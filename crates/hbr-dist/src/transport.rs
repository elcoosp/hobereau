//! The transport seam and the JSON:API response shapes (HM-81 A3
//! foundation): the client builds requests, a transport sends them, and
//! every recorded fixture replays through the same seam (the
//! "recorded fixtures plus canary" risk mitigation). The real HTTPS edge
//! is a [`AscTransport`] implementation at the T3 lane — this module
//! ships the seam and the response parser, never a socket.

use serde_json::Value;

use crate::client::AscRequest;
use crate::error::{DistError, DistResult};

/// A transport response: the HTTP status line value and the body text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AscResponse {
    /// The HTTP status code the transport observed.
    pub status: u16,
    /// The response body text (the JSON:API envelope for successes).
    pub body: String,
}

/// The seam a real HTTP edge implements. The client never opens a socket;
/// the recorded-fixture canary and the later upload milestone implement
/// this trait instead.
pub trait AscTransport {
    /// Sends a built request and returns the response.
    ///
    /// # Errors
    ///
    /// A transport-level failure, typed as the implementor chooses within
    /// [`DistError`] (the recorded canary replays never fail on the
    /// fixture side).
    fn send(&self, request: &AscRequest) -> DistResult<AscResponse>;
}

/// One typed resource reference from a JSON:API envelope: the `id` and
/// the `type` of a `data` entry (certificates, profiles, bundleIds,
/// devices all carry the same shape).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResourceRef {
    /// The resource id.
    pub id: String,
    /// The resource type (`"certificates"`, `"profiles"`, …).
    pub resource_type: String,
}

/// Parses the resource references out of a JSON:API envelope body: the
/// `data` array's `id`/`type` pairs, in document order.
///
/// # Errors
///
/// [`DistError::ResponseInvalid`] when the body is not the JSON:API
/// envelope (unparseable JSON, `data` not an array, or an entry without
/// string `id`/`type`).
pub fn parse_resource_refs(body: &str) -> DistResult<Vec<ResourceRef>> {
    let envelope: Value =
        serde_json::from_str(body).map_err(|detail| DistError::ResponseInvalid {
            detail: detail.to_string(),
        })?;
    let data = envelope
        .get("data")
        .ok_or_else(|| DistError::ResponseInvalid {
            detail: "the envelope carries no data member".to_owned(),
        })?;
    let entries = data.as_array().ok_or_else(|| DistError::ResponseInvalid {
        detail: "the data member is not an array".to_owned(),
    })?;
    entries
        .iter()
        .map(|entry| {
            let id = entry.get("id").and_then(Value::as_str).ok_or_else(|| {
                DistError::ResponseInvalid {
                    detail: "a data entry carries no string id".to_owned(),
                }
            })?;
            let resource_type = entry.get("type").and_then(Value::as_str).ok_or_else(|| {
                DistError::ResponseInvalid {
                    detail: "a data entry carries no string type".to_owned(),
                }
            })?;
            Ok(ResourceRef {
                id: id.to_owned(),
                resource_type: resource_type.to_owned(),
            })
        })
        .collect()
}

/// The shared-reference adapter: any transport is usable through a
/// shared reference (the pin suites drive the real backend over the
/// same server object for both seams).
impl<T: AscTransport> AscTransport for &T {
    fn send(&self, request: &AscRequest) -> DistResult<AscResponse> {
        T::send(self, request)
    }
}

#[cfg(test)]
mod tests {
    use super::{ResourceRef, parse_resource_refs};
    use crate::error::DistError;

    #[test]
    fn the_json_api_envelope_parses_in_document_order() {
        let body = serde_json::json!({
            "data": [
                {"id": "PROFILE-1", "type": "profiles", "attributes": {"name": "a"}},
                {"id": "PROFILE-2", "type": "profiles", "attributes": {"name": "b"}},
            ],
            "links": {"self": "https://api.appstoreconnect.com/v1/profiles"},
        })
        .to_string();
        let refs = parse_resource_refs(&body).expect("the envelope parses");
        assert_eq!(
            refs,
            vec![
                ResourceRef {
                    id: "PROFILE-1".to_owned(),
                    resource_type: "profiles".to_owned(),
                },
                ResourceRef {
                    id: "PROFILE-2".to_owned(),
                    resource_type: "profiles".to_owned(),
                },
            ]
        );
    }

    #[test]
    fn malformed_envelopes_refuse_with_the_response_diagnostic() {
        assert!(matches!(
            parse_resource_refs("not json"),
            Err(DistError::ResponseInvalid { .. })
        ));
        assert!(matches!(
            parse_resource_refs("{\"data\": 3}"),
            Err(DistError::ResponseInvalid { .. })
        ));
        assert!(matches!(
            parse_resource_refs("{\"data\": [{\"type\": \"profiles\"}]}"),
            Err(DistError::ResponseInvalid { .. })
        ));
    }
}
