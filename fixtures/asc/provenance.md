# ASC fixtures (HM-87)

Shape-faithful fixtures for the App Store Connect build-upload and
TestFlight resources, built 2026-12-14 from Apple's own documentation
pages — this sandbox holds no App Store Connect credentials, so no live
call was recorded. Every field name below is quoted from the
documentation; the values are synthetic. The live recorded-vs-documented
canary stays the T4 lane (scheduled job with real credentials, HM-87
scope). The decision to ride the API backend over the
`iTMSTransporter` delegation is ADR-0027
(`docs/adr/0027-s4-appstore-connect-upload-path.md`).

Sources (fetched 2026-12-14 via the /tutorials/data JSON endpoints):

- Uploading Assets to App Store Connect (the reservation → parts →
  commit → verify protocol; `uploadOperations` with `method`/`url`/
  `length`/`offset`/`requestHeaders[{name,value}]`,
  `assetDeliveryState` with `state` AWAITING_UPLOAD and `errors[]`,
  the commit `PATCH` attributes `uploaded: true` +
  `sourceFileChecksum`, the AWAITING_UPLOAD → COMPLETE / FAILED
  terminal state machine, the "resend it at any time before you commit"
  resumability sentence):
  `https://developer.apple.com/documentation/appstoreconnectapi/uploading-assets-to-app-store-connect`
- `BuildUpload` ("A multi-file upload operation for submitting an app
  build to App Store Connect"):
  `https://developer.apple.com/documentation/appstoreconnectapi/buildupload`
- `BuildUploadFile` ("A single file upload record within a build upload
  operation, containing the upload URL and checksum for verification"):
  `https://developer.apple.com/documentation/appstoreconnectapi/builduploadfile`
- `BuildUploadFileUpdateRequest` ("The request body you use to commit a
  build upload file"):
  `https://developer.apple.com/documentation/appstoreconnectapi/builduploadfileupdaterequest`
- `AppMediaAssetState` ("The state of an app or media upload, including
  any errors and warnings") and `AppMediaStateError` ("An error code and
  description"):
  `https://developer.apple.com/documentation/appstoreconnectapi/appmediastatestate-error`
  (asset state) and `.../appmediastateerror`
- Read build upload file information for a build upload
  (GET `/v1/buildUploads/{id}/buildUploadFiles`):
  `https://developer.apple.com/documentation/appstoreconnectapi/get-v1-builduploads-_id_-builduploadfiles`
- `BuildUploadState` ("A string that represents the state of a build
  upload" — the page carries no case values this session; the parser
  refuses undocumented strings, see ADR-0027 Consequences):
  `https://developer.apple.com/documentation/appstoreconnectapi/builduploadstate`
- `BuildBetaGroupsLinkagesRequest` ("A request body you use to add or
  remove beta groups from a build"):
  `https://developer.apple.com/documentation/appstoreconnectapi/buildbetagroupslinkagesrequest`
- `BetaGroup` ("A group of beta testers and builds that you use to
  manage TestFlight distribution for an app"):
  `https://developer.apple.com/documentation/appstoreconnectapi/betagroup`
- `BetaBuildLocalization` ("The localized 'What's New' text shown to
  TestFlight testers in a specific language for a build"; the
  `whatsNew` attribute is the "What to Test" text):
  `https://developer.apple.com/documentation/appstoreconnectapi/betabuildlocalization`
- `Build.Attributes` (the export-compliance member
  `usesNonExemptEncryption`):
  `https://developer.apple.com/tutorials/data/documentation/appstoreconnectapi/Build/Attributes-data.dictionary.json`

Fixture map:

- `build-upload-create-response.json` — the reservation response
  (`POST /v1/buildUploads`, the documented `{data: {type, id,
  attributes, relationships}}` envelope).
- `build-upload-file-create-response.json` — the file record with two
  `uploadOperations` entries (64 bytes at offset 0, 40 bytes at offset
  64) and `assetDeliveryState.state` AWAITING_UPLOAD — the chunk plan
  the resumable upload walks.
- `build-upload-file-commit-request.json` — the commit `PATCH` body
  (`uploaded: true`, `sourceFileChecksum` = the MD5 of the whole file).
- `build-upload-file-commit-response.json` — the post-commit record
  (`assetDeliveryState.state` COMPLETE).
- `build-upload-processing-error-response.json` — the terminal FAILED
  record with two `errors[]` entries (`code` + `description`); the
  synthetic codes exercise the code-preservation diagnostic (A3).
- `beta-groups-linkages-response.json` — the current
  `GET /v1/builds/{id}/relationships/betaGroups` payload the
  idempotency planner diffs against (A4).
- `beta-group-add-request.json` — the linkage POST body
  (`BuildBetaGroupsLinkagesRequest`) for the one missing group.
- `beta-build-localization-create-request.json` — the what-to-test
  create body (`locale`, `whatsNew`, the `build` relationship).
