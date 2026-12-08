//! A project reader owns no service, credentials or durable history writer.
//! Blocking reads stay off the terminal thread. Closing Watch drops the lease.
use crate::{
    mcp::time::now_ms,
    monitor::{
        activity::Batch,
        frame::{Frame, Row},
    },
    project::{pi, scope::Project},
    tool_trace::{agent::Agent, store::Store},
};
use std::{io, path::PathBuf, sync::mpsc, thread, time::Duration};

pub(super) struct Local {
    agent: Agent,
    latest: Option<Row>,
    updates: mpsc::Receiver<Row>,
}

impl Local {
    pub fn opencode(path: &std::path::Path, root: Project, inspect: bool) -> io::Result<Self> {
        let mut reader = crate::project::opencode::reader::Reader::new(path, root, inspect);
        Self::start(Agent::OpenCode, "OpenCode v2", move |store, since, now| {
            reader.poll(store, since, now)
        })
    }
    pub fn pi(root: Project) -> io::Result<Self> {
        let mut reader = pi::Reader::default();
        let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
        Self::start(Agent::Pi, "Saved sessions", move |store, since, now| {
            if !home.is_absolute() {
                return Err(io::Error::other("Missing Pi home"));
            }
            let partial = reader.poll(&pi::directory(&home)?, root, since, now, store)?;
            #[cfg(feature = "web")]
            if !reader.fresh.is_empty() {
                return Ok(partial | crate::tool_trace::service::pi::reconcile(&reader.fresh));
            }
            Ok(partial)
        })
    }
    fn start(
        agent: Agent,
        method: &'static str,
        mut poll: impl FnMut(&mut Store, i64, i64) -> io::Result<bool> + Send + 'static,
    ) -> io::Result<Self> {
        let (tx, updates) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name(format!("reader-{}", agent.client()))
            .spawn(move || {
                let since_ms = now_ms();
                let mut store = Store::default();
                loop {
                    let now = now_ms();
                    let result = poll(&mut store, since_ms, now);
                    let snapshot = store.snapshot();
                    let calls = store.updates_after(0);
                    let historical = calls.iter().filter(|c| c.historical).count();
                    let batch = Batch {
                        epoch: snapshot.collector_epoch,
                        sequence: snapshot.watermark,
                        since_ms,
                        partial: result.as_ref().copied().unwrap_or(true),
                        demo: false,
                        items: calls
                            .iter()
                            .map(|c| {
                                let mut item = crate::activity::project::call(c, false);
                                item.id = c.id;
                                item.revision = c.revision;
                                item
                            })
                            .collect(),
                    };
                    let mut row = batch.project(now).rows.pop().unwrap_or_else(|| {
                        Row::empty(
                            agent.key().into(),
                            agent.label().into(),
                            if historical > 0 {
                                "Historical"
                            } else {
                                "No results"
                            },
                            now,
                        )
                    });
                    // Only this terminal-owned row gets the opted-in preview.
                    // The shared monitor and serialized observations omit it.
                    if agent == Agent::OpenCode {
                        for note in &mut row.notes {
                            if let Some(input) = calls
                                .iter()
                                .find(|c| c.id == note.id)
                                .and_then(|c| c.inspection.as_ref())
                                .and_then(|ctx| ctx.input.as_deref())
                            {
                                note.details
                                    .insert(1, format!("Command · {}", input.escape_debug()));
                            }
                        }
                    }
                    row.partial |= batch.partial;
                    if result.is_err() {
                        row.status = "Offline".into()
                    }
                    row.context
                        .insert(0, format!("{method} · {historical} historical"));
                    if matches!(tx.try_send(row), Err(mpsc::TrySendError::Disconnected(_))) {
                        break;
                    }
                    thread::sleep(Duration::from_millis(500));
                }
            })?;
        Ok(Self {
            agent,
            latest: None,
            updates,
        })
    }
    pub fn merge(&mut self, f: &mut Frame) {
        if let Ok(row) = self.updates.try_recv() {
            self.latest = Some(row)
        }
        let Some(row) = &self.latest else { return };
        if let Some(slot) = f.rows.iter_mut().find(|r| r.key == self.agent.key()) {
            if slot.last_ms.is_none() {
                *slot = row.clone()
            } else {
                slot.context.push(row.context[0].clone());
            }
        }
    }
}
