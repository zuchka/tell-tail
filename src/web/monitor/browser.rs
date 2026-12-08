//! Exact decimal counters for the browser. The terminal wire and the
//! independent v1 log metrics stream retain their original representations.
use crate::{
    monitor::{
        files::label,
        frame::{Frame, MAX_BYTES, Row},
    },
    snapshots::SnapshotReader,
    web_frame::MAX_FRAME_BYTES,
};
use axum::{
    extract::Request,
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use serde_json::Value;
use std::{io, path::Path};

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

pub(in crate::web) async fn read(reader: SnapshotReader, req: Request) -> Response {
    if super::forbidden(&req) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let p = reader.latest();
    let row = Row::single(label(Path::new(&p.snapshot.source)), &p);
    let mut frame = Frame::new(row.revision.clone(), row.observed_ms);
    frame.push(row);
    match encode(&frame, p.generation) {
        Ok(bytes) => ([(header::CONTENT_TYPE, "application/json")], bytes).into_response(),
        Err(_) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
