//! The HM-56 runnable demo (`examples/daemon_roundtrip.rs`): start the
//! daemon serve loop (a real unix socket in a temp runtime dir, the same
//! protocol v1 the CLI speaks), run the client half's `status` → `logs` →
//! `stop` round trips over it and print the measured CLI-to-daemon round
//! trip (the milestone's Performance line: "CLI-to-daemon round trip:
//! record; intent single-digit milliseconds").
//!
//! Run with `cargo run -p hbr-daemon --example daemon_roundtrip`.

use std::time::{Duration, Instant};

use hbr_daemon::{DaemonConfig, DaemonEnv, serve};

fn main() {
    let dir = std::env::temp_dir().join(format!(
        "hbr-daemon-example-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("the clock is after the epoch")
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).expect("the example runtime dir is created");
    let socket_dir = dir.join("daemon");
    let config = DaemonConfig {
        socket_dir: socket_dir.clone(),
        idle: Duration::from_secs(60),
        protocol_version: hbr_daemon::PROTO_VERSION,
        memory_cap_bytes: 64 * 1024 * 1024,
    };
    // The serve loop on a thread is the demo's stand-in for the
    // auto-spawned `hobereaud` process: same code path, same socket, same
    // protocol (the auto-spawn itself is exercised end to end by the
    // `hbr-cli` A1 pins over the real binary).
    let server = std::thread::spawn({
        let config = config.clone();
        move || serve(DaemonEnv::default(), &config)
    });
    let socket_path = socket_dir.join("daemon.sock");
    let deadline = Instant::now() + Duration::from_secs(10);
    while !socket_path.exists() {
        assert!(
            Instant::now() < deadline,
            "the example daemon never started"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let env = DaemonEnv::default();

    // Round trip 1: status (the connect + handshake + frame exchange the
    // benchmark times).
    let started = Instant::now();
    let status =
        hbr_daemon::client::status(&socket_path, &socket_dir, &env).expect("the status round trip");
    let status_ms = started.elapsed().as_millis();
    println!("status round trip: {status_ms} ms");
    println!(
        "  proto v{} pid {} uptime {} ms, cap {} bytes",
        status["daemon-status-v1"]["proto_version"],
        status["daemon-status-v1"]["pid"],
        status["daemon-status-v1"]["uptime_ms"],
        status["daemon-status-v1"]["cap_bytes"]
    );

    // Round trip 2: the lifecycle log ring.
    let logs =
        hbr_daemon::client::logs(&socket_path, &socket_dir, &env, 10).expect("the logs round trip");
    println!("logs round trip: {} lines", logs.len());
    for line in logs.iter().take(3) {
        println!("  {line}");
    }

    // Round trip 3: the clean stop (no stale socket or lock afterwards).
    let started = Instant::now();
    hbr_daemon::client::stop(&socket_path, &socket_dir, &env).expect("the stop round trip");
    let stop_ms = started.elapsed().as_millis();
    let _ = server.join();
    println!("stop round trip: {stop_ms} ms");
    println!(
        "runtime dir left clean: socket={} lock={}",
        !socket_path.exists(),
        !socket_dir.join("lock").exists()
    );
    let _ = std::fs::remove_dir_all(&dir);
}
