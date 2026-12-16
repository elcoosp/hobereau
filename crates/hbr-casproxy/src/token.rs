//! The reference server's write-auth lane (HM-100 A3: "Unauthenticated
//! writes are refused when tokens are required"): a bearer-token guard
//! over the secrets layer's [`Secret`] — the token lives zeroized, is
//! never `Debug`-printed, and never reaches a log line (the server
//! journals method shapes only, never headers). The comparison is
//! constant-time, and the refusals are the registered `HBR-2007`
//! (unauthenticated write) and `HBR-2008` (credential mismatch)
//! diagnostics, never a silent drop.
//!
//! The gate is a WRITE gate: reads stay open when tokens are required
//! (the pin refuses unauthenticated writes; the reference server's reads
//! are the operator's own monitoring surface). The gRPC write verbs and
//! the HTTP lane's PUT consult the same guard.

use hbr_model::Secret;

use crate::error::CasproxyError;

/// The `Authorization: Bearer <token>` scheme prefix the lane speaks.
const BEARER_PREFIX: &str = "Bearer ";

/// The write-auth guard: when a token is required, every write presents
/// `Bearer <token>` or is refused typed. The token lives in the secrets
/// layer (zeroized on drop, no `Display`/`Debug` exposure).
pub struct TokenGuard {
    required: Secret<String>,
}

impl TokenGuard {
    /// Builds the guard over the operator's token.
    #[must_use]
    pub fn new(required: Secret<String>) -> Self {
        Self { required }
    }

    /// Checks one presented `Authorization` header value (or its absence)
    /// against the required token. Absent credentials are the
    /// [`CasproxyError::WriteUnauthenticated`] refusal (`HBR-2007`);
    /// present-but-mismatching credentials are
    /// [`CasproxyError::TokenInvalid`] (`HBR-2008`). The comparison is
    /// constant-time: the refusal timing does not leak how much of the
    /// token matched.
    ///
    /// # Errors
    ///
    /// [`CasproxyError::WriteUnauthenticated`] when no credential is
    /// presented; [`CasproxyError::TokenInvalid`] when the presented
    /// credential does not match the required token.
    pub fn check(&self, presented: Option<&str>) -> Result<(), CasproxyError> {
        let Some(value) = presented else {
            return Err(CasproxyError::WriteUnauthenticated {
                detail: "the write presented no credential while tokens are required".to_owned(),
            });
        };
        let Some(token) = value.strip_prefix(BEARER_PREFIX) else {
            return Err(CasproxyError::TokenInvalid {
                detail: "the credential is not the Bearer scheme".to_owned(),
            });
        };
        if constant_time_eq(token.as_bytes(), self.required.expose().as_bytes()) {
            Ok(())
        } else {
            Err(CasproxyError::TokenInvalid {
                detail: "the presented token does not match the required token".to_owned(),
            })
        }
    }
}

/// The constant-time byte equality: folds the XOR of both buffers into a
/// single accumulator, so the comparison cost is the same for equal and
/// near-miss inputs of the same length. Length differences still cost
/// their length (the token length is not the secret).
fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut fold = 0_u8;
    for (l, r) in left.iter().zip(right.iter()) {
        fold |= l ^ r;
    }
    fold == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn guard(token: &str) -> TokenGuard {
        TokenGuard::new(Secret::new(token.to_owned()))
    }

    /// The accepted path: the exact `Bearer <token>` value passes.
    #[test]
    fn the_matching_bearer_credential_is_accepted() {
        let guard = guard("the-operator-token");
        assert!(guard.check(Some("Bearer the-operator-token")).is_ok());
    }

    /// The refused paths are typed: no credential is `HBR-2007`, a wrong
    /// token or a foreign scheme is `HBR-2008` — never a silent drop.
    #[test]
    fn the_refused_paths_are_typed() {
        let guard = guard("the-operator-token");
        let error = guard.check(None).expect_err("no credential");
        assert_eq!(error.diagnostic().code().raw(), 2007);
        let error = guard
            .check(Some("Bearer not-the-token"))
            .expect_err("wrong token");
        assert_eq!(error.diagnostic().code().raw(), 2008);
        let error = guard
            .check(Some("Basic the-operator-token"))
            .expect_err("foreign scheme");
        assert_eq!(error.diagnostic().code().raw(), 2008);
    }

    /// The comparison is constant-time in spirit: an empty token never
    /// matches, and every byte contributes to the fold (a prefix match is
    /// not a match).
    #[test]
    fn a_prefix_never_matches() {
        let guard = guard("the-operator-token");
        assert!(guard.check(Some("Bearer the-operator")).is_err());
        assert!(guard.check(Some("Bearer ")).is_err());
    }
}
