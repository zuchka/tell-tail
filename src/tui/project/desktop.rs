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

    pub(super) fn frame(&mut self) -> io::Result<Frame> {
        if self.running.is_finished() {
            return Err(io::Error::other("Desktop log collection stopped"));
        }
        let mut frame = self.collector.frame(now_ms())?;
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
