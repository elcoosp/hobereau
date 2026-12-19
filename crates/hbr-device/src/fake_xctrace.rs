//! The scripted fake xctrace (HM-95's T2 `FakeDriver`): a
//! [`hbr_exec::ToolDriver`] implementation that models the real
//! tool's observable behavior — `list templates` replays the canned
//! listing, `record` and `export` return their canned bodies, every
//! invocation lands in the argv journal the pins assert on — with
//! per-verb fault injection (the next call exits non-zero once) and
//! per-verb spawn refusals (the next call cannot run at all, the
//! missing-instrument path). Every response is deterministic: no
//! wall clock, no pids, no durations.

use std::collections::BTreeMap;
use std::sync::Mutex;

use hbr_diag::{Code, Diagnostic};
use hbr_exec::{ToolDriver, ToolRequest, ToolResponse};

/// The scripted fake xctrace: canned verb bodies + journals + fault
/// injection (the mutex keeps the shared-reference pins honest — the
/// `ToolDriver` bound is `Send + Sync`).
pub struct FakeXctrace {
    state: Mutex<FakeState>,
}

struct FakeState {
    /// The verb key each canned body/refusal/fault rides.
    templates_stdout: String,
    record_stdout: String,
    export_stdout: String,
    argv: Vec<String>,
    faults: BTreeMap<String, (i32, String)>,
    refusals: BTreeMap<String, String>,
}

/// The invocation's verb key: the subcommand path after `xcrun
/// xctrace` (`record`, `export`, `list templates`).
fn verb_key(argv: &[String]) -> String {
    let mut key = String::new();
    for part in argv.iter().skip(2).take(2) {
        if !key.is_empty() {
            key.push(' ');
        }
        key.push_str(part);
        if part != "list" {
            break;
        }
    }
    key
}

impl FakeXctrace {
    /// Builds the fake from the canned verb bodies (the listing text
    /// `list templates` prints, the stdout `record` returns, the
    /// stdout `export` returns — the recorded-shape bodies the pins
    /// replay).
    #[must_use]
    pub fn new(templates_stdout: &str, record_stdout: &str, export_stdout: &str) -> Self {
        Self {
            state: Mutex::new(FakeState {
                templates_stdout: templates_stdout.to_owned(),
                record_stdout: record_stdout.to_owned(),
                export_stdout: export_stdout.to_owned(),
                argv: Vec::new(),
                faults: BTreeMap::new(),
                refusals: BTreeMap::new(),
            }),
        }
    }

    /// Injects one fault: the next call of `verb` exits `exit` with
    /// `detail` on stderr (the A3 verb-failure injection).
    ///
    /// # Panics
    ///
    /// Panics when the fake's state mutex is poisoned (never in
    /// practice: no closure panics while holding the lock).
    pub fn fail_next(&self, verb: &str, exit: i32, detail: &str) {
        self.state
            .lock()
            .expect("the fake's state lock holds")
            .faults
            .insert(verb.to_owned(), (exit, detail.to_owned()));
    }

    /// Injects one spawn refusal: the next call of `verb` cannot run
    /// at all (the missing-instrument path — the driver surface's
    /// `HBR-1006` spawn diagnostic carries the detail).
    ///
    /// # Panics
    ///
    /// Panics when the fake's state mutex is poisoned (never in
    /// practice: no closure panics while holding the lock).
    pub fn refuse_next(&self, verb: &str, detail: &str) {
        self.state
            .lock()
            .expect("the fake's state lock holds")
            .refusals
            .insert(verb.to_owned(), detail.to_owned());
    }

    /// The argv journal: every invocation's joined argv, in order
    /// (the pins assert the planned argv reached the seam).
    ///
    /// # Panics
    ///
    /// Panics when the fake's state mutex is poisoned (never in
    /// practice: no closure panics while holding the lock).
    #[must_use]
    pub fn argv_lines(&self) -> Vec<String> {
        self.state
            .lock()
            .expect("the fake's state lock holds")
            .argv
            .clone()
    }
}

impl ToolDriver for FakeXctrace {
    fn run(&self, req: &ToolRequest) -> Result<ToolResponse, Diagnostic> {
        let mut state = self.state.lock().expect("the fake's state lock holds");
        state.argv.push(req.argv.join(" "));
        let key = verb_key(&req.argv);
        if let Some(detail) = state.refusals.get(&key) {
            let detail = detail.clone();
            return Err(Diagnostic::new(
                Code::new(hbr_diag::codes::EXEC_SPAWN),
                format!("the xcrun spawn failed: {detail}"),
                "the xcrun spawn rides the sanctioned hbr-exec seam; the refusal is the \
                 missing-instrument path the typed delegation error maps",
            ));
        }
        let fault = state.faults.get(&key).cloned();
        let exit = fault.as_ref().map_or(0, |(exit, _)| *exit);
        let stderr = fault.map_or_else(String::new, |(_, detail)| detail);
        let stdout = match key.as_str() {
            "list templates" => state.templates_stdout.clone(),
            "record" => state.record_stdout.clone(),
            "export" => state.export_stdout.clone(),
            _ => String::new(),
        };
        Ok(ToolResponse {
            exit,
            signal: None,
            stdout: stdout.into_bytes(),
            stderr: stderr.into_bytes(),
            dur: std::time::Duration::ZERO,
            stdout_spill: None,
            stderr_spill: None,
        })
    }
}
