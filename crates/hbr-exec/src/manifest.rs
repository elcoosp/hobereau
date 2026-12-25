//! The llbuild build-manifest ingestion (HM-40, ADR-0018): the recorded
//! tool invocations of an Apple build, read from the build description
//! bundle the XCBuild/Swift Build engine persists
//! (`XCBuildData/<signature>.xcbuilddata/manifest.json`, the JSON-encoded
//! llbuild build-system file).
//!
//! ADR-0018 decision 1: the llbuild manifest is the argv-oracle capture
//! source — every `tool = "shell"` command's `args` array is the recorded
//! tool argv, `description` is the human task label, `working-directory`
//! the spawn directory — and the grammar is the documented llbuild
//! build-system file format (swift-llbuild `docs/buildsystem.rst`; the
//! swift-build writer cites it verbatim). Non-shell commands (`phony`,
//! `mkdir`, `symlink`, custom llbuild tools) carry no external tool argv
//! and are skipped, never recorded.
//!
//! Failure mapping (P2: never silently skip): a document without a
//! `commands` section, a `shell` command without a non-empty string
//! `args` array, or a non-JSON document is
//! [`ExecError::ManifestInvalid`] (`HBR-1012`) — a manifest-shaped file
//! that yields no invocations is an error, never an empty capture.

use serde_json::Value;

use crate::error::ExecError;

/// One recorded tool invocation: the TU it compiles, the tool it ran and
/// the argv it ran with, verbatim (normalization happens at diff time,
/// never at capture time — ADR-0018 decision 5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestInvocation {
    /// The translation unit the invocation belongs to: the
    /// `-module-name` value when the argv carries one, else the
    /// command's `description` label, else the llbuild command id.
    pub tu: String,
    /// The tool the invocation ran (`args[0]`'s basename — the recorded
    /// path is absolute, the oracle joins on the bare tool name).
    pub tool: String,
    /// The recorded argv, verbatim (`args[0]` is the tool path).
    pub argv: Vec<String>,
    /// The recorded spawn directory, verbatim (`working-directory`).
    pub working_directory: Option<String>,
    /// The recorded human task label (`description`).
    pub description: Option<String>,
}

/// Parses the JSON-encoded llbuild build manifest text into the recorded
/// tool invocations, in command-key order (the writer emits them sorted;
/// a foreign order is kept verbatim — the recording stays the raw
/// evidence).
///
/// # Errors
///
/// [`ExecError::ManifestInvalid`] for a non-JSON document, a missing
/// `commands` section, or a `shell` command whose `args` is missing, not
/// an array of strings, or empty.
pub fn parse_llbuild_manifest(text: &str) -> Result<Vec<ManifestInvocation>, ExecError> {
    let invalid = |detail: String| Err(ExecError::ManifestInvalid { detail });
    let document: Value = match serde_json::from_str(text) {
        Ok(document) => document,
        Err(detail) => {
            return invalid(format!("the build manifest is not valid JSON: {detail}"));
        }
    };
    let Some(commands) = document.get("commands").and_then(Value::as_object) else {
        return invalid(String::from(
            "the build manifest carries no commands section (fail closed)",
        ));
    };
    let mut invocations = Vec::new();
    for (id, command) in commands {
        let Some(tool) = command.get("tool").and_then(Value::as_str) else {
            // The grammar allows commands without an explicit tool only
            // as far as llbuild does; a command with no tool field is not
            // a subprocess definition — skip it with the others.
            continue;
        };
        if tool != "shell" {
            // `phony`, `mkdir`, `symlink` and the custom llbuild tools
            // carry no external tool argv (ADR-0018): skipped.
            continue;
        }
        let Some(recorded) = command.get("args").and_then(Value::as_array) else {
            return invalid(format!("the shell command {id} carries no args array"));
        };
        let mut argv = Vec::with_capacity(recorded.len());
        for entry in recorded {
            let Some(arg) = entry.as_str() else {
                return invalid(format!(
                    "the shell command {id} carries a non-string args entry"
                ));
            };
            argv.push(String::from(arg));
        }
        if argv.is_empty() {
            return invalid(format!(
                "the shell command {id} carries an empty args array"
            ));
        }
        let working_directory = command
            .get("working-directory")
            .and_then(Value::as_str)
            .map(String::from);
        let description = command
            .get("description")
            .and_then(Value::as_str)
            .map(String::from);
        let tu = tu_of(&argv, description.as_deref()).unwrap_or_else(|| id.clone());
        let tool = argv[0]
            .rsplit('/')
            .next()
            .unwrap_or(argv[0].as_str())
            .to_owned();
        invocations.push(ManifestInvocation {
            tu,
            tool,
            argv,
            working_directory,
            description,
        });
    }
    Ok(invocations)
}

/// The TU identity of one invocation: the `-module-name` value (either
/// spelling), else the `description` label, else the caller's command-id
/// fallback.
fn tu_of(argv: &[String], description: Option<&str>) -> Option<String> {
    let mut index = 0;
    while index < argv.len() {
        let arg = argv[index].as_str();
        if let Some(value) = arg.strip_prefix("-module-name=") {
            return Some(value.to_owned());
        }
        if arg == "-module-name" {
            return argv.get(index + 1).cloned();
        }
        index += 1;
    }
    description.map(String::from)
}

/// Parses the Swift-driver invocations recorded in the `XCBuild` task store
/// (`task-store.msgpack`, the `MessagePack` file the build description
/// bundle carries beside `manifest.json`).
///
/// On Xcode 26.4 the persisted llbuild manifest serialises Swift
/// compilations as `tool = "swift-driver-compilation"` with no `args`
/// array, so the driver command line lives only in the task store: each
/// `["builtin-SwiftDriver", "--", "<swiftc>", ...]` string array is the
/// argv the build ran. The returned [`ManifestInvocation`]s keep that
/// argv verbatim starting at the `swiftc` path, identify the TU through
/// `-module-name` and the spawn directory through `-working-directory`.
/// A task store without a `SwiftDriver` record yields no invocations (the
/// caller falls back to the manifest's shell commands).
///
/// # Errors
///
/// [`ExecError::ManifestInvalid`] for a truncated or invalid `MessagePack`
/// document.
pub fn parse_task_store_invocations(bytes: &[u8]) -> Result<Vec<ManifestInvocation>, ExecError> {
    // The task store is a concatenated MessagePack stream (the task
    // records followed by the other persisted state): decode every
    // document until the payload is consumed.
    let mut reader = MsgpackReader { bytes, offset: 0 };
    let mut invocations = Vec::new();
    while reader.offset < bytes.len() {
        let value = reader
            .value()
            .map_err(|detail| ExecError::ManifestInvalid {
                detail: format!("the task store is not valid MessagePack: {detail}"),
            })?;
        collect_swift_driver(&value, &mut invocations);
    }
    Ok(invocations)
}

/// The leading token of the task-store `SwiftDriver` record.
const SWIFT_DRIVER_MARKER: &str = "builtin-SwiftDriver";

/// The minimal `MessagePack` value model the task-store walk needs (the
/// document is a nested record array; string arrays carry the argv).
#[derive(Debug)]
enum Msgpack {
    Scalar,
    Text(String),
    Binary,
    Ext,
    Array(Vec<Self>),
    Map(Vec<(Self, Self)>),
}

/// The cursor over a `MessagePack` byte slice.
struct MsgpackReader<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl MsgpackReader<'_> {
    /// Takes the next `count` bytes or reports a truncation.
    fn take(&mut self, count: usize) -> Result<&[u8], String> {
        let end = self
            .offset
            .checked_add(count)
            .ok_or_else(|| format!("MessagePack length overflow at offset {}", self.offset))?;
        if end > self.bytes.len() {
            return Err(format!("truncated MessagePack at offset {}", self.offset));
        }
        let slice = &self.bytes[self.offset..end];
        self.offset = end;
        Ok(slice)
    }

    /// Reads the next byte.
    fn byte(&mut self) -> Result<u8, String> {
        self.take(1).map(|slice| slice[0])
    }

    /// Reads a big-endian unsigned integer of `count` bytes.
    fn unsigned(&mut self, count: usize) -> Result<u64, String> {
        let mut value = 0_u64;
        for byte in self.take(count)? {
            value = (value << 8) | u64::from(*byte);
        }
        Ok(value)
    }

    /// Reads a big-endian unsigned integer and narrows it to `usize`.
    fn length(&mut self, count: usize) -> Result<usize, String> {
        let value = self.unsigned(count)?;
        usize::try_from(value)
            .map_err(|_| format!("MessagePack length {value} does not fit this host"))
    }

    /// Reads a big-endian two's-complement signed integer of `count` bytes.
    fn signed(&mut self, count: usize) -> Result<i64, String> {
        let unsigned = self.unsigned(count)?;
        let bits = count * 8;
        let shift = 64 - bits;
        Ok(((unsigned << shift).cast_signed()) >> shift)
    }

    /// Reads an IEEE float of `count` bytes.
    fn float(&mut self, count: usize) -> Result<f64, String> {
        let bytes = self.take(count)?;
        if count == 4 {
            let raw: [u8; 4] = bytes
                .try_into()
                .map_err(|_| String::from("truncated MessagePack float32"))?;
            return Ok(f64::from(f32::from_be_bytes(raw)));
        }
        let raw: [u8; 8] = bytes
            .try_into()
            .map_err(|_| String::from("truncated MessagePack float64"))?;
        Ok(f64::from_be_bytes(raw))
    }

    /// Reads a UTF-8 string payload.
    fn text(&mut self, length: usize) -> Result<String, String> {
        let bytes = self.take(length)?;
        String::from_utf8(bytes.to_vec())
            .map_err(|error| format!("non-UTF-8 MessagePack string: {error}"))
    }

    /// Reads an array payload.
    fn array(&mut self, length: usize) -> Result<Msgpack, String> {
        let mut items = Vec::with_capacity(length.min(1024));
        for _ in 0..length {
            items.push(self.value()?);
        }
        Ok(Msgpack::Array(items))
    }

    /// Reads a map payload (key and value are both decoded to keep the
    /// cursor aligned; the walk descends the values).
    fn map(&mut self, length: usize) -> Result<Msgpack, String> {
        let mut entries = Vec::with_capacity(length.min(1024));
        for _ in 0..length {
            let key = self.value()?;
            let value = self.value()?;
            entries.push((key, value));
        }
        Ok(Msgpack::Map(entries))
    }

    /// Decodes the next `MessagePack` value.
    fn value(&mut self) -> Result<Msgpack, String> {
        let prefix = self.byte()?;
        match prefix {
            0x00..=0x7f | 0xc0 | 0xc2 | 0xc3 | 0xe0..=0xff => Ok(Msgpack::Scalar),
            0x80..=0x8f => self.map(usize::from(prefix & 0x0f)),
            0x90..=0x9f => self.array(usize::from(prefix & 0x0f)),
            0xa0..=0xbf => Ok(Msgpack::Text(self.text(usize::from(prefix & 0x1f))?)),
            0xc4..=0xc6 => {
                let width = match prefix {
                    0xc4 => 1,
                    0xc5 => 2,
                    _ => 4,
                };
                let length = self.length(width)?;
                self.take(length)?;
                Ok(Msgpack::Binary)
            }
            0xc7..=0xc9 => {
                let width = match prefix {
                    0xc7 => 1,
                    0xc8 => 2,
                    _ => 4,
                };
                let length = self.length(width)?;
                self.byte()?;
                self.take(length)?;
                Ok(Msgpack::Ext)
            }
            0xca => {
                self.float(4)?;
                Ok(Msgpack::Scalar)
            }
            0xcb => {
                self.float(8)?;
                Ok(Msgpack::Scalar)
            }
            0xcc..=0xcf => {
                let width = match prefix {
                    0xcc => 1,
                    0xcd => 2,
                    0xce => 4,
                    _ => 8,
                };
                self.unsigned(width)?;
                Ok(Msgpack::Scalar)
            }
            0xd0..=0xd3 => {
                let width = match prefix {
                    0xd0 => 1,
                    0xd1 => 2,
                    0xd2 => 4,
                    _ => 8,
                };
                self.signed(width)?;
                Ok(Msgpack::Scalar)
            }
            0xd4..=0xd8 => {
                let width = match prefix {
                    0xd4 => 1,
                    0xd5 => 2,
                    0xd6 => 4,
                    0xd7 => 8,
                    _ => 16,
                };
                self.byte()?;
                self.take(width)?;
                Ok(Msgpack::Ext)
            }
            0xd9..=0xdb => {
                let width = match prefix {
                    0xd9 => 1,
                    0xda => 2,
                    _ => 4,
                };
                let length = self.length(width)?;
                Ok(Msgpack::Text(self.text(length)?))
            }
            0xdc | 0xdd => {
                let width = if prefix == 0xdc { 2 } else { 4 };
                let length = self.length(width)?;
                self.array(length)
            }
            0xde | 0xdf => {
                let width = if prefix == 0xde { 2 } else { 4 };
                let length = self.length(width)?;
                self.map(length)
            }
            _ => Err(format!("invalid MessagePack prefix 0x{prefix:02x}")),
        }
    }
}

/// Walks the decoded task store and collects every `SwiftDriver` argv
/// array (`builtin-SwiftDriver -- <swiftc> ...`).
fn collect_swift_driver(value: &Msgpack, output: &mut Vec<ManifestInvocation>) {
    match value {
        Msgpack::Array(items) => {
            if let Some(strings) = string_array(items)
                && let Some(argv) = swift_driver_argv(&strings)
            {
                push_unique(output, task_store_invocation(argv));
            }
            for item in items {
                collect_swift_driver(item, output);
            }
        }
        Msgpack::Map(entries) => {
            for (_, item) in entries {
                collect_swift_driver(item, output);
            }
        }
        _ => {}
    }
}

/// The string array value, when every item is a `MessagePack` string.
fn string_array(items: &[Msgpack]) -> Option<Vec<String>> {
    let mut strings = Vec::with_capacity(items.len());
    for item in items {
        let Msgpack::Text(text) = item else {
            return None;
        };
        strings.push(text.clone());
    }
    Some(strings)
}

/// The recorded tool argv of a `SwiftDriver` task record (the profile
/// prefix and its `--` separator are dropped; the tool path leads).
fn swift_driver_argv(strings: &[String]) -> Option<Vec<String>> {
    if strings.len() < 3 || strings[0] != SWIFT_DRIVER_MARKER || strings[1] != "--" {
        return None;
    }
    Some(strings[2..].to_vec())
}

/// Pushes `invocation` unless an identical record is already recorded
/// (the task stores carry the same driver record twice).
fn push_unique(output: &mut Vec<ManifestInvocation>, invocation: ManifestInvocation) {
    if !output.contains(&invocation) {
        output.push(invocation);
    }
}

/// One recovered `SwiftDriver` invocation: the tool basename, the TU from
/// `-module-name` and the spawn directory from `-working-directory`.
fn task_store_invocation(argv: Vec<String>) -> ManifestInvocation {
    let working_directory = flag_value(&argv, "-working-directory");
    let tool = argv
        .first()
        .map(|path| path.rsplit('/').next().unwrap_or(path).to_owned())
        .unwrap_or_default();
    let tu = tu_of(&argv, None).unwrap_or_else(|| tool.clone());
    ManifestInvocation {
        tu,
        tool,
        argv,
        working_directory,
        description: None,
    }
}

/// The value of `flag` in either the `-flag value` or `-flag=value`
/// spelling.
fn flag_value(argv: &[String], flag: &str) -> Option<String> {
    for (index, arg) in argv.iter().enumerate() {
        if let Some(value) = arg
            .strip_prefix(flag)
            .and_then(|rest| rest.strip_prefix('='))
        {
            return Some(value.to_owned());
        }
        if arg == flag {
            return argv.get(index + 1).cloned();
        }
    }
    None
}
