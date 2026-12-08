//! Only the user-level logs signal. Never replace another telemetry route.
use super::{change::insert_json, clients::Client};
use crate::{project::agents, tool_trace::agent::Agent};
use serde_json::Value;
use std::{collections::BTreeMap, env, io, path::Path};

fn blocked() -> io::Error {
    io::Error::other("Claude policy or exporter · left unchanged")
}
pub fn read(root: &Path, home: &Path) -> io::Result<Client> {
    Client::read(
        Agent::ClaudeCode,
        agents::claude_home(home).join("settings.json"),
        root,
    )
}
pub fn settings(client: &Client, _inspect: bool) -> io::Result<String> {
    let raw = client.original().unwrap_or("{}");
    let parsed: Value = serde_json::from_str(raw).map_err(|_| blocked())?;
    let inherited = [
        "CLAUDE_CODE_ENABLE_TELEMETRY",
        "OTEL_LOGS_EXPORTER",
        "OTEL_EXPORTER_OTLP_ENDPOINT",
        "OTEL_EXPORTER_OTLP_PROTOCOL",
        "OTEL_EXPORTER_OTLP_HEADERS",
        "OTEL_EXPORTER_OTLP_LOGS_ENDPOINT",
        "OTEL_EXPORTER_OTLP_LOGS_PROTOCOL",
        "OTEL_EXPORTER_OTLP_LOGS_HEADERS",
        "OTEL_EXPORTER_OTLP_LOGS_COMPRESSION",
    ];
    if inherited.iter().any(|k| env::var_os(k).is_some())
        || [
            "/Library/Application Support/ClaudeCode/managed-settings.json",
            "/Library/Application Support/ClaudeCode/managed-settings.d",
            "/etc/claude-code/managed-settings.json",
        ]
        .iter()
        .any(|p| Path::new(p).try_exists().unwrap_or(true))
        || inherited[2..]
            .iter()
            .any(|k| parsed["env"].get(k).is_some())
    {
        return Err(blocked());
    }
    let g = &client.grant;
    let entries = BTreeMap::from([
        ("CLAUDE_CODE_ENABLE_TELEMETRY".into(), Value::from("1")),
        ("OTEL_LOGS_EXPORTER".into(), Value::from("otlp")),
        (
            "OTEL_EXPORTER_OTLP_LOGS_ENDPOINT".into(),
            Value::from(format!(
                "http://127.0.0.1:{}/v1/agents/claude_code/logs",
                g.port
            )),
        ),
        (
            "OTEL_EXPORTER_OTLP_LOGS_PROTOCOL".into(),
            Value::from("http/protobuf"),
        ),
        (
            "OTEL_EXPORTER_OTLP_LOGS_HEADERS".into(),
            Value::from(format!("x-tell-tail-probe-key={}", g.token)),
        ),
    ]);
    insert_json(raw, &["env"], &entries)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tool_trace::service::clients::transaction;
    use std::fs;
    #[test]
    fn user_logs_only_are_repeatable_and_reversible() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        let original = r#"{ "env": {"OTEL_METRICS_EXPORTER":"none"}, "plugins": ["keep"] }"#;
        fs::write(&file, original).unwrap();
        let read = || Client::at(dir.path(), Agent::ClaudeCode, file.clone(), 4318).unwrap();
        for _ in 0..2 {
            let c = read();
            let after = settings(&c, false).unwrap();
            let value: Value = serde_json::from_str(&after).unwrap();
            assert_eq!(value["env"]["OTEL_METRICS_EXPORTER"], "none");
            assert!(value["env"].get("OTEL_TRACES_EXPORTER").is_none());
            assert_eq!(
                value["env"]["OTEL_EXPORTER_OTLP_LOGS_PROTOCOL"],
                "http/protobuf"
            );
            transaction(&c.plan(Some(after), false).unwrap(), || Ok(())).unwrap();
        }
        transaction(&read().plan(None, false).unwrap(), || Ok(())).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), original);
        fs::write(
            &file,
            r#"{"env":{"OTEL_EXPORTER_OTLP_ENDPOINT":"elsewhere"}}"#,
        )
        .unwrap();
        assert!(settings(&read(), false).is_err());
    }
}
