//! Exact decimal counters for the browser. The terminal wire and the
//! independent v1 log metrics stream retain their original representations.
use crate::{
    monitor::frame::{Frame, MAX_BYTES},
    web_frame::MAX_FRAME_BYTES,
};
use axum::body::Bytes;
use serde_json::Value;
use std::{
    io,
    time::{Duration, Instant},
};

#[derive(Default)]
pub(super) struct Cache {
    latest: Option<(Instant, Bytes)>,
    sequence: Option<u64>,
    solo: Option<u64>,
}

impl Cache {
    pub fn recent(&self) -> Option<Bytes> {
        self.latest
            .as_ref()
            .filter(|(t, _)| t.elapsed() < Duration::from_millis(150))
            .map(|(_, b)| b.clone())
    }

    // A solo publication can be repeated at EOF. Adding or removing a peer
    // also advances the view, independently of any reader's generation.
    pub fn publish(&mut self, frame: &Frame) -> io::Result<Bytes> {
        let solo = match frame.rows.as_slice() {
            [row] if row.key == "primary" => Some(row.generation),
            _ => None,
        };
        if solo.is_some()
            && self.solo == solo
            && let Some((_, bytes)) = &self.latest
        {
            return Ok(bytes.clone());
        }
        let seq = self
            .sequence
            .map_or(0, |s| s.saturating_add(1))
            .max(solo.unwrap_or(0));
        let bytes = Bytes::from(encode(frame, seq)?);
        self.sequence = Some(seq);
        self.solo = solo;
        self.latest = Some((Instant::now(), bytes.clone()));
        Ok(bytes)
    }
}

fn decimals(value: &mut Value) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(decimals),
        Value::Object(fields) => {
            for (key, value) in fields {
                match key.as_str() {
                    "generation" | "id" | "records" | "errors" | "rate" | "calls" | "results"
                    | "failed" | "events"
                        if value.is_u64() =>
                    {
                        *value = Value::String(value.to_string());
                    }
                    _ => decimals(value),
                }
            }
        }
        _ => (),
    }
}

fn encode(frame: &Frame, sequence: u64) -> io::Result<Vec<u8>> {
    let mut value = serde_json::to_value(frame)?;
    value["sequence"] = sequence.to_string().into();
    if let Some(pin) = &frame.activity {
        value["activity"] = serde_json::to_value(pin)?;
    }
    decimals(&mut value);
    for (row, source) in value["rows"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .zip(&frame.rows)
    {
        for (note, original) in row["notes"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .zip(&source.notes)
        {
            note["mark"] = original.mark.into();
            if let Some(evidence) = &original.investigation {
                note["investigation"] = serde_json::to_value(evidence)?;
            }
        }
    }
    let limit = if frame.rows.len() == 1 {
        MAX_FRAME_BYTES
    } else {
        MAX_BYTES
    };
    let mut bytes = serde_json::to_vec(&value)?;
    if bytes.len() > limit {
        for row in value["rows"].as_array_mut().unwrap() {
            let notes = row["notes"].as_array_mut().unwrap();
            if notes.len() > 3 {
                let count = notes.len();
                notes.truncate(3);
                row["partial"] = true.into();
                row["context"]
                    .as_array_mut()
                    .unwrap()
                    .push(format!("Showing 3 of {count} retained previews").into());
            }
        }
        bytes = serde_json::to_vec(&value)?;
    }
    if bytes.len() > limit {
        return Err(io::Error::other("Browser monitor frame exceeds limit"));
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_only_activity_revision_is_independent_of_rows_and_publications() {
        use crate::monitor::frame::{ActivityPin, Row};
        let mut f = Frame::new("collector".into(), 80_000);
        let mut cache = Cache::default();
        assert!(
            serde_json::from_slice::<Value>(&cache.publish(&f).unwrap())
                .unwrap()
                .get("activity")
                .is_none()
        );
        for as_of in [0, u64::MAX] {
            f.activity = Some(ActivityPin {
                as_of,
                since_ms: 30_000,
                partial: true,
                tool_status: "disabled",
            });
            assert!(serde_json::to_value(&f).unwrap().get("activity").is_none());
            let bytes = cache.publish(&f).unwrap();
            assert_eq!(cache.recent().unwrap(), bytes);
            let v: Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(v["epoch"], "collector");
            assert_eq!(v["activity"]["as_of"], as_of.to_string());
            assert_eq!(v["activity"]["since_ms"], 30_000);
            assert_eq!(v["activity"]["tool_status"], "disabled");
            assert_ne!(v["sequence"], v["activity"]["as_of"]);
            f.push(Row::empty(
                "managed:1".into(),
                "api.log".into(),
                "Waiting",
                80_000,
            ));
        }
    }

    #[test]
    fn tool_inspection_uses_the_frozen_verdict_without_capturing_inputs() {
        let mut b = crate::monitor::fixture::batch();
        let item = &mut b.items[7];
        item.plugin = Some("demo-deploy".into());
        item.duration_ms = Some(u64::MAX);
        item.duration_basis = Some("source_reported");
        item.terminal_received_ms = Some(item.received_ms + 500);
        let f = b.project(b.since_ms + 60_000);
        let v: Value = serde_json::from_slice(&encode(&f, 1).unwrap()).unwrap();
        let tool = &v["rows"][0]["notes"][0]["investigation"];
        assert_eq!(tool["plugin"], "demo-deploy");
        assert_eq!(tool["host"], "completed");
        assert_eq!(tool["verdict"]["execution"], true);
        assert_eq!(tool["verdict"]["nonzero_exit"], 1);
        assert!(tool["verdict"]["tool_error"].is_null());
        assert_eq!(tool["duration_ms"], u64::MAX.to_string());
        assert_eq!(tool["result_ms"], tool["first_ms"].as_i64().unwrap() + 500);
        assert!(!v.to_string().contains("secret command"));
        assert!(!serde_json::to_string(&f).unwrap().contains("investigation"));
    }

    #[test]
    fn recovery_keeps_both_record_ids_and_requires_unambiguous_order_and_scope() {
        let mut b = crate::monitor::fixture::batch();
        let evidence = |b: &crate::monitor::activity::Batch| {
            let f = b.project(b.since_ms + 60_000);
            let v: Value = serde_json::from_slice(&encode(&f, 1).unwrap()).unwrap();
            v["rows"][1]["notes"].clone()
        };
        let rows = evidence(&b);
        let pair = &rows[2]["investigation"]["recovery"];
        assert_eq!(pair["failure"], "9");
        assert_eq!(pair["ready"], "11");
        assert_eq!(pair, &rows[0]["investigation"]["recovery"]);
        assert_eq!(rows[1]["investigation"]["recovery"]["state"], "other_run");
        b.items[10].occurred_ms = b.items[8].occurred_ms;
        assert_eq!(
            evidence(&b)[2]["investigation"]["recovery"]["state"],
            "indeterminate"
        );
        b.items.pop();
        assert_eq!(
            evidence(&b)[1]["investigation"]["recovery"]["state"],
            "unresolved"
        );
        b.items[8].scope_ref = None;
        assert_eq!(
            evidence(&b)[1]["investigation"]["recovery"]["state"],
            "indeterminate"
        );
    }

    #[test]
    fn crowded_monitor_preserves_recovery_when_the_failure_preview_is_trimmed() {
        use crate::monitor::frame::{MAX_NOTES, MAX_ROWS};
        let mut b = crate::monitor::fixture::batch();
        let samples = b.items.split_off(8);
        b.items.clear();
        for server in 0..MAX_ROWS {
            for n in 0..MAX_NOTES {
                // One failure, other runs, then Ready from the failed run.
                let mut event = match n {
                    0 => samples[0].clone(),
                    _ if n == MAX_NOTES - 1 => samples[2].clone(),
                    _ => samples[1].clone(),
                };
                event.id = b.items.len() as u64 + 1;
                event.server = Some(format!("docs-{server}"));
                b.items.push(event);
            }
        }
        let f = b.project(b.since_ms + 60_000);
        let bytes = encode(&f, 1).unwrap();
        assert!(bytes.len() <= MAX_BYTES);
        let v: Value = serde_json::from_slice(&bytes).unwrap();
        let rows = v["rows"].as_array().unwrap();
        assert_eq!(rows.len(), MAX_ROWS);
        for row in rows {
            assert_eq!(row["partial"], true);
            assert_eq!(row["notes"].as_array().unwrap().len(), 3);
            let ready = &row["notes"][0];
            let pair = &ready["investigation"]["recovery"];
            assert_eq!(pair["ready"], ready["id"]);
            assert_eq!(pair["state"], "matched");
            assert!(
                row["notes"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|n| n["id"] != pair["failure"])
            );
        }
    }

    #[test]
    fn browser_matches_the_terminal_minute_without_rounding_counters() {
        let mut f = crate::monitor::fixture::four();
        // Stabilize randomly generated log session IDs for the shared fixture.
        for row in &mut f.rows[..2] {
            row.revision = row.key.clone();
        }
        let bytes = encode(&f, 7).unwrap();
        let v: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(v["rows"][0]["notes"][0]["mark"], 29);
        assert_eq!(v["rows"][2]["notes"][0]["mark"], 28);
        assert_eq!(v["rows"][3]["notes"][2]["mark"], 15);
        let fixture = "tests/fixtures/monitor/browser.json";
        if std::env::var_os("UPDATE_BROWSER_FIXTURE").is_some() {
            std::fs::write(fixture, bytes).unwrap();
        }
        assert_eq!(
            v,
            serde_json::from_slice::<Value>(&std::fs::read(fixture).unwrap()).unwrap()
        );
        f.rows[0].notes[0].id = u64::MAX;
        let v: Value = serde_json::from_slice(&encode(&f, u64::MAX).unwrap()).unwrap();
        assert_eq!(v["sequence"], u64::MAX.to_string());
        assert_eq!(v["rows"][0]["notes"][0]["id"], v["sequence"]);
    }
}
