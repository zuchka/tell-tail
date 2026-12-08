//! Selected saved sessions only. Never copy message bodies to the monitor.
use super::{
    agents,
    scope::{Evidence, Project},
};
use crate::tool_trace::{
    agent::{Agent, Method},
    bridge::Event,
    model::Phase,
    store::Store,
};
use serde_json::Value;
use std::{
    collections::HashMap,
    fs,
    io::{self, Read, Seek, SeekFrom},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

const TAIL: u64 = 128 * 1024;
const FILES: usize = 32;
pub(crate) fn directory(home: &Path) -> io::Result<PathBuf> {
    if std::env::var_os("PI_CODING_AGENT_SESSION_DIR").is_some() {
        return Ok(agents::pi_sessions(home));
    }
    let settings = agents::pi_home(home).join("settings.json");
    if settings.try_exists()? {
        let mut raw = vec![];
        crate::platform::open_regular(&settings)?
            .take(65537)
            .read_to_end(&mut raw)?;
        let v: Value = serde_json::from_slice(&raw)?;
        if let Some(dir) = v["sessionDir"].as_str() {
            if let Some(suffix) = dir.strip_prefix("~/") {
                return Ok(home.join(suffix));
            }
            if Path::new(dir).is_absolute() {
                return Ok(dir.into());
            }
            return Err(io::Error::other("Ambiguous Pi session directory"));
        }
    }
    Ok(agents::pi_sessions(home))
}
#[derive(Default)]
pub(crate) struct Reader {
    offsets: HashMap<(u64, u64, String), u64>,
    sampled: bool,
    #[cfg(feature = "web")]
    pub fresh: Vec<Event>,
}
impl Reader {
    pub fn poll(
        &mut self,
        dir: &Path,
        root: Project,
        since: i64,
        now: i64,
        store: &mut Store,
    ) -> io::Result<bool> {
        let mut files = vec![];
        let mut partial = false;
        let mut dirs = vec![dir.to_owned()];
        let mut visits = 0;
        if !dir.try_exists()? {
            return Ok(false);
        }
        'outer: while let Some(folder) = dirs.pop() {
            if !folder.symlink_metadata()?.is_dir() {
                return Err(io::Error::other("Invalid Pi directory"));
            }
            for entry in fs::read_dir(&folder)? {
                visits += 1;
                if visits > 1024 {
                    partial = true;
                    break 'outer;
                }
                let entry = entry?;
                let kind = entry.file_type()?;
                if kind.is_dir() && folder == dir {
                    dirs.push(entry.path())
                } else if kind.is_file() && entry.path().extension().is_some_and(|s| s == "jsonl") {
                    files.push((entry.metadata()?.modified()?, entry.path()));
                }
            }
        }
        files.sort_unstable_by(|a, b| b.cmp(a));
        partial |= files.len() > FILES;
        let mut next = Self::default();
        for (_, path) in files.into_iter().take(FILES) {
            partial |= self
                .tail(&path, root, (since, now), store, &mut next)
                .unwrap_or(true);
        }
        next.sampled = true;
        *self = next;
        Ok(partial)
    }
    fn tail(
        &self,
        path: &Path,
        root: Project,
        (since, now): (i64, i64),
        store: &mut Store,
        next: &mut Self,
    ) -> io::Result<bool> {
        let mut file = crate::platform::open_regular(path)?;
        let meta = file.metadata()?;
        let mut header = vec![];
        use std::io::BufRead;
        io::BufReader::new(file.by_ref().take(8192)).read_until(b'\n', &mut header)?;
        if !header.ends_with(b"\n") {
            return Ok(true);
        }
        let value: Value = serde_json::from_slice(&header)?;
        let (Some(session), Some(cwd)) = (value["id"].as_str(), value["cwd"].as_str()) else {
            return Ok(true);
        };
        if value["type"] != "session"
            || !matches!(value["version"].as_u64(), Some(1..=3))
            || session.is_empty()
            || session.len() > 256
            || session.chars().any(char::is_control)
        {
            return Ok(true);
        }
        if !Evidence::local(Path::new(cwd)).matches(root) {
            return Ok(false);
        }
        let key = (meta.dev(), meta.ino(), session.to_owned());
        let start = self
            .offsets
            .get(&key)
            .copied()
            .filter(|n| *n <= meta.len())
            .unwrap_or(header.len() as u64);
        let mut pos = start.max(meta.len().saturating_sub(TAIL));
        let mut partial = pos > start;
        file.seek(SeekFrom::Start(pos))?;
        let mut data = vec![];
        file.take(meta.len().saturating_sub(pos))
            .read_to_end(&mut data)?;
        for (index, line) in data.split_inclusive(|&b| b == b'\n').enumerate() {
            if !line.ends_with(b"\n") {
                break;
            }
            pos += line.len() as u64;
            if index == 0 && partial {
                continue;
            }
            let Ok(v) = serde_json::from_slice::<Value>(line) else {
                partial = true;
                continue;
            };
            let m = &v["message"];
            if v["type"] != "message" || m["role"] != "toolResult" {
                continue;
            }
            let (Some(call), Some(tool), Some(error)) = (
                m["toolCallId"].as_str(),
                m["toolName"].as_str(),
                m["isError"].as_bool(),
            ) else {
                partial = true;
                continue;
            };
            let time_ms = m["timestamp"].as_i64();
            let historical = !self.sampled || time_ms.is_none_or(|t| t < since || t > now + 5000);
            let event = Event {
                version: 1,
                session: session.into(),
                call: call.into(),
                tool: tool.into(),
                cwd: Some(cwd.into()),
                parent: None,
                command: None,
                phase: if error {
                    Phase::Failed
                } else {
                    Phase::Completed
                },
                success: None,
                time_ms,
                duration_ms: m["durationMs"].as_u64(),
            };
            let Ok(mut obs) = event.clone().observation(Agent::Pi, false, "pi") else {
                partial = true;
                continue;
            };
            obs.origin.method = Method::Session;
            obs.tool_error = Some(error);
            match store.accept_project(root, obs, now, historical) {
                Err(_) => partial = true,
                #[cfg(feature = "web")]
                Ok(Some(_)) if !historical => {
                    if next.fresh.len() < 16 {
                        next.fresh.push(event)
                    } else {
                        partial = true
                    }
                }
                _ => {}
            }
        }
        next.offsets.insert(key, pos);
        Ok(partial)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    #[test]
    fn selected_tails_keep_history_separate_across_rotation_and_forks() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let project = dir.join("repo");
        fs::create_dir(&project).unwrap();
        let root = Project::at(&project).unwrap();
        let header = |id: &str, cwd: &Path| {
            format!(
                "{}\n",
                serde_json::json!({"id":id,"cwd":cwd,"type":"session","version":3})
            )
        };
        let result = |id: &str| {
            format!(
                "{}\n",
                serde_json::json!({"type":"message","parentId":"branch","message":{"role":"toolResult","toolName":"read","toolCallId":id,"isError":true,"timestamp":1001,"content":"PRIVATE"}})
            )
        };
        let path = dir.join("active.jsonl");
        fs::write(&path, header("a", &project) + &result("old")).unwrap();
        fs::write(
            dir.join("other.jsonl"),
            header("b", dir) + &result("ignore"),
        )
        .unwrap();
        let mut reader = Reader::default();
        let mut store = Store::default();
        let mut poll = |store: &mut Store| reader.poll(dir, root, 1000, 1002, store).unwrap();
        assert!(!poll(&mut store));
        assert!(store.updates_after(0)[0].historical);
        let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();
        let line = result("new");
        file.write_all(&line.as_bytes()[..10]).unwrap();
        poll(&mut store);
        assert_eq!(store.updates_after(0).len(), 1);
        file.write_all(&line.as_bytes()[10..]).unwrap();
        poll(&mut store);
        assert!(!store.updates_after(0)[1].historical);
        fs::rename(&path, dir.join("old.jsonl")).unwrap();
        fs::write(
            &path,
            header("fork", &project) + &"x".repeat(TAIL as usize) + "\n" + &line,
        )
        .unwrap();
        assert!(poll(&mut store));
        poll(&mut store);
        assert_eq!(store.updates_after(0).len(), 3);
    }
}
