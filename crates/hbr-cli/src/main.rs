//! The `hobereau` binary: parses the §7 surface, runs the command
//! pipeline and maps the result to the §7 exit codes (0 ok, 1 failure,
//! 2 usage).

fn main() {
    // HM-124 A2: a panic in any command writes the crash report (the
    // backtrace and the last 200 journal events) and prints the
    // internal-error diagnostic before the unwind ends the process. The
    // report dir is the working directory the invocation ran in; the
    // events ride the newest recorded journal when the cache has one.
    let _handler = hbr_cli::support::install_crash_handler(
        &std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from(".")),
        hbr_cli::support::latest_journal().as_deref(),
    );
    let argv: Vec<String> = std::env::args().collect();
    let owned: Vec<&str> = argv.iter().map(String::as_str).collect();
    let code = hbr_cli::cli::run_argv(&owned, None, None).unwrap_or_else(|error| {
        eprintln!("{}", error.diagnostic().message());
        error.exit_code()
    });
    std::process::exit(code);
}
