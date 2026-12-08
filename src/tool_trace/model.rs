use super::inspection::Inspection;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

pub const SCHEMA_VERSION: u32 = 1;
pub const MAX_RECORD_BYTES: usize = 16 * 1024;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, Eq, PartialEq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Started,
    Completed,
    Failed,
    Cancelled,
    Denied,
    TimedOut,
}

/// Input is intentionally not serializable: raw correlation identifiers must
/// never be sent to a browser, printed in diagnostics, or copied to an export.
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Observation {
    #[serde(skip)]
    pub project: crate::project::scope::Evidence,
    #[serde(default)]
    pub origin: super::agent::Origin,
    pub parent_call_id: Option<String>,
    pub workspace: Option<crate::history::workspace::ReportedWorkspace>,
    #[serde(skip)]
    pub inspection: Option<Arc<Inspection>>,
    pub schema_version: u32,
    pub source: String,
    pub source_epoch: String,
    pub execution_id: String,
    pub call_id: Option<String>,
    pub event_id: Option<String>,
    pub tool: String,
    pub server: Option<String>,
    pub plugin: Option<String>,
    pub phase: Phase,
    pub timestamp_ms: Option<i64>,
    pub duration_ms: Option<u64>,
    pub execution_success: Option<bool>,
    pub tool_error: Option<bool>,
}

impl Observation {
    pub fn parse(bytes: &[u8]) -> Result<Self, &'static str> {
        if bytes.len() > MAX_RECORD_BYTES {
            return Err("Trace record exceeds the byte limit");
        }
        let value: Self = serde_json::from_slice(bytes).map_err(|_| "Invalid trace record")?;
        value.validate()?;
        Ok(value)
    }

    pub fn validate(&self) -> Result<(), &'static str> {
        if self.schema_version != SCHEMA_VERSION {
            return Err("Unsupported trace schema");
        }
        let identifier =
            |s: &str| !s.is_empty() && s.len() <= 256 && !s.chars().any(char::is_control);
        let label = |s: &str| {
            !s.is_empty()
                && s.len() <= 128
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_./:-".contains(&b))
        };
        if ![&self.source, &self.source_epoch, &self.execution_id]
            .into_iter()
            .all(|s| identifier(s))
            || [&self.call_id, &self.event_id, &self.parent_call_id]
                .into_iter()
                .any(|s| s.as_deref().is_some_and(|s| !identifier(s)))
            || !label(&self.tool)
            || [&self.server, &self.plugin]
                .into_iter()
                .any(|s| s.as_deref().is_some_and(|s| !label(s)))
        {
            return Err("Invalid trace identity or label");
        }
        if self
            .timestamp_ms
            .is_some_and(|n| !(0..=253_402_300_799_999).contains(&n))
            || self.duration_ms.is_some_and(|n| n > 86_400_000)
        {
            return Err("Invalid trace timing");
        }
        if self.phase == Phase::Started
            && (self.duration_ms.is_some()
                || self.execution_success.is_some()
                || self.tool_error.is_some())
        {
            return Err("A start cannot report an outcome");
        }
        if self.phase == Phase::Denied
            && (self.duration_ms.is_some()
                || self.execution_success.is_some()
                || self.tool_error.is_some())
        {
            return Err("A denied call cannot report an execution outcome");
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, Eq, PartialEq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Running,
    Completed,
    Failed,
    Cancelled,
    Denied,
    Incomplete,
    Conflict,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum DurationBasis {
    SourceReported,
    SourceTimestamps,
}

#[derive(Clone, Debug, Serialize, Eq, PartialEq)]
pub struct Call {
    #[serde(skip)]
    pub project: crate::project::scope::Evidence,
    pub origin: super::agent::Origin,
    #[serde(skip)]
    pub invocation: Option<String>,
    #[serde(skip)]
    pub parent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace: Option<crate::history::workspace::Workspace>,
    #[serde(skip)]
    pub history_key: Option<crate::history::fact::CallKey>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inspection: Option<Arc<Inspection>>,
    #[serde(serialize_with = "decimal")]
    pub id: u64,
    #[serde(serialize_with = "decimal")]
    pub revision: u64,
    pub source: String,
    pub execution: String,
    pub correlated: bool,
    #[serde(skip)]
    pub scope_known: bool,
    pub tool: String,
    pub server: Option<String>,
    pub plugin: Option<String>,
    pub status: Status,
    #[serde(skip)]
    pub terminal_phase: Option<Phase>,
    pub started_ms: Option<i64>,
    pub completed_ms: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub terminal_received_ms: Option<i64>,
    pub received_ms: i64,
    pub duration_ms: Option<u64>,
    pub duration_basis: Option<DurationBasis>,
    pub execution_success: Option<bool>,
    pub tool_error: Option<bool>,
    pub start_observed: bool,
    pub completion_observed: bool,
    pub gap_observed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gap_observed_ms: Option<i64>,
    pub historical: bool,
}

/// Fields exposed by the conversation panel even when local inspection is enabled.
#[cfg(feature = "web")]
#[derive(Serialize, Deserialize)]
pub(crate) struct PanelCall {
    pub tool: String,
    pub status: Status,
    pub completed_ms: Option<i64>,
    pub received_ms: i64,
    pub duration_ms: Option<u64>,
    pub execution_success: Option<bool>,
}

#[cfg(feature = "web")]
impl From<&Call> for PanelCall {
    fn from(call: &Call) -> Self {
        Self {
            tool: call.tool.clone(),
            status: call.status,
            completed_ms: call.completed_ms,
            received_ms: call.received_ms,
            duration_ms: call.duration_ms,
            execution_success: call.execution_success,
        }
    }
}

pub fn decimal<S: serde::Serializer>(value: &u64, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&value.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn input() -> serde_json::Value {
        serde_json::json!({"schema_version":1,"source":"synthetic","source_epoch":"epoch",
            "execution_id":"PRIVATE_EXECUTION","call_id":"PRIVATE_CALL","tool":"docs.search",
            "plugin":"example","phase":"completed","timestamp_ms":100,"duration_ms":12,
            "execution_success":true,"tool_error":false})
    }
    #[test]
    fn contract_rejects_payloads_and_errors_never_echo_them() {
        let mut v = input();
        assert!(Observation::parse(&serde_json::to_vec(&v).unwrap()).is_ok());
        v["arguments"] = serde_json::json!({"password":"PRIVATE_PASSWORD"});
        let err = Observation::parse(&serde_json::to_vec(&v).unwrap())
            .err()
            .unwrap();
        assert_eq!(err, "Invalid trace record");
        assert!(!err.contains("PRIVATE"));
    }
    #[test]
    fn validates_versions_timings_and_labels() {
        for (key, value) in [
            ("schema_version", serde_json::json!(2)),
            ("tool", serde_json::json!("<script>")),
            ("duration_ms", serde_json::json!(u64::MAX)),
            ("timestamp_ms", serde_json::json!(-1)),
            ("phase", serde_json::json!("started")),
        ] {
            let mut v = input();
            v[key] = value;
            assert!(Observation::parse(&serde_json::to_vec(&v).unwrap()).is_err());
        }
        assert!(Observation::parse(&vec![b' '; MAX_RECORD_BYTES + 1]).is_err());
    }
}
