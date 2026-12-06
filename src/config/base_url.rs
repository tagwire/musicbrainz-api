//! Server root URL.

use std::fmt;

use super::ConfigError;

/// Root of a MusicBrainz server, e.g. `https://musicbrainz.org`.
///
/// The web service path (`/ws/2/`) is appended by the crate.
#[derive(Clone, PartialEq, Eq)]
pub struct BaseUrl {
    https: bool,
    host: String,
    port: Option<u16>,
    /// Path prefix without trailing slash (empty for the root).
    prefix: String,
}

impl BaseUrl {
    /// `https://musicbrainz.org`.
    #[must_use]
    pub fn musicbrainz() -> Self {
        Self {
            https: true,
            host: "musicbrainz.org".to_owned(),
            port: None,
            prefix: String::new(),
        }
    }

    /// Parses `http(s)://host[:port][/path]`. The host is lowercased and a
    /// trailing dot removed (`MusicBrainz.org.` is `musicbrainz.org`).
    ///
    /// # Errors
    ///
    /// [`ConfigError::InvalidBaseUrl`] for another scheme, credentials, a
    /// query, a fragment or an invalid host or port.
    pub fn parse(input: &str) -> Result<Self, ConfigError> {
        let err = |reason: &str| ConfigError::InvalidBaseUrl {
            reason: format!("{reason}: `{input}`"),
        };
        let (https, rest) = if let Some(r) = input.strip_prefix("https://") {
            (true, r)
        } else if let Some(r) = input.strip_prefix("http://") {
            (false, r)
        } else {
            return Err(err("the scheme must be http or https"));
        };
        if rest.contains(['?', '#', '@']) {
            return Err(err("credentials, query and fragment are not allowed"));
        }
        let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
        // `[v6]:port`, `[v6]`, `host:port` or `host`.
        let (host, port) = if authority.starts_with('[') {
            let (h, after) = authority
                .split_once(']')
                .ok_or_else(|| err("invalid host"))?;
            let port = match after.strip_prefix(':') {
                Some(p) => Some(p.parse::<u16>().map_err(|_| err("invalid port"))?),
                None if after.is_empty() => None,
                None => return Err(err("invalid host")),
            };
            (authority.get(..=h.len()).unwrap_or(authority), port)
        } else if let Some((h, p)) = authority.split_once(':') {
            (h, Some(p.parse::<u16>().map_err(|_| err("invalid port"))?))
        } else {
            (authority, None)
        };
        // `musicbrainz.org.` names the same server as `musicbrainz.org`:
        // one form only, so that both share one rate limiter and the
        // musicbrainz.org rules apply to both.
        let host = if host.starts_with('[') {
            host
        } else {
            host.strip_suffix('.').unwrap_or(host)
        };
        let empty_label = !host.starts_with('[')
            && (host.starts_with('.') || host.ends_with('.') || host.contains(".."));
        let host_ok = !host.is_empty()
            && !empty_label
            && host
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-.[]:".contains(c));
        if !host_ok {
            return Err(err("invalid host"));
        }
        let path = path.trim_end_matches('/');
        let path_ok = path
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-._~/".contains(c));
        if !path_ok {
            return Err(err("invalid path"));
        }
        let prefix = if path.is_empty() {
            String::new()
        } else {
            format!("/{path}")
        };
        let default_port = if https { 443 } else { 80 };
        Ok(Self {
            https,
            host: host.to_ascii_lowercase(),
            port: port.filter(|p| *p != default_port),
            prefix,
        })
    }

    /// Whether the scheme is HTTPS.
    #[must_use]
    pub const fn is_https(&self) -> bool {
        self.https
    }

    /// Host name.
    #[must_use]
    pub fn host(&self) -> &str {
        &self.host
    }

    /// Whether this is `musicbrainz.org` or one of its sub-domains.
    #[must_use]
    pub fn is_musicbrainz_org(&self) -> bool {
        self.host == "musicbrainz.org" || self.host.ends_with(".musicbrainz.org")
    }

    /// Scheme, host and port: the key of the shared rate limiter.
    ///
    /// The production servers of MusicBrainz (`musicbrainz.org` and
    /// `beta.musicbrainz.org`, whatever the scheme or port) share one key:
    /// the operators limit the rate per source IP address, and do not say
    /// that the beta server has a budget of its own. Both are spaced as one
    /// host, so that a process using both never sends twice the rate. The
    /// key is that of `https://musicbrainz.org`, unchanged, so that its
    /// cross-process slot file stays the one older versions use.
    /// `test.musicbrainz.org` is a separate server and keeps its own key.
    pub(crate) fn host_key(&self) -> String {
        if matches!(
            self.host.as_str(),
            "musicbrainz.org" | "beta.musicbrainz.org"
        ) {
            return "https://musicbrainz.org:443".to_owned();
        }
        let scheme = if self.https { "https" } else { "http" };
        let port = self.port.unwrap_or(if self.https { 443 } else { 80 });
        format!("{scheme}://{}:{port}", self.host)
    }

    /// `scheme://host[:port]`.
    pub(crate) fn origin(&self) -> String {
        let scheme = if self.https { "https" } else { "http" };
        match self.port {
            Some(p) => format!("{scheme}://{}:{p}", self.host),
            None => format!("{scheme}://{}", self.host),
        }
    }

    /// `scheme://host[:port][/prefix]`, without trailing slash.
    #[cfg(feature = "oauth")]
    pub(crate) fn root(&self) -> String {
        format!("{}{}", self.origin(), self.prefix)
    }

    /// `scheme://host[:port][/prefix]/ws/2`, without trailing slash.
    pub(crate) fn ws_root(&self) -> String {
        format!("{}{}/ws/2", self.origin(), self.prefix)
    }
}

impl Default for BaseUrl {
    fn default() -> Self {
        Self::musicbrainz()
    }
}

impl fmt::Display for BaseUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{}", self.origin(), self.prefix)
    }
}

impl fmt::Debug for BaseUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "BaseUrl({self})")
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]
    use super::*;

    #[test]
    fn parses_and_normalises() {
        let u = BaseUrl::parse("https://Test.MusicBrainz.org:443/").unwrap();
        assert_eq!(u.to_string(), "https://test.musicbrainz.org");
        assert!(u.is_musicbrainz_org());
        assert_eq!(u.ws_root(), "https://test.musicbrainz.org/ws/2");
        let local = BaseUrl::parse("http://localhost:5000/mb").unwrap();
        assert_eq!(local.ws_root(), "http://localhost:5000/mb/ws/2");
        assert_eq!(local.host_key(), "http://localhost:5000");
        assert!(!local.is_https());

        // A trailing dot names the same server: same limiter, same rules.
        let dotted = BaseUrl::parse("https://MusicBrainz.org./").unwrap();
        assert_eq!(dotted, BaseUrl::musicbrainz());
        assert!(dotted.is_musicbrainz_org());
        assert_eq!(dotted.host_key(), BaseUrl::musicbrainz().host_key());
        let dotted = BaseUrl::parse("https://beta.musicbrainz.org.:443/mb").unwrap();
        assert_eq!(dotted.to_string(), "https://beta.musicbrainz.org/mb");
    }

    /// The production servers share one rate limiter (one budget per IP
    /// address), with the key older versions use for musicbrainz.org; the
    /// test server and mirrors keep their own.
    #[test]
    fn production_servers_share_one_limiter_key() {
        let key = |u: &str| BaseUrl::parse(u).unwrap().host_key();
        let production = BaseUrl::musicbrainz().host_key();
        assert_eq!(production, "https://musicbrainz.org:443");
        for u in [
            "https://beta.musicbrainz.org",
            "https://Beta.MusicBrainz.org./ws",
            "http://musicbrainz.org",
            "https://musicbrainz.org:8443",
        ] {
            assert_eq!(key(u), production, "{u}");
        }
        assert_eq!(
            key("https://test.musicbrainz.org"),
            "https://test.musicbrainz.org:443"
        );
        assert_eq!(key("https://mb.example"), "https://mb.example:443");
    }

    #[test]
    fn rejects_bad_urls() {
        for u in [
            "ftp://x",
            "https://",
            "https://u:p@host",
            "https://host/?q",
            "https://host:99999",
            "https://ho st",
            "https://evilmusicbrainz.org/a b",
            "https://.",
            "https://musicbrainz.org..",
            "https://.musicbrainz.org",
            "https://musicbrainz..org",
        ] {
            assert!(BaseUrl::parse(u).is_err(), "{u}");
        }
        assert!(
            !BaseUrl::parse("https://evilmusicbrainz.org")
                .unwrap()
                .is_musicbrainz_org()
        );
    }
}
