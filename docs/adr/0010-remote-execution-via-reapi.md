# ADR-0010 — remote cache and execution via REAPI (D10)

Status: accepted (HM-03, decision D10). v1 scoped remote work to a CAS
upload/download pair with no execution story. Decision: remote integration
targets REAPI — cache first (HM-97), execution second (HM-99) — with
BLAKE3/SHA-256 digest negotiation (spike S8), content verification of every
fetched blob, writer-signature poisoning defense (HM-98) and namespaces by
toolchain fingerprint; `hbr-casproxy` additionally serves Xcode's own LLVM
compile cache to local Xcode/SwiftPM (HM-62). Consequences: the CAS layer
must expose REAPI-shaped digests and the trust model must be in place before
untrusted cache entries are ever executed (ADR-0011).
