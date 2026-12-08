//! A bounded metadata inventory. Never execute a discovered program or read
//! a project configuration, transcript or network endpoint here.
use crate::tool_trace::agent::Agent;
use std::{
    env, fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Candidate {
    pub agent: Agent,
    pub executable: bool,
    pub desktop: bool,
    pub legacy_terminal: bool,
    pub settings_present: bool,
    pub sessions: bool,
}

#[derive(Default)]
pub struct Inventory {
    pub candidates: Vec<Candidate>,
    pub partial: bool,
}

pub fn location(key: &str, default: PathBuf) -> PathBuf {
    env::var_os(key)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or(default)
}

pub fn pi_home(home: &Path) -> PathBuf {
    location("PI_CODING_AGENT_DIR", home.join(".pi/agent"))
}
pub fn pi_sessions(home: &Path) -> PathBuf {
    location(
        "PI_CODING_AGENT_SESSION_DIR",
        pi_home(home).join("sessions"),
    )
}
pub fn opencode_service(home: &Path) -> PathBuf {
    location("XDG_STATE_HOME", home.join(".local/state")).join("opencode/service.json")
}
pub fn claude_home(home: &Path) -> PathBuf {
    location("CLAUDE_CONFIG_DIR", home.join(".claude"))
}

pub fn discover(root: &Path) -> Inventory {
    static BUSY: AtomicBool = AtomicBool::new(false);
    let incomplete = || Inventory {
        partial: true,
        ..Default::default()
    };
    let Some(home) = env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
    else {
        return incomplete();
    };
    if BUSY.swap(true, Ordering::AcqRel) {
        return incomplete();
    }
    let root = root.to_owned();
    let (tx, rx) = mpsc::sync_channel(1);
    if std::thread::Builder::new()
        .name("agent-inventory".into())
        .spawn(move || {
            let path = env::var_os("PATH").unwrap_or_default();
            let result = scan(
                &root,
                &home,
                env::split_paths(&path),
                Path::new("/Applications"),
            );
            BUSY.store(false, Ordering::Release);
            let _ = tx.send(result);
        })
        .is_err()
    {
        BUSY.store(false, Ordering::Release);
        return incomplete();
    }
    rx.recv_timeout(Duration::from_millis(350))
        .unwrap_or_else(|_| incomplete())
}

// A Claude chat application alone does not imply a local Code runtime.
fn code_runtime(home: &Path) -> bool {
    let base = home.join("Library/Application Support/Claude/claude-code");
    if !base.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return false;
    }
    fs::read_dir(base).is_ok_and(|entries| {
        entries.take(32).flatten().any(|entry| {
            entry.file_type().is_ok_and(|t| t.is_dir())
                && entry
                    .path()
                    .join("claude.app/Contents/MacOS/claude")
                    .symlink_metadata()
                    .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
    })
}

fn scan(root: &Path, home: &Path, paths: impl Iterator<Item = PathBuf>, apps: &Path) -> Inventory {
    let mut result = Inventory::default();
    let mut bins = vec![];
    for dir in paths
        .chain([home.join(".local/bin"), home.join(".opencode/bin")])
        .take(48)
    {
        if !dir.is_absolute() || dir.starts_with(root) {
            continue;
        }
        let Ok(bin) = dir.canonicalize() else {
            continue;
        };
        if !bin.starts_with(root)
            && !bins.contains(&bin)
            && bin
                .metadata()
                .is_ok_and(|m| m.is_dir() && m.permissions().mode() & 0o002 == 0)
        {
            bins.push(bin)
        }
    }
    for agent in Agent::ALL {
        let (names, app, settings): (&[&str], &str, PathBuf) = match agent {
            Agent::Codex => (
                &["codex"],
                "ChatGPT.app",
                location("CODEX_HOME", home.join(".codex")).join("config.toml"),
            ),
            Agent::ClaudeCode => (
                &["claude"],
                "Claude.app",
                claude_home(home).join("settings.json"),
            ),
            Agent::Pi => (&["pi"], "", pi_home(home).join("settings.json")),
            Agent::CursorEditor => (&["cursor"], "Cursor.app", home.join(".cursor/hooks.json")),
            Agent::CursorTerminal => (
                &["cursor-agent", "grok", "grok-build"],
                "",
                home.join(".grok/hooks"),
            ),
            Agent::OpenCode => (
                &["opencode", "opencode2"],
                "OpenCode.app",
                location(
                    "OPENCODE_CONFIG_DIR",
                    location("XDG_CONFIG_HOME", home.join(".config")).join("opencode"),
                )
                .join("opencode.json"),
            ),
        };
        let installed = |name: &str| {
            bins.iter().any(|dir| {
                let path = dir.join(name);
                let Ok(real) = path.canonicalize() else {
                    return false;
                };
                !real.starts_with(root)
                    && real.metadata().is_ok_and(|m| {
                        m.is_file()
                            && m.permissions().mode() & 0o111 != 0
                            && m.permissions().mode() & 0o002 == 0
                    })
            })
        };
        let executable = names.iter().any(|name| installed(name));
        let legacy_terminal = agent == Agent::CursorTerminal
            && installed("cursor-agent")
            && !installed("grok")
            && !installed("grok-build");
        let desktop = !app.is_empty()
            && (agent != Agent::ClaudeCode || code_runtime(home))
            && [apps.to_owned(), home.join("Applications")]
                .iter()
                .any(|dir| {
                    dir.join(app).join("Contents/MacOS").is_dir()
                        || (agent == Agent::CursorEditor
                            && dir.join("Grok Build.app/Contents/MacOS").is_dir())
                });
        let metadata = |p: &Path| fs::symlink_metadata(p).ok();
        let settings_present = (agent == Agent::OpenCode
            && metadata(&opencode_service(home)).is_some_and(|m| m.is_file()))
            || !settings.starts_with(root)
                && metadata(&settings)
                    .is_some_and(|m| m.is_file() || (agent == Agent::CursorTerminal && m.is_dir()));
        let sessions =
            agent == Agent::Pi && metadata(&pi_sessions(home)).is_some_and(|m| m.is_dir());
        if executable || desktop || sessions || settings_present {
            result.candidates.push(Candidate {
                agent,
                executable,
                legacy_terminal,
                desktop,
                settings_present,
                sessions,
            });
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;
    #[test]
    fn desktop_code_requires_a_runtime_and_shares_the_cli_row() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let apps = home.join("apps");
        fs::create_dir_all(apps.join("Claude.app/Contents/MacOS")).unwrap();
        let find = || {
            scan(&home.join("project"), home, std::iter::empty(), &apps)
                .candidates
                .into_iter()
                .filter(|c| c.agent == Agent::ClaudeCode && c.desktop)
                .count()
        };
        assert_eq!(find(), 0);
        let runtime = home.join(
            "Library/Application Support/Claude/claude-code/1/claude.app/Contents/MacOS/claude",
        );
        fs::create_dir_all(runtime.parent().unwrap()).unwrap();
        fs::write(&runtime, []).unwrap();
        fs::set_permissions(&runtime, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(find(), 1);
    }
    #[test]
    fn terminal_compatibility_files_do_not_duplicate_editor_discovery() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let bin = home.join("bin");
        fs::create_dir_all(home.join(".cursor")).unwrap();
        fs::write(home.join(".cursor/hooks.json"), "{}").unwrap();
        fs::create_dir(&bin).unwrap();
        for name in ["cursor-agent", "grok"] {
            let path = bin.join(name);
            fs::write(&path, "do not run").unwrap();
            fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
            let inventory = scan(&home.join("repo"), home, [bin.clone()].into_iter(), home);
            assert_eq!(
                inventory
                    .candidates
                    .iter()
                    .filter(|c| c.agent == Agent::CursorEditor)
                    .count(),
                1
            );
            let terminal = inventory
                .candidates
                .iter()
                .filter(|c| c.agent == Agent::CursorTerminal)
                .collect::<Vec<_>>();
            assert_eq!(terminal.len(), 1);
            assert_eq!(terminal[0].legacy_terminal, name == "cursor-agent");
        }
    }
    #[test]
    fn inventory_never_runs_candidates_or_follows_checkout_commands() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let root = home.join("project");
        let bin = home.join("bin");
        for dir in [&root, &bin] {
            fs::create_dir(dir).unwrap()
        }
        for file in [root.join("claude"), bin.join("pi")] {
            fs::write(&file, "#!/bin/sh\nexit 1").unwrap();
            fs::set_permissions(&file, fs::Permissions::from_mode(0o700)).unwrap();
        }
        symlink(root.join("claude"), bin.join("claude")).unwrap();
        symlink("missing", bin.join("grok")).unwrap();
        fs::create_dir_all(home.join(".cursor")).unwrap();
        fs::write(home.join(".cursor/hooks.json"), b"SECRET").unwrap();
        let result = scan(
            &root,
            &home,
            [root.clone(), bin.clone(), bin].into_iter(),
            &home,
        );
        let find = |a| result.candidates.iter().find(|c| c.agent == a);
        assert!(find(Agent::ClaudeCode).is_none_or(|c| !c.executable));
        assert!(find(Agent::CursorTerminal).is_none_or(|c| !c.executable));
        assert!(find(Agent::Pi).unwrap().executable);
        assert!(!find(Agent::CursorEditor).unwrap().executable);
        assert_eq!(
            result
                .candidates
                .iter()
                .filter(|c| c.agent == Agent::Pi)
                .count(),
            1
        );
        assert_eq!(
            fs::read(home.join(".cursor/hooks.json")).unwrap(),
            b"SECRET"
        );
    }
}
