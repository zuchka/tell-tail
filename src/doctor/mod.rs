//! Read-only, allowlisted collection diagnostics suitable for support output.
pub(crate) mod collector;
mod logs;
use crate::{history, mcp::time::now_ms};
use clap::{Parser, ValueEnum};
use serde::Serialize;
use std::io::{self, Write};

#[derive(Parser)]
#[command(
    name = "tell-tail doctor",
    about = "Inspect collection health and evidence without changing settings"
)]
pub struct Args {
    /// Inspect this explicitly selected Tell-Tail dashboard on IPv4 loopback.
    #[arg(long,value_parser=clap::value_parser!(u16).range(1..))]
    web_port: Option<u16>,
    /// Check the matching receiver socket without sending an OTLP batch.
    #[arg(long,requires="web_port",value_parser=clap::value_parser!(u16).range(1..))]
    trace_port: Option<u16>,
    /// Emit the versioned support report.
    #[arg(long)]
    json: bool,
    /// Exit 1 unless this capability is verified. May be repeated.
    #[arg(long, value_enum)]
    require: Vec<Capability>,
}
#[derive(Clone, Copy, ValueEnum)]
enum Capability {
    Desktop,
    CodexMcp,
    ClaudeMcp,
    Service,
    Exporter,
    Collector,
    Receiver,
    ToolResults,
    History,
}
impl Capability {
    fn code(self) -> &'static str {
        match self {
            Self::Desktop => "desktop.records",
            Self::CodexMcp => "codex_mcp.records",
            Self::ClaudeMcp => "claude_mcp.records",
            Self::Service => "managed.service",
            Self::Exporter => "exporter.config",
            Self::Collector => "collector.local",
            Self::Receiver => "tools.receiver",
            Self::ToolResults => "tools.result",
            Self::History => "history.commit",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Status {
    Ok,
    Quiet,
    Waiting,
    Disabled,
    Degraded,
    Broken,
    Unsupported,
}
impl Status {
    fn label(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Quiet => "quiet",
            Self::Waiting => "waiting",
            Self::Disabled => "disabled",
            Self::Degraded => "degraded",
            Self::Unsupported => "unsupported",
            Self::Broken => "broken",
        }
    }
}
#[derive(Serialize)]
pub(crate) struct Check {
    code: &'static str,
    status: Status,
    source: &'static str,
    observed_at_ms: Option<i64>,
    age_ms: Option<i64>,
    finding: &'static str,
    action: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    count: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    interval_start_ms: Option<i64>,
}
#[derive(Serialize)]
pub(crate) struct Report {
    schema_version: u8,
    checked_at_ms: i64,
    checks: Vec<Check>,
    host_capabilities: &'static [history::capabilities::HostCapability],
}
pub(crate) const NONE: &str = "No action needed.";
const DAY: i64 = 86_400_000;
impl Report {
    pub(crate) fn new(now: i64) -> Self {
        Self {
            schema_version: 1,
            checked_at_ms: now,
            checks: vec![],
            host_capabilities: history::capabilities::HOSTS,
        }
    }
    pub(crate) fn check(
        &mut self,
        code: &'static str,
        status: Status,
        source: &'static str,
        at: Option<i64>,
        finding: &'static str,
        action: &'static str,
    ) -> &mut Check {
        self.checks.push(Check {
            code,
            status,
            source,
            observed_at_ms: at,
            age_ms: at.map(|v| self.checked_at_ms.saturating_sub(v).max(0)),
            finding,
            action,
            count: None,
            interval_start_ms: None,
        });
        self.checks.last_mut().unwrap()
    }
    fn verified(&self, cap: Capability) -> bool {
        self.checks
            .iter()
            .any(|c| c.code == cap.code() && matches!(c.status, Status::Ok | Status::Quiet))
    }
    #[cfg(feature = "web")]
    pub(crate) fn checked_at_ms(&self) -> i64 {
        self.checked_at_ms
    }
    fn unsupported_manager(&mut self) {
        for code in ["managed.install", "managed.service", "exporter.config"] {
            self.check(
                code,
                Status::Unsupported,
                "managed_setup",
                None,
                "Managed tracing inspection requires macOS and the web feature.",
                "Select a manual collector with --web-port.",
            );
        }
    }
    fn history(&mut self) {
        use Status::*;
        let health = history::directory().and_then(|dir| history::diagnostics::inspect(&dir));
        let source = "private_history_store";
        let now = self.checked_at_ms;
        match health {
            std::result::Result::Ok(h) if h.enabled => {
                let (s, f, a) = match h.last_saved_ms {
                    None => (
                        Waiting,
                        "History is enabled and has no committed evidence.",
                        "Collect a tool result or an MCP event.",
                    ),
                    Some(t) if now.saturating_sub(t) > DAY => (
                        Quiet,
                        "The latest committed evidence is over a day old.",
                        "Check whether any new activity was expected.",
                    ),
                    Some(_) => (Ok, "History contains committed evidence.", NONE),
                };
                self.check("history.commit", s, source, h.last_saved_ms, f, a);
                let (s, f, a) = if h.gaps > 0 {
                    (
                        Degraded,
                        "The archive recorded collection gaps.",
                        "Review the recorded gap interval in Saved history.",
                    )
                } else {
                    (Ok, "The archive has recorded no collection gaps.", NONE)
                };
                let gap = self.check("history.gaps", s, source, h.last_gap_end_ms, f, a);
                gap.count = Some(h.gaps);
                gap.interval_start_ms = h.last_gap_start_ms;
            }
            std::result::Result::Ok(_) | Err(history::Error::Disabled) => {
                self.check(
                    "history.commit",
                    Disabled,
                    source,
                    None,
                    "Local history capture is off.",
                    "Use history preview if you want saved evidence.",
                );
            }
            Err(history::Error::Busy) => {
                self.check(
                    "history.commit",
                    Degraded,
                    source,
                    None,
                    "The archive is busy.",
                    "Retry after the current write finishes.",
                );
            }
            Err(_) => {
                self.check(
                    "history.commit",
                    Broken,
                    source,
                    None,
                    "The archive could not be inspected read-only.",
                    "Check the archive permissions and supported SQLite format.",
                );
            }
        }
    }
    fn render(&self, out: &mut impl Write, json: bool) -> io::Result<()> {
        if json {
            serde_json::to_writer_pretty(&mut *out, self)?;
            return writeln!(out);
        }
        for c in &self.checks {
            let at = c
                .observed_at_ms
                .map_or_else(|| "never observed".to_owned(), crate::mcp::time::utc);
            writeln!(out, "{:<11} {}  {}", c.status.label(), c.code, c.finding)?;
            writeln!(out, "            {} · {} · {}", c.source, at, c.action)?;
            if let Some(n) = c.count {
                writeln!(out, "            Recorded count {n}")?;
            }
            if let Some(start) = c.interval_start_ms {
                writeln!(
                    out,
                    "            Interval began {}",
                    crate::mcp::time::utc(start)
                )?;
            }
        }
        writeln!(out, "Host capabilities")?;
        for h in self.host_capabilities {
            writeln!(
                out,
                "{} ({}) · {}\n  {}. {}",
                h.host, h.adapter, h.mode, h.evidence, h.limitations
            )?;
        }
        Ok(())
    }
}
pub fn run(args: Args) -> io::Result<i32> {
    let mut report = Report::new(now_ms());
    #[cfg(feature = "web")]
    let managed = if cfg!(target_os = "macos") {
        crate::tool_trace::service::health::inspect(&mut report)
    } else {
        report.unsupported_manager();
        None
    };
    #[cfg(not(feature = "web"))]
    let managed = {
        report.unsupported_manager();
        None
    };
    let target = args
        .web_port
        .map(|web| collector::Target {
            web,
            trace: args.trace_port,
        })
        .or(managed);
    let web = collector::inspect(&mut report, target);
    logs::inspect(&mut report, web);
    report.history();
    report.render(&mut io::stdout().lock(), args.json)?;
    Ok(i32::from(
        !args.require.iter().all(|cap| report.verified(*cap)),
    ))
}
