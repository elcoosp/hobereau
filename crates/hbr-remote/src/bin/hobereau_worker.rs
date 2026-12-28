//! The `hobereau-worker` binary (HM-129 slice e; the row's Scope names
//! it: "hobereau-worker implementing the REAPI worker side with
//! ephemeral sandboxed working directories and a clean env; advertises
//! toolchain and SDK fingerprints"): enroll, advertise, serve — or
//! execute one action and report it.
//!
//! ```text
//! hobereau-worker --enrollment <record.json> --cas <ip:port>
//!                 --pool-root <dir> [--instance <name>]
//!                 [--exec <hash>:<size>] [--readiness <path>]
//! ```
//!
//! Serve mode (no `--exec`): enroll (the record replay path, or the
//! live probe when `--enrollment` is absent — a probe-less host refuses
//! typed, `HBR-1917`), front the CAS lane over the real transport
//! (refusing `HBR-1901`-shaped [`hbr_remote::RemoteError::BackendUnreachable`]
//! when it cannot), bind the REAPI endpoint (`--listen`, default an
//! ephemeral loopback port) serving `Capabilities`, `Execution/Execute`
//! and `Execution/WaitExecution` over the real `WorkerSandbox` edge,
//! print the `worker-serve-v1` startup document as one JSON line
//! (mirrored into the `--readiness` file when given, carrying the bound
//! `listen` address) and park — an enrolled worker the pool can
//! terminate and the HM-99 client can execute against.
//!
//! Execute mode (`--exec <hash>:<size>`): the same enroll-and-front
//! steps, then one action runs through the real
//! [`hbr_remote::WorkerSandbox`] edge (fingerprint gate, ephemeral
//! sandbox, real spawn, declared outputs uploaded) and the
//! `worker-execution-v1` result document rides stdout. The pool root is
//! empty on every exit path (the leak contract).
//!
//! Refusals print the typed diagnostic in the HM-01 human format on
//! stderr and exit 1; argv misuse prints the usage and exits 2.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use hbr_diag::render_human;
use hbr_exec::RealDriver;
use hbr_remote::RemoteError;
use hbr_remote::backend::BlobBackend;
use hbr_remote::digest::RemoteDigest;
use hbr_remote::grpc::GrpcCasBackend;
use hbr_remote::sandbox::WorkerSandbox;
use hbr_remote::worker::WorkerAgent;
use hbr_remote::worker_serve::{
    enroll_from_record, execution_document, startup_document, write_readiness,
};

/// The usage line printed on argv misuse (exit 2).
const USAGE: &str = "usage: hobereau-worker --enrollment <record.json> --cas <ip:port> \
                     --pool-root <dir> [--instance <name>] [--listen <ip:port>] \
                     [--exec <hash>:<size>] [--readiness <path>]";

/// The parsed argv: the enrollment source, the lane, the pool and the
/// optional one-shot execution.
struct Args {
    enrollment: Option<PathBuf>,
    cas: SocketAddr,
    pool_root: PathBuf,
    instance: String,
    listen: SocketAddr,
    exec: Option<String>,
    readiness: Option<PathBuf>,
}

/// Parses the argv (hand-rolled: the workspace's binaries carry no arg
/// crate). Unknown flags and missing values exit 2 with the usage.
fn parse_args() -> Args {
    let mut enrollment: Option<PathBuf> = None;
    let mut cas: Option<SocketAddr> = None;
    let mut pool_root: Option<PathBuf> = None;
    let mut instance = String::new();
    let mut listen: SocketAddr = SocketAddr::from(([127, 0, 0, 1], 0));
    let mut exec: Option<String> = None;
    let mut readiness: Option<PathBuf> = None;
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let mut index = 0;
    while index < argv.len() {
        let flag = argv[index].as_str();
        let value = |flag: &str| -> String {
            argv.get(index + 1).cloned().unwrap_or_else(|| {
                eprintln!("hobereau-worker: {flag} needs a value\n{USAGE}");
                std::process::exit(2);
            })
        };
        match flag {
            "--enrollment" => enrollment = Some(PathBuf::from(value(flag))),
            "--cas" => {
                let raw = value(flag);
                cas = Some(raw.parse().unwrap_or_else(|_| {
                    eprintln!("hobereau-worker: --cas is not an ip:port: {raw}\n{USAGE}");
                    std::process::exit(2);
                }));
            }
            "--pool-root" => pool_root = Some(PathBuf::from(value(flag))),
            "--instance" => instance = value(flag),
            "--listen" => {
                let raw = value(flag);
                listen = raw.parse().unwrap_or_else(|_| {
                    eprintln!("hobereau-worker: --listen is not an ip:port: {raw}\n{USAGE}");
                    std::process::exit(2);
                });
            }
            "--exec" => exec = Some(value(flag)),
            "--readiness" => readiness = Some(PathBuf::from(value(flag))),
            other => {
                eprintln!("hobereau-worker: unknown argument {other}\n{USAGE}");
                std::process::exit(2);
            }
        }
        index += 2;
    }
    let Some(cas) = cas else {
        eprintln!("hobereau-worker: --cas is required\n{USAGE}");
        std::process::exit(2);
    };
    let Some(pool_root) = pool_root else {
        eprintln!("hobereau-worker: --pool-root is required\n{USAGE}");
        std::process::exit(2);
    };
    Args {
        enrollment,
        cas,
        pool_root,
        instance,
        listen,
        exec,
        readiness,
    }
}

/// The typed refusal edge: the HM-01 human diagnostic on stderr, exit 1.
fn refuse(error: &RemoteError) -> ! {
    eprintln!("hobereau-worker: {}", render_human(&error.diagnostic()));
    std::process::exit(1);
}

/// Enrolls the agent: the record replay path when `--enrollment` names a
/// record, else the live probe over the process env (the macOS host
/// edge; a probe-less host refuses typed `HBR-1917`, never a guessed
/// fingerprint).
fn enroll(args: &Args) -> Result<WorkerAgent, RemoteError> {
    if let Some(record) = args.enrollment.as_ref() {
        return enroll_from_record(record);
    }
    let env: BTreeMap<String, String> = std::env::vars().collect();
    let layout = hbr_toolchain::probe(&env, &RealDriver::new()).map_err(|error| {
        RemoteError::WorkerProbe {
            detail: error.to_string(),
        }
    })?;
    WorkerAgent::probe(&layout)
}

fn main() {
    let args = parse_args();

    // The pool root is the operator's provisioning: an absent root is a
    // refusal before any lane is fronted (the worker never creates it).
    if !args.pool_root.is_dir() {
        refuse(&RemoteError::WorkerSandbox {
            detail: format!(
                "the pool root {} does not exist (the pool operator provisions it)",
                args.pool_root.display()
            ),
        });
    }

    // Enroll: the replay path or the live probe — one vocabulary.
    let agent = match enroll(&args) {
        Ok(agent) => agent,
        Err(error) => refuse(&error),
    };

    // Front the real CAS lane over the real transport (serve and exec
    // both ride it: an advertisement naming an unreachable lane is not
    // honest).
    let backend = match GrpcCasBackend::connect(args.cas, &args.instance) {
        Ok(backend) => Arc::new(backend) as Arc<dyn BlobBackend>,
        Err(error) => refuse(&error),
    };

    if let Some(raw) = args.exec.as_ref() {
        // One-shot execution: the digest parses, the action runs
        // through the real sandbox edge, the result document rides
        // stdout.
        let digest = parse_digest(raw).unwrap_or_else(|error| refuse(&error));
        let sandbox = WorkerSandbox::new(agent, backend, args.pool_root.clone());
        match sandbox.run(&digest) {
            Ok(result) => {
                let document = execution_document(&digest, &result);
                println!(
                    "{}",
                    serde_json::to_string(&document).expect("the document serializes")
                );
            }
            Err(error) => refuse(&error),
        }
        return;
    }

    // Serve: bind the REAPI endpoint first (the startup document
    // reports the ACTUAL bound address — `--listen 127.0.0.1:0` lets the
    // OS pick the port), then the startup document rides stdout
    // (flushed before the park) and mirrors into the readiness file.
    let sandbox = Arc::new(WorkerSandbox::new(
        agent.clone(),
        backend,
        args.pool_root.clone(),
    ));
    let server = match hbr_remote::worker_server::WorkerServer::spawn(args.listen, sandbox) {
        Ok(server) => server,
        Err(error) => refuse(&error),
    };
    let document = startup_document(
        &agent,
        &enrollment_source(&args),
        &args.cas,
        &args.pool_root,
        Some(server.addr()),
    );
    let line = serde_json::to_string(&document).expect("the document serializes");
    println!("{line}");
    let _ = std::io::stdout().flush();
    if let Some(readiness) = args.readiness.as_ref()
        && let Err(error) = write_readiness(readiness, &document)
    {
        refuse(&error);
    }
    park();
}

/// The enrollment source the startup document names: the record path the
/// agent restarted from, or the live-probe marker.
fn enrollment_source(args: &Args) -> PathBuf {
    args.enrollment
        .clone()
        .unwrap_or_else(|| PathBuf::from("live-probe"))
}

/// Parks the enrolled worker: an idle serve loop until the process is
/// terminated (`SIGINT`/`SIGTERM`; the spawn seam kills the whole
/// group). Never returns.
fn park() -> ! {
    loop {
        std::thread::sleep(std::time::Duration::from_secs(3600));
    }
}

/// Parses the `--exec <hash>:<size>` digest (the same shape the REAPI
/// wire vocabulary spells).
fn parse_digest(raw: &str) -> Result<RemoteDigest, RemoteError> {
    let (hash, size) = raw
        .split_once(':')
        .ok_or_else(|| RemoteError::ResponseInvalid {
            detail: format!("--exec is not <hash>:<size>: {raw}"),
        })?;
    let size: u64 = size.parse().map_err(|_| RemoteError::ResponseInvalid {
        detail: format!("--exec size is not a number: {raw}"),
    })?;
    Ok(RemoteDigest {
        hash: hash.to_owned(),
        size,
    })
}
