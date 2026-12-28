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

Without `--exec` the worker binds its REAPI endpoint (`--listen
<ip:port>`, default an ephemeral loopback port), prints its
`worker-serve-v1` startup document — the sorted advertisement, the CAS
address, the pool root and the bound `listen` address — as one JSON
line on stdout, mirrors it into the `--readiness` file when given, and
serves until terminated. The endpoint speaks the REAPI verbs a client
needs: `Capabilities/GetCapabilities` advertises the digest function
the CAS lane negotiated; `ActionCache/GetActionResult` and
`ActionCache/UpdateActionResult` forward the REAPI action-cache verbs
to the same lane the worker fronts; `Execution/Execute` runs the action
through the sandbox edge and streams the queued update plus the
completed `google.longrunning.Operation` whose `ExecuteResponse`
carries the `ActionResult`; `Execution/WaitExecution` re-attaches to a
completed operation by name. A fingerprint mismatch completes with the
REAPI `FAILED_PRECONDITION` status — the HM-99 `RemoteExecutor` client
types it as `WorkerUnavailable` (`HBR-1915`), the worker-side
`HBR-1916` refusal — and nothing executes. A nonzero command exit is a
result (`ActionResult.exit_code`), never a refusal.

## The action cache

`Execution/Execute` honors the REAPI action-cache contract: unless the
request sets `skip_cache_lookup`, the worker consults the lane's
`ActionCache` under the action digest first. An honest hit returns the
stored `ActionResult` with `ExecuteResponse.cached_result = true` and
creates NO sandbox; a miss executes the action and writes the
successful result back (a request whose `ResultsCachePolicy` priority
is `0` forbids caching). Refusals are never stored, and a cache-lane
failure fails closed — the typed error completes the operation with an
error status (`HBR-1913` on the client) instead of silently running the
action as if the cache had missed. `RemoteExecutor::execute_skipping_cache`
sets the wire `skip_cache_lookup` field to force a fresh execution.
With `--exec <hash>:<size>` the worker executes exactly one action
without binding a listener: the fingerprint gate runs first
(`HBR-1916` on a mismatch, before any directory exists), the action's
inputs are materialized into a fresh `hbr-sandbox-*` directory under
the pool root, the command spawns through the real driver seam with
exactly the declared environment, the declared outputs upload to the
CAS, and the `worker-execution-v1` result document reports the exit
code and the output digests. The sandbox is removed on every exit
path — the pool root is empty afterwards, success or refusal.

## The pool manager

The pool is the actuator behind the autoscaler (`hbr-remote::pool`):
each `reconcile` tick observes the workers it started through their own
advertisements, computes the autoscaler's decisions over the queue
depth, and acts. Every `WorkerHandle` also reports the `listen`
address the worker's readiness document declared, so the farm's client
can execute actions against the served endpoint (`RemoteExecutor`). Growing a fingerprint starts the REAL `hobereau-worker`
serve process from its `worker-enrollment-record-v1` record — the
`PoolSpec` carries one record per fingerprint the pool may host (the
nightly probe posts them, `examples/worker_enroll.rs` prints them); a
fingerprint no record provisions refuses typed (`HBR-1922`) before any
process exists, and the worker's reported advertisement is parsed
fail-closed and verified against the decision before the pool counts
it. Shrinking retires the newest idle workers of the fingerprint: the
process group is terminated (the HM-56 discipline), the process is
reaped and its readiness document removed — a broken contract refuses
typed (`HBR-1923`), never a silent orphan. `drain` (and dropping the
manager) reaps everything the pool started, so the pool root and the
process table hold nothing of the pool's afterwards. The pool root
itself stays operator provisioning (`HBR-1919`): the manager refuses a
root that does not exist rather than creating it.

## Fail-closed boundaries

The worker edge treats every action and input tree as untrusted (HM-129
slice g). Input-tree node names must be plain basenames: a Directory
proto naming `../escape.txt` or an absolute path refuses typed
(`HBR-1918`) before anything is materialized. A declared output that is
a symlink — or a path traversing a symlinked directory — refuses the
same way, so host bytes never reach the CAS. An ephemeral sandbox
directory is created with `create_dir`, never reused from a stale left
over directory, and is removed on every exit path. The worker writes
its `worker-serve-v1` readiness document atomically (sibling temp file
+ rename), so the pool never observes a partial advertisement; an
unwritable `--readiness` path refuses typed (`HBR-1919`). The pool
clears any stale readiness document for the serial it is about to
start before spawning the worker — the serial restarts at 1 with every
manager — and refuses typed (`HBR-1922`) when that path cannot be
cleared.

Slice h completes the input-tree and output vocabulary. Input-tree
symlink nodes are materialized (a safe relative target resolves, at the
root or nested); a symlink target that is absolute or climbs above the
sandbox root refuses typed (`HBR-1918`) before the link is created, and
two nodes claiming the same name in one Directory refuse
(`ResponseInvalid`) rather than shadowing each other. A working
directory that names an input symlink is resolved and checked against
the sandbox root before the child starts. A declared output that is a
directory is collected into the CAS as a REAPI `Tree` (`tree_digest` +
`root_directory_digest`, every file uploaded, the executable bit kept,
nested symlinks recorded but never followed) — both from modern
`output_paths` and from the deprecated `output_directories` field; the
`worker-execution-v1` document reports the collected directory trees
alongside the files. A missing directory output refuses typed
(`HBR-1913`), never silently omitted. The ignored macOS T3 pin
(`hm129_slice_h.rs`, `--features worker-macos-t3`) probes the real
host toolchain and drives the real worker binary with the resulting
advertisement on the nightly macOS lane.

## The pool root and the image

The pool root is operator provisioning: it must exist before the
worker starts (the worker refuses `HBR-1919` rather than creating it).
The reference image recipe that builds a worker whose probe
fingerprint equals the declared one is `tools/worker-image/`
(`recipe.pkr.hcl` + `declared-fingerprint.json`); its execution —
Tart/Packer on a macOS host — is the row's T4 remainder, so the
binary is fully usable against any REAPI CAS today and rides the
recorded enrollment record until the image lane lands its first run.
