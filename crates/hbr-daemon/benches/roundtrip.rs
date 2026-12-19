//! HM-56 performance bench: the CLI-to-daemon round trip (the milestone's
//! Performance line: "CLI-to-daemon round trip: record; intent
//! single-digit milliseconds"). The bench drives a REAL daemon over a
//! REAL unix socket — serve loop on a thread, the client half in the
//! harness — and times one full `Status` exchange (connect, handshake,
//! frame write, frame read) as the protocol's latency floor.

use std::time::Duration;

use criterion::{Criterion, criterion_group, criterion_main};

use hbr_daemon::{DaemonConfig, DaemonEnv, serve};

/// The bench fixture: a temp runtime dir, the serve loop on a thread with
/// a long idle budget, the client timing the status round trip.
fn bench_status_round_trip(c: &mut Criterion) {
    let dir = tempfile::tempdir().expect("tempdir");
    let socket_dir = dir.path().join("daemon");
    let config = DaemonConfig {
        socket_dir: socket_dir.clone(),
        idle: Duration::from_secs(3600),
        protocol_version: hbr_daemon::PROTO_VERSION,
        memory_cap_bytes: 64 * 1024 * 1024,
    };
    let serve_config = config.clone();
    let server = std::thread::spawn(move || {
        let _ = serve(DaemonEnv::default(), &serve_config);
    });
    let socket_path = socket_dir.join("daemon.sock");
    // Wait for the socket to become CONNECTABLE (existence alone is not
    // the signal — the first connect is the server's own warm-up), then
    // time the round trips.
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        if std::os::unix::net::UnixStream::connect(&socket_path).is_ok() {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the bench daemon never bound its socket"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let env = DaemonEnv::default();
    let socket_dir_for_client = socket_dir.clone();
    let socket_path_for_client = socket_path.clone();
    let mut group = c.benchmark_group("daemon_roundtrip");
    group.sample_size(10);
    group.bench_function("status", |b| {
        b.iter(|| {
            let reply =
                hbr_daemon::client::status(&socket_path_for_client, &socket_dir_for_client, &env)
                    .expect("the status round trip");
            assert!(
                reply["daemon-status-v1"]["pid"].is_u64(),
                "the status document carries the pid"
            );
        });
    });
    group.finish();
    // The bench daemon is a detached thread with a long idle budget: stop
    // it cleanly so the temp dir can go away.
    let _ = hbr_daemon::client::stop(&socket_path, &socket_dir, &env);
    let _ = server.join();
}

criterion_group!(benches, bench_status_round_trip);
criterion_main!(benches);
