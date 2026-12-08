//! Only the selected desktop adapters run. Never create a trace receiver or
//! a second history writer for a project.
use crate::{
    mcp::{cli::Args, discovery, model::Host, runtime::Running, time::now_ms},
    monitor::{
        collector::Collector,
        frame::{Frame, Row},
    },
    project::settings::Source,
    runtime::Signals,
};
use clap::Parser;
use std::{io, path::PathBuf};

pub(super) fn candidates() -> (Vec<Source>, bool) {
    let Some(home) = std::env::var_os("HOME") else {
        return (vec![], false);
    };
    let found = discovery::discover(&discovery::defaults(&PathBuf::from(home)));
    let mut sources: Vec<_> = [Host::CodexDesktop, Host::ClaudeDesktop]
        .into_iter()
        .filter(|host| found.candidates.iter().any(|c| c.host == *host))
        .map(Source::Desktop)
        .collect();
    let configured = port().is_some();
    if configured
        || (cfg!(all(feature = "web", target_os = "macos"))
            && sources.contains(&Source::Desktop(Host::CodexDesktop)))
    {
        sources.insert(0, Source::CodexTools);
    }
    (sources, configured)
}

/// Only invoked by the explicit confirmation in the terminal. Use the
/// installed lifecycle command so ownership, rollback and lock checks apply.
pub(super) fn enable() -> io::Result<()> {
    let result = std::process::Command::new(std::env::current_exe()?)
        .args(["tracing", "enable"])
        .output()?;
    if result.status.success() && port().is_some() {
        Ok(())
    } else {
        Err(io::Error::other(
            "Setup failed. Check tell-tail tracing status",
        ))
    }
}

pub(super) fn port() -> Option<u16> {
    #[cfg(feature = "web")]
    {
        crate::tool_trace::service::project_port()
    }
    #[cfg(not(feature = "web"))]
    {
        None
    }
}

pub(super) struct Desktop {
    running: Running,
    collector: Collector,
    hosts: Vec<Host>,
}

impl Desktop {
    pub(super) fn start(sources: &[Source], signals: &Signals) -> io::Result<Option<Self>> {
        let hosts: Vec<_> = sources
            .iter()
            .filter_map(|s| match s {
                Source::Desktop(host) => Some(*host),
                _ => None,
            })
            .collect();
        if hosts.is_empty() {
            return Ok(None);
        }
        let mut args = Args::parse_from(["mcp", "--output=tui"]);
        if let [host] = hosts.as_slice() {
            args.source = Some(*host);
        }
        let running = Running::start(&args, signals.requested.clone())?;
        let collector = Collector::new(&running, false);
        Ok(Some(Self {
            running,
            collector,
            hosts,
        }))
    }

    pub(super) fn frame(&mut self, at: i64) -> io::Result<Frame> {
        if self.running.is_finished() {
            return Err(io::Error::other("Desktop log collection stopped"));
        }
        let mut frame = self.collector.frame(at)?;
        let store = self
            .running
            .shared
            .lock()
            .map_err(|_| io::Error::other("Desktop log reader failed"))?;
        for host in &self.hosts {
            let prefix = format!("mcp:{}:", host.client_id());
            if !frame.rows.iter().any(|r| r.key.starts_with(&prefix)) {
                let following = store.sources.iter().any(|s| s.host == *host);
                let mut row = Row::empty(
                    prefix,
                    format!("{} MCP", host.label().trim_end_matches(" Desktop")),
                    if following { "No events" } else { "No log yet" },
                    frame.at_ms,
                );
                row.context.push(
                    if following {
                        "Waiting for a new MCP event"
                    } else {
                        "No supported log is open"
                    }
                    .into(),
                );
                row.context.push("Desktop-wide · all chats".into());
                frame.push(row);
            }
        }
        Ok(frame)
    }
}

pub(super) fn receiver() -> Option<(u16, bool)> {
    #[cfg(feature = "web")]
    {
        let port = port()?;
        let health = crate::tool_trace::service::snapshot(port)?;
        Some((port, health["status"] == "waiting_for_exporter"))
    }
    #[cfg(not(feature = "web"))]
    {
        None
    }
}

pub(super) fn offline(at: i64) -> Row {
    let mut row = Row::empty("tools:codex".into(), "Codex".into(), "Offline", at);
    row.context = vec![
        "Check tell-tail tracing status".into(),
        "Run tell-tail . again after reconnecting".into(),
    ];
    row
}

pub(super) fn managed(
    (port, setup): (u16, bool),
    sources: &[Source],
    signals: &Signals,
    watch: impl FnOnce(&mut dyn FnMut() -> io::Result<Frame>) -> io::Result<i32>,
) -> io::Result<i32> {
    use crate::monitor::scope::AgentScope;
    let scope = AgentScope {
        codex_mcp: sources.contains(&Source::Desktop(Host::CodexDesktop)),
        claude_mcp: false,
    };
    // The managed LaunchAgent follows only Codex. Claude remains a
    // session-owned follower, including during a collector disconnect.
    let mut claude = if sources.contains(&Source::Desktop(Host::ClaudeDesktop)) {
        Desktop::start(&[Source::Desktop(Host::ClaudeDesktop)], signals)?
    } else {
        None
    };
    super::super::attach::with_reader(port, Some(scope), |read| {
        watch(&mut || {
            let mut f = read()?;
            // The project owns live file readers. Never align new file data
            // with a stale remote clock or present stale agent rows as live.
            if f.connection.is_some() {
                f.rows.clear();
                f.at_ms = now_ms();
            }
            if !f.rows.iter().any(|r| r.key == "tools:codex") {
                let (status, hint) = if f.connection.is_some() {
                    ("Offline", "Check tell-tail tracing status")
                } else if setup {
                    ("No results", "Restart Codex once after first setup")
                } else {
                    ("No results", "Waiting for a Codex tool result")
                };
                let mut row = Row::empty("tools:codex".into(), "Codex".into(), status, f.at_ms);
                row.context = vec![hint.into(), "Desktop-wide · all chats".into()];
                f.push(row);
            }
            let prefix = format!("mcp:{}:", Host::CodexDesktop.client_id());
            if scope.codex_mcp && !f.rows.iter().any(|r| r.key.starts_with(&prefix)) {
                let mut row = Row::empty(
                    prefix,
                    "Codex MCP".into(),
                    if f.connection.is_some() {
                        "Offline"
                    } else {
                        "No events"
                    },
                    f.at_ms,
                );
                row.context
                    .push("No MCP events available · all chats".into());
                f.push(row);
            }
            if let Some(claude) = &mut claude {
                let local = claude.frame(f.at_ms)?;
                f.omitted += local.omitted;
                for row in local.rows {
                    f.push(row);
                }
            }
            Ok(f)
        })
    })
}
