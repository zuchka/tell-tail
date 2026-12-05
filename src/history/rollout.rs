//! Bulk metadata reader. Private response bodies, commands and instructions have no fields here.
use crate::{mcp::time::timestamp_ms, tool_trace::jsonl};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

mod evidence;
pub use evidence::{Evidence, MAX_WITNESSES, Witness};
#[derive(Default, Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Host {
    Cli,
    Desktop,
    #[default]
    Unknown,
}
#[derive(Default, Deserialize)]
struct Git {
    branch: Option<String>,
    commit_hash: Option<String>,
}
#[derive(Default, Deserialize)]
struct Metadata {
    id: Option<String>,
    source: Option<serde_json::Value>,
    originator: Option<String>,
    cwd: Option<String>,
    git: Option<Git>,
}
impl Metadata {
    fn host(&self) -> Host {
        let declared = match self.source.as_ref().and_then(|s| s.as_str()) {
            Some("cli" | "exec") => Host::Cli,
            Some("desktop") => Host::Desktop,
            _ => Host::Unknown,
        };
        let named = match self.originator.as_deref() {
            Some("codex_exec" | "codex_cli_rs") => Host::Cli,
            Some("Codex Desktop" | "codex_desktop" | "Codex App") => Host::Desktop,
            _ => Host::Unknown,
        };
        if declared == Host::Unknown && self.source.is_none() {
            named
        } else if named == Host::Desktop
            && matches!(
                self.source.as_ref().and_then(|s| s.as_str()),
                Some("vscode" | "appServer" | "app_server")
            )
        {
            Host::Desktop
        } else if named == Host::Unknown || named == declared {
            declared
        } else {
            Host::Unknown
        }
    }
}
#[derive(Deserialize)]
struct Envelope<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
    timestamp: Option<&'a str>,
    #[serde(borrow)]
    payload: &'a serde_json::value::RawValue,
}
#[derive(Default, Deserialize)]
struct Payload {
    #[serde(rename = "type")]
    kind: Option<String>,
    turn_id: Option<String>,
    thread_id: Option<String>,
    cwd: Option<String>,
    call_id: Option<String>,
    name: Option<String>,
    namespace: Option<String>,
    #[serde(default)]
    internal_chat_message_metadata_passthrough: Option<Turn>,
    started_at_ms: Option<i64>,
    completed_at_ms: Option<i64>,
    item: Option<NativeItem>,
}
#[derive(Deserialize)]
struct Turn {
    turn_id: Option<String>,
}
#[derive(Deserialize)]
struct NativeItem {
    #[serde(rename = "type")]
    kind: String,
    id: Option<String>,
    source: Option<String>,
    status: Option<String>,
    exit_code: Option<i32>,
    duration: Option<Duration>,
    tool: Option<String>,
    server: Option<String>,
}
#[derive(Deserialize)]
struct Duration {
    secs: u64,
    nanos: u32,
}
impl Duration {
    fn ms(&self) -> Option<u64> {
        (self.secs <= 86400 && self.nanos < 1_000_000_000)
            .then(|| self.secs * 1000 + u64::from(self.nanos / 1_000_000))
            .filter(|v| *v <= 86_400_000)
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    Request,
    Result,
    Output,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Fields {
    pub request_ms: Option<i64>,
    pub output_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_ms: Option<i64>,
    pub started_ms: Option<i64>,
    pub ended_ms: Option<i64>,
    pub duration_ms: Option<u64>,
    pub exit_code: Option<i32>,
    pub status: Option<crate::tool_trace::model::Phase>,
}
impl Fields {
    pub(in crate::history) fn occurred(&self) -> Option<i64> {
        self.request_ms
            .or(self.started_ms)
            .or(self.ended_ms)
            .or(self.result_ms)
            .or(self.output_ms)
    }
}
#[derive(Default)]
pub(super) struct Call {
    pub turn: Option<String>,
    pub call: Option<String>,
    pub tool: Option<String>,
    pub server: Option<String>,
    pub cwd: Option<Arc<str>>,
    pub fields: Fields,
    pub witnesses: Vec<(Shape, u64)>,
    pub ambiguous: bool,
    pub reused: bool,
    first_line_hash: [u8; 32],
    request_seen: bool,
    pub conflict: bool,
}
fn count<S: serde::Serializer>(offsets: &[u64], serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_u64(offsets.len() as u64)
}
fn present<S: serde::Serializer>(offsets: &[u64], serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_bool(!offsets.is_empty())
}
impl Call {
    pub(super) fn unfinished(&self) -> bool {
        self.witnesses
            .iter()
            .all(|(shape, _)| *shape == Shape::Request)
    }
}
#[derive(Default, Serialize)]
pub(super) struct Coverage {
    pub origin: Host,
    #[serde(serialize_with = "count")]
    pub malformed: Vec<u64>,
    #[serde(serialize_with = "count")]
    pub unsupported: Vec<u64>,
    #[serde(serialize_with = "count")]
    pub interrupted_turns: Vec<u64>,
    pub unfinished_calls: usize,
    pub ambiguous_calls: usize,
    #[serde(serialize_with = "present", rename = "usage_present")]
    pub usage: Vec<u64>,
}
pub(super) struct Rollout {
    pub session: Option<String>,
    pub calls: Vec<Call>,
    pub coverage: Coverage,
    pub root: Option<Arc<str>>,
    pub branch: Option<String>,
    pub revision: Option<String>,
    pub checkout_ms: Option<i64>,
}
pub(super) fn native_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 256
        && !s.chars().any(|c| c.is_control() || c.is_whitespace())
        && !matches!(
            s.to_ascii_lowercase().as_str(),
            "unknown"
                | "unscoped"
                | "redacted"
                | "[redacted]"
                | "****"
                | "00000000-0000-0000-0000-000000000000"
        )
}
fn session_id(s: &str) -> bool {
    s.len() == 36
        && native_id(s)
        && s.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}
fn recorded_root(path: Option<String>) -> Option<Arc<str>> {
    path.filter(|s| s.len() <= 4096 && std::path::Path::new(s).is_absolute())
        .map(Arc::from)
}
fn date(t: Option<i64>) -> Option<i64> {
    t.filter(|t| (0..=253402300799999).contains(t))
}
fn set<T: PartialEq>(slot: &mut Option<T>, value: Option<T>, conflict: &mut bool) {
    if let Some(v) = value {
        if slot.as_ref().is_some_and(|s| *s != v) {
            *conflict = true;
        } else {
            *slot = Some(v);
        }
    }
}
impl Rollout {
    pub(super) fn read(bytes: &[u8]) -> Self {
        let mut lines = jsonl::lines(bytes);
        let header = lines.next().and_then(|(_, l)| serde_line(l));
        let meta = header
            .as_ref()
            .filter(|e| e.kind == "session_meta")
            .and_then(|e| serde_json::from_str::<Metadata>(e.payload.get()).ok());
        let recognized = meta.is_some();
        let m = meta.unwrap_or_default();
        let mut r = Self {
            coverage: Coverage {
                origin: m.host(),
                unsupported: if !recognized && !bytes.is_empty() {
                    vec![0]
                } else {
                    vec![]
                },
                ..Default::default()
            },
            session: m.id.filter(|s| session_id(s)),
            calls: Vec::new(),
            root: recorded_root(m.cwd),
            branch: m.git.as_ref().and_then(|g| g.branch.clone()),
            revision: m.git.and_then(|g| g.commit_hash),
            checkout_ms: header.and_then(|h| h.timestamp.and_then(timestamp_ms)),
        };
        if r.coverage.origin != Host::Cli {
            return r;
        }
        let mut index = BTreeMap::new();
        let mut active = None;
        let mut roots = BTreeMap::new();
        let mut open = BTreeMap::new();
        let mut aborted = BTreeMap::new();
        for (offset, line) in lines.filter(|(_, l)| !l.is_empty()) {
            let Some(e) = serde_line(line) else {
                r.coverage.malformed.push(offset);
                active = None;
                continue;
            };
            match e.kind {
                "token_usage_record" => {
                    r.coverage.usage.push(offset);
                    continue;
                }
                "session_meta" => {
                    r.coverage.malformed.push(offset);
                    break;
                }
                "world_state" | "compacted" => continue,
                "turn_context" | "response_item" | "event_msg" => (),
                _ => {
                    r.coverage.unsupported.push(offset);
                    continue;
                }
            }
            let Ok(p) = serde_json::from_str::<Payload>(e.payload.get()) else {
                r.coverage.malformed.push(offset);
                active = None;
                continue;
            };
            let kind = p.kind.as_deref().unwrap_or("");
            if p.thread_id
                .as_ref()
                .is_some_and(|t| Some(t) != r.session.as_ref())
            {
                r.coverage.unsupported.push(offset);
                continue;
            }
            let nested = p
                .internal_chat_message_metadata_passthrough
                .and_then(|t| t.turn_id);
            let direct = p.turn_id;
            let disputed = nested
                .as_ref()
                .zip(direct.as_ref())
                .is_some_and(|(a, b)| a != b)
                || nested.iter().chain(&direct).any(|id| !native_id(id));
            let explicit = nested.or(direct).filter(|_| !disputed);
            if e.kind == "turn_context" {
                if let Some(t) = explicit {
                    roots.insert(t, recorded_root(p.cwd));
                }
                continue;
            }
            if e.kind == "event_msg" {
                if disputed && matches!(kind, "task_started" | "task_complete" | "turn_aborted") {
                    active = None;
                    r.coverage.unsupported.push(offset);
                    continue;
                }
                match kind {
                    "task_started" => {
                        active = explicit.clone();
                        if let Some(t) = explicit {
                            open.entry(t).or_insert(offset);
                        }
                        continue;
                    }
                    "task_complete" | "turn_aborted" => {
                        if let Some(t) = explicit.as_ref().or(active.as_ref()) {
                            open.remove(t);
                            if kind == "turn_aborted" {
                                aborted.entry(t.clone()).or_insert(offset);
                            }
                        } else if kind == "turn_aborted" {
                            r.coverage.unsupported.push(offset);
                        }
                        if explicit.is_none() || explicit == active {
                            active = None;
                        }
                        continue;
                    }
                    "item_completed" => (),
                    _ => continue,
                }
            }
            let turn = explicit.or_else(|| {
                if !disputed && open.len() == 1 {
                    active.clone()
                } else {
                    None
                }
            });
            let at = e.timestamp.and_then(timestamp_ms);
            let (call, name, shape, item) = match (e.kind, kind) {
                ("response_item", "function_call" | "custom_tool_call") => {
                    let name = p
                        .name
                        .map(|n| p.namespace.map_or(n.clone(), |ns| format!("{ns}.{n}")));
                    (p.call_id, name, Shape::Request, None)
                }
                ("response_item", "function_call_output" | "custom_tool_call_output") => {
                    (p.call_id, None, Shape::Output, None)
                }
                ("event_msg", "item_completed") => {
                    let Some(i) = p.item else {
                        r.coverage.malformed.push(offset);
                        continue;
                    };
                    let name = match i.kind.as_str() {
                        "CommandExecution" if i.source.as_deref() == Some("user_shell") => continue,
                        "CommandExecution" => match i.source.as_deref() {
                            Some("unified_exec_interaction") => Some("write_stdin".into()),
                            Some("unified_exec_startup") => Some("exec_command".into()),
                            _ => None,
                        },
                        "McpToolCall" | "MCPToolCall" => i.tool.clone(),
                        "AgentMessage" | "UserMessage" | "Reasoning" | "Plan" => continue,
                        _ => {
                            r.coverage.unsupported.push(offset);
                            continue;
                        }
                    };
                    (i.id.clone(), name, Shape::Result, Some(i))
                }
                _ => continue,
            };
            let id = call.filter(|s| native_id(s));
            let key = (turn.clone(), id.clone());
            let unique = turn.is_some() && id.is_some();
            let n = if unique {
                *index.entry(key).or_insert(r.calls.len())
            } else {
                r.calls.len()
            };
            if n == r.calls.len() {
                r.calls.push(Call {
                    cwd: turn
                        .as_ref()
                        .and_then(|t| roots.get(t))
                        .cloned()
                        .unwrap_or_else(|| r.root.clone()),
                    turn,
                    call: id,
                    first_line_hash: ring::digest::digest(&ring::digest::SHA256, line)
                        .as_ref()
                        .try_into()
                        .expect("SHA-256 digest length"),
                    ambiguous: !unique || r.session.is_none(),
                    ..Default::default()
                });
            }
            let c = &mut r.calls[n];
            c.witnesses.push((shape, offset));
            // Request spelling is authoritative. Native shell aliases vary by host.
            if shape == Shape::Request || c.tool.is_none() {
                if shape == Shape::Request && c.request_seen {
                    set(&mut c.tool, name, &mut c.conflict);
                } else if name.is_some() {
                    c.tool = name;
                }
            }
            c.request_seen |= shape == Shape::Request;
            match shape {
                Shape::Request => set(&mut c.fields.request_ms, at, &mut c.conflict),
                Shape::Output => set(&mut c.fields.output_ms, at, &mut c.conflict),
                Shape::Result => {
                    use crate::tool_trace::model::Phase;
                    let i = item.unwrap();
                    set(&mut c.server, i.server, &mut c.conflict);
                    set(&mut c.fields.result_ms, at, &mut c.conflict);
                    set(
                        &mut c.fields.started_ms,
                        date(p.started_at_ms),
                        &mut c.conflict,
                    );
                    set(
                        &mut c.fields.ended_ms,
                        date(p.completed_at_ms),
                        &mut c.conflict,
                    );
                    set(&mut c.fields.exit_code, i.exit_code, &mut c.conflict);
                    set(
                        &mut c.fields.duration_ms,
                        i.duration.and_then(|v| v.ms()),
                        &mut c.conflict,
                    );
                    set(
                        &mut c.fields.status,
                        match i.status.as_deref() {
                            Some("completed") => Some(Phase::Completed),
                            Some("failed") => Some(Phase::Failed),
                            Some("declined") => Some(Phase::Denied),
                            Some("interrupted" | "cancelled") => Some(Phase::Cancelled),
                            _ => None,
                        },
                        &mut c.conflict,
                    );
                }
            }
        }
        aborted.extend(open);
        r.coverage.interrupted_turns = aborted.into_values().collect();
        r.coverage.interrupted_turns.sort_unstable();
        let mut owners = BTreeMap::<String, BTreeSet<Option<String>>>::new();
        for c in &r.calls {
            if let Some(id) = &c.call {
                owners.entry(id.clone()).or_default().insert(c.turn.clone());
            }
        }
        for c in &mut r.calls {
            c.reused = c.call.as_ref().is_some_and(|id| owners[id].len() != 1);
            c.ambiguous |= c.reused || c.tool.is_none();
            r.coverage.ambiguous_calls += usize::from(c.ambiguous);
            r.coverage.unfinished_calls += usize::from(c.unfinished());
        }
        r
    }
}
fn serde_line(line: &[u8]) -> Option<Envelope<'_>> {
    jsonl::decode(line)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unknown_hosts_malformed_rows_and_interrupted_calls_are_explicit() {
        let fixture = include_str!("../../tests/fixtures/codex-rollout/exec-0.171.jsonl");
        let mut header: serde_json::Value =
            serde_json::from_str(fixture.lines().next().unwrap()).unwrap();
        let p = header["payload"].as_object_mut().unwrap();
        p.remove("source");
        p.remove("originator");
        assert_eq!(
            Rollout::read(header.to_string().as_bytes()).coverage.origin,
            Host::Unknown
        );
        header["payload"]["source"] = "desktop".into();
        assert_eq!(
            Rollout::read(header.to_string().as_bytes()).coverage.origin,
            Host::Desktop
        );
        let mut partial = fixture.lines().take(4).collect::<Vec<_>>().join("\n");
        partial.push_str("\n{");
        let r = Rollout::read(partial.as_bytes());
        assert_eq!(r.calls.len(), 1);
        assert_eq!(r.coverage.interrupted_turns.len(), 1);
        assert_eq!(r.coverage.unfinished_calls, 1);
        assert_eq!(r.coverage.malformed.len(), 1);
        let r = Rollout::read(
            fixture
                .replace("01a244f1-f26d-7273-9979-b17059186264", "redacted")
                .as_bytes(),
        );
        assert!(r.calls[0].ambiguous);
        assert!(!session_id("00000000-0000-0000-0000-000000000000"));
        assert!(!native_id(" "));
        assert!(recorded_root(Some("relative".into())).is_none());
        assert!(recorded_root(Some("/".repeat(5000))).is_none());
    }
    #[test]
    fn conflicting_explicit_turns_cannot_fall_back_to_the_active_turn() {
        let fixture = include_str!("../../tests/fixtures/codex-rollout/exec-0.171.jsonl");
        let disputed = fixture.replace(
            "\"id\":\"fc_1\"",
            "\"id\":\"fc_1\",\"turn_id\":\"different\"",
        );
        let r = Rollout::read(disputed.as_bytes());
        assert_eq!(r.calls.len(), 2);
        assert_eq!(r.coverage.ambiguous_calls, 2);
        assert!(r.calls[0].turn.is_none());
        let foreign = fixture.replace("\"id\":\"fc_1\"", "\"id\":\"fc_1\",\"thread_id\":\"other\"");
        let r = Rollout::read(foreign.as_bytes());
        assert_eq!(r.coverage.unsupported.len(), 1);
        assert!(r.calls.iter().all(|c| !c.request_seen));
    }
    #[test]
    fn installed_exec_fixture_collapses_three_shapes_and_ignores_private_bodies() {
        let r = Rollout::read(include_bytes!(
            "../../tests/fixtures/codex-rollout/exec-0.171.jsonl"
        ));
        assert_eq!(r.coverage.origin, Host::Cli);
        assert_eq!(r.calls.len(), 1);
        let c = &r.calls[0];
        assert_eq!(c.witnesses.len(), 3);
        assert_eq!(c.fields.exit_code, Some(0));
        assert_eq!(c.fields.duration_ms, Some(0));
        let fixture = include_str!("../../tests/fixtures/codex-rollout/exec-0.171.jsonl");
        let without_completion = fixture.replace(",\"completed_at_ms\":1796453036773", "");
        let missing = Rollout::read(without_completion.as_bytes());
        assert_eq!(missing.calls[0].fields.ended_ms, None);
        assert!(missing.calls[0].fields.result_ms.is_some());
        assert!(!c.ambiguous);
        assert_eq!(r.coverage.malformed.len(), 0);
        assert_eq!(r.coverage.interrupted_turns.len(), 0);
    }
}
