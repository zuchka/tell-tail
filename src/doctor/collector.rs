use super::{NONE, Report, Status};
use crate::loopback::response_json;
use serde::Deserialize;
use serde_json::Value;
use std::{
    net::{Ipv4Addr, SocketAddr, TcpStream},
    time::Duration,
};

#[derive(Clone, Copy)]
pub(crate) struct Target {
    pub web: u16,
    pub trace: Option<u16>,
}
#[derive(Deserialize)]
struct Trace {
    schema_version: u32,
    kind: String,
    adapter: String,
    enabled: bool,
    status: String,
    receiver_port: Option<u16>,
    last_received_ms: Option<i64>,
    last_result_ms: Option<i64>,
    last_rejected_ms: Option<i64>,
    last_rejection: Option<String>,
    ignored_records: String,
}
impl Trace {
    fn read(v: Value) -> Option<(Self, bool)> {
        let clock = v.get("last_result_ms").is_some();
        let t: Self = serde_json::from_value(v).ok()?;
        (t.schema_version == 1
            && t.kind == "trace_source"
            && matches!(
                t.adapter.as_str(),
                "codex-otlp-tool-result-v1" | "normalized_fixture_v1"
            ))
        .then_some((t, clock))
    }
}

pub(super) fn inspect(r: &mut Report, target: Option<Target>) -> Option<u16> {
    use Status::*;
    let trace = target
        .and_then(|p| response_json(p.web, "/api/traces/snapshot"))
        .and_then(Trace::read);
    let now = Some(r.checked_at_ms);
    let (state, finding, action) = match (&trace, target) {
        (Some(_), _) => (
            Ok,
            "The configured dashboard returned a Tell-Tail trace snapshot.",
            NONE,
        ),
        (None, Some(_)) => (
            Broken,
            "The configured dashboard did not return a supported Tell-Tail snapshot.",
            "Check the collector process and its dashboard port.",
        ),
        (None, None) => (
            Waiting,
            "No active managed or explicitly selected dashboard is configured.",
            "For a manual collector, pass its dashboard port with --web-port.",
        ),
    };
    r.check(
        "collector.local",
        state,
        "loopback_dashboard",
        target.and(now),
        finding,
        action,
    );
    let Some((t, clock)) = trace else {
        for code in ["tools.receiver", "tools.batch", "tools.result"] {
            r.check(
                code,
                state,
                "loopback_dashboard",
                None,
                "Tool intake could not be inspected.",
                action,
            );
        }
        return None;
    };
    if !t.enabled || t.adapter == "normalized_fixture_v1" || t.status == "stopped" {
        let (status, f, a) = if !t.enabled {
            (
                Disabled,
                "Tool telemetry is off.",
                "Enable tool tracing if this signal is needed.",
            )
        } else if t.adapter == "normalized_fixture_v1" {
            (
                Unsupported,
                "The selected collector is replaying synthetic data.",
                "Select the live collector dashboard.",
            )
        } else {
            (
                Broken,
                "The receiver has stopped.",
                "Inspect the collector process.",
            )
        };
        for (code, at) in [
            ("tools.receiver", now),
            ("tools.batch", t.last_received_ms),
            ("tools.result", t.last_result_ms),
        ] {
            r.check(code, status, "trace_snapshot", at, f, a);
        }
        return target.map(|p| p.web);
    }
    let selected = target.and_then(|p| p.trace);
    let (s, f, a) = match (selected, t.receiver_port) {
        (None, _) => (
            Waiting,
            "The collector reports a receiver but its port was not supplied.",
            "Pass its configured --trace-port to verify TCP reachability.",
        ),
        (Some(_), None) => (
            Unsupported,
            "This collector does not identify its bound receiver port.",
            "Use a collector with doctor evidence support.",
        ),
        (Some(port), Some(bound)) if port != bound => (
            Broken,
            "The selected receiver port differs from the collector's bound port.",
            "Check the receiver port in the selected collector configuration.",
        ),
        (Some(port), Some(_)) => {
            let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
            if TcpStream::connect_timeout(&addr, Duration::from_millis(300)).is_ok() {
                (
                    Ok,
                    "The configured receiver socket accepted a TCP connection.",
                    NONE,
                )
            } else {
                (
                    Broken,
                    "The configured receiver socket refused or timed out.",
                    "Check the receiver port in the selected collector configuration.",
                )
            }
        }
    };
    let receiver_broken = s == Broken;
    r.check(
        "tools.receiver",
        s,
        "configured_loopback_socket",
        selected.and(now),
        f,
        a,
    );
    let rejected = t.last_rejected_ms.is_some() && t.last_rejected_ms > t.last_received_ms;
    let (why, remedy) = match t.last_rejection.as_deref() {
        Some("access_denied") => (
            "Receiver access checks rejected a request.",
            "Compare the exporter credential and request origin with the receiver configuration.",
        ),
        Some("malformed_protobuf" | "unsupported_encoding") => (
            "The receiver rejected the telemetry format.",
            "Check that the exporter sends supported uncompressed OTLP protobuf.",
        ),
        Some("queue_full") => (
            "The receiver queue could not accept a batch.",
            "Check collector load and exporter retries.",
        ),
        Some("body_limit") => (
            "An exporter batch exceeded the receiver limit.",
            "Reduce the exporter batch size.",
        ),
        _ => (
            "The receiver rejected an intake attempt.",
            "Review the exporter settings and collector diagnostics.",
        ),
    };
    let (s, f, a) = if rejected {
        (Degraded, why, remedy)
    } else if t.last_received_ms.is_some() {
        (Ok, "The receiver accepted an OTLP batch.", NONE)
    } else {
        (
            Waiting,
            "The receiver has never accepted an OTLP batch.",
            "Run a tool in the configured client.",
        )
    };
    r.check(
        "tools.batch",
        s,
        "trace_snapshot",
        if rejected {
            t.last_rejected_ms
        } else {
            t.last_received_ms
        },
        f,
        a,
    );
    let (s, f, a) = match t.last_result_ms {
        _ if !clock => (
            Unsupported,
            "This collector does not report a tool-result receipt clock.",
            "Use a collector with doctor evidence support.",
        ),
        _ if receiver_broken => (
            Broken,
            "Live tool intake is unreachable.",
            "Restore the configured receiver.",
        ),
        _ if t.last_rejected_ms.is_some() && t.last_rejected_ms > t.last_result_ms => {
            (Degraded, why, remedy)
        }
        Some(at) if r.checked_at_ms.saturating_sub(at) > 30_000 => (
            Quiet,
            "A tool result was verified earlier; the receiver is quiet.",
            "Run a tool if a fresh receipt is needed.",
        ),
        Some(_) => (
            Ok,
            "The live collector accepted a recognizable Codex tool result.",
            NONE,
        ),
        None if t.ignored_records.parse::<u64>().unwrap_or(0) > 0 => (
            Degraded,
            "Received telemetry included ignored records and no recognized tool result.",
            "Check the client adapter and run a supported tool.",
        ),
        None => (
            Waiting,
            "No recognizable Codex tool result has been received.",
            "Run a tool in the configured client and check again.",
        ),
    };
    r.check(
        "tools.result",
        s,
        "authenticated_tool_results",
        t.last_result_ms,
        f,
        a,
    );
    target.map(|p| p.web)
}
