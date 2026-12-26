//! Every Team of Silicons address this client and the `remind` command know. Nothing else in
//! these two crates spells one out.
//!
//! Calls go to `backend.<app>.teamofsilicons.com`; pages a person opens are on
//! `<app>.teamofsilicons.com`. Everything here is a default: [`crate::Client::new`] and
//! [`crate::accounts::SignIn::new`] take any other address, and `remind` reads its own from a
//! flag, the environment or a saved setting.

/// Remind's backend.
pub const REMIND_BACKEND: &str = "https://backend.remind.teamofsilicons.com";
/// Remind's documentation (pages).
pub const REMIND_DOCS: &str = "https://docs.remind.teamofsilicons.com";
/// Silicon Accounts' backend: sign-in, refresh and sign-out calls go here.
pub const ACCOUNTS_BACKEND: &str = "https://backend.accounts.teamofsilicons.com";
