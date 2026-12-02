//! Identity of the project's own tools (fixture recorder, live tests) towards
//! musicbrainz.org.
//!
//! Applications using the crate define their own User-Agent; this one is
//! only for this repository's tooling. Shared by `xtask` and `tests/live.rs`
//! (included there with `#[path]`), so there is a single place to change it.

use musicbrainz_api::config::{Contact, UserAgent};

/// Contact sent in the User-Agent: the repository, never a personal e-mail.
pub(crate) const PROJECT_CONTACT: &str = "https://github.com/tagwire/musicbrainz-api";

/// User-Agent of the project's tools: `musicbrainz-api-dev/1 ( <repo> ) musicbrainz-api/<version>`.
///
/// # Panics
///
/// Never in practice: the name, version and contact are constants known to
/// be valid (checked by the tests).
#[must_use]
pub(crate) fn user_agent() -> UserAgent {
    match UserAgent::new(
        "musicbrainz-api-dev",
        // Fixed: this file is compiled by several crates with different versions.
        "1",
        Contact::url(PROJECT_CONTACT),
    ) {
        Ok(ua) => ua,
        Err(e) => unreachable!("invalid project User-Agent: {e}"),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn project_user_agent_is_valid_and_has_no_personal_contact() {
        let ua = super::user_agent();
        assert!(ua.as_str().starts_with(
            "musicbrainz-api-dev/1 ( https://github.com/tagwire/musicbrainz-api ) musicbrainz-api/"
        ));
        assert!(!ua.as_str().contains('@'));
    }
}
