//! Multiline stack-trace grouper for real developer log debugging.
//! Unlike Tell-Tail v0.7 (which drops stack-trace continuations as Unknown),
//! this attaches Python tracebacks, Node/JS `at ...` stacks, Rust panics,
//! Go goroutine dumps, and Java `Caused by:` frames directly onto their
//! parent error record.

use crate::event::Severity;
use std::time::{Duration, Instant};

const MAX_GROUP_LINES: usize = 64;
const MAX_GROUP_BYTES: usize = 32 * 1024;
const FLUSH_IDLE: Duration = Duration::from_millis(60);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupedRecord {
    pub severity: Severity,
    pub headline: String,
    pub body: Option<String>,
    pub line_count: usize,
    pub start_offset: u64,
}

#[derive(Default)]
pub struct MultilineGrouper {
    pending: Option<PendingGroup>,
}

struct PendingGroup {
    severity: Severity,
    headline: String,
    lines: Vec<String>,
    bytes: usize,
    start_offset: u64,
    updated: Instant,
}

impl MultilineGrouper {
    /// Feed one classified line. Returns any completed record(s) ready to emit.
    pub fn push(&mut self, severity: Severity, raw_line: &str) -> Vec<GroupedRecord> {
        self.push_at(severity, raw_line, 0)
    }

    /// Feed one classified line tagged with its starting byte offset in the source file.
    pub fn push_at(
        &mut self,
        severity: Severity,
        raw_line: &str,
        start_offset: u64,
    ) -> Vec<GroupedRecord> {
        let mut out = Vec::new();
        let now = Instant::now();

        if let Some(group) = &mut self.pending {
            let is_continuation = severity == Severity::Unknown
                && looks_like_continuation(raw_line, group.lines.len())
                && group.lines.len() < MAX_GROUP_LINES
                && group.bytes + raw_line.len() < MAX_GROUP_BYTES;

            if is_continuation {
                group.bytes += raw_line.len() + 1;
                group.lines.push(raw_line.to_string());
                group.updated = now;
                return out;
            }
            if let Some(done) = self.pending.take() {
                out.push(done.finish());
            }
        }

        if starts_multiline_group(severity, raw_line) {
            let effective_severity = if severity == Severity::Unknown {
                Severity::Error
            } else {
                severity
            };
            self.pending = Some(PendingGroup {
                severity: effective_severity,
                headline: raw_line.to_string(),
                lines: vec![raw_line.to_string()],
                bytes: raw_line.len(),
                start_offset,
                updated: now,
            });
        } else {
            out.push(GroupedRecord {
                severity,
                headline: raw_line.to_string(),
                body: None,
                line_count: 1,
                start_offset,
            });
        }
        out
    }

    pub fn has_pending(&self) -> bool {
        self.pending.is_some()
    }

    /// Flush pending group if idle past `FLUSH_IDLE` (so live errors never stall).
    pub fn flush_if_idle(&mut self) -> Option<GroupedRecord> {
        let idle = self
            .pending
            .as_ref()
            .is_some_and(|p| p.updated.elapsed() >= FLUSH_IDLE);
        if idle {
            self.pending.take().map(PendingGroup::finish)
        } else {
            None
        }
    }

    pub fn flush(&mut self) -> Option<GroupedRecord> {
        self.pending.take().map(PendingGroup::finish)
    }
}

impl PendingGroup {
    fn finish(self) -> GroupedRecord {
        let line_count = self.lines.len();
        let body = if line_count > 1 {
            Some(self.lines.join("\n"))
        } else {
            None
        };
        GroupedRecord {
            severity: self.severity,
            headline: self.headline,
            body,
            line_count,
            start_offset: self.start_offset,
        }
    }
}

fn starts_multiline_group(severity: Severity, line: &str) -> bool {
    if matches!(severity, Severity::Error | Severity::Fatal) {
        return true;
    }
    let trimmed = line.trim_start();
    trimmed.starts_with("Traceback (most recent call last):")
        || trimmed.starts_with("thread '") && trimmed.contains("panicked at")
        || trimmed.starts_with("panic: ")
        || trimmed.starts_with("UnhandledPromiseRejection")
        || trimmed.starts_with("Error: ")
        || trimmed.starts_with("TypeError: ")
        || trimmed.starts_with("ReferenceError: ")
}

fn looks_like_continuation(line: &str, existing_lines: usize) -> bool {
    if line.is_empty() {
        return false;
    }
    // Leading indentation (tabs or spaces) — Python/Node/Java/Rust stack frames
    if line.starts_with(' ') || line.starts_with('\t') {
        return true;
    }
    let trimmed = line.trim_start();
    // Explicit stack/cause markers
    if trimmed.starts_with("Caused by:")
        || trimmed.starts_with("at ")
        || trimmed.starts_with("File \"")
        || trimmed.starts_with("stack backtrace:")
        || trimmed.starts_with("note:")
        || trimmed.starts_with("goroutine ")
        || trimmed.starts_with("... ")
        || trimmed.starts_with("During handling of the above exception")
        || trimmed.starts_with("The above exception was the direct cause")
    {
        return true;
    }
    // Python final exception line right after indented traceback frames (e.g. `ValueError: bad`)
    if existing_lines >= 2 && looks_like_exception_summary(trimmed) {
        return true;
    }
    false
}

fn looks_like_exception_summary(trimmed: &str) -> bool {
    let Some((prefix, _)) = trimmed.split_once(':') else {
        return false;
    };
    !prefix.is_empty()
        && prefix.len() <= 64
        && !prefix.contains(' ')
        && (prefix.ends_with("Error")
            || prefix.ends_with("Exception")
            || prefix.ends_with("Fault")
            || prefix.ends_with("Panic"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ingest::parse::Classifier;

    #[test]
    fn groups_python_traceback_and_node_stack_into_parent_errors() {
        let clf = Classifier;
        let mut grouper = MultilineGrouper::default();
        let lines = [
            "INFO server started",
            "Traceback (most recent call last):",
            "  File \"app.py\", line 42, in handle",
            "    return parse(payload)",
            "ValueError: invalid token",
            "INFO recovered",
            "ERROR request failed",
            "    at handleRequest (/srv/api.js:18:11)",
            "    at processTicksAndRejections (node:internal/process/task_queues:95:5)",
            "Caused by: ECONNREFUSED 127.0.0.1:5432",
            "INFO next ok",
        ];
        let mut records = Vec::new();
        for line in lines {
            let sev = clf.classify(line.as_bytes()).level;
            records.extend(grouper.push(sev, line));
        }
        if let Some(last) = grouper.flush() {
            records.push(last);
        }
        assert_eq!(records.len(), 5);
        assert_eq!(records[0].severity, Severity::Info);
        assert_eq!(records[1].severity, Severity::Error);
        assert_eq!(records[1].line_count, 4);
        assert!(
            records[1]
                .body
                .as_ref()
                .unwrap()
                .contains("ValueError: invalid token")
        );
        assert_eq!(records[2].severity, Severity::Info);
        assert_eq!(records[3].severity, Severity::Error);
        assert_eq!(records[3].line_count, 4);
        assert!(records[3].body.as_ref().unwrap().contains("ECONNREFUSED"));
        assert_eq!(records[4].severity, Severity::Info);
    }
}
