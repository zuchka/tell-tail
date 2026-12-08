//! Read only an opted-in local session and the exact matching tool block.
//! Do not use parentUuid (a conversation branch) as a parent invocation.
use super::{identity::is_chat_id, inspection::Inspection, model::Observation};
use std::{
    fs,
    io::{Read, Seek, SeekFrom},
    path::Path,
    sync::Arc,
};

pub fn enrich(root: &Path, o: &mut Observation) {
    let Some(call) = o.call_id.as_deref() else {
        return;
    };
    if !is_chat_id(&o.execution_id)
        || !root.is_absolute()
        || !root.symlink_metadata().is_ok_and(|m| m.is_dir())
    {
        return;
    }
    let Ok(dirs) = fs::read_dir(root) else { return };
    for dir in dirs.take(128).flatten() {
        if !dir.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let path = dir.path().join(format!("{}.jsonl", o.execution_id));
        if !path.symlink_metadata().is_ok_and(|m| m.is_file()) {
            continue;
        }
        let Ok(mut file) = crate::platform::open_regular(&path) else {
            return;
        };
        const LIMIT: u64 = 1024 * 1024;
        let Ok(meta) = file.metadata() else { return };
        let offset = meta.len().saturating_sub(LIMIT);
        let mut bytes = vec![];
        if file.seek(SeekFrom::Start(offset)).is_err()
            || file.take(LIMIT).read_to_end(&mut bytes).is_err()
        {
            return;
        }
        let mut lines = bytes.split(|b| *b == b'\n');
        if offset > 0 {
            lines.next();
        }
        for line in lines.rev().take(256) {
            if line.len() > 128 * 1024 {
                continue;
            }
            let Ok(value) = serde_json::from_slice::<serde_json::Value>(line) else {
                continue;
            };
            if value["sessionId"] != o.execution_id || value["type"] != "assistant" {
                continue;
            }
            let Some(blocks) = value["message"]["content"].as_array() else {
                continue;
            };
            for block in blocks.iter().take(64) {
                if block["type"] != "tool_use" || block["id"] != call || block["name"] != o.tool {
                    continue;
                }
                let (kind, field) = match o.tool.as_str() {
                    "Bash" => ("Shell command", "command"),
                    "Read" | "Edit" | "Write" => ("File path", "file_path"),
                    _ => return,
                };
                if let Some(s) = block["input"][field].as_str() {
                    let mut end = s.len().min(1536);
                    while !s.is_char_boundary(end) {
                        end -= 1
                    }
                    o.inspection = Some(Arc::new(Inspection {
                        input: Some(s[..end].into()),
                        input_kind: Some(kind),
                        truncated: end < s.len(),
                        ..Default::default()
                    }));
                }
                return;
            }
        }
        return;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn siblings_match_exact_ids_and_branches_are_not_parents() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("checkout");
        fs::create_dir(&dir).unwrap();
        let id = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";
        let record = serde_json::json!({"sessionId":id,"type":"assistant","parentUuid":"PRIVATE_BRANCH","message":{"content":[
            {"type":"tool_use","name":"Bash","id":"b","input":{"command":"PRIVATE_OTHER"}},
            {"type":"tool_use","name":"Bash","id":"a","input":{"command":"PRIVATE_SELECTED"}}]}});
        fs::write(dir.join(format!("{id}.jsonl")), record.to_string()).unwrap();
        let mut o=Observation::parse(br#"{"schema_version":1,"source":"sample","source_epoch":"e","execution_id":"aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee","call_id":"a","tool":"Bash","phase":"completed"}"#).unwrap();
        enrich(tmp.path(), &mut o);
        assert_eq!(
            o.inspection.as_ref().unwrap().input.as_deref(),
            Some("PRIVATE_SELECTED")
        );
        assert!(o.parent_call_id.is_none());
        o.inspection = None;
        o.call_id = Some("missing".into());
        enrich(tmp.path(), &mut o);
        assert!(o.inspection.is_none());
    }
}
