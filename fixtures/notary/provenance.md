# Notary fixtures (HM-85)

Shape-faithful fixtures for the Apple Notary API v2 (`notarytool`'s REST
service), built 2026-12-14 from Apple's own documentation pages — this
sandbox holds no notarization credentials, so no live call was recorded.
Every field name below is quoted from the documentation; the values are
synthetic. The live recorded-vs-documented canary stays the T4 lane
(scheduled job with real credentials, HM-85 scope).

Sources (fetched 2026-12-14):

- Submit Software: `POST https://appstoreconnect.apple.com/notary/v2/submissions`
  — `https://developer.apple.com/documentation/notaryapi/submit-software`
- NewSubmissionRequest (`submissionName`, `sha256`, optional
  `notifications[].target`):
  `https://developer.apple.com/documentation/notaryapi/newsubmissionrequest`
- NewSubmissionResponse.Data.Attributes (`awsAccessKeyId`,
  `awsSecretAccessKey`, `awsSessionToken`, `bucket`, `object`):
  `https://developer.apple.com/tutorials/data/documentation/notaryapi/newsubmissionresponse/Data-data.dictionary/Attributes-data.dictionary.json`
- Get Submission Status: `GET .../notary/v2/submissions/{submissionId}`;
  the status string is one of `Accepted`, `In Progress`, `Invalid`,
  `Rejected` (`createdDate` ISO 8601, `name`):
  `https://developer.apple.com/documentation/notaryapi/get-submission-status`
- Get Submission Log: `GET .../notary/v2/submissions/{submissionId}/logs`
  returning `developerLogUrl`:
  `https://developer.apple.com/documentation/notaryapi/get-submission-log`
- ErrorResponse (`description`, `labels[]`, `name`):
  `https://developer.apple.com/documentation/notaryapi/errorresponse`

The notarization log file itself (`notarization-log.json`, fetched by the
`developerLogUrl`) is documented by Apple as "JSON-formatted data ...
that enumerates any issues"; the per-issue field names ride the HM-85 A2
pin (path, message, severity, doc URL) and the `ticketContents` entries
ride the staple scope. The exact log schema is canaried against a real
`notarytool log` recording at the T3/T4 lane.

Auth: the notary service takes the same App Store Connect API key —
"Use the same key to sign tokens for the notary service that you use for
the App Store Connect API" (`https://developer.apple.com/documentation/
notaryapi/submitting-software-for-notarization-over-the-web`).
