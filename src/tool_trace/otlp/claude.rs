//! Claude Code 2.1.220 emits an AnyValue body and short event.name.
//! Require both a dedicated credential (receiver) and the service resource.
use super::*;
use crate::tool_trace::agent::{Agent, Origin};

const FIELDS: &[&str] = &[
    "event.name",
    "session.id",
    "tool_use_id",
    "tool_name",
    "mcp_server_name",
    "success",
    "duration_ms",
    "decision",
    "error_type",
];

fn record(raw: &[u8], budget: &mut usize, epoch: &str) -> Result<Option<Observation>, Invalid> {
    let mut attrs = BTreeMap::new();
    let mut body = None;
    let mut timestamp = None;
    walk(raw, budget, |n, v, budget| {
        match (n, v) {
            (1, Value::Fixed(ns)) if ns > 0 => timestamp = Some((ns / 1_000_000) as i64),
            (5, Value::Bytes(value)) => {
                if body.is_some() {
                    return Err(Invalid("duplicate_body"));
                }
                body = scalar(value, budget, 64)?;
            }
            (6, Value::Bytes(a)) => {
                if let Some((key, value)) = attribute(a, budget, FIELDS, false)?
                    && attrs.insert(key, value).is_some()
                {
                    return Err(Invalid("duplicate_attribute"));
                }
            }
            _ => (),
        }
        Ok(())
    })?;
    let get = |key| text(attrs.get(key)).filter(|v| !v.is_empty());
    let phase = match (text(body.as_ref()), get("event.name")) {
        (Some("claude_code.tool_result"), Some("tool_result") | None)
        | (None, Some("tool_result")) => Phase::Completed,
        (Some("claude_code.tool_decision"), Some("tool_decision") | None)
        | (None, Some("tool_decision"))
            if matches!(get("decision"), Some("reject" | "deny")) =>
        {
            Phase::Denied
        }
        _ => return Ok(None),
    };
    let Some(name) = get("tool_name").and_then(crate::history::fact::label) else {
        return Ok(None);
    };
    let result = phase == Phase::Completed;
    let success = match attrs.get("success") {
        Some(Scalar::Bool(b)) => Some(*b),
        Some(Scalar::Text("true")) => Some(true),
        Some(Scalar::Text("false")) => Some(false),
        _ => None,
    };
    let session = get("session.id");
    let o = Observation {
        project: Default::default(),
        origin: Origin {
            agent: Agent::ClaudeCode,
            ..Default::default()
        },
        schema_version: 1,
        workspace: None,
        inspection: None,
        parent_call_id: None,
        source: Agent::ClaudeCode.client().into(),
        source_epoch: epoch.into(),
        execution_id: session.unwrap_or("unscoped").into(),
        call_id: session.and_then(|_| get("tool_use_id")).map(str::to_owned),
        event_id: None,
        tool: name,
        server: get("mcp_server_name").and_then(crate::history::fact::label),
        plugin: None,
        phase,
        timestamp_ms: timestamp,
        duration_ms: result
            .then(|| number(attrs.get("duration_ms")))
            .flatten()
            .filter(|n| *n <= 86_400_000),
        execution_success: result.then_some(success).flatten(),
        tool_error: None,
    };
    o.validate().map_err(|_| Invalid("invalid_claude_result"))?;
    Ok(Some(o))
}

pub fn decode(bytes: &[u8], epoch: &str) -> Result<Batch, Invalid> {
    if bytes.len() > MAX_BODY {
        return Err(Invalid("body_limit"));
    }
    let mut budget = MAX_FIELDS;
    let mut batch = Batch::default();
    let mut records = 0;
    walk(bytes, &mut budget, |n, v, budget| {
        let (1, Value::Bytes(group)) = (n, v) else {
            return Ok(());
        };
        let mut service = None;
        let mut scopes = vec![];
        walk(group, budget, |n, v, budget| {
            match (n, v) {
                (1, Value::Bytes(resource)) => walk(resource, budget, |n, v, budget| {
                    if let (1, Value::Bytes(kv)) = (n, v)
                        && let Some((_, value)) = attribute(kv, budget, &["service.name"], false)?
                        && service.replace(value).is_some()
                    {
                        return Err(Invalid("duplicate_service"));
                    }
                    Ok(())
                })?,
                (2, Value::Bytes(scope)) => scopes.push(scope),
                _ => (),
            }
            Ok(())
        })?;
        if text(service.as_ref()) != Some("claude-code") {
            return Err(Invalid("wrong_service"));
        }
        for scope in scopes {
            walk(scope, budget, |n, v, budget| {
                if let (2, Value::Bytes(raw)) = (n, v) {
                    records += 1;
                    if records > MAX_RECORDS {
                        return Err(Invalid("record_limit"));
                    }
                    if let Some(o) = record(raw, budget, epoch)? {
                        batch.observations.push(o)
                    } else {
                        batch.ignored += 1
                    }
                }
                Ok(())
            })?;
        }
        Ok(())
    })?;
    Ok(batch)
}
