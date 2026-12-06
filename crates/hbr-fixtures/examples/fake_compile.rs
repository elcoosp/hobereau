//! HM-05 demo: a scripted multi-tool compile driven entirely by
//! [`FakeDriver`] — zero real tool invocations (docs/ARCHITECTURE.md §12,
//! HM-05 A2).
//!
//! Run: `cargo run -p hbr-fixtures --example fake_compile`

use std::path::PathBuf;

use hbr_fixtures::{FakeDriver, ScriptStep, ToolDriver, ToolRequest, ToolResponse, macho_object};

fn main() {
    let worktree = PathBuf::from("/tmp/hbr-fixtures-fake_compile");
    std::fs::create_dir_all(worktree.join("build")).expect("build dir is creatable");

    // The scripted "compile": swiftc lowers Swift to an object, clang
    // compiles the C shim, ld links both. Every response byte is recorded
    // in the script; the object file contents come from the deterministic
    // Mach-O builder.
    let object = macho_object(b"; deterministic __text payload for the demo\n")
        .expect("fixture object builds");
    let driver = FakeDriver::new(vec![
        ScriptStep::new(
            &["swiftc", "-module-name", "App"],
            ToolResponse {
                exit: 0,
                stdout: b"Compile SwiftModule normal arm64 App\n".to_vec(),
                stderr: Vec::new(),

                ..Default::default()
            },
        )
        .creates("build/App.o", object.clone()),
        ScriptStep::new(
            &["clang", "-c", "shim.c"],
            ToolResponse {
                exit: 0,
                stdout: Vec::new(),
                stderr: b"clang: note: scripted shim compile\n".to_vec(),

                ..Default::default()
            },
        )
        .creates("build/shim.o", object.clone()),
        ScriptStep::new(
            &["ld", "-o", "build/App"],
            ToolResponse {
                exit: 0,
                stdout: Vec::new(),
                stderr: Vec::new(),

                ..Default::default()
            },
        )
        .creates("build/App", object),
    ]);

    let invocations = [
        vec![
            "swiftc",
            "-module-name",
            "App",
            "-emit-object",
            "src/App.swift",
        ],
        vec!["clang", "-c", "shim.c", "-o", "build/shim.o"],
        vec!["ld", "-o", "build/App", "build/App.o", "build/shim.o"],
    ];
    for argv in &invocations {
        let request = ToolRequest {
            argv: argv.iter().map(ToString::to_string).collect(),
            env: [("LANG".to_string(), "C".to_string())]
                .into_iter()
                .collect(),
            cwd: worktree.clone(),

            ..Default::default()
        };
        let response = driver.run(&request).expect("scripted step matches");
        println!("$ {}", argv.join(" "));
        println!(
            "  exit={} stdout={:?}",
            response.exit,
            String::from_utf8_lossy(&response.stdout).trim()
        );
    }

    println!(
        "\ninvocation log: {} calls, 0 real tools spawned",
        driver.invocations().len()
    );
    for created in ["build/App.o", "build/shim.o", "build/App"] {
        let bytes = std::fs::read(worktree.join(created)).expect("scripted file exists");
        println!(
            "  {created}: {} bytes (deterministic fixture bytes)",
            bytes.len()
        );
    }
    println!("\nno swiftc/clang/ld binary was invoked: all responses are scripted (HM-08 A2)");
}
