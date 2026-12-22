# hobereau-worker (HM-129)

`hobereau-worker` is the build farm's worker program: it enrolls its
host, advertises the toolchain and SDK fingerprints as platform
properties, fronts the REAPI CAS lane, and executes actions inside
ephemeral sandboxed working directories that are cleaned up on every
exit path. The library seams it drives (`hbr-remote`'s
`WorkerAgent`, `WorkerSandbox`, the gRPC CAS backend) were landed by
HM-129 slices a–d; the binary is the program an operator actually runs
on a pool machine.

## Enrolling

```sh
hobereau-worker --enrollment enrollment.json --cas 10.0.0.5:50051 \
                --pool-root /srv/hobereau/pool
```

Enrollment has two edges, one vocabulary. On a macOS host with Xcode,
run the binary without `--enrollment` and it probes the live toolchain
and SDK trees through the real `hbr-toolchain` walk (the same digests
the client side rides). Inside the reference worker image, the T4 lane
runs the enrollment edge first (`cargo run -p hbr-remote --example
worker_enroll`) and posts the printed
`worker-enrollment-record-v1` record; the worker then restarts from
that record — the replay path — without re-walking the trees. The
record parse is fail-closed: only the two fingerprint property names
are accepted, the toolchain fingerprint is required, and a record the
agent cannot trust refuses with the typed `HBR-1917` diagnostic. A
worker never enrolls with a guessed fingerprint.

## Serving and executing

Without `--exec` the worker prints its `worker-serve-v1` startup
document — the sorted advertisement, the CAS address, the pool root —
as one JSON line on stdout, mirrors it into the `--readiness` file
when given, and parks: an enrolled idle worker the pool can terminate.
With `--exec <hash>:<size>` it executes exactly one action: the
fingerprint gate runs first (`HBR-1916` on a mismatch, before any
directory exists), the action's inputs are materialized into a fresh
`hbr-sandbox-*` directory under the pool root, the command spawns
through the real driver seam with exactly the declared environment,
the declared outputs upload to the CAS, and the
`worker-execution-v1` result document reports the exit code and the
output digests. The sandbox is removed on every exit path — the pool
root is empty afterwards, success or refusal.

## The pool root and the image

The pool root is operator provisioning: it must exist before the
worker starts (the worker refuses `HBR-1919` rather than creating it).
The reference image recipe that builds a worker whose probe
fingerprint equals the declared one is `tools/worker-image/`
(`recipe.pkr.hcl` + `declared-fingerprint.json`); its execution —
Tart/Packer on a macOS host — is the row's T4 remainder, so the
binary is fully usable against any REAPI CAS today and rides the
recorded enrollment record until the image lane lands its first run.
