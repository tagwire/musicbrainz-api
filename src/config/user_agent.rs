//! User-Agent in the format required by MusicBrainz.

use std::fmt;

use super::ConfigError;

/// How the MusicBrainz operators can contact the application's author.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Contact {
    /// An e-mail address.
    Email(String),
    /// A web page (`http://` or `https://`).
    Url(String),
}

impl Contact {
    /// An e-mail contact (validated by [`UserAgent::new`]).
    pub fn email(address: impl Into<String>) -> Self {
        Self::Email(address.into())
    }

    /// A URL contact (validated by [`UserAgent::new`]).
    pub fn url(url: impl Into<String>) -> Self {
        Self::Url(url.into())
    }
}

/// A validated User-Agent: `Name/version ( contact )`.
///
/// MusicBrainz throttles or blocks anonymous clients; a meaningful
/// User-Agent with a contact is mandatory to build a client.
///
/// ```
/// use musicbrainz_api::config::{Contact, UserAgent};
///
/// let ua = UserAgent::new("MyTagger", "1.2.0", Contact::email("me@example.com"))?;
/// assert!(ua.as_str().starts_with("MyTagger/1.2.0 ( me@example.com ) musicbrainz-api/"));
/// # Ok::<(), musicbrainz_api::config::ConfigError>(())
/// ```
#[derive(Clone, PartialEq, Eq)]
pub struct UserAgent {
    header: String,
    /// `name-version`, the `client` parameter of submissions.
    client: String,
}

impl UserAgent {
    /// Builds and validates a User-Agent. The crate name and version are
    /// appended as a suffix.
    ///
    /// # Errors
    ///
    /// [`ConfigError::InvalidUserAgent`] if the name or version is empty or
    /// contains whitespace, `/` or parentheses, or if the contact is not a
    /// plausible e-mail address or `http(s)` URL.
    pub fn new(name: &str, version: &str, contact: Contact) -> Result<Self, ConfigError> {
        check_token("application name", name)?;
        check_token("application version", version)?;
        let plausible = match &contact {
            Contact::Email(s) => s
                .split_once('@')
                .is_some_and(|(local, domain)| !local.is_empty() && domain.contains('.')),
            Contact::Url(s) => s.starts_with("https://") || s.starts_with("http://"),
        };
        let c = match contact {
            Contact::Email(s) | Contact::Url(s) => s,
        };
        if !plausible
            || c.chars()
                .any(|ch| ch.is_whitespace() || ch.is_control() || "()".contains(ch))
        {
            return Err(ConfigError::InvalidUserAgent {
                reason: format!("invalid contact `{c}`"),
            });
        }
        Ok(Self {
            header: format!(
                "{name}/{version} ( {c} ) {}/{}",
                env!("CARGO_PKG_NAME"),
                env!("CARGO_PKG_VERSION")
            ),
            // MusicBrainz reads `client` as `name-version`, with no `-` in
            // the version: a `-` there (`1.0-beta`) becomes a `.`.
            client: format!("{name}-{}", version.replace('-', ".")),
        })
    }

    /// The header value.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.header
    }

    /// The `client` parameter that submissions carry: `name-version`, e.g.
    /// `MyTagger-1.2.0`. The documented form has no `-` in the version: a
    /// `-` there becomes a `.`.
    ///
    /// ```
    /// use musicbrainz_api::config::{Contact, UserAgent};
    ///
    /// let ua = UserAgent::new("MyTagger", "1.2.0-beta", Contact::email("me@example.com"))?;
    /// assert_eq!(ua.submission_client(), "MyTagger-1.2.0.beta");
    /// # Ok::<(), musicbrainz_api::config::ConfigError>(())
    /// ```
    #[must_use]
    pub fn submission_client(&self) -> &str {
        &self.client
    }
}

fn check_token(what: &str, value: &str) -> Result<(), ConfigError> {
    let bad = value.is_empty()
        || value
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || "/()".contains(c));
    if bad {
        Err(ConfigError::InvalidUserAgent {
            reason: format!("invalid {what} `{value}`"),
        })
    } else {
        Ok(())
    }
}

impl fmt::Debug for UserAgent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("UserAgent").field(&self.header).finish()
    }
}

impl fmt::Display for UserAgent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.header)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]
    use super::*;

    #[test]
    fn formats_as_required() {
        let ua = UserAgent::new("App", "1.0", Contact::url("https://example.org/app")).unwrap();
        assert!(
            ua.as_str()
                .starts_with("App/1.0 ( https://example.org/app ) musicbrainz-api/")
        );
    }

    #[test]
    fn rejects_invalid_parts() {
        for (n, v, c) in [
            ("", "1", Contact::email("a@b.c")),
            ("My App", "1", Contact::email("a@b.c")),
            ("App", "1/2", Contact::email("a@b.c")),
            ("App", "1", Contact::email("nobody")),
            ("App", "1", Contact::email("a@b.c )")),
            ("App", "1", Contact::url("ftp://x")),
        ] {
            assert!(UserAgent::new(n, v, c).is_err(), "{n} {v}");
        }
    }
}
