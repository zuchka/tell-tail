//! Health of the roots the collector actually follows. Without a source frame,
//! discovery inspects only standard roots and opens regular files read-only.
use super::{DAY, NONE, Report, Status};
use crate::{
    activity::store::sources::{LogSignals, SignalReceipt},
    loopback::response_json,
    mcp::{
        discovery,
        model::{Host, MAX_SOURCES},
    },
    platform::open_regular,
};
use serde::Deserialize;
use std::path::Path;

#[derive(Deserialize)]
struct Frame {
    schema_version: u8,
    sources: Sources,
}
#[derive(Default, Deserialize)]
struct Sources {
    running: bool,
    demo: bool,
    roots: Vec<Root>,
    files: Vec<File>,
    discovery_limited: bool,
    open_failures: String,
    rejected_files: String,
    signals: Option<LogSignals>,
}
#[derive(Deserialize)]
struct Root {
    host: Host,
    status: String,
}
#[derive(Deserialize)]
struct File {
    host: Host,
    status: String,
    modified_ms: i64,
    backlog_bytes: String,
}

fn offline(home: &Path) -> Sources {
    let d = discovery::discover(&discovery::defaults(home));
    let mut s = Sources {
        running: false,
        demo: false,
        roots: d
            .roots
            .into_iter()
            .map(|r| Root {
                host: r.host,
                status: r.status.into(),
            })
            .collect(),
        files: vec![],
        discovery_limited: d.limited || d.candidates.len() > MAX_SOURCES,
        open_failures: "0".into(),
        rejected_files: d.rejected.to_string(),
        signals: None,
    };
    for c in d.candidates.into_iter().take(MAX_SOURCES) {
        let readable = open_regular(&c.path).is_ok();
        s.files.push(File {
            host: c.host,
            status: if readable { "watching" } else { "read failed" }.into(),
            modified_ms: c.modified_ms,
            backlog_bytes: "0".into(),
        });
    }
    s
}
pub(super) fn inspect(r: &mut Report, web: Option<u16>) {
    let frame = web
        .and_then(|p| response_json(p, "/api/activity/snapshot"))
        .and_then(|v| serde_json::from_value::<Frame>(v).ok())
        .filter(|f| f.schema_version == 1);
    let live = frame.is_some();
    let source = if live {
        "activity_source_frame"
    } else {
        "standard_log_discovery"
    };
    let home = std::env::var_os("HOME");
    let s = frame.map(|f| f.sources).unwrap_or_else(|| {
        home.as_deref()
            .map(|dir| offline(Path::new(dir)))
            .unwrap_or_default()
    });
    let now = Some(r.checked_at_ms);
    let (status, f, a) = if s.discovery_limited || s.open_failures != "0" || s.rejected_files != "0"
    {
        (
            Status::Degraded,
            "Discovery was limited or some files could not be opened.",
            "Review the Sources view for collection limits and read failures.",
        )
    } else if !live && s.roots.is_empty() {
        (
            Status::Unsupported,
            "Automatic host log discovery is unavailable on this platform.",
            "Select a desktop collector with an explicit log root.",
        )
    } else {
        (
            Status::Ok,
            "The bounded discovery inventory was inspected.",
            NONE,
        )
    };
    r.check("logs.discovery", status, source, now, f, a);
    for host in [Host::CodexDesktop, Host::ClaudeDesktop] {
        let (root_code, file_code) = match host {
            Host::CodexDesktop => ("codex.discovery", "codex.readable"),
            Host::ClaudeDesktop => ("claude.discovery", "claude.readable"),
        };
        let root = s.roots.iter().find(|e| e.host == host);
        let (rs, f, a) = match root.map(|v| v.status.as_str()) {
            Some("watching") => (Status::Ok, "The host log root was discovered.", NONE),
            Some("waiting for directory") => (
                Status::Waiting,
                "The host log directory is absent.",
                "Open the host application if this integration is wanted.",
            ),
            Some("some directories inaccessible") => (
                Status::Degraded,
                "Part of the host log directory could not be read.",
                "Check read access to the host log directory.",
            ),
            Some(_) => (
                Status::Broken,
                "The host log directory is inaccessible or invalid.",
                "Check the configured log directory and its permissions.",
            ),
            None if live && s.running => (
                Status::Disabled,
                "This host was not selected in the collector.",
                "Select this host if its MCP activity is needed.",
            ),
            None if !live && s.roots.is_empty() => (
                Status::Unsupported,
                "No standard log root is available for this host.",
                "Select a collector configured with an explicit log root.",
            ),
            None => (
                Status::Waiting,
                "No host discovery frame is available yet.",
                "Check again after the collector scans its roots.",
            ),
        };
        r.check(root_code, rs, source, now, f, a);
        let files = s
            .files
            .iter()
            .filter(|e| e.host == host)
            .collect::<Vec<_>>();
        let readable = files.iter().filter(|f| f.status == "watching").count();
        let modified = files
            .iter()
            .filter(|f| f.status == "watching")
            .map(|f| f.modified_ms)
            .max();
        let (fs, f, a) = if readable == 0 && !files.is_empty() {
            (
                Status::Broken,
                "The selected log files could not be read.",
                "Check read permissions on the selected logs.",
            )
        } else if !matches!(rs, Status::Ok | Status::Degraded) {
            (rs, f, a)
        } else if files.is_empty() {
            (
                Status::Waiting,
                "No readable matching log files are visible.",
                "Check the host log location and produce activity.",
            )
        } else if readable < files.len() || files.iter().any(|f| f.backlog_bytes != "0") {
            (
                Status::Degraded,
                "Some files are unreadable or the follower has a backlog.",
                "Inspect file status in the Sources view.",
            )
        } else if modified.is_some_and(|t| r.checked_at_ms.saturating_sub(t) > DAY) {
            (
                Status::Quiet,
                "The latest readable file was modified over a day ago.",
                "Confirm that this host is still writing to the selected directory.",
            )
        } else {
            (Status::Ok, "Matching log files are readable.", NONE)
        };
        r.check(file_code, fs, source, modified, f, a).count = Some(readable as u64);
        let signals = s.signals.as_ref();
        let mut receipt = |code, signal: Option<&SignalReceipt>| {
            let at = signal.and_then(|v| v.last_accepted_ms);
            let (state, f, a) = if s.demo {
                (
                    Status::Unsupported,
                    "The selected collector contains synthetic activity.",
                    "Select a live desktop collector.",
                )
            } else if !live {
                (
                    if web.is_some() {
                        Status::Unsupported
                    } else {
                        Status::Waiting
                    },
                    "Live adapter receipts are unavailable.",
                    "Select a running desktop collector with --web-port.",
                )
            } else if !s.running {
                (
                    Status::Waiting,
                    "The desktop follower is not running.",
                    "Check the desktop collector process.",
                )
            } else if !matches!(fs, Status::Ok | Status::Quiet) {
                (fs, f, a)
            } else if signal.is_none() {
                (
                    Status::Unsupported,
                    "This collector does not report per-adapter receipts.",
                    "Use a collector with doctor evidence support.",
                )
            } else if signal
                .is_some_and(|s| s.last_unsupported_ms.is_some() && s.last_unsupported_ms > at)
            {
                (
                    Status::Degraded,
                    "The adapter saw an unsupported record after its last recognized evidence.",
                    "Check the host version and supported log formats.",
                )
            } else if at.is_none() {
                (
                    Status::Waiting,
                    "No recognized record has been observed for this signal.",
                    "Produce the corresponding activity in the host and check again.",
                )
            } else if fs == Status::Quiet
                || signal.is_some_and(|s| s.last_live_ms.is_none())
                || at.is_some_and(|t| r.checked_at_ms.saturating_sub(t) > DAY)
            {
                (
                    Status::Quiet,
                    "Recognized evidence exists; only older or bootstrap activity is visible.",
                    "Produce a new host event if fresh evidence is needed.",
                )
            } else {
                (
                    Status::Ok,
                    "The collector recognized a live record for this signal.",
                    NONE,
                )
            };
            r.check(code, state, "activity_adapter_receipts", at, f, a);
        };
        match host {
            Host::CodexDesktop => {
                receipt("desktop.records", signals.map(|s| &s.desktop));
                receipt("codex_mcp.records", signals.map(|s| &s.codex_mcp));
            }
            Host::ClaudeDesktop => receipt("claude_mcp.records", signals.map(|s| &s.claude_mcp)),
        }
    }
}
