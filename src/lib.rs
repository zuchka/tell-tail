pub mod cli;

pub mod alerts;

pub mod slack;

pub mod discord;

pub mod framing;

pub mod parse;

pub mod stats;

pub mod engine;
pub mod output;

pub mod input;
pub mod platform;

pub mod recent;
pub mod runtime;

pub mod snapshots;

pub mod web_frame;

#[cfg(feature = "web")]
pub mod web;

pub mod prometheus;

#[cfg(test)]
mod monitor {
    pub(crate) mod log;
}

pub mod tui;

pub mod writer;

pub mod webhook;

pub mod webhook_delivery;

pub mod mcp;

pub mod tool_trace;

pub mod activity;

#[cfg(feature = "web")]
pub mod log_sources;

pub mod history;

pub mod doctor;

mod loopback;

#[cfg(feature = "web")]
pub mod incident;
