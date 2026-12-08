//! A single LaunchAgent may have no Codex exporter. Never use an unrelated
//! running job or take ownership of a plist by label alone.
use super::{change::Change, *};
use crate::tool_trace::{agent::Agent, bridge::Grant};

pub(super) fn only(paths: &Paths) -> bool {
    paths.root.join("receiver-only").is_file()
}

/// Keep the client edits reversible until the last reviewed preference commits.
pub fn apply(changes: &[Change], finish: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
    if changes.is_empty() {
        return finish();
    }
    if !cfg!(target_os = "macos") {
        return Err(io::Error::other("Login service unavailable"));
    }
    let paths = Paths::discover()?;
    private_dir(&paths.root)?;
    private_dir(&paths.root.join("trace.agents"))?;
    let lock = paths.root.join("setup.lock");
    let guard = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&lock)
        .map_err(|_| io::Error::other("Another setup is in progress"))?;
    let result = apply_at(&paths, changes, &std::env::current_exe()?, finish);
    drop(guard);
    let _ = fs::remove_file(lock);
    result
}

pub(super) fn apply_at(
    paths: &Paths,
    changes: &[Change],
    binary: &Path,
    finish: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    for c in changes {
        c.check()?
    }
    let installed = paths.root.join("install.json").try_exists()?;
    let was_loaded = launchctl(&["print", &paths.job()])?;
    let old_plist = read_optional(&paths.plist)?;
    let owned = || io::Error::other("Service ownership changed · setup skipped");
    let install = if installed {
        paths.install()?
    } else {
        Install {
            version: Some(env!("CARGO_PKG_VERSION").into()),
            command: CollectorCommand::Ai,
            config: paths.config.clone(),
            inspect_calls: false,
            trace_links: false,
            trace_port: 63701,
            web_port: 61193,
        }
    };
    if (was_loaded && old_plist.is_none())
        || old_plist
            .as_ref()
            .is_some_and(|p| !installed || *p != plist(&paths.root, &install, &paths.label))
    {
        return Err(owned());
    }
    if was_loaded && snapshot(install.web_port).is_none_or(|s| s["agent_scope"] != 2) {
        return Err(io::Error::other(
            "Collector needs repair or upgrade. Check s",
        ));
    }
    let codex = old_plist.is_some() && !only(paths);
    if !was_loaded {
        let _trace = TcpListener::bind((Ipv4Addr::LOCALHOST, install.trace_port))?;
        let _web = TcpListener::bind((Ipv4Addr::LOCALHOST, install.web_port))?;
    }
    let mut edits = changes.to_vec();
    let mut stage = |path: PathBuf, value: String| -> io::Result<()> {
        let mut edit = Change::read(path)?;
        edit.after = Some(value);
        edits.push(edit);
        Ok(())
    };
    let executable = paths.root.join("tell-tail");
    if !installed {
        if executable.try_exists()? || paths.root.join("otel.toml").try_exists()? {
            return Err(owned());
        }
        let key = receiver::token(&paths.root.join("trace.key"))?;
        stage(
            paths.root.join("install.json"),
            serde_json::to_string(&install)?,
        )?;
        stage(
            paths.root.join("otel.toml"),
            setup_config::fragment(install.trace_port, &key, false),
        )?;
    }
    if !codex {
        stage(paths.root.join("receiver-only"), "1".into())?;
    }
    if !was_loaded {
        lifecycle::copy_binary(binary, &executable)?;
        stage(
            paths.plist.clone(),
            plist(&paths.root, &install, &paths.label),
        )?;
    }
    let mut stopped = false;
    let mut started = false;
    let result = clients::transaction(&edits, || {
        let needed = codex || clients::active(&paths.root);
        // Restart on revoke to clear every retained private revision.
        let revoke = changes.iter().any(|e| {
            e.path.extension().is_some_and(|v| v == "grant")
                && e.before.is_some()
                && e.before != e.after
        });
        if was_loaded && (!needed || revoke) {
            lifecycle::stop(paths, &install)?;
            stopped = true;
        }
        if !needed {
            let mut removal = Change::read(paths.plist.clone())?;
            if removal.before != Some(plist(&paths.root, &install, &paths.label)) {
                return Err(owned());
            }
            removal.after = None;
            return clients::transaction(&[removal], finish);
        } else {
            if !was_loaded || stopped {
                started = true;
                lifecycle::start(paths, &install)?;
            }
            if !healthy(&install)
                || snapshot(install.web_port).is_none_or(|s| s["agent_scope"] != 2)
            {
                return Err(io::Error::other("Local receiver did not verify"));
            }
        }
        finish()
    });
    if result.is_err() {
        if started {
            let _ = lifecycle::stop(paths, &install);
        }
        if stopped && lifecycle::start(paths, &install).is_err() {
            return Err(io::Error::other(
                "Settings restored · collector restart failed",
            ));
        }
        if !installed {
            let _ = fs::remove_file(executable);
        }
    }
    result
}

pub(super) fn remove_clients(paths: &Paths) -> io::Result<()> {
    let dir = paths.root.join("trace.agents");
    let mut changes = vec![];
    for agent in Agent::ALL {
        if Grant::path(&dir, agent).try_exists()? {
            changes.extend(clients::removal(
                &paths.root,
                agent,
                paths.install()?.trace_port,
            )?);
        }
    }
    clients::transaction(&changes, || Ok(()))?;
    let _ = fs::remove_dir(dir);
    Ok(())
}

/// Authenticated transport only. Checks bypass decoding, queues and archives.
pub fn check(agent: Agent) -> String {
    let probe = || -> Option<String> {
        let paths = Paths::discover().ok()?;
        let install = paths.install().ok()?;
        let snapshot = snapshot(install.web_port)?;
        if snapshot["receiver_version"] != 1 {
            return Some("Older collector · delivery unverified".into());
        }
        let (route, key, kind) = if agent == Agent::Codex {
            (
                "check".into(),
                read(&paths.root.join("trace.key")).ok()?.trim().to_owned(),
                "application/x-protobuf",
            )
        } else {
            let grant = Grant::read(&paths.root.join("trace.agents"), agent).ok()?;
            (
                format!("agents/{}/check", agent.client()),
                grant.token,
                "application/json",
            )
        };
        let client: ureq::Agent = ureq::Agent::config_builder()
            .proxy(None)
            .max_redirects(0)
            .timeout_global(Some(Duration::from_millis(750)))
            .build()
            .into();
        let status = client
            .post(format!(
                "http://127.0.0.1:{}/v1/{route}",
                install.trace_port
            ))
            .content_type(kind)
            .header("x-tell-tail-probe-key", &key)
            .send("")
            .ok()?
            .status();
        if !status.is_success() {
            return None;
        }
        let id = serde_json::to_value(agent).ok()?;
        let last = snapshot["agent_results"][id.as_str()?].as_i64();
        Some(match last {
            None => "Delivery OK · waiting for first result".into(),
            Some(t) => format!(
                "Delivery OK · last result {}s ago",
                (crate::mcp::time::now_ms() - t).max(0) / 1000
            ),
        })
    };
    probe().unwrap_or_else(|| "Delivery unavailable · check setup or retry".into())
}
