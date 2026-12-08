//! Read one collector revision. Cache only its bounded display projection.
//! The collector and manager remain the sole owners of their readers.
use super::{
    activity::Batch,
    frame::{Frame, MAX_ROWS},
};
use crate::{
    activity,
    mcp::{runtime::Running, time::now_ms},
    tool_trace::identity::Identity,
};
use std::io;

pub struct Collector {
    activity: Option<activity::runtime::Shared>,
    mcp: crate::mcp::runtime::Shared,
    traces: crate::tool_trace::live::Shared,
    epoch: String,
    demo: bool,
    since: i64,
    cached: Option<(u64, Frame)>,
}

impl Collector {
    pub fn new(running: &Running, demo: bool) -> Self {
        Self {
            activity: running.activity.clone(),
            mcp: running.shared.clone(),
            traces: running.traces.clone(),
            epoch: Identity::default().label("monitor", 0),
            demo,
            since: now_ms(),
            cached: None,
        }
    }

    fn cached(&self, epoch: &str, seq: u64, at: i64) -> Option<Frame> {
        let (sequence, frame) = self.cached.as_ref()?;
        (frame.epoch == epoch && *sequence == seq && frame.at_ms / 1000 == at / 1000).then(|| {
            Frame {
                at_ms: at,
                ..frame.clone()
            }
        })
    }

    pub fn frame(&mut self, at: i64) -> io::Result<Frame> {
        self.scoped(at, None)
    }
    pub fn scoped(
        &mut self,
        at: i64,
        scope: Option<super::scope::AgentScope>,
    ) -> io::Result<Frame> {
        let mut batch = Batch {
            epoch: self.epoch.clone(),
            sequence: 0,
            since_ms: self.since,
            partial: false,
            demo: self.demo,
            items: vec![],
        };
        #[cfg(feature = "web")]
        let mut pin = None;
        // Only a scoped project frame can offer the separate, explicit
        // input request. Never put the private bytes in a monitor frame.
        let mut previews = std::collections::HashSet::new();
        if let Some(activity) = &self.activity {
            let s = activity
                .lock()
                .map_err(|_| io::Error::other("Activity collector unavailable"))?;
            if scope.is_none()
                && let Some(cached) = self.cached(&s.epoch, s.sequence, at)
            {
                return Ok(cached);
            }
            let snapshot = s.snapshot();
            batch.epoch = s.epoch.clone();
            batch.sequence = s.sequence;
            batch.partial = s.has_evicted_items()
                || snapshot.sources.projection_gaps > 0
                || snapshot.rejected > 0;
            #[cfg(feature = "web")]
            {
                let sources = &snapshot.sources;
                pin = Some(super::frame::ActivityPin {
                    as_of: batch.sequence,
                    since_ms: batch.since_ms,
                    partial: batch.partial
                        || sources.discovery_limited
                        || sources.rejected_files > 0
                        || sources.open_failures > 0
                        || sources.trace.rejected_batches > 0,
                    tool_status: sources.trace.status,
                });
            }
            batch.items = s
                .view(s.sequence)
                .map_err(io::Error::other)?
                .into_iter()
                .filter(|i| {
                    scope.is_none_or(|s| s.allows(i))
                        && i.facts.is_some()
                        && (!i.historical || self.demo)
                        && (i.client != "synthetic_replay" || self.demo)
                })
                .map(|i| {
                    if scope.is_some() && i.inspection.as_ref().is_some_and(|c| c.input.is_some()) {
                        previews.insert(i.id);
                    }
                    let mut item = i.clone();
                    retain_verdict(&mut item);
                    item
                })
                .collect();
        } else {
            // The MCP-only command has no Activity bridge. Use its already
            // authorized trace store and never hold both collector locks.
            let trace = self
                .traces
                .lock()
                .map_err(|_| io::Error::other("Trace collector unavailable"))?;
            let snapshot = trace.store.snapshot();
            let live = trace.enabled && !trace.replay;
            let watermark = if live { snapshot.watermark } else { 0 };
            drop(trace);
            let events = {
                let s = self
                    .mcp
                    .lock()
                    .map_err(|_| io::Error::other("MCP collector unavailable"))?;
                if scope.is_none()
                    && let Some(cached) =
                        self.cached(&self.epoch, s.sequence.saturating_add(watermark), at)
                {
                    return Ok(cached);
                }
                batch.sequence = s.sequence.saturating_add(watermark);
                batch.partial = s.counts.evicted_events > 0 || s.discovery_limited;
                s.events
                    .iter()
                    .filter(|e| !e.historical || self.demo)
                    .cloned()
                    .collect::<Vec<_>>()
            };
            batch.items = events
                .iter()
                .map(|e| {
                    let mut item = activity::project::mcp(e);
                    item.id = e.id;
                    item
                })
                .collect();
            if live {
                let trace = self
                    .traces
                    .lock()
                    .map_err(|_| io::Error::other("Trace collector unavailable"))?;
                let current = trace.store.snapshot();
                batch.sequence = batch
                    .sequence
                    .saturating_sub(watermark)
                    .saturating_add(current.watermark);
                batch.partial |= current.counts.evicted_calls > 0 || trace.rejected_records > 0;
                let calls = trace.store.updates_after(0);
                drop(trace);
                batch
                    .items
                    .extend(calls.iter().filter(|c| !c.historical).map(|call| {
                        let mut item = activity::project::call(call, false);
                        item.id = call.id;
                        item.revision = call.revision;
                        retain_verdict(&mut item);
                        item
                    }));
            }
        }
        if let Some(s) = scope {
            batch.items.retain(|i| s.allows(i));
            let mut frame = batch.project(at);
            s.retain(&mut frame);
            for note in frame.rows.iter_mut().flat_map(|r| &mut r.notes) {
                if previews.contains(&note.id) {
                    note.details.insert(
                        1.min(note.details.len()),
                        super::frame::PRIVATE_INPUT.into(),
                    );
                }
            }
            return Ok(frame);
        }
        let mut frame = batch.project(at);
        #[cfg(feature = "web")]
        {
            frame.activity = pin;
        }
        if let Some((_, old)) = &self.cached {
            frame.rows.sort_by_key(|row| {
                old.rows
                    .iter()
                    .position(|r| r.key == row.key)
                    .unwrap_or(MAX_ROWS)
            });
        }
        self.cached = Some((batch.sequence, frame.clone()));
        Ok(frame)
    }
}

fn retain_verdict(item: &mut activity::model::Item) {
    // Retain only the already-authorized process verdict.
    item.inspection = item
        .inspection
        .as_ref()
        .and_then(|ctx| ctx.exit_code)
        .map(|code| {
            crate::tool_trace::inspection::Inspection {
                exit_code: Some(code),
                ..Default::default()
            }
            .into()
        });
}
