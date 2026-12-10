//! The resolve-lane configuration (HM-51 scope: "Registry identities
//! (SE-0292 HTTP API), mirrors.json, netrc credentials, --offline"):
//! `mirrors.json` v1 prefix rules (`SwiftPM`'s `MirrorsConfig` shape),
//! the `netrc` credential store (`SwiftPM`'s `AuthorizationProvider`
//! input) and the SE-0292 package-identity rule. Everything parses
//! fail-closed: an unknown schema version or a truncated credential
//! block is a typed refusal (`HBR-0525`), never a silently ignored
//! config.

use crate::error::{SwiftpmError, SwiftpmResult};
use serde::Deserialize;

// ---------------------------------------------------------------------------
// mirrors.json
// ---------------------------------------------------------------------------

/// The `mirrors.json` v1 document (`SwiftPM`'s `MirrorsConfig`): a list
/// of prefix rules mapping source URL prefixes to their mirrors.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MirrorsConfig {
    /// The prefix rules, in declaration order.
    pub rules: Vec<MirrorRule>,
}

/// One prefix rule: URLs that start with `source` fetch from `mirror`
/// instead (the pin keeps the source URL — mirrors are a fetch-time
/// concern).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MirrorRule {
    /// The source URL prefix.
    pub source: String,
    /// The mirror URL prefix fetched instead.
    pub mirror: String,
}

/// The serde view of the v1 document.
#[derive(Deserialize)]
struct MirrorsJson {
    /// The schema version marker (`"v": 1`).
    v: u64,
    /// The rule list.
    mirrors: Vec<MirrorJson>,
}

#[derive(Deserialize)]
struct MirrorJson {
    source: String,
    mirror: String,
}

impl MirrorsConfig {
    /// Parses `mirrors.json` (v1: `{"v": 1, "mirrors": [{"source",
    /// "mirror"}]}`).
    ///
    /// # Errors
    ///
    /// [`SwiftpmError::ResolveConfigInvalid`] (`HBR-0525`) when the JSON
    /// does not parse or the schema marker is not `1`.
    pub fn parse(text: &str) -> SwiftpmResult<Self> {
        let json: MirrorsJson =
            serde_json::from_str(text).map_err(|error| SwiftpmError::ResolveConfigInvalid {
                detail: format!("mirrors.json does not parse: {error}"),
            })?;
        if json.v != 1 {
            return Err(SwiftpmError::ResolveConfigInvalid {
                detail: format!("unknown mirrors.json schema version {}", json.v),
            });
        }
        Ok(MirrorsConfig {
            rules: json
                .mirrors
                .into_iter()
                .map(|rule| MirrorRule {
                    source: rule.source,
                    mirror: rule.mirror,
                })
                .collect(),
        })
    }

    /// The fetch URL for `url`: the longest matching source prefix is
    /// replaced by its mirror prefix; an unmatched URL rides unchanged.
    #[must_use]
    pub fn fetch_url<'url>(&self, url: &'url str) -> std::borrow::Cow<'url, str> {
        let mut best: Option<&MirrorRule> = None;
        for rule in &self.rules {
            if url.starts_with(&rule.source) {
                let longer = best.is_none_or(|current| rule.source.len() > current.source.len());
                if longer {
                    best = Some(rule);
                }
            }
        }
        match best {
            // The prefix was verified to sit at the start, so the first
            // occurrence is the prefix itself.
            Some(rule) => std::borrow::Cow::Owned(url.replacen(&rule.source, &rule.mirror, 1)),
            None => std::borrow::Cow::Borrowed(url),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::MirrorsConfig;

    #[test]
    fn mirrors_parse_and_apply_the_longest_prefix() {
        let config = MirrorsConfig::parse(
            r#"{"v": 1, "mirrors": [
                {"source": "https://github.com/apple/", "mirror": "https://mirror.invalid/apple/"},
                {"source": "https://github.com/apple/swift-log", "mirror": "https://log-mirror.invalid/swift-log"}
            ]}"#,
        )
        .expect("mirrors parse");
        assert_eq!(config.rules.len(), 2);
        // The longest matching prefix wins.
        assert_eq!(
            config.fetch_url("https://github.com/apple/swift-log.git"),
            "https://log-mirror.invalid/swift-log.git",
            "the swift-log rule (longer prefix) wins"
        );
        assert_eq!(
            config.fetch_url("https://github.com/apple/swift-atomics.git"),
            "https://mirror.invalid/apple/swift-atomics.git",
            "the apple rule applies to the rest"
        );
        assert_eq!(
            config.fetch_url("https://gitlab.com/apple/swift-log.git"),
            "https://gitlab.com/apple/swift-log.git",
            "unmatched URLs ride unchanged"
        );
    }

    #[test]
    fn mirrors_fail_closed_on_unknown_schema() {
        let error = MirrorsConfig::parse(r#"{"v": 2, "mirrors": []}"#)
            .expect_err("unknown schema is refused");
        assert!(
            error.to_string().contains("schema version 2"),
            "the refusal names the version: {error}"
        );
        assert!(MirrorsConfig::parse("not json").is_err());
    }
}

// ---------------------------------------------------------------------------
// netrc
// ---------------------------------------------------------------------------

/// One credential block of a netrc file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetrcCredential {
    /// The host the credential applies to (`default` for the catch-all).
    pub machine: String,
    /// The login name.
    pub login: String,
    /// The password.
    pub password: String,
}

/// The parsed netrc credential store (`SwiftPM` reads `~/.netrc` for
/// registry and download credentials).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Netrc {
    /// The credential blocks, in file order.
    pub credentials: Vec<NetrcCredential>,
}

impl Netrc {
    /// Parses a netrc file: `machine <host> login <user> password
    /// <pass>` blocks plus the `default` catch-all. Unknown tokens ride
    /// ignored (netrc files are forgiving); a `login`/`password` token
    /// without its value is a typed refusal.
    ///
    /// # Errors
    ///
    /// [`SwiftpmError::ResolveConfigInvalid`] (`HBR-0525`) when a
    /// credential token lacks its value.
    pub fn parse(text: &str) -> SwiftpmResult<Self> {
        let mut credentials = Vec::new();
        let mut machine = String::new();
        let mut login = String::new();
        let mut password = String::new();
        let mut started = false;
        let flush = |machine: &mut String,
                     login: &mut String,
                     password: &mut String,
                     started: &mut bool,
                     credentials: &mut Vec<NetrcCredential>| {
            if *started && !login.is_empty() {
                credentials.push(NetrcCredential {
                    machine: std::mem::take(machine),
                    login: std::mem::take(login),
                    password: std::mem::take(password),
                });
            } else {
                machine.clear();
                login.clear();
                password.clear();
            }
            *started = false;
        };
        let mut tokens = text.split_whitespace();
        while let Some(token) = tokens.next() {
            match token {
                "machine" => {
                    flush(
                        &mut machine,
                        &mut login,
                        &mut password,
                        &mut started,
                        &mut credentials,
                    );
                    machine = tokens.next().map(str::to_owned).ok_or_else(|| {
                        SwiftpmError::ResolveConfigInvalid {
                            detail: "the netrc `machine` token carries no host".to_owned(),
                        }
                    })?;
                    started = true;
                }
                "default" => {
                    flush(
                        &mut machine,
                        &mut login,
                        &mut password,
                        &mut started,
                        &mut credentials,
                    );
                    machine = String::new();
                    started = true;
                }
                "login" => {
                    login = tokens.next().map(str::to_owned).ok_or_else(|| {
                        SwiftpmError::ResolveConfigInvalid {
                            detail: "the netrc `login` token carries no value".to_owned(),
                        }
                    })?;
                    started = true;
                }
                "password" => {
                    password = tokens.next().map(str::to_owned).ok_or_else(|| {
                        SwiftpmError::ResolveConfigInvalid {
                            detail: "the netrc `password` token carries no value".to_owned(),
                        }
                    })?;
                    started = true;
                }
                // `account`, `macdef` and friends ride ignored: netrc is
                // a forgiving format and the resolve lane consumes only
                // machine/login/password.
                _ => {}
            }
        }
        flush(
            &mut machine,
            &mut login,
            &mut password,
            &mut started,
            &mut credentials,
        );
        Ok(Netrc { credentials })
    }

    /// The credential for a URL's host: the exact machine match wins,
    /// then the `default` catch-all; `None` when no credential applies.
    #[must_use]
    pub fn credential_for<'a>(&'a self, url: &str) -> Option<&'a NetrcCredential> {
        let host = host_of(url);
        let exact = self
            .credentials
            .iter()
            .find(|credential| credential.machine == host);
        exact.or_else(|| {
            self.credentials
                .iter()
                .find(|credential| credential.machine.is_empty())
        })
    }
}

/// The host component of a URL (`https://github.com/x` →
/// `github.com`); an empty string without a scheme (netrc lookups only
/// apply to absolute URLs).
#[must_use]
pub fn host_of(url: &str) -> String {
    let Some(without_scheme) = url.split_once("://").map(|(_, rest)| rest) else {
        return String::new();
    };
    without_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("")
        .split('@')
        .next_back()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("")
        .to_owned()
}

// ---------------------------------------------------------------------------
// SE-0292 registry identities
// ---------------------------------------------------------------------------

/// Derives the SE-0292 registry package identity: the lowercased
/// scope-qualified name (`Some("mona")`, `"linalg"` → `mona.linalg`;
/// unscoped names ride lowercased). The identity keys every registry
/// request and every registry pin.
#[must_use]
pub fn registry_identity(scope: Option<&str>, name: &str) -> String {
    match scope {
        Some(scope) if !scope.is_empty() => {
            format!("{}.{}", scope.to_lowercase(), name.to_lowercase())
        }
        _ => name.to_lowercase(),
    }
}

/// The release-listing request URL for one identity: the SE-0292
/// manifest endpoint `{registry-base-url}/{identity}.json`.
#[must_use]
pub fn registry_listing_url(base_url: &str, identity: &str) -> String {
    format!("{}/{}.json", base_url.trim_end_matches('/'), identity)
}

#[cfg(test)]
mod netrc_tests {
    use super::{Netrc, host_of, registry_identity, registry_listing_url};

    #[test]
    fn netrc_parses_blocks_and_the_default_catchall() {
        let netrc = Netrc::parse(
            "machine github.com\nlogin user\npassword pass\n\nmachine mirror.invalid\n\
             login u2\npassword p2\ndefault login anon password anonpass\n",
        )
        .expect("netrc parses");
        assert_eq!(netrc.credentials.len(), 3);
        let exact = netrc.credential_for("https://github.com/apple/swift-log.git");
        assert_eq!(exact.map(|c| c.login.as_str()), Some("user"));
        let default = netrc.credential_for("https://unknown.invalid/x");
        assert_eq!(default.map(|c| c.login.as_str()), Some("anon"));
        assert!(
            netrc.credential_for("not-a-url").is_some(),
            "the default applies"
        );
    }

    #[test]
    fn netrc_fails_closed_on_truncated_blocks() {
        let error = Netrc::parse("machine github.com\nlogin\n").expect_err("no login value");
        assert!(
            error.to_string().contains("`login`"),
            "the refusal names the token: {error}"
        );
        assert!(Netrc::parse("machine").is_err());
    }

    #[test]
    fn registry_identities_are_scoped_and_lowercased() {
        assert_eq!(registry_identity(Some("Mona"), "Linalg"), "mona.linalg");
        assert_eq!(registry_identity(None, "Swift-Log"), "swift-log");
        assert_eq!(registry_identity(Some(""), "log"), "log");
        assert_eq!(
            registry_listing_url("https://registry.invalid/", "mona.linalg"),
            "https://registry.invalid/mona.linalg.json"
        );
    }

    #[test]
    fn hosts_extract_from_urls() {
        assert_eq!(
            host_of("https://github.com/apple/swift-log.git"),
            "github.com"
        );
        assert_eq!(
            host_of("https://user@mirror.invalid:8443/x"),
            "mirror.invalid"
        );
        assert_eq!(host_of("../relative/path"), "");
    }
}
