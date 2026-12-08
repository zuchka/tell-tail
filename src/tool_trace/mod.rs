//! Source-independent, bounded per-tool diagnostic evidence.
//! A replay contract is not a claim of desktop capture support.
pub mod agent;
#[cfg(feature = "web")]
mod chat_names;
#[cfg(feature = "web")]
mod claude_inspect;
mod correlate;
pub(crate) mod identity;
pub mod inspection;
pub(crate) mod jsonl;
pub mod model;
pub mod replay;
pub mod store;
pub mod turn;

#[cfg(feature = "web")]
pub mod bridge;
pub mod live;
pub mod otlp;
#[cfg(feature = "web")]
pub mod receiver;

#[cfg(feature = "web")]
mod setup_config;

#[cfg(feature = "web")]
pub mod service;
