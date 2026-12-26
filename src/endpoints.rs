//! Every Team of Silicons address the API and the worker know. Nothing else in this crate
//! spells one out.
//!
//! Calls go to `backend.<app>.teamofsilicons.com`; pages a person opens are on
//! `<app>.teamofsilicons.com`. Everything here is a default that [`crate::config`] replaces
//! from the environment.

/// Remind's own backend.
pub const REMIND_BACKEND: &str = "https://backend.remind.teamofsilicons.com";
/// Remind's documentation (pages).
pub const REMIND_DOCS: &str = "https://docs.remind.teamofsilicons.com";
/// Silicon Accounts' backend.
pub const ACCOUNTS_BACKEND: &str = "https://backend.accounts.teamofsilicons.com";
/// Silicon Accounts' pages, and the name (`iss`) its tokens carry. A name is compared, never
/// called, and never built from the backend's address.
pub const ACCOUNTS: &str = "https://accounts.teamofsilicons.com";
/// Ting's backend, where due reminders are sent.
pub const TING_BACKEND: &str = "https://backend.ting.teamofsilicons.com";
