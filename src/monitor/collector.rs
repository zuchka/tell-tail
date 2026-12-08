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
            epoch: Identity::default().label("monitor", 0),
            demo,
            since: now_ms(),
            cached: None,
        }
    }

    fn cached(&self, seq: u64, at: i64) -> Option<Frame> {
        let (sequence, frame) = self.cached.as_ref()?;
        (*sequence == seq && frame.at_ms / 1000 == at / 1000).then(|| Frame {
            at_ms: at,
            ..frame.clone()
        })
    }

    pub fn frame(&mut self, at: i64) -> io::Result<Frame> {
        let mut batch = Batch {
            epoch: self.epoch.clone(),
            sequence: 0,
            since_ms: self.since,
            partial: false,
            demo: self.demo,
            items: vec![],
        };
        if let Some(activity) = &self.activity {
            let s = activity
                .lock()
                .map_err(|_| io::Error::other("Activity collector unavailable"))?;
            if let Some(cached) = self.cached(s.sequence, at) {
                return Ok(cached);
            }
            let snapshot = s.snapshot();
            batch.epoch = s.epoch.clone();
            batch.sequence = s.sequence;
            batch.partial = s.has_evicted_items()
                || snapshot.sources.projection_gaps > 0
                || snapshot.rejected > 0;
            batch.items = s
                .view(s.sequence)
                .map_err(io::Error::other)?
                .into_iter()
                .filter(|i| {
                    i.facts.is_some()
                        && (!i.historical || self.demo)
                        && (i.client != "synthetic_replay" || self.demo)
                })
                .map(|i| {
                    let mut item = i.clone();
                    // Retain only the already-authorized process verdict.
                    item.inspection =
                        i.inspection
                            .as_ref()
                            .and_then(|ctx| ctx.exit_code)
                            .map(|code| {
                                crate::tool_trace::inspection::Inspection {
                                    exit_code: Some(code),
                                    ..Default::default()
                                }
                                .into()
                            });
                    item
                })
                .collect();
        } else {
            let events = {
                let s = self
                    .mcp
                    .lock()
                    .map_err(|_| io::Error::other("MCP collector unavailable"))?;
                if let Some(cached) = self.cached(s.sequence, at) {
                    return Ok(cached);
                }
                batch.sequence = s.sequence;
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
        }
        let mut frame = batch.project(at);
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
