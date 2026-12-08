//! Bounded evidence, mirror matching and execution-scoped failure groups.
use super::{
    collection::{Record, SourceView},
    discovery::RootView,
    model::*,
    parse,
    time::now_ms,
};
use serde::Serialize;
use std::{
    collections::{HashSet, VecDeque, hash_map::RandomState},
    hash::BuildHasher,
};

#[derive(Clone, Debug, Serialize)]
pub struct Issue {
    pub id: u64,
    pub host: Host,
    pub server: String,
    pub scope: String,
    pub phase: &'static str,
    pub reason: Reason,
    pub first_ms: i64,
    pub last_ms: i64,
    pub observations: u64,
    pub last_event_id: u64,
    pub historical: bool,
    pub recovered_ms: Option<i64>,
    pub advice: &'static str,
}

impl Issue {
    fn ready_time(&self, event: &Event) -> Option<i64> {
        let time = event.timestamp_ms?;
        (event.kind == Kind::Ready
            && event.scope_known
            && self.host == event.host
            && self.server == event.server
            && self.scope == event.scope
            && matches!(self.phase, "startup" | "connection")
            && time > self.last_ms)
            .then_some(time)
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct ServerState {
    pub host: Host,
    pub server: String,
    pub scope: String,
    pub kind: Kind,
    pub timestamp_ms: i64,
    pub historical: bool,
    pub event_id: u64,
}
#[derive(Clone, Debug, Default, Serialize)]
pub struct Counts {
    pub observations: u64,
    pub mirrors: u64,
    pub ignored: u64,
    pub unknown: u64,
    pub evicted_events: u64,
    pub evicted_issues: u64,
    pub evicted_states: u64,
}
#[derive(Clone, Serialize)]
pub struct Snapshot {
    pub demo: bool,
    pub schema_version: u32,
    pub sequence: u64,
    pub observed_ms: i64,
    pub running: bool,
    pub roots: Vec<RootView>,
    pub sources: Vec<SourceView>,
    pub discovery_limited: bool,
    pub rejected_files: usize,
    pub open_failures: u64,
    pub retired_sources: u64,
    pub counts: Counts,
    pub events: Vec<Event>,
    pub issues: Vec<Issue>,
    pub servers: Vec<ServerState>,
    pub oldest_event_id: Option<u64>,
    pub retained_events: usize,
    pub retained_issues: usize,
    pub retained_states: usize,
    pub view_omitted: usize,
}
pub struct Store {
    pub history: Option<crate::history::Keys>,
    pub demo: bool,
    pub events: VecDeque<Event>,
    pub issues: VecDeque<Issue>,
    pub servers: VecDeque<ServerState>,
    pub counts: Counts,
    pub roots: Vec<RootView>,
    pub sources: Vec<SourceView>,
    pub discovery_limited: bool,
    pub rejected_files: usize,
    pub open_failures: u64,
    pub retired_sources: u64,
    pub running: bool,
    pub sequence: u64,
    // An undated failure can outlive its event in the bounded issue overview.
    undated_issues: HashSet<u64>,
    next_id: u64,
    hash: RandomState,
}
impl Default for Store {
    fn default() -> Self {
        Self {
            history: None,
            demo: false,
            events: VecDeque::new(),
            issues: VecDeque::new(),
            servers: VecDeque::new(),
            counts: Counts::default(),
            roots: vec![],
            sources: vec![],
            discovery_limited: false,
            rejected_files: 0,
            open_failures: 0,
            retired_sources: 0,
            running: true,
            sequence: 0,
            undated_issues: HashSet::new(),
            next_id: 1,
            hash: RandomState::new(),
        }
    }
}
impl Store {
    pub fn accept(&mut self, r: Record<'_>) {
        let _ = self.accept_delta(r);
    }
    fn prior_start(&self, r: &Record<'_>, p: &Parsed) -> Option<&Event> {
        self.events
            .iter()
            .rev()
            .filter(|e| {
                e.host == p.host
                    && e.server == p.server
                    && e.kind == Kind::Starting
                    && e.evidence
                        .iter()
                        .any(|v| v.source_id == r.source_id && v.generation == r.generation)
                    && e.timestamp_ms
                        .zip(p.timestamp_ms)
                        .is_some_and(|(a, b)| a <= b)
            })
            .max_by_key(|e| (e.timestamp_ms, e.id))
    }
    /// Return the sanitized accepted revision, including a mirror evidence update.
    pub fn accept_delta(&mut self, r: Record<'_>) -> Option<Event> {
        let Some(p) = parse::record(r.host, r.bytes) else {
            self.counts.ignored += 1;
            return None;
        };
        let evidence = Evidence {
            archive: self.history.as_ref().map(|k| k.edge(&r)),
            source_id: r.source_id,
            generation: r.generation,
            offset: r.offset,
        };
        if p.host == Host::ClaudeDesktop
            && let Some(stamp) = p.timestamp_ms
        {
            let mirror = self.events.iter().position(|e| {
                e.host == p.host
                    && e.server == p.server
                    && e.level == p.level
                    && e.aggregate != p.aggregate
                    && e.fingerprint == p.fingerprint
                    && e.evidence.len() == 1
                    && e.evidence[0].source_id != r.source_id
                    && e.timestamp_ms.is_some_and(|t| t.abs_diff(stamp) <= 50)
            });
            if let Some(index) = mirror {
                // The aggregate may have arrived before its server log. A mirror
                // can now prove the start in that file and generation.
                let scope = if self.events[index].saved_scope.is_none()
                    && let Some(k) = &self.history
                    && self.events[index].saved_generation.as_ref() == Some(&k.generation)
                    && p.server != "unknown-server"
                {
                    self.prior_start(&r, &p)
                        .filter(|s| s.saved_generation.as_ref() == Some(&k.generation))
                        .and_then(|s| s.saved_scope.clone())
                } else {
                    None
                };
                let e = &mut self.events[index];
                if scope.is_some() {
                    e.saved_scope = scope;
                }

                if p.aggregate {
                    e.evidence.push(evidence);
                } else {
                    e.evidence.insert(0, evidence);
                }
                self.counts.mirrors += 1;
                self.sequence += 1;
                return Some(e.clone());
            }
        }
        let id = self.next_id;
        self.next_id += 1;
        let prior_start = self.prior_start(&r, &p);
        let scope_known = p.server != "unknown-server"
            && (p.scope.is_some()
                || (p.host == Host::ClaudeDesktop
                    && (p.kind == Kind::Starting || prior_start.is_some())));
        let scope = if let Some(scope) = p.scope.as_deref() {
            format!("{:016x}", self.hash.hash_one((p.host, &p.server, scope)))
        } else if p.host == Host::ClaudeDesktop && p.kind == Kind::Starting {
            format!("{:016x}", self.hash.hash_one((p.host, &p.server, id)))
        } else if p.host == Host::ClaudeDesktop
            && let Some(start) = prior_start
        {
            start.scope.clone()
        } else {
            format!(
                "{:016x}",
                self.hash
                    .hash_one((p.host, &p.server, r.source_id, r.generation, "unknown"))
            )
        };
        let summary = match p.reason {
            Some(reason) => format!("{}: {}", p.kind.label(), reason.label()),
            None => p.kind.label().into(),
        };
        let saved_scope = self.history.as_ref().filter(|_| scope_known).and_then(|k| {
            if let Some(native) = p.scope.as_ref() {
                Some(k.digest(
                    "mcp-scope-v1",
                    &[
                        p.host.label().as_bytes(),
                        p.server.as_bytes(),
                        native.as_bytes(),
                    ],
                ))
            } else if p.kind == Kind::Starting {
                evidence.archive.as_ref().map(|e| e.key.clone())
            } else {
                prior_start
                    .filter(|e| e.saved_generation.as_ref() == Some(&k.generation))
                    .and_then(|e| e.saved_scope.clone())
            }
        });
        let event = Event {
            saved_generation: self.history.as_ref().map(|k| k.generation.clone()),
            saved_scope,
            id,
            host: p.host,
            server: p.server,
            scope,
            scope_known,
            timestamp_ms: p.timestamp_ms,
            observed_ms: now_ms(),
            historical: r.historical,
            level: p.level,
            kind: p.kind,
            reason: p.reason,
            summary,
            method: p.method,
            evidence: vec![evidence],
            payload_available: false,
            fingerprint: p.fingerprint,
            aggregate: p.aggregate,
        };
        self.update_state(&event);
        self.events.push_back(event.clone());
        self.counts.observations += 1;
        self.counts.unknown += u64::from(p.kind == Kind::Unknown);
        if self.events.len() > MAX_EVENTS {
            self.events.pop_front();
            self.counts.evicted_events += 1;
        }
        self.sequence += 1;
        Some(event)
    }
    fn update_state(&mut self, e: &Event) {
        let at = e.timestamp_ms.unwrap_or(e.observed_ms);
        if let Some(reason) = e.reason {
            let issue = self.issues.iter_mut().find(|i| {
                i.host == e.host
                    && i.server == e.server
                    && i.scope == e.scope
                    && i.phase == e.kind.phase()
                    && i.reason == reason
            });
            let issue = if let Some(i) = issue {
                i.observations += 1;
                i.first_ms = i.first_ms.min(at);
                if at >= i.last_ms {
                    i.last_ms = at;
                    i.last_event_id = e.id;
                    i.historical = e.historical;
                }
                i
            } else {
                if self.issues.len() >= MAX_ISSUES
                    && let Some(oldest) = self.issues.pop_front()
                {
                    self.undated_issues.remove(&oldest.id);
                    self.counts.evicted_issues += 1;
                }
                self.issues.push_back(Issue {
                    id: e.id,
                    host: e.host,
                    server: e.server.clone(),
                    scope: e.scope.clone(),
                    phase: e.kind.phase(),
                    reason,
                    first_ms: at,
                    last_ms: at,
                    observations: 1,
                    last_event_id: e.id,
                    historical: e.historical,
                    recovered_ms: None,
                    advice: reason.advice(),
                });
                self.issues
                    .back_mut()
                    .expect("just inserted a failure group")
            };
            if e.timestamp_ms.is_none() {
                self.undated_issues.insert(issue.id);
                issue.recovered_ms = None;
            } else if e.scope_known
                && matches!(e.kind, Kind::Failed | Kind::UnexpectedClose)
                && !self.undated_issues.contains(&issue.id)
                && (issue.observations == 1 || issue.recovered_ms.is_some_and(|r| r <= at))
            {
                // A late failure can invalidate the first Ready while a later
                // one still proves recovery. Recheck only the affected group.
                issue.recovered_ms = self.events.iter().filter_map(|r| issue.ready_time(r)).min();
            }
        }
        if e.kind == Kind::Ready && e.scope_known {
            for issue in &mut self.issues {
                if let Some(time) = issue.ready_time(e)
                    && !self.undated_issues.contains(&issue.id)
                {
                    issue.recovered_ms = Some(issue.recovered_ms.map_or(time, |old| old.min(time)));
                }
            }
        }
        if matches!(
            e.kind,
            Kind::Protocol | Kind::Unknown | Kind::DiagnosticFailed | Kind::DiscoveryFailed
        ) {
            return;
        }
        let key = |s: &ServerState| s.host == e.host && s.server == e.server && s.scope == e.scope;
        let state = ServerState {
            host: e.host,
            server: e.server.clone(),
            scope: e.scope.clone(),
            kind: e.kind,
            timestamp_ms: at,
            historical: e.historical,
            event_id: e.id,
        };
        if let Some(index) = self.servers.iter().position(key) {
            if self.servers[index].timestamp_ms <= at {
                self.servers.remove(index);
                self.servers.push_back(state);
            }
        } else {
            self.servers.push_back(state);
        }
        if self.servers.len() > MAX_ISSUES {
            self.servers.pop_front();
            self.counts.evicted_states += 1;
        }
    }
    pub fn snapshot(&self) -> Snapshot {
        let mut issues: Vec<_> = self.issues.iter().cloned().collect();
        issues.sort_by_key(|i| std::cmp::Reverse(i.last_ms));
        issues.truncate(40);
        Snapshot {
            demo: self.demo,
            schema_version: SCHEMA_VERSION,
            sequence: self.sequence,
            observed_ms: now_ms(),
            running: self.running,
            roots: self.roots.clone(),
            sources: self.sources.clone(),
            discovery_limited: self.discovery_limited,
            rejected_files: self.rejected_files,
            open_failures: self.open_failures,
            retired_sources: self.retired_sources,
            counts: self.counts.clone(),
            events: self.events.iter().rev().take(100).cloned().collect(),
            issues,
            servers: self.servers.iter().rev().take(40).cloned().collect(),
            oldest_event_id: self.events.front().map(|e| e.id),
            retained_events: self.events.len(),
            retained_issues: self.issues.len(),
            retained_states: self.servers.len(),
            view_omitted: 0,
        }
    }
}
impl Snapshot {
    /// Independently bound transport size even at maximum source/state cardinality.
    pub fn json(mut self) -> Result<Vec<u8>, serde_json::Error> {
        loop {
            let bytes = serde_json::to_vec(&self)?;
            if bytes.len() <= 64 * 1024 {
                return Ok(bytes);
            }
            if self.events.pop().is_none()
                && self.issues.pop().is_none()
                && self.servers.pop().is_none()
            {
                // Source names and roots are bounded by construction; this is unreachable.
                return Err(serde_json::Error::io(std::io::Error::other(
                    "MCP overview exceeds byte budget",
                )));
            }
            self.view_omitted += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn put(s: &mut Store, source: u64, host: Host, line: &str) {
        s.accept(Record {
            file_identity: (0, 1),
            source_id: source,
            generation: 0,
            offset: 0,
            historical: true,
            host,
            bytes: line.as_bytes(),
        });
    }
    #[test]
    fn mirrors_pair_once_and_keep_legitimate_repetitions() {
        let mut s = Store::default();
        for _ in 0..675 {
            put(
                &mut s,
                1,
                Host::ClaudeDesktop,
                "2026-11-12T00:00:00.000Z [info] [example] Client transport closed",
            );
        }
        for _ in 0..675 {
            put(
                &mut s,
                2,
                Host::ClaudeDesktop,
                "2026-11-12T00:00:00.031Z [example] [info] Client transport closed { metadata: undefined }",
            );
        }
        assert_eq!(s.events.len(), 675);
        assert_eq!(s.counts.mirrors, 675);
        assert_eq!(s.issues.len(), 0);
        assert!(
            s.events
                .iter()
                .all(|e| e.evidence.len() == 2 && e.evidence[0].source_id == 2)
        );
    }
    #[test]
    fn recovery_uses_the_first_strictly_later_ready_in_either_arrival_order() {
        let send = |s: &mut Store, second: u8, status: &str| {
            put(
                s,
                1,
                Host::CodexDesktop,
                &format!(
                    "2026-11-12T00:00:{second:02}Z info [AppServerConnection] mcp_server_startup_status_updated server=docs status={status} threadId=a"
                ),
            );
        };
        for order in [["failed", "ready"], ["ready", "failed"]] {
            let mut s = Store::default();
            for status in order {
                send(&mut s, 1, status);
            }
            assert_eq!(s.issues[0].recovered_ms, None);
            send(&mut s, 4, "ready");
            let later = s.events.back().unwrap().timestamp_ms;
            send(&mut s, 2, "ready");
            let first = s.events.back().unwrap().timestamp_ms;
            send(&mut s, 5, "ready");
            assert_eq!(s.issues[0].recovered_ms, first);
            send(&mut s, 2, "failed");
            assert_eq!(s.issues[0].recovered_ms, later);
            send(&mut s, 5, "failed");
            assert_eq!(s.issues[0].recovered_ms, None);
        }
    }

    #[test]
    fn receipt_time_cannot_order_an_undated_failure_against_ready() {
        let mut s = Store::default();
        put(
            &mut s,
            1,
            Host::CodexDesktop,
            "unknown warning [AppServerConnection] mcp_server_startup_status_updated server=docs status=failed threadId=a",
        );
        put(
            &mut s,
            1,
            Host::CodexDesktop,
            "2099-11-12T00:00:01Z info [AppServerConnection] mcp_server_startup_status_updated server=docs status=ready threadId=a",
        );
        assert_eq!(s.issues[0].recovered_ms, None);
    }

    #[test]
    fn failures_group_and_recovery_cannot_cross_executions() {
        let mut s = Store::default();
        let fail = "2026-11-12T00:00:00Z warning [AppServerConnection] mcp_server_startup_status_updated server=example status=failed failureReason=reauthenticationRequired error=\"PRIVATE_TOKEN\" threadId=PRIVATE_A";
        put(&mut s, 1, Host::CodexDesktop, fail);
        put(&mut s, 1, Host::CodexDesktop, fail);
        put(
            &mut s,
            1,
            Host::CodexDesktop,
            "2026-11-12T00:00:01Z info [AppServerConnection] mcp_server_startup_status_updated server=example status=ready error=null threadId=PRIVATE_B",
        );
        assert_eq!(s.issues.len(), 1);
        assert_eq!(s.issues[0].observations, 2);
        assert!(s.issues[0].recovered_ms.is_none());
        put(
            &mut s,
            1,
            Host::CodexDesktop,
            "2026-11-12T00:00:02Z info [AppServerConnection] mcp_server_startup_status_updated server=example status=ready error=null threadId=PRIVATE_A",
        );
        assert!(s.issues[0].recovered_ms.is_some());
        let json = String::from_utf8(s.snapshot().json().unwrap()).unwrap();
        assert!(!json.contains("PRIVATE"));
    }
    #[test]
    fn normal_closes_and_two_error_lines_are_one_issue() {
        let mut s = Store::default();
        for i in 0..43 {
            let ts = format!("2026-11-12T00:{i:02}:00Z");
            put(
                &mut s,
                1,
                Host::ClaudeDesktop,
                &format!("{ts} [example] [info] Initializing server..."),
            );
            let body = if i < 34 {
                "Server transport closed (intentional shutdown)"
            } else if i < 42 {
                "Server transport closed (renderer released port)"
            } else {
                "Server transport closed unexpectedly"
            };
            put(
                &mut s,
                1,
                Host::ClaudeDesktop,
                &format!("{ts} [example] [info] {body}"),
            );
        }
        put(
            &mut s,
            1,
            Host::ClaudeDesktop,
            "2026-11-12T00:42:00Z [example] [error] Server disconnected.",
        );
        assert_eq!(s.issues.len(), 1);
        assert_eq!(s.issues[0].observations, 2);
    }
    #[test]
    fn retention_and_frames_are_bounded() {
        let mut s = Store::default();
        for n in 0..2100 {
            let stamp = if n % 2 == 0 {
                "unknown"
            } else {
                "2026-11-12T00:00:00Z"
            };
            put(
                &mut s,
                1,
                Host::CodexDesktop,
                &format!(
                    "{stamp} warning [AppServerConnection] mcp_server_startup_status_updated server=example status=failed threadId={n}"
                ),
            );
        }
        assert_eq!(s.events.len(), MAX_EVENTS);
        assert_eq!(s.issues.len(), MAX_ISSUES);
        assert_eq!(s.undated_issues.len(), MAX_ISSUES / 2);
        assert_eq!(s.servers.len(), MAX_ISSUES);
        assert_eq!(s.counts.evicted_events, 100);
        assert!(s.snapshot().json().unwrap().len() <= 64 * 1024);
    }
    #[test]
    fn claude_scope_does_not_cross_unrelated_files_or_generations() {
        let mut s = Store::default();
        put(
            &mut s,
            1,
            Host::ClaudeDesktop,
            "2026-11-12T00:00:00Z [example] [info] Initializing server...",
        );
        put(
            &mut s,
            2,
            Host::ClaudeDesktop,
            "2026-11-12T00:00:01Z [example] [info] Server started and connected successfully",
        );
        assert!(!s.events[1].scope_known);
        s.accept(Record {
            file_identity: (0, 1),
            source_id: 1,
            generation: 1,
            offset: 0,
            historical: false,
            host: Host::ClaudeDesktop,
            bytes:
                b"2026-11-12T00:00:02Z [example] [info] Server started and connected successfully",
        });
        assert!(!s.events[2].scope_known);
    }
    #[test]
    fn late_historical_failure_uses_later_matching_recovery_only() {
        let mut s = Store::default();
        put(
            &mut s,
            1,
            Host::CodexDesktop,
            "2026-11-12T00:00:02Z info [AppServerConnection] mcp_server_startup_status_updated server=example status=ready threadId=a",
        );
        put(
            &mut s,
            2,
            Host::CodexDesktop,
            "2026-11-12T00:00:01Z warning [AppServerConnection] mcp_server_startup_status_updated server=example status=failed threadId=a",
        );
        assert!(s.issues[0].recovered_ms.is_some());
        assert_eq!(s.servers[0].kind, Kind::Ready);
        put(
            &mut s,
            1,
            Host::CodexDesktop,
            "2026-11-12T00:00:03Z warning [AppServerConnection] mcp_server_startup_status_updated server=example status=failed threadId=a",
        );
        assert!(s.issues[0].recovered_ms.is_none());
        assert_eq!(s.servers[0].kind, Kind::Failed);
    }
    #[test]
    fn sanitized_unknown_server_names_cannot_confirm_recovery() {
        let mut s = Store::default();
        put(
            &mut s,
            1,
            Host::CodexDesktop,
            "2026-11-12T00:00:00Z warning [AppServerConnection] mcp_server_startup_status_updated server=../first status=failed threadId=a",
        );
        put(
            &mut s,
            1,
            Host::CodexDesktop,
            "2026-11-12T00:00:01Z info [AppServerConnection] mcp_server_startup_status_updated server=../second status=ready threadId=a",
        );
        assert!(s.events.iter().all(|e| !e.scope_known));
        assert!(s.issues[0].recovered_ms.is_none());
    }
}
