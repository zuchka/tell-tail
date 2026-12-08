//! Synthetic records replayed through the same filesystem collector as real logs.
use super::time::utc;
use super::{discovery::Root, model::Host, time::now_ms};
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    time::{Duration, Instant},
};

pub struct Demo {
    directory: tempfile::TempDir,
    phase: u64,
    desktop: bool,
    next: Instant,
}
impl Demo {
    pub fn new() -> io::Result<Self> {
        let mut demo = Self {
            directory: tempfile::tempdir()?,
            phase: 0,
            desktop: false,
            next: Instant::now(),
        };
        fs::create_dir(demo.directory.path().join("codex"))?;
        fs::create_dir(demo.directory.path().join("claude"))?;
        demo.tick()?;
        Ok(demo)
    }
    pub fn enable_desktop(&mut self) -> io::Result<()> {
        self.desktop = true;
        self.desktop_record("[browser-session-registry] browser_use_iab_backend_startup_started")?;
        self.desktop_record("[browser-session-registry] browser_use_iab_backend_startup_ready")?;
        self.desktop_record("[AppServerConnection] plugin_install_succeeded")?;
        self.desktop_record("[electron-message-handler] chatgpt_pubsub_transport_opened")
    }
    fn desktop_record(&self, body: &str) -> io::Result<()> {
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.directory.path().join("codex/activity.log"))?;
        writeln!(file, "{} info {body}", utc(now_ms()))
    }
    pub fn roots(&self) -> Vec<Root> {
        vec![
            Root {
                host: Host::CodexDesktop,
                path: self.directory.path().join("codex"),
            },
            Root {
                host: Host::ClaudeDesktop,
                path: self.directory.path().join("claude"),
            },
        ]
    }
    pub fn tick(&mut self) -> io::Result<()> {
        if Instant::now() < self.next {
            return Ok(());
        }
        self.write_phase(now_ms())
    }
    fn write_phase(&mut self, at: i64) -> io::Result<()> {
        let stamp = utc(at);
        let round = self.phase / 8;
        let (status, reason, body) = match self.phase % 8 {
            0 => (
                "failed",
                "failureReason=reauthenticationRequired",
                "Initializing server...",
            ),
            1 => ("starting", "", "Server started and connected successfully"),
            2 => (
                "ready",
                "",
                "Message from client: {\"method\":\"tools/list\",\"id\":1}",
            ),
            3 => (
                "ready",
                "",
                "Server transport closed (intentional shutdown)",
            ),
            4 => (
                "failed",
                "error=\"connection timeout\"",
                "Initializing server...",
            ),
            5 => (
                "failed",
                "error=\"connection timeout\"",
                "Server transport closed unexpectedly",
            ),
            6 => ("ready", "", "Server disconnected."),
            _ => ("ready", "", "Server started and connected successfully"),
        };
        let files = [
            (
                "codex/demo.log",
                format!(
                    "{stamp} info [AppServerConnection] mcp_server_startup_status_updated server=demo-calendar status={status} {reason} threadId=demo-{round} hostId=demo\n"
                ),
            ),
            (
                "claude/mcp.log",
                format!("{stamp} [info] [demo-files] {body}\n"),
            ),
            (
                "claude/mcp-server-demo-files.log",
                format!("{stamp} [demo-files] [info] {body} {{ metadata: undefined }}\n"),
            ),
        ];
        for (name, line) in files {
            let mut file = OpenOptions::new()
                .create(true)
                .write(true)
                .append(self.phase % 8 != 0)
                .truncate(self.phase % 8 == 0)
                .open(self.directory.path().join(name))?;
            file.write_all(line.as_bytes())?;
        }
        if self.desktop {
            self.desktop_record(match self.phase % 4 {
                0 => "[electron-message-handler] chatgpt_pubsub_transport_opened",
                1 => "[AppServerConnection] response_routed method=thread/read durationMs=41",
                2 => "[electron-message-handler] chatgpt_pubsub_transport_closed",
                _ => "[electron-message-handler] chatgpt_pubsub_reconnect_scheduled retryCount=1",
            })?;
        }
        self.phase += 1;
        self.next = Instant::now() + Duration::from_secs(2);
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::{collection::Collector, store::Store};
    #[test]
    fn demo_replays_failures_recovery_and_mirrors_through_files() {
        let mut demo = Demo::new().unwrap();
        let mut collector = Collector::new(demo.roots());
        let mut store = Store::default();
        collector.poll(|r| store.accept(r));
        // Exercise the real two-second spacing without racing the wall clock.
        let start = now_ms();
        for phase in 1..8 {
            demo.write_phase(start + phase * 2_000).unwrap();
            collector.poll(|r| store.accept(r));
        }
        assert_eq!(store.counts.observations, 16);
        assert_eq!(store.counts.mirrors, 8);
        assert_eq!(store.issues.len(), 3);
        assert!(store.issues.iter().all(|i| i.recovered_ms.is_some()));
        for value in [0, 951782400000, now_ms(), 253402300799999] {
            assert_eq!(super::super::time::timestamp_ms(&utc(value)), Some(value));
        }
    }
}
