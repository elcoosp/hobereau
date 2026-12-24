// The reference hobereau worker image recipe (HM-129 slice d, A4):
//
//   "A reference image recipe produces a worker image whose probe
//    fingerprint equals the declared one (T4)."
//
// The recipe is a real Packer HCL source consumed by `packer build` with
// the Tart builder plugin (github.com/cirruslabs/tart): it clones the
// pinned base macOS VM, uploads the worker + enrollment binaries, runs
// the enrollment probe INSIDE the guest (the real `hbr-toolchain` probe
// + fingerprint walk over the image's own toolchain — see
// `crates/hbr-remote/examples/worker_enroll.rs`) and downloads the
// posted enrollment record. The record is the artifact the T4 pin
// compares against `declared-fingerprint.json` through
// `hbr_remote::image::recipe_verdict`.
//
// Build (on an Apple-silicon macOS host — Tart requires the hypervisor):
//
//   packer init .
//   packer build -var "worker_binary=$PWD/target/release/hobereau" \
//                -var "enrollment_binary=$PWD/target/release/examples/worker_enroll" \
//                -var "enrollment_record=$PWD/worker-fingerprints.json" \
//                recipe.pkr.hcl
//
// The lane wiring lives in `.github/workflows/worker-image.yml`. The
// checked-in `declared-fingerprint.json` ships UNRECORDED; the lane's
// record is committed into it (digests only) when the pinned base or
// toolchain intentionally moves — the shrink-only ratchet the oracle
// lanes (HM-39/40) set.

packer {
  required_plugins {
    tart = {
      version = ">= 1.11.1"
      source  = "github.com/cirruslabs/tart"
    }
  }
}

variable "base_image" {
  type        = string
  default     = "ghcr.io/cirruslabs/macos-sonoma-xcode:latest"
  description = "The base VM to clone (a local Tart VM or an OCI registry image). Pin a dated tag in production; the default tracks the published image."
}

variable "vm_name" {
  type        = string
  default     = "hobereau-worker-macos"
  description = "The built worker image's Tart VM name (the declared manifest's `image` stamp)."
}

variable "worker_binary" {
  type        = string
  description = "Path to the built hobereau binary (`cargo build --release -p hbr-cli --bin hobereau`), uploaded into the image."
}

variable "enrollment_binary" {
  type        = string
  description = "Path to the built enrollment edge (`cargo build --release -p hbr-remote --example worker_enroll`), uploaded into the image."
}

variable "enrollment_record" {
  type        = string
  default     = "worker-fingerprints.json"
  description = "Where the host-side build writes the downloaded enrollment record."
}

source "tart-cli" "hobereau_worker" {
  vm_base_name = var.base_image
  vm_name      = var.vm_name
  cpu_count    = 4
  memory_gb    = 8
  ssh_username = "admin"
  ssh_password = "admin"
  ssh_timeout  = "120s"
}

build {
  sources = ["source.tart-cli.hobereau_worker"]

  // Determinism hygiene (the published templates' practice): the image
  // carries no Spotlight indexing noise.
  provisioner "shell" {
    inline = ["sudo mdutil -a -i off"]
  }

  // The worker itself: the hobereau binary the pool's actions run
  // through, and the enrollment edge that probes the image's own
  // toolchain through the real `hbr-toolchain` seams.
  provisioner "file" {
    direction   = "upload"
    source      = var.worker_binary
    destination = "/tmp/hobereau"
  }
  provisioner "file" {
    direction   = "upload"
    source      = var.enrollment_binary
    destination = "/tmp/worker_enroll"
  }

  // The in-guest enrollment: DEVELOPER_DIR resolves through the guest's
  // own `xcode-select` (one invocation, the probe's resolution order),
  // the agent probes + fingerprints the layout, and the record lands as
  // JSON for the host to compare against the declared manifest.
  provisioner "shell" {
    inline = [
      "chmod +x /tmp/hobereau /tmp/worker_enroll",
      "DEVELOPER_DIR=$(xcode-select -p) /tmp/worker_enroll > /tmp/worker-fingerprints.json",
      "cat /tmp/worker-fingerprints.json",
    ]
  }

  provisioner "file" {
    direction   = "download"
    source      = "/tmp/worker-fingerprints.json"
    destination = var.enrollment_record
  }
}
