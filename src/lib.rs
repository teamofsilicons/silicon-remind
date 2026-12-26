//! Silicon Remind backend library.
//!
//! The crate is a modular monolith. Domain policy is isolated from transport,
//! persistence, and provider details; the API and worker binaries are thin
//! composition roots.

#![forbid(unsafe_code)]
#![deny(clippy::dbg_macro)]
#![deny(clippy::expect_used)]
#![deny(clippy::todo)]
#![deny(clippy::unimplemented)]
#![deny(clippy::unwrap_used)]

pub mod api;
pub mod application;
pub mod commands;
pub mod config;
pub mod domain;
pub mod endpoints;
pub mod error;
pub mod infrastructure;
pub mod logging;
pub mod metrics;
pub mod request_context;
pub mod shutdown;
#[cfg(test)]
pub(crate) mod test_support;
pub mod worker;
