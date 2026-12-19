//! The HM-76 runnable demo: metal shaders compile to `.air` with `-MMD`
//! depfiles and link into `default.metallib` through the metal delegation
//! — the action plan, the documented argv shapes with the MTL_* settings
//! mapping, the depfile-driven header-precise invalidation (edit one
//! header, re-run only the shaders that include it), the per-family
//! cached consult and the typed no-metal-toolchain refusal — on Linux,
//! with a scripted fake driver standing in for metal (the real tool runs
//! on macOS with the Metal toolchain component installed, or through
//! remote execution; the doctor surfaces a missing component with the
//! `xcodebuild -downloadComponent metalToolchain` fix command).
//!
//! Run: `cargo run -p hbr-resources --example metal_plan`

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use hbr_cas::{ActionCache, CasStore};
use hbr_diag::{Code, Diagnostic};
use hbr_resources::{
    CachedMetal, MetalActionKind, MetalCompileOptions, ResourceCache, ResourceError,
    compile_metal_shaders, compile_metal_shaders_cached, metal_actions,
};
use hbr_toolchain::{ToolDriver, ToolRequest, ToolResponse};

/// The demo shader fixtures: one header shared by Main only, one private
/// to Kernel — the invalidation demo edits the shared header.
const MAIN_METAL: &str =
    "#include \"Common.h\"\nfragment float4 main_shader() { return float4(1.0); }\n";
const KERNEL_METAL: &str = "#include \"Kernel.h\"\nkernel void kernel_shader() {}\n";
const COMMON_H: &str = "float4 tint();\n";
const KERNEL_H: &str = "void tint();\n";

/// The fake compiled `.air` bytes.
const FAKE_AIR: &[u8] = b"AIR-FIXTURE (the real metal writes Apple Intermediate Representation)\n";

/// The fake linked metallib bytes.
const FAKE_METALLIB: &[u8] = b"METALLIB-FIXTURE (the real metal writes a shader library)\n";

/// A host without the metal tool: the seam refuses with the `HBR-1006`
/// spawn failure, exactly what the real driver emits when the Metal
/// toolchain component is absent.
struct NoMetal;

impl ToolDriver for NoMetal {
    fn run(&self, _req: &ToolRequest) -> Result<ToolResponse, Diagnostic> {
        Err(Diagnostic::new(
            Code::new(hbr_diag::codes::EXEC_SPAWN),
            "metal could not be spawned: No such file or directory (os error 2)",
            "probe the toolchain so metal resolves before the compile consult",
        ))
    }
}

/// The scripted metal fake: matches the planned argv (the tool name
/// first), writes the `.air` intermediate, the `-MF` depfile with the
/// shader's real includes and the linked library — the Linux stand-in for
/// the real tool.
struct ScriptedMetal {
    root: PathBuf,
    invocations: Mutex<Vec<String>>,
}

impl ScriptedMetal {
    fn new(root: PathBuf) -> Self {
        Self {
            root,
            invocations: Mutex::new(Vec::new()),
        }
    }

    fn argv_log(&self) -> Vec<String> {
        self.invocations
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// The depfile the compile writes: the `.air` target (the compile's
    /// `-o` destination) and the shader's includes (the GCC `-MMD` shape
    /// the invalidation parses).
    fn depfile_bytes(&self, air_target: &Path, input: &str) -> Vec<u8> {
        let includes = match Path::new(input).file_name().and_then(|name| name.to_str()) {
            Some("Main.metal") => vec!["Common.h"],
            _ => vec!["Kernel.h"],
        };
        let mut text = format!("{}: \\\n", air_target.display());
        for (index, include) in includes.iter().enumerate() {
            let separator = if index + 1 == includes.len() {
                ""
            } else {
                " \\"
            };
            let _ = std::fmt::Write::write_fmt(
                &mut text,
                format_args!(
                    "  {}{}\n",
                    self.root.join("Resources/Shaders").join(include).display(),
                    separator
                ),
            );
        }
        text.into_bytes()
    }
}

impl ToolDriver for ScriptedMetal {
    fn run(&self, req: &ToolRequest) -> Result<ToolResponse, Diagnostic> {
        self.invocations
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(req.argv.join(" "));
        if req.argv.first().map(String::as_str) != Some("metal") {
            return Err(Diagnostic::new(
                Code::new(hbr_diag::codes::EXEC_INVALID_REQUEST),
                "the scripted fake drives metal only",
                "keep the delegation on the documented argv shape",
            ));
        }
        // The compile outputs: the `.air` intermediate (the argv's `-o`
        // target names the exact path) and the `-MF` depfile.
        if req.argv.iter().any(|s| s == "-c") {
            let output_at = req
                .argv
                .iter()
                .position(|s| s == "-o")
                .expect("the compile carries -o");
            let target = PathBuf::from(&req.argv[output_at + 1]);
            std::fs::create_dir_all(target.parent().expect("the output parent"))
                .expect("the output dir is creatable");
            std::fs::write(&target, FAKE_AIR).expect("the fake output is written");
            let mf_at = req
                .argv
                .iter()
                .position(|s| s == "-MF")
                .expect("the compile carries -MF");
            let depfile = PathBuf::from(&req.argv[mf_at + 1]);
            std::fs::create_dir_all(depfile.parent().expect("the depfile parent"))
                .expect("the depfile dir is creatable");
            let input = req.argv.last().expect("the compile ends with the input");
            let bytes = self.depfile_bytes(&target, input);
            std::fs::write(depfile, bytes).expect("the depfile is written");
        } else {
            // The link output: the library at the bundle root (the argv's
            // `-o` target).
            let output_at = req
                .argv
                .iter()
                .position(|s| s == "-o")
                .expect("the link carries -o");
            let target = PathBuf::from(&req.argv[output_at + 1]);
            std::fs::create_dir_all(target.parent().expect("the output parent"))
                .expect("the output dir is creatable");
            std::fs::write(target, FAKE_METALLIB).expect("the fake link output is written");
        }
        Ok(ToolResponse::plain(0, Vec::new(), Vec::new()))
    }
}

fn main() {
    let root = std::env::temp_dir().join(format!("hbr-metal-plan-{}", std::process::id()));
    std::fs::create_dir_all(&root).expect("the scratch root is creatable");
    println!("root: {}", root.display());

    // The fixtures: two shaders, each with its own header.
    std::fs::create_dir_all(root.join("Resources/Shaders")).expect("the shader dir is creatable");
    std::fs::write(root.join("Resources/Shaders/Main.metal"), MAIN_METAL)
        .expect("the shader is written");
    std::fs::write(root.join("Resources/Shaders/Kernel.metal"), KERNEL_METAL)
        .expect("the shader is written");
    std::fs::write(root.join("Resources/Shaders/Common.h"), COMMON_H)
        .expect("the header is written");
    std::fs::write(root.join("Resources/Shaders/Kernel.h"), KERNEL_H)
        .expect("the header is written");

    // The options: the MTL_* mapping the golden pins.
    let options = MetalCompileOptions::new("demo-metal-fingerprint")
        .expect("the options validate")
        .with_language_version("metal3.1")
        .with_fast_math()
        .with_debug_info(hbr_resources::MetalDebugInfo::LineTablesOnly)
        .with_define("SHADER_VERSION", "2");

    // The action plan (A1): two compiles and the target's one link.
    let inputs = vec![
        "Resources/Shaders/Main.metal".to_owned(),
        "Resources/Shaders/Kernel.metal".to_owned(),
    ];
    let actions = metal_actions(&root, &inputs, &root.join("build/resources"), &options)
        .expect("the plan builds");
    for action in &actions {
        println!(
            "{} {} -> {}",
            match action.kind {
                MetalActionKind::Compile => "compile",
                MetalActionKind::Link => "link   ",
            },
            action.inputs.join(","),
            action.output
        );
    }

    // The consult: misses run every action through the seam; the warm-up
    // consult keys the compiles on their discovered headers; the stable
    // consult is a full hit (zero invocations); editing one header
    // re-runs only the shaders that include it (A1).
    let cache_dir = root.join(".hbr/cache");
    let handles = ResourceCache {
        store: &CasStore::open(&cache_dir).expect("the store opens"),
        cache: &ActionCache::open(&cache_dir).expect("the cache opens"),
    };
    let raw_env = BTreeMap::from([("PATH".to_owned(), "/usr/bin:/bin".to_owned())]);
    let driver = ScriptedMetal::new(root.clone());

    let first = consult(&driver, &root, &inputs, &options, &raw_env, &handles);
    println!(
        "first consult: hit={} files={} ({} invocation(s))",
        first.hit,
        first.output.files.join(", "),
        driver.argv_log().len()
    );
    for (shader, headers) in &first.output.headers {
        println!("  {shader} includes: {}", headers.join(", "));
    }

    let warmed = consult(&driver, &root, &inputs, &options, &raw_env, &handles);
    println!(
        "warm-up consult: hit={} (the compiles key on the discovered headers now; \
         {} invocation(s) total)",
        warmed.hit,
        driver.argv_log().len()
    );
    let stable = consult(&driver, &root, &inputs, &options, &raw_env, &handles);
    println!(
        "stable consult: hit={} ({} invocation(s) total — a full hit never invokes)",
        stable.hit,
        driver.argv_log().len()
    );

    // Edit the shared header: only Main.metal re-runs (A1's
    // header-precise invalidation).
    let common = root.join("Resources/Shaders/Common.h");
    let mut edited = std::fs::read(&common).expect("the header reads");
    edited.push(b'\n');
    std::fs::write(&common, &edited).expect("the header is edited");
    let runs_before = driver.argv_log().len();
    let after_edit = consult(&driver, &root, &inputs, &options, &raw_env, &handles);
    println!(
        "after the header edit: hit={} ({} action(s) re-ran: only the dependent shader's \
         compile; the link and the untouched shader hit)",
        after_edit.hit,
        driver.argv_log().len() - runs_before,
    );

    // A host without the Metal toolchain component: the typed refusal
    // (never a silent skip) — the build half of A2; the doctor half rides
    // the `hbr-toolchain` `metal` check (ADR-0025).
    print_no_metal_refusal(&root, &inputs, &options, &raw_env);

    // Clean the scratch root so re-runs start fresh.
    let _ = std::fs::remove_dir_all(root);
}

/// The no-metal refusal demo: the typed `HBR-1327` build diagnostic with
/// its component-install remediation.
fn print_no_metal_refusal(
    root: &Path,
    inputs: &[String],
    options: &MetalCompileOptions,
    raw_env: &BTreeMap<String, String>,
) {
    let missing = compile_metal_shaders(
        &NoMetal,
        root,
        inputs,
        &root.join("build/absent"),
        options,
        raw_env,
    )
    .expect_err("a host without metal refuses");
    let ResourceError::MetalToolUnavailable { tool, .. } = &missing else {
        panic!("expected MetalToolUnavailable, got {missing:?}");
    };
    let diagnostic = missing.diagnostic();
    println!("no metal: tool={tool} code=HBR-{}", diagnostic.code().raw());
    println!("  {}", diagnostic.message());
    println!("  remediation: {}", diagnostic.remediation());
}

/// One cached consult with the accumulated invocation log.
fn consult(
    driver: &ScriptedMetal,
    root: &Path,
    inputs: &[String],
    options: &MetalCompileOptions,
    raw_env: &BTreeMap<String, String>,
    handles: &ResourceCache<'_>,
) -> CachedMetal {
    match compile_metal_shaders_cached(
        driver,
        root,
        inputs,
        &root.join("build/resources"),
        options,
        raw_env,
        handles,
    ) {
        Ok(cached) => cached,
        Err(error) => panic!("the demo consult failed: {error:?}"),
    }
}
