//! Only the read-side lifecycle primitives are used by doctor.
use super::{Install, Paths, launchctl, plist, read, read_optional, setup_config};
use crate::doctor::{NONE, Report, Status, collector::Target};
use std::{fs, io, os::unix::fs::PermissionsExt};

pub(crate) fn inspect(r: &mut Report) -> Option<Target> {
    let paths = Paths::discover();
    match paths.and_then(|p| inspect_paths(r, &p, || launchctl(&["print", &p.job()]))) {
        Ok(target) => target,
        Err(_) => {
            for (code, source) in [
                ("managed.install", "installation_metadata"),
                ("managed.service", "launch_agent"),
                ("exporter.config", "owned_exporter"),
            ] {
                r.check(
                    code,
                    Status::Broken,
                    source,
                    None,
                    "Managed setup could not be inspected.",
                    "Check ownership and readability of the managed setup files.",
                );
            }
            None
        }
    }
}

fn inspect_paths(
    r: &mut Report,
    p: &Paths,
    loaded: impl FnOnce() -> io::Result<bool>,
) -> io::Result<Option<Target>> {
    use Status::{Broken, Disabled, Ok as Healthy, Unsupported};
    let now = Some(r.checked_at_ms());
    let metadata = read_optional(&p.root.join("install.json"))?;
    let definition = read_optional(&p.plist);
    let config = read_optional(&p.config).map(Option::unwrap_or_default);
    let has_exporter = config
        .as_ref()
        .ok()
        .and_then(|s| setup_config::has_otel(s).ok());
    let Some(metadata) = metadata else {
        let orphan = !matches!(definition, Ok(None)) || p.root.join("otel.toml").try_exists()?;
        let status = if orphan { Broken } else { Disabled };
        let find = if orphan {
            "Managed setup files exist without an installation manifest."
        } else {
            "No managed tracing installation was found."
        };
        let act = if orphan {
            "Review the incomplete managed installation."
        } else {
            "Use tracing enable if managed capture is needed."
        };
        r.check(
            "managed.install",
            status,
            "installation_metadata",
            now,
            find,
            act,
        );
        r.check("managed.service", status, "launch_agent", None, find, act);
        let (state, f, a) = match has_exporter {
            Some(true) => (
                Unsupported,
                "The client has an exporter outside managed ownership.",
                "Inspect that exporter in its owning configuration.",
            ),
            Some(false) => (status, find, act),
            None => (
                Broken,
                "The client configuration could not be read as TOML.",
                "Check access to the client configuration and its TOML syntax.",
            ),
        };
        r.check("exporter.config", state, "owned_exporter", now, f, a);
        return Ok(None);
    };
    let install: Install = serde_json::from_str(&metadata).map_err(io::Error::other)?;
    if install.trace_port == 0 || install.web_port == 0 || install.trace_port == install.web_port {
        return Err(io::Error::other("invalid ports"));
    }
    let is_loaded = loaded();
    let same_home = install.config == p.config;
    let intentionally_off = matches!(definition, Ok(None))
        && matches!(is_loaded, Ok(false))
        && same_home
        && has_exporter == Some(false);
    let definition_matches =
        definition.ok().flatten().as_deref() == Some(&plist(&p.root, &install, &p.label));
    let bin = fs::symlink_metadata(p.root.join("tell-tail"))
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
    r.check(
        "managed.install",
        if bin { Healthy } else { Broken },
        "installation_metadata",
        now,
        if bin {
            "The managed collector executable and manifest are present."
        } else {
            "The installed executable is missing or is not executable."
        },
        if bin {
            NONE
        } else {
            "Review the managed collector installation."
        },
    );
    let (s, f, a) = if intentionally_off {
        (
            Disabled,
            "Managed tracing is disabled.",
            "Use tracing enable if managed capture is needed.",
        )
    } else if !definition_matches {
        (
            Broken,
            "The launch agent definition is missing or differs from the owned definition.",
            "Review the launch agent before using managed setup.",
        )
    } else if matches!(is_loaded, Ok(true)) {
        (Healthy, "launchd has loaded the owned launch agent.", NONE)
    } else if is_loaded.is_err() {
        (
            Status::Degraded,
            "The launchd service query did not complete.",
            "Retry in the collector owner's login session.",
        )
    } else {
        (
            Broken,
            "The owned launch agent is present but is not loaded.",
            "Review the collector login service with tracing status.",
        )
    };
    r.check("managed.service", s, "launch_agent", now, f, a);
    let (s, f, a) = if intentionally_off {
        (
            Disabled,
            "The owned exporter has been removed from the client.",
            "Use tracing enable if tool capture is needed.",
        )
    } else if super::shared::only(p) {
        if has_exporter == Some(true) {
            (
                Unsupported,
                "The Codex exporter is managed separately from this receiver.",
                NONE,
            )
        } else {
            (
                Disabled,
                "The shared receiver has no managed Codex exporter.",
                NONE,
            )
        }
    } else if !same_home {
        (
            Broken,
            "The managed exporter belongs to a different Codex configuration.",
            "Inspect it using the Codex home that owns this installation.",
        )
    } else if config.is_ok_and(|v| exporter_matches(p, &install, &v)) {
        (
            Healthy,
            "The client exporter matches the managed fragment, port and credential.",
            NONE,
        )
    } else {
        (
            Broken,
            "The exporter, credential or owned fragment is missing or differs from the managed configuration.",
            "Review the owned exporter and the active client configuration.",
        )
    };
    r.check("exporter.config", s, "owned_exporter", now, f, a);
    Ok(
        (definition_matches && matches!(is_loaded, Ok(true))).then_some(Target {
            web: install.web_port,
            trace: Some(install.trace_port),
        }),
    )
}

fn exporter_matches(p: &Paths, install: &Install, config: &str) -> bool {
    let path = p.root.join("trace.key");
    let valid = fs::symlink_metadata(&path)
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o077 == 0);
    if !valid {
        return false;
    }
    let (Ok(key), Ok(owned)) = (read(&path), read(&p.root.join("otel.toml"))) else {
        return false;
    };
    let key = key.trim();
    key.len() == 64
        && key.bytes().all(|b| b.is_ascii_hexdigit())
        && setup_config::is_enabled(
            &owned,
            &setup_config::fragment(install.trace_port, key, install.trace_links),
        )
        && setup_config::is_enabled(config, &owned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tool_trace::service::CollectorCommand;
    #[test]
    fn reads_only_owned_configuration_and_distinguishes_unloaded_from_disabled() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().to_owned();
        let p = Paths {
            plist: root.join("agent.plist"),
            config: root.join("config.toml"),
            root,
            domain: "fixture".into(),
            label: "fixture".into(),
        };
        let i = Install {
            version: None,
            command: CollectorCommand::Desktop,
            config: p.config.clone(),
            inspect_calls: false,
            trace_links: false,
            web_port: 10001,
            trace_port: 10002,
        };
        fs::write(p.root.join("install.json"), serde_json::to_vec(&i).unwrap()).unwrap();
        let bin = p.root.join("tell-tail");
        fs::write(&bin, "").unwrap();
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o700)).unwrap();
        let key = "a".repeat(64);
        let k = p.root.join("trace.key");
        fs::write(&k, &key).unwrap();
        fs::set_permissions(&k, fs::Permissions::from_mode(0o600)).unwrap();
        let frag = setup_config::fragment(i.trace_port, &key, false);
        fs::write(p.root.join("otel.toml"), &frag).unwrap();
        fs::write(&p.config, &frag).unwrap();
        fs::write(&p.plist, plist(&p.root, &i, &p.label)).unwrap();
        let run = |loaded| {
            let mut r = Report::new(100);
            let target = inspect_paths(&mut r, &p, || Ok(loaded)).unwrap();
            let v = serde_json::to_value(&r).unwrap();
            assert!(!v.to_string().contains(&key));
            let results = v["checks"]
                .as_array()
                .unwrap()
                .iter()
                .map(|c| c["status"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>();
            (target.is_some(), results)
        };
        assert_eq!(run(true).1, ["ok", "ok", "ok"]);
        fs::remove_file(&p.config).unwrap();
        fs::create_dir(&p.config).unwrap();
        assert!(run(true).0);
        assert_eq!(run(true).1, ["ok", "ok", "broken"]);
        fs::remove_dir(&p.config).unwrap();
        fs::write(&p.config, "[otel]\nlog_user_prompt=true\n").unwrap();
        assert_eq!(run(true).1, ["ok", "ok", "broken"]);
        assert!(!run(false).0);
        assert_eq!(run(false).1[1], "broken");
        fs::write(p.root.join("receiver-only"), "1").unwrap();
        assert_eq!(run(true).1, ["ok", "ok", "unsupported"]);
        fs::write(&p.config, "").unwrap();
        assert_eq!(run(true).1, ["ok", "ok", "disabled"]);
        assert!(run(true).0);
        fs::remove_file(&p.plist).unwrap();
        assert_eq!(run(false).1, ["ok", "disabled", "disabled"]);
    }
}
