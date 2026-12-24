# The reference worker image (HM-129 slice d, A4)

The golden VM image recipe for the hobereau build farm: a Packer HCL
source consumed by `packer build` with the Tart builder plugin
(`github.com/cirruslabs/tart`) on an Apple-silicon macOS host.

- `recipe.pkr.hcl` — the recipe: clones the pinned base macOS VM,
  uploads the `hobereau` worker binary and the enrollment edge
  (`crates/hbr-remote/examples/worker_enroll.rs`), runs the enrollment
  probe inside the guest (the real `hbr-toolchain` probe + fingerprint
  walk over the image's own toolchain and SDK trees), and downloads the
  posted enrollment record.
- `declared-fingerprint.json` — the declared fingerprint manifest: the
  identity contract the built image must satisfy. Its property names are
  the wire constants the worker agent advertises
  (`hbr.toolchain-fingerprint`, `hbr.sdk-fingerprint`); the digest values
  ship EMPTY (unrecorded) — the T4 lane records them from the enrollment
  record. Never hand-edit a digest you have not seen a real probe post.

## The A4 pin

> "A reference image recipe produces a worker image whose probe
> fingerprint equals the declared one (T4)."

The evidence chain is the lane (`.github/workflows/worker-image.yml`):

1. `packer build` produces the image and the enrollment record.
2. The ignored T4 pin
   (`crates/hbr-remote/tests/hm129_slice_d.rs::a4_t4_the_built_image_probes_to_the_declared_fingerprint`,
   behind `--features worker-image-t4`) parses the record into
   `WorkerAgent::from_fingerprints` and enforces
   `hbr_remote::image::recipe_verdict == ImageVerdict::Equal` against the
   manifest.

A recorded disagreement refuses typed (`HBR-1921`); an unrecorded
manifest never passes (`ImageVerdict::Unrecorded`).

## Running the recipe locally

```sh
cargo build --release -p hbr-cli --bin hobereau
cargo build --release -p hbr-remote --example worker_enroll
brew install openai/tools/tart   # Apple silicon required
packer init .
packer build \
  -var "worker_binary=$PWD/target/release/hobereau" \
  -var "enrollment_binary=$PWD/target/release/examples/worker_enroll" \
  -var "enrollment_record=$PWD/worker-fingerprints.json" \
  recipe.pkr.hcl
HBR_WORKER_IMAGE_RECORD=$PWD/worker-fingerprints.json \
  cargo test -p hbr-remote --features worker-image-t4 \
  --test hm129_slice_d -- --ignored
```

The default `base_image` tracks the published
`ghcr.io/cirruslabs/macos-sonoma-xcode` image; pin a dated tag in
production and update the manifest's `base_image` stamp together with
the recorded digests (the stamps and the digests move together — the
ratchet the oracle lanes HM-39/40 set).
