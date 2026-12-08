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

pub(super) fn candidates() -> Vec<Source> {
    let Some(home) = std::env::var_os("HOME") else {
        return vec![];
    };
    let found = discovery::discover(&discovery::defaults(&PathBuf::from(home)));
    [Host::CodexDesktop, Host::ClaudeDesktop]
        .into_iter()
        .filter(|host| found.candidates.iter().any(|c| c.host == *host))
        .map(Source::Desktop)
        .collect()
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

pub(super) fn receiver() -> Option<(u16, bool, bool)> {
    #[cfg(feature = "web")]
    {
        let port = crate::tool_trace::service::project_port()?;
        let health = crate::tool_trace::service::snapshot(port)?;
        Some((
            port,
            health["status"] == "waiting_for_exporter",
            health["agent_scope"] == 2,
        ))
    }
    #[cfg(not(feature = "web"))]
    {
        None
    }
}

use crate::{monitor::scope::AgentScope, project::scope::Project, tool_trace::agent::Agent};

pub(super) fn fill(f: &mut Frame, scope: AgentScope, connected: bool, setup: bool) {
    for a in Agent::ALL {
        if scope.includes(a) && !f.rows.iter().any(|r| r.key == a.key()) {
            let (status, hint) = if !connected || f.connection.is_some() {
                ("Offline", "s Settings, then Enter to reconnect")
            } else if setup && a == Agent::Codex {
                ("No results", "Restart Codex once after first setup")
            } else {
                ("No results", "Waiting for a tool result")
            };
            let mut row = Row::empty(a.key().into(), a.label().into(), status, f.at_ms);
            row.context = vec![
                hint.into(),
                if a == Agent::Codex {
                    "Desktop-wide · all chats"
                } else {
                    "Check scope in Settings"
                }
                .into(),
            ];
            f.push(row);
        }
    }
    f.rows.sort_by_key(|r| {
        Agent::ALL
            .iter()
            .position(|a| a.key() == r.key)
            .unwrap_or(Agent::ALL.len())
    });
}

pub(super) fn managed(
    (port, setup, modern): (u16, bool, bool),
    root: Project,
    sources: &[Source],
    signals: &Signals,
    watch: impl FnOnce(&mut dyn FnMut() -> io::Result<Frame>) -> io::Result<i32>,
) -> io::Result<i32> {
    let requested = AgentScope::selected(sources, root);
    let scope = if modern {
        requested
    } else {
        requested.legacy()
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
            fill(&mut f, scope, true, setup);
            fill(&mut f, requested, modern, false);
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
