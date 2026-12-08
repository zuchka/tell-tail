//! Bounded read model shared by owned and explicitly attached monitors.
pub(crate) mod activity;
pub(crate) mod collector;
pub(crate) mod frame;
pub(crate) mod log;

#[cfg(test)]
pub(crate) mod fixture;

pub(crate) mod files;

#[cfg(all(test, feature = "web"))]
mod file_contract;

pub(crate) mod scope;
