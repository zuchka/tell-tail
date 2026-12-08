//! Bounded live trace state, shared by receiver, NDJSON output, and dashboard.
use super::store::Store;
use std::sync::{Arc, Mutex};
pub type Shared = Arc<Mutex<State>>;
#[derive(Default)]
pub struct State {
    pub results: std::collections::BTreeMap<super::agent::Agent, i64>,
    pub store: Store,
    pub enabled: bool,
    pub inspecting: bool,
    pub links: super::turn::links::Links,
    pub turn_root: Option<std::path::PathBuf>,
    pub replay: bool,
    pub running: bool,
    pub receiver_port: Option<u16>,
    pub last_received_ms: Option<i64>,
    /// Receipt time of the most recent authenticated tool result accepted by the store.
    pub last_result_ms: Option<i64>,
    pub last_rejected_ms: Option<i64>,
    pub accepted_batches: u64,
    pub rejected_batches: u64,
    pub ignored_records: u64,
    pub rejected_records: u64,
    pub last_rejection: Option<&'static str>,
}
impl State {
    pub fn snapshot(&self) -> serde_json::Value {
        let status = if !self.enabled {
            "disabled"
        } else if self.replay {
            if self.running {
                "loading_replay"
            } else {
                "replay_complete"
            }
        } else if !self.running {
            "stopped"
        } else if let Some(last) = self.last_received_ms {
            if crate::mcp::time::now_ms() - last > 30_000 {
                "quiet"
            } else {
                "receiving"
            }
        } else {
            "waiting_for_exporter"
        };
        serde_json::json!({"schema_version":1,"kind":"trace_source","collector_version":env!("CARGO_PKG_VERSION"),"enabled":self.enabled,"status":status,
            "mode":if self.replay {"synthetic_replay"} else {"result_only"},"adapter":if self.replay {"normalized_fixture_v1"} else {"codex-otlp-tool-result-v1"},"verified_client":if self.replay {None} else {Some("26.1111.21308 / codex-cli 0.169.0-alpha.11.1")},
            "agent_scope":2,"agent_results":self.results,"receiver_version":1, "panel_scopes": ["chat","desktop"],
            "capabilities":if self.replay {serde_json::json!({"synthetic_fixture":true,"live_capture_verified":false})} else {serde_json::json!({"starts":false,"nested_calls":"verified_railway","parallel_calls":"verified_railway","subagents":"unverified","cancellation":"unverified","tool_errors":"unverified","parent_calls":self.inspecting,"retained_turn_link_records":self.links.retained_records()})},
            "attribution":if self.replay {"Fixture supplied labels; no verified plugin mapping"} else {"Hosted provider namespace suffix; not an installed manifest identity"},
            "observed_plugins":self.store.observed_plugins(),"receiver_port":self.receiver_port,"last_received_ms":self.last_received_ms,"last_result_ms":self.last_result_ms,"last_rejected_ms":self.last_rejected_ms,"accepted_batches":self.accepted_batches.to_string(),"rejected_batches":self.rejected_batches.to_string(),
            "last_rejection":self.last_rejection,"ignored_records":self.ignored_records.to_string(),"rejected_records":self.rejected_records.to_string(),"inspecting":self.inspecting,"durable":false,"snapshot":self.store.snapshot()})
    }
}
