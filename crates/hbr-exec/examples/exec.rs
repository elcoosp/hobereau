//! HM-07 runnable demo of the `ToolDriver` seam: a scripted fake run, a
//! real spawn through the `EnvPolicy` whitelist, a timeout group kill, and a
//! deterministic recording. Runnable on Linux (and any Unix) without any
//! Apple tool: every child is `/bin/sh`.

use std::sync::Arc;
use std::time::Duration;

use hbr_diag::Diagnostic;
use hbr_exec::{
    EnvPolicy, OutputLimits, RealDriver, RecordingDriver, ToolDriver, ToolRequest, ToolResponse,
};

/// The scripted fake: two steps, the second creates a file under the
/// request cwd (the T2 pattern downstream crates use through hbr-fixtures'
/// `FakeDriver`).
struct DemoFake {
    steps: Vec<(Vec<String>, ToolResponse)>,
}

impl ToolDriver for DemoFake {
    fn run(&self, req: &ToolRequest) -> Result<ToolResponse, Diagnostic> {
        let matched = self
            .steps
            .iter()
            .find(|(pattern, _)| pattern.iter().zip(req.argv.iter()).all(|(e, a)| e == a));
        match matched {
            Some((_, response)) => Ok(response.clone()),
            None => Err(Diagnostic::new(
                hbr_diag::Code::new(hbr_diag::codes::EXEC_INVALID_REQUEST),
                format!("the demo fake has no step for: {}", req.argv.join(" ")),
                "add a scripted step matching the invocation argv prefix",
            )),
        }
    }
}

fn main() {
    // 1. A real spawn: the child environment is exactly the EnvPolicy
    //    whitelist (HM-07 A3), captured with caps and a spill directory.
    let scratch = std::env::temp_dir().join("hbr-exec-example");
    std::fs::create_dir_all(&scratch).expect("scratch dir");
    let spill = scratch.join("spill");
    let policy = EnvPolicy::builder()
        .path_entries(["/usr/bin", "/bin"])
        .tmp_dir(scratch.join("tmp"))
        .build();
    let driver = RealDriver::new();
    let request = ToolRequest {
        argv: ["/bin/sh", "-c", "printf hello-from-the-seam"]
            .iter()
            .map(ToString::to_string)
            .collect(),
        env: policy.env().clone(),
        cwd: scratch.clone(),
        limits: OutputLimits::capped(8, spill.clone()),
        tag: "example-capture".to_owned(),
        ..Default::default()
    };
    let response = driver.run(&request).expect("sh runs");
    println!(
        "real spawn: exit={} stdout={:?} (8 bytes kept; the rest spilled to {})",
        response.exit,
        String::from_utf8_lossy(&response.stdout),
        spill.join("example-capture.stdout").display(),
    );

    // 2. A timeout: the child is killed together with its whole process
    //    group and the call returns the typed HBR-1009 diagnostic (A2).
    let request = ToolRequest {
        argv: ["/bin/sh", "-c", "sleep 30"]
            .iter()
            .map(ToString::to_string)
            .collect(),
        env: policy.env().clone(),
        cwd: scratch.clone(),
        timeout: Some(Duration::from_millis(150)),
        tag: "example-timeout".to_owned(),
        ..Default::default()
    };
    let error = driver.run(&request).expect_err("the child hangs");
    println!("timeout: {} — {}", error.code(), error.message());

    // 3. The deterministic recording (A4): identical request sequences
    //    render byte-identical NDJSON logs; no wall-clock field exists.
    let fake = Arc::new(DemoFake {
        steps: vec![(
            vec!["swiftc".to_owned()],
            ToolResponse {
                exit: 0,
                stdout: b"compiled\n".to_vec(),
                ..Default::default()
            },
        )],
    });
    let recording = RecordingDriver::new(Arc::clone(&fake) as Arc<dyn ToolDriver>, scratch.clone());
    let request = ToolRequest {
        argv: vec!["swiftc".to_owned(), "main.swift".to_owned()],
        env: EnvPolicy::builder()
            .path_entries(["/usr/bin", "/bin"])
            .tmp_dir(scratch.join("tmp"))
            .build()
            .env()
            .clone(),
        cwd: scratch.clone(),
        tag: "compile".to_owned(),
        ..Default::default()
    };
    let _ = recording.run(&request).expect("the scripted step matches");
    println!("recording (deterministic NDJSON):\n{}", recording.render());
}
