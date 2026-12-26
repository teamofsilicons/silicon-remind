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
/// Silicon Accounts' backend. It names the issuer of its tokens, and its pages, itself.
pub const ACCOUNTS_BACKEND: &str = "https://backend.accounts.teamofsilicons.com";
/// Uploaded profile photos, as saved before Silicon Accounts' backend had its own address.
const OLD_PHOTOS: &str = "https://accounts.teamofsilicons.com/v1/photos/";
/// Ting's backend, where due reminders are sent.
pub const TING_BACKEND: &str = "https://backend.ting.teamofsilicons.com";

/// Where a saved profile photo is today. Saved links are never rewritten, because the version
/// before this one may still run next to it; an old one is translated when it is read.
#[must_use]
pub fn photo(saved: &str) -> String {
    saved.strip_prefix(OLD_PHOTOS).map_or_else(
        || saved.to_owned(),
        |photo| format!("{ACCOUNTS_BACKEND}/v1/photos/{photo}"),
    )
}

#[cfg(test)]
mod tests {
    use super::photo;

    #[test]
    fn only_old_links_to_uploaded_photos_are_translated() {
        assert_eq!(
            photo("https://accounts.teamofsilicons.com/v1/photos/a/b.webp?v=2"),
            "https://backend.accounts.teamofsilicons.com/v1/photos/a/b.webp?v=2"
        );
        for other in [
            "",
            "https://backend.accounts.teamofsilicons.com/v1/photos/a",
            "https://accounts.teamofsilicons.com/me",
            "https://example.test/https://accounts.teamofsilicons.com/v1/photos/a",
        ] {
            assert_eq!(photo(other), other);
        }
    }
}
