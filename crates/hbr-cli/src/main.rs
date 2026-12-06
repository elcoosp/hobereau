//! The `hobereau` binary: parses the §7 surface, runs the command
//! pipeline and maps the result to the §7 exit codes (0 ok, 1 failure,
//! 2 usage).

fn main() {
    let argv: Vec<String> = std::env::args().collect();
    let owned: Vec<&str> = argv.iter().map(String::as_str).collect();
    let code = hbr_cli::cli::run_argv(&owned, None, None).unwrap_or_else(|error| {
        eprintln!("{}", error.diagnostic().message());
        error.exit_code()
    });
    std::process::exit(code);
}
