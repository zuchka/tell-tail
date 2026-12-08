//! Only owned settings are editable. A configured exporter is distinct from a
//! receiver currently getting results, which Watch checks on attachment.
use super::{CollectorCommand, Paths, read, read_optional, setup_config};
use std::{io, process::Command};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Capture {
    pub enabled: bool,
    pub inspect: bool,
    pub needs_upgrade: bool,
    ports: Option<(u16, u16)>,
}

impl Capture {
    pub fn read() -> io::Result<Self> {
        Self::at(&Paths::discover()?)
    }

    fn at(paths: &Paths) -> io::Result<Self> {
        let config = read_optional(&paths.config)?.unwrap_or_default();
        let exporter = setup_config::has_otel(&config)?;
        let conflict = || io::Error::other("Other or edited exporter · left unchanged");
        if !paths.root.join("install.json").try_exists()? {
            if exporter || paths.plist.try_exists()? {
                return Err(conflict());
            }
            return Ok(Self::default());
        }
        let install = paths.install()?;
        if install.config != paths.config
            || (exporter || super::shared::only(paths) && super::clients::active(&paths.root))
                != paths.plist.try_exists()?
        {
            return Err(conflict());
        }
        if exporter && !setup_config::is_enabled(&config, &read(&paths.root.join("otel.toml"))?) {
            return Err(conflict());
        }
        let old = install.version.as_deref().is_none_or(|v| {
            let mut parts = v.split('.');
            parts.next() == Some("0")
                && parts
                    .next()
                    .and_then(|s| s.parse::<u32>().ok())
                    .is_some_and(|minor| minor < 7)
        });
        Ok(Self {
            enabled: exporter,
            inspect: exporter && install.inspect_calls,
            needs_upgrade: exporter && (old || install.command == CollectorCommand::Mcp),
            ports: Some((install.trace_port, install.web_port)),
        })
    }

    fn arguments(self, enabled: bool, inspect: bool, upgrade: bool) -> Vec<String> {
        match (self.enabled, enabled) {
            (false, true) => {
                let mut args = vec!["enable".into()];
                if let Some((trace, web)) = self.ports {
                    args.extend([format!("--trace-port={trace}"), format!("--web-port={web}")]);
                }
                if inspect {
                    args.push("--inspect-calls".into());
                }
                args
            }
            (true, false) => vec!["disable".into()],
            (true, true) if inspect != self.inspect => {
                vec!["upgrade".into(), format!("--inspect-calls={inspect}")]
            }
            (true, true) | (false, false) if upgrade && (self.enabled || self.ports.is_some()) => {
                vec!["upgrade".into()]
            }
            _ => vec![],
        }
    }

    /// Reuse the locked, reversible service lifecycle. Its output belongs to
    /// the standalone CLI and must never be printed into the active terminal.
    pub fn apply(self, enabled: bool, inspect: bool, upgrade: bool) -> io::Result<()> {
        let args = self.arguments(enabled, inspect, upgrade);
        if args.is_empty() {
            return Ok(());
        }
        if Self::read()? != self {
            return Err(io::Error::other("Settings changed while choosing"));
        }
        let result = Command::new(std::env::current_exe()?)
            .arg("tracing")
            .args(args)
            .output()?;
        if !result.status.success() {
            return Err(io::Error::other("Could not update Codex capture"));
        }
        let now = Self::read()?;
        if now.enabled != enabled || now.inspect != inspect || now.needs_upgrade {
            return Err(io::Error::other("Could not verify Codex capture"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tool_trace::service::Args;
    use clap::Parser;
    use std::fs;

    #[test]
    fn choose_one_lifecycle_change_or_leave_the_receiver_alone() {
        let off = Capture::default();
        let on = Capture {
            enabled: true,
            ..off
        };
        let inspect = Capture {
            inspect: true,
            ..on
        };
        for (was, enabled, detail, expected) in [
            (on, true, false, vec!["upgrade"]),
            (
                Capture {
                    ports: Some((12345, 23456)),
                    ..off
                },
                false,
                false,
                vec!["upgrade"],
            ),
            (off, true, true, vec!["enable", "--inspect-calls"]),
            (off, true, false, vec!["enable"]),
            (on, true, true, vec!["upgrade", "--inspect-calls=true"]),
            (
                inspect,
                true,
                false,
                vec!["upgrade", "--inspect-calls=false"],
            ),
            (inspect, false, false, vec!["disable"]),
            (
                Capture {
                    needs_upgrade: true,
                    ..on
                },
                true,
                false,
                vec!["upgrade"],
            ),
            (
                Capture {
                    ports: Some((12345, 23456)),
                    ..off
                },
                true,
                false,
                vec!["enable", "--trace-port=12345", "--web-port=23456"],
            ),
        ] {
            let args = was.arguments(enabled, detail, true);
            assert_eq!(args, expected);
            assert!(
                Args::try_parse_from(std::iter::once("tracing".to_owned()).chain(args)).is_ok()
            );
        }
        for was in [
            off,
            on,
            inspect,
            Capture {
                needs_upgrade: true,
                ..on
            },
        ] {
            assert!(was.arguments(was.enabled, was.inspect, false).is_empty());
        }
    }

    #[test]
    fn read_owned_exporter_and_recognize_a_disabled_installation() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths {
            root: dir.path().to_owned(),
            config: dir.path().join("config.toml"),
            plist: dir.path().join("agent.plist"),
            domain: String::new(),
            label: String::new(),
        };
        assert_eq!(Capture::at(&paths).unwrap(), Capture::default());
        let fragment = setup_config::fragment(34567, "fixture", true);
        fs::write(&paths.config, &fragment).unwrap();
        assert!(Capture::at(&paths).is_err());
        fs::write(
            paths.root.join("install.json"),
            serde_json::json!({
                "command":"ai", "version":"0.7.0", "config":paths.config, "trace_port":34567,
                "web_port":45678, "inspect_calls":true, "trace_links":true,
            })
            .to_string(),
        )
        .unwrap();
        fs::write(&paths.plist, "fixture").unwrap();
        fs::write(paths.root.join("otel.toml"), &fragment).unwrap();
        let active = Capture::at(&paths).unwrap();
        assert!(active.enabled && active.inspect && !active.needs_upgrade);
        fs::write(&paths.config, fragment.replace("fixture", "edited")).unwrap();
        assert!(Capture::at(&paths).is_err());
        fs::remove_file(&paths.plist).unwrap();
        fs::write(&paths.config, "").unwrap();
        let off = Capture::at(&paths).unwrap();
        assert!(!off.enabled && !off.inspect);
        assert_eq!(off.ports, active.ports);
    }
}
