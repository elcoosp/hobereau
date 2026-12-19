//! The sans-IO App Store Connect request builder (HM-81 A3): every read
//! and write operation the foundation names (certificates, profiles,
//! bundleIds, devices) becomes a fully-built [`AscRequest`] — method, path,
//! query, bearer token and JSON:API body — deterministically, given the
//! fixed `now_unix` clock. The client never opens a socket: the transport
//! seam lives in [`crate::transport`], and the real HTTP edge rides it at
//! the T3 lane.

use crate::auth::AscAuth;
use crate::error::{DistError, DistResult};

/// The API origin Apple documents for App Store Connect.
pub const ASC_API_ORIGIN: &str = "https://api.appstoreconnect.com";

/// The JSON content type every request body carries.
const JSON_CONTENT_TYPE: &str = "application/json";

/// The write posture of a client (A3: "write operations require
/// --allow-writes and are dry-run by default"). The default is
/// [`WriteMode::DryRun`]: write operations refuse with
/// `HBR-1503` until the caller switches to [`WriteMode::AllowWrites`],
/// which is what the `--allow-writes` CLI flag maps to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WriteMode {
    /// The default: every write is refused (the dry run). Callers preview
    /// the request a write would send via [`AscClient::plan_write`].
    #[default]
    DryRun,
    /// Writes are enabled — the `--allow-writes` posture.
    AllowWrites,
}

impl WriteMode {
    /// The stable wire text of the mode (dry-run reports and logs).
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::DryRun => "dry-run",
            Self::AllowWrites => "allow-writes",
        }
    }
}

/// The HTTP method of a built request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AscMethod {
    /// `GET` (reads).
    Get,
    /// `POST` (writes: create).
    Post,
    /// `PATCH` (writes: update).
    Patch,
    /// `DELETE` (writes: remove).
    Delete,
}

impl AscMethod {
    /// The wire text of the method.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
            Self::Patch => "PATCH",
            Self::Delete => "DELETE",
        }
    }

    /// Whether the method mutates App Store Connect state (the write gate
    /// applies).
    #[must_use]
    pub fn is_write(self) -> bool {
        matches!(self, Self::Post | Self::Patch | Self::Delete)
    }
}

/// A fully-built App Store Connect request: everything an HTTP edge needs
/// to open the socket, minus the socket. Byte-deterministic for a fixed
/// clock (A3): the bearer token rides the fixed clock, the query keeps its
/// build order and the body key-sorts through `serde_json`'s `BTreeMap`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AscRequest {
    /// The HTTP method.
    pub method: AscMethod,
    /// The versioned API path, e.g. `/v1/profiles`.
    pub path: String,
    /// The query pairs in build order (already percent-encoded).
    pub query: Vec<(String, String)>,
    /// The ES256 bearer token (JWT compact serialization).
    pub bearer_jwt: String,
    /// The JSON:API body, when the method carries one.
    pub body: Option<String>,
}

impl AscRequest {
    /// The full request URL: the API origin, the path and the encoded
    /// query (no trailing `?` when the query is empty).
    #[must_use]
    pub fn url(&self) -> String {
        if self.query.is_empty() {
            format!("{}{}", ASC_API_ORIGIN, self.path)
        } else {
            let pairs = self
                .query
                .iter()
                .map(|(key, value)| format!("{key}={value}"))
                .collect::<Vec<_>>()
                .join("&");
            format!("{}{}?{}", ASC_API_ORIGIN, self.path, pairs)
        }
    }

    /// The request headers in build order: the bearer authorization, the
    /// JSON content type when a body rides, and the JSON accept.
    #[must_use]
    pub fn headers(&self) -> Vec<(&'static str, String)> {
        let mut headers = vec![("Authorization", format!("Bearer {}", self.bearer_jwt))];
        if self.body.is_some() {
            headers.push(("Content-Type", JSON_CONTENT_TYPE.to_owned()));
        }
        headers.push(("Accept", JSON_CONTENT_TYPE.to_owned()));
        headers
    }

    /// The one-line summary the dry-run previews and logs carry:
    /// `METHOD path?query` (never the bearer token).
    #[must_use]
    pub fn summary(&self) -> String {
        if self.query.is_empty() {
            format!("{} {}", self.method.as_str(), self.path)
        } else {
            let pairs = self
                .query
                .iter()
                .map(|(key, value)| format!("{key}={value}"))
                .collect::<Vec<_>>()
                .join("&");
            format!("{} {}?{}", self.method.as_str(), self.path, pairs)
        }
    }
}

/// The documented ASC profile types (the `profileType` attribute values
/// and the `filter[profileType]` terms).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfileType {
    /// iOS App Store distribution.
    IosAppStore,
    /// iOS ad-hoc distribution.
    IosAppAdHoc,
    /// iOS development.
    IosAppDevelopment,
    /// macOS Mac App Store distribution.
    MacAppStore,
    /// macOS development.
    MacAppDevelopment,
    /// macOS Developer ID direct distribution.
    MacAppDirect,
    /// tvOS App Store distribution.
    TvosAppStore,
    /// tvOS ad-hoc distribution.
    TvosAppAdHoc,
    /// tvOS development.
    TvosAppDevelopment,
}

impl ProfileType {
    /// The wire text (the documented `profileType` value).
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::IosAppStore => "IOS_APP_STORE",
            Self::IosAppAdHoc => "IOS_APP_ADHOC",
            Self::IosAppDevelopment => "IOS_APP_DEVELOPMENT",
            Self::MacAppStore => "MAC_APP_STORE",
            Self::MacAppDevelopment => "MAC_APP_DEVELOPMENT",
            Self::MacAppDirect => "MAC_APP_DIRECT",
            Self::TvosAppStore => "TVOS_APP_STORE",
            Self::TvosAppAdHoc => "TVOS_APP_ADHOC",
            Self::TvosAppDevelopment => "TVOS_APP_DEVELOPMENT",
        }
    }
}

/// The filters the profiles read accepts (the documented `filter[*]`
/// terms this foundation carries; additional filters ride the client's
/// private read-request seam as the later dist milestones name them).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProfilesQuery {
    /// `filter[profileType]` — one type per read.
    pub profile_type: Option<ProfileType>,
    /// `filter[bundleId]` — the exact bundle identifier.
    pub bundle_id: Option<String>,
}

/// The filters the bundleIds read accepts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BundleIdsQuery {
    /// `filter[identifier]` — the exact reverse-DNS identifier.
    pub identifier: Option<String>,
    /// `filter[name]` — the exact name.
    pub name: Option<String>,
}

/// The filters the devices read accepts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DevicesQuery {
    /// `filter[platform]` — `IOS` or `MAC_OS`.
    pub platform: Option<&'static str>,
    /// `filter[udid]` — the exact device UDID.
    pub udid: Option<String>,
}

/// The spec of a `POST /v1/profiles` write (the automatic-style
/// provisioning edge: when the HM-81 matcher finds no local profile, the
/// automatic flow provisions one here, dry-run by default).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreateProfileSpec {
    /// The profile name attribute.
    pub name: String,
    /// The `profileType` attribute.
    pub profile_type: ProfileType,
    /// The related `bundleIds` resource id.
    pub bundle_id_resource_id: String,
    /// The related `certificates` resource ids.
    pub certificate_resource_ids: Vec<String>,
    /// The related `devices` resource ids (empty for store profiles).
    pub device_resource_ids: Vec<String>,
}

/// The spec of a `PATCH /v1/profiles/{id}` write (enable/disable a profile,
/// swap its certificates or devices).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PatchProfileSpec {
    /// The profile resource id (the path tail).
    pub id: String,
    /// The optional new name.
    pub name: Option<String>,
    /// The optional replacement certificate set.
    pub certificate_resource_ids: Option<Vec<String>>,
    /// The optional replacement device set.
    pub device_resource_ids: Option<Vec<String>>,
}

/// The spec of a `DELETE /v1/profiles/{id}` write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeleteProfileSpec {
    /// The profile resource id (the path tail).
    pub id: String,
}

/// A write operation the client can plan or (with writes allowed) emit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WriteOp {
    /// `POST /v1/profiles`.
    CreateProfile(CreateProfileSpec),
    /// `PATCH /v1/profiles/{id}`.
    PatchProfile(PatchProfileSpec),
    /// `DELETE /v1/profiles/{id}`.
    DeleteProfile(DeleteProfileSpec),
}

impl WriteOp {
    /// The human summary the `HBR-1503` refusal and the dry-run preview
    /// carry (the method, the path and the operation name — never the
    /// bearer token).
    #[must_use]
    pub fn summary(&self) -> String {
        match self {
            Self::CreateProfile(spec) => {
                format!("POST /v1/profiles (create profile {:?})", spec.name)
            }
            Self::PatchProfile(spec) => {
                format!("PATCH /v1/profiles/{} (update profile)", spec.id)
            }
            Self::DeleteProfile(spec) => {
                format!("DELETE /v1/profiles/{} (delete profile)", spec.id)
            }
        }
    }

    /// The method the operation builds.
    #[must_use]
    pub fn method(&self) -> AscMethod {
        match self {
            Self::CreateProfile(_) => AscMethod::Post,
            Self::PatchProfile(_) => AscMethod::Patch,
            Self::DeleteProfile(_) => AscMethod::Delete,
        }
    }

    /// The path the operation builds.
    #[must_use]
    pub fn path(&self) -> String {
        match self {
            Self::CreateProfile(_) => "/v1/profiles".to_owned(),
            Self::PatchProfile(spec) => format!("/v1/profiles/{}", spec.id),
            Self::DeleteProfile(spec) => format!("/v1/profiles/{}", spec.id),
        }
    }

    /// The JSON:API body the operation builds (`None` for deletes).
    #[must_use]
    pub fn body(&self) -> Option<String> {
        match self {
            Self::CreateProfile(spec) => {
                let mut relationships = serde_json::Map::new();
                relationships.insert(
                    "bundleId".to_owned(),
                    serde_json::json!({"data": {"id": spec.bundle_id_resource_id,
                        "type": "bundleIds"}}),
                );
                let certificates = spec
                    .certificate_resource_ids
                    .iter()
                    .map(|id| serde_json::json!({"id": id, "type": "certificates"}))
                    .collect::<Vec<_>>();
                relationships.insert(
                    "certificates".to_owned(),
                    serde_json::json!({"data": certificates}),
                );
                let devices = spec
                    .device_resource_ids
                    .iter()
                    .map(|id| serde_json::json!({"id": id, "type": "devices"}))
                    .collect::<Vec<_>>();
                relationships.insert("devices".to_owned(), serde_json::json!({"data": devices}));
                Some(
                    serde_json::json!({
                        "data": {
                            "attributes": {
                                "name": spec.name,
                                "profileType": spec.profile_type.as_str(),
                            },
                            "relationships": relationships,
                            "type": "profiles",
                        }
                    })
                    .to_string(),
                )
            }
            Self::PatchProfile(spec) => {
                let mut attributes = serde_json::Map::new();
                if let Some(name) = &spec.name {
                    attributes.insert("name".to_owned(), serde_json::json!(name));
                }
                let mut relationships = serde_json::Map::new();
                if let Some(certificates) = &spec.certificate_resource_ids {
                    let data = certificates
                        .iter()
                        .map(|id| serde_json::json!({"id": id, "type": "certificates"}))
                        .collect::<Vec<_>>();
                    relationships
                        .insert("certificates".to_owned(), serde_json::json!({"data": data}));
                }
                if let Some(devices) = &spec.device_resource_ids {
                    let data = devices
                        .iter()
                        .map(|id| serde_json::json!({"id": id, "type": "devices"}))
                        .collect::<Vec<_>>();
                    relationships.insert("devices".to_owned(), serde_json::json!({"data": data}));
                }
                Some(
                    serde_json::json!({
                        "data": {
                            "attributes": attributes,
                            "id": spec.id,
                            "relationships": relationships,
                            "type": "profiles",
                        }
                    })
                    .to_string(),
                )
            }
            Self::DeleteProfile(_) => None,
        }
    }
}

/// The App Store Connect client: the auth plus the write posture. Reads
/// always build; writes refuse in the default dry-run mode (A3).
pub struct AscClient {
    auth: AscAuth,
    write_mode: WriteMode,
}

impl AscClient {
    /// Builds a client in the default dry-run posture (A3: writes are
    /// dry-run by default).
    #[must_use]
    pub fn new(auth: AscAuth) -> Self {
        Self {
            auth,
            write_mode: WriteMode::default(),
        }
    }

    /// Builds a client with an explicit write posture (`WriteMode::
    /// AllowWrites` is what the `--allow-writes` flag maps to).
    #[must_use]
    pub fn with_write_mode(auth: AscAuth, write_mode: WriteMode) -> Self {
        Self { auth, write_mode }
    }

    /// The client's write posture.
    #[must_use]
    pub fn write_mode(&self) -> WriteMode {
        self.write_mode
    }

    /// Builds a read against the certificates resource
    /// (`GET /v1/certificates`).
    ///
    /// # Errors
    ///
    /// [`DistError::JwtSignFailed`] when the token build fails.
    pub fn list_certificates(&self, now_unix: u64) -> DistResult<AscRequest> {
        self.read_request(now_unix, AscMethod::Get, "/v1/certificates", Vec::new())
    }

    /// Builds a read against the profiles resource (`GET /v1/profiles`).
    ///
    /// # Errors
    ///
    /// [`DistError::JwtSignFailed`] when the token build fails.
    pub fn list_profiles(&self, now_unix: u64, query: &ProfilesQuery) -> DistResult<AscRequest> {
        let mut pairs = Vec::new();
        if let Some(profile_type) = query.profile_type {
            pairs.push((
                "filter[profileType]".to_owned(),
                profile_type.as_str().to_owned(),
            ));
        }
        if let Some(bundle_id) = &query.bundle_id {
            pairs.push(("filter[bundleId]".to_owned(), encode_query_value(bundle_id)));
        }
        self.read_request(now_unix, AscMethod::Get, "/v1/profiles", pairs)
    }

    /// Builds a read against the bundleIds resource (`GET /v1/bundleIds`).
    ///
    /// # Errors
    ///
    /// [`DistError::JwtSignFailed`] when the token build fails.
    pub fn list_bundle_ids(&self, now_unix: u64, query: &BundleIdsQuery) -> DistResult<AscRequest> {
        let mut pairs = Vec::new();
        if let Some(identifier) = &query.identifier {
            pairs.push((
                "filter[identifier]".to_owned(),
                encode_query_value(identifier),
            ));
        }
        if let Some(name) = &query.name {
            pairs.push(("filter[name]".to_owned(), encode_query_value(name)));
        }
        self.read_request(now_unix, AscMethod::Get, "/v1/bundleIds", pairs)
    }

    /// Builds a read against the devices resource (`GET /v1/devices`).
    ///
    /// # Errors
    ///
    /// [`DistError::JwtSignFailed`] when the token build fails.
    pub fn list_devices(&self, now_unix: u64, query: &DevicesQuery) -> DistResult<AscRequest> {
        let mut pairs = Vec::new();
        if let Some(platform) = query.platform {
            pairs.push(("filter[platform]".to_owned(), (*platform).to_owned()));
        }
        if let Some(udid) = &query.udid {
            pairs.push(("filter[udid]".to_owned(), encode_query_value(udid)));
        }
        self.read_request(now_unix, AscMethod::Get, "/v1/devices", pairs)
    }

    /// The shared read build: method, path, query pairs and the signed
    /// bearer token (no body).
    fn read_request(
        &self,
        now_unix: u64,
        method: AscMethod,
        path: &str,
        query: Vec<(String, String)>,
    ) -> DistResult<AscRequest> {
        let bearer_jwt = self.auth.bearer_token(now_unix)?;
        Ok(AscRequest {
            method,
            path: path.to_owned(),
            query,
            bearer_jwt,
            body: None,
        })
    }

    /// The dry-run preview of a write (A3: "dry-run by default"): builds
    /// the exact request the write would send, without requiring
    /// `--allow-writes`. The preview is byte-identical to what
    /// [`AscClient::write`] emits once writes are allowed.
    ///
    /// # Errors
    ///
    /// [`DistError::JwtSignFailed`] when the token build fails.
    pub fn plan_write(&self, now_unix: u64, op: &WriteOp) -> DistResult<AscRequest> {
        let bearer_jwt = self.auth.bearer_token(now_unix)?;
        Ok(AscRequest {
            method: op.method(),
            path: op.path(),
            query: Vec::new(),
            bearer_jwt,
            body: op.body(),
        })
    }

    /// Emits the request a write sends (A3: "write operations require
    /// --allow-writes"). In the default [`WriteMode::DryRun`] posture the
    /// write refuses with `HBR-1503` and the caller previews via
    /// [`AscClient::plan_write`]; in [`WriteMode::AllowWrites`] the built
    /// request is byte-identical to the preview.
    ///
    /// # Errors
    ///
    /// [`DistError::WritesBlocked`] when the client runs dry-run;
    /// [`DistError::JwtSignFailed`] when the token build fails.
    pub fn write(&self, now_unix: u64, op: &WriteOp) -> DistResult<AscRequest> {
        if self.write_mode == WriteMode::DryRun {
            return Err(DistError::WritesBlocked { op: op.summary() });
        }
        self.plan_write(now_unix, op)
    }
}

/// Percent-encodes a query value (RFC 3986 unreserved bytes stay literal,
/// everything else rides `%XX`), keeping the URL build deterministic.
fn encode_query_value(value: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(byte as char);
            }
            other => {
                out.push('%');
                let _ = write!(out, "{other:02X}");
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{ASC_API_ORIGIN, encode_query_value};

    #[test]
    fn query_encoding_keeps_unreserved_bytes_and_escapes_the_rest() {
        assert_eq!(encode_query_value("dev.elcoosp.app"), "dev.elcoosp.app");
        assert_eq!(encode_query_value("App Name"), "App%20Name");
        assert_eq!(encode_query_value("a~b-c_d.e"), "a~b-c_d.e");
        assert_eq!(encode_query_value("100%"), "100%25");
    }

    #[test]
    fn the_api_origin_is_the_documented_host() {
        assert_eq!(ASC_API_ORIGIN, "https://api.appstoreconnect.com");
    }
}
