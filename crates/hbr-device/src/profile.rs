//! The Time Profiler export reader and the speedscope converter
//! (HM-95): `xctrace export` writes the trace's tables as XML — one
//! `<row>` per sample, carrying the sample-time (nanoseconds since
//! the recording's start), the thread (its `tid`, the process
//! reference), the optional weight (often a reference node), and the
//! backtrace. The row shape and the reference-node convention (`ref`
//! attributes pointing back at the originals carrying `id`s) are the
//! documented export shape; the backtrace carries symbolicated
//! `<frame name addr>` elements since Xcode 14.3 and raw
//! `<text-addresses>` before (see
//! `fixtures/device/xctrace-provenance.md` for the field-by-field
//! sources). The conversion emits the speedscope file-format's
//! sampled profiles (one per thread, the root-first stack order the
//! collapsed-stack convention uses, weights in nanoseconds) and the
//! validator is the schema gate (HM-95 A2).
//!
//! Plan pin, quoted verbatim from `milestones/HM-95.md`:
//!
//! > **A2** "A recorded Time Profiler export converts to a valid
//! > speedscope profile with symbolicated frames (golden)."

use std::collections::BTreeMap;

use crate::error::{DeviceError, DeviceResult};

/// The speedscope `$schema` marker (the file-format schema's own
/// URL — the validator refuses anything else).
pub const SPEEDSCOPE_SCHEMA: &str = "https://www.speedscope.app/file-format-schema.json";

/// The exporter tag the conversion stamps (the schema's `exporter`
/// field, the recommended "name" form).
pub const SPEEDSCOPE_EXPORTER: &str = "hobereau";

/// One backtrace frame: the exported symbol name (present in the
/// post-Xcode-14.3 symbolicated rows) and the raw address (present
/// in the pre-14.3 rows, and alongside the name in the symbolicated
/// form).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileFrame {
    /// The frame's symbol name, when the export carried it.
    pub name: Option<String>,
    /// The frame's raw address, when the export carried one.
    pub addr: Option<u64>,
}

/// One Time Profiler sample (one `<row>`): the sample time and the
/// thread it was collected on, plus the backtrace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileSample {
    /// The sample time in nanoseconds (the `sample-time` text;
    /// relative to the recording's start).
    pub time_ns: u64,
    /// The sample's weight in nanoseconds (the row's weight node's
    /// text, or the weight reference resolved through its original),
    /// when the row carried one.
    pub weight_ns: Option<u64>,
    /// The thread id the sample was collected on (the `tid` text).
    pub tid: u32,
    /// The process id the thread belongs to (the process reference
    /// resolved through the original; `0` when the row carries no
    /// process reference).
    pub pid: u32,
    /// The backtrace's frames, innermost (leaf) first — the order
    /// the export writes them.
    pub frames: Vec<ProfileFrame>,
}

/// The parsed Time Profiler table: every row, in export order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TimeProfile {
    /// The table's samples.
    pub samples: Vec<ProfileSample>,
}

/// The dSYM-derived address→symbol table (the HM-48 dSYM action's
/// product): pre-14.3 exports carry only raw addresses, and the map
/// is what symbolication resolves them through.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SymbolMap {
    /// The address→symbol entries, sorted by address (deterministic).
    entries: BTreeMap<u64, String>,
}

impl SymbolMap {
    /// Records one address→symbol entry.
    pub fn insert(&mut self, addr: u64, symbol: String) {
        self.entries.insert(addr, symbol);
    }

    /// Resolves the address, when the map carries it.
    #[must_use]
    pub fn resolve(&self, addr: u64) -> Option<&str> {
        self.entries.get(&addr).map(String::as_str)
    }
}

/// Applies the symbol map over the profile: frames with a name keep
/// it, nameless frames with an address resolve through the map, and
/// an address with no entry stays nameless (the converter renders it
/// as its hex form — honest, never dropped).
pub fn symbolicate(profile: &mut TimeProfile, map: &SymbolMap) {
    for sample in &mut profile.samples {
        for frame in &mut sample.frames {
            if frame.name.is_none()
                && let Some(addr) = frame.addr
                && let Some(symbol) = map.resolve(addr)
            {
                frame.name = Some(symbol.to_owned());
            }
        }
    }
}

// ---------------------------------------------------------------------
// The minimal XML reader: the export shape is a plain XML subset
// (elements, attributes, text, comments; no namespaces, no CDATA, no
// processing instructions beyond the declaration). The reader builds
// the element tree once; the table parser walks it.
// ---------------------------------------------------------------------

/// One element node: its name, attributes, direct text and children.
#[derive(Debug)]
struct Node {
    /// The element's lowercased name.
    name: String,
    /// The element's attributes (names lowercased), in order.
    attrs: Vec<(String, String)>,
    /// The element's direct text content (whitespace-trimmed,
    /// entities decoded), concatenated in document order.
    text: String,
    /// The element's child elements, in document order.
    children: Vec<Node>,
}

impl Node {
    /// The attribute value, when the node carries it.
    fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    /// The direct children carrying the name.
    fn children_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Node> + 'a {
        self.children.iter().filter(move |n| n.name == name)
    }
}

/// The parse failure text (the offset and the reason).
fn unreadable(offset: usize, reason: &str) -> DeviceError {
    DeviceError::TraceExportUnreadable {
        detail: format!("offset {offset}: {reason}"),
    }
}

/// Decodes the XML entities the export writes (`&amp;`, `&lt;`,
/// `&gt;`, `&quot;`, `&apos;` and the `&#N;`/`&#xN;` numeric form);
/// an unknown entity passes through verbatim.
fn decode_entities(text: &str) -> String {
    if !text.contains('&') {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        if let Some(semi) = tail.find(';') {
            let entity = &tail[1..semi];
            let decoded = match entity {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                digits => digits
                    .strip_prefix('#')
                    .and_then(|d| {
                        if let Some(h) = d.strip_prefix('x') {
                            u32::from_str_radix(h, 16).ok()
                        } else {
                            d.parse::<u32>().ok()
                        }
                    })
                    .and_then(char::from_u32),
            };
            if let Some(ch) = decoded {
                out.push(ch);
                rest = &tail[semi + 1..];
            } else {
                out.push('&');
                rest = &tail[1..];
            }
        } else {
            out.push('&');
            rest = &tail[1..];
        }
    }
    out.push_str(rest);
    out
}

/// Builds the element tree: the well-formed document's single root.
/// Text, comments and the declaration fold into their owners; every
/// open tag needs its close tag at the same depth.
fn parse_tree(xml: &str) -> DeviceResult<Node> {
    let bytes = xml.as_bytes();
    let mut i = 0usize;
    // The synthetic root holds the document's top-level nodes.
    let mut stack: Vec<Node> = vec![Node {
        name: String::from("#root"),
        attrs: Vec::new(),
        text: String::new(),
        children: Vec::new(),
    }];
    while i < bytes.len() {
        if bytes[i] == b'<' {
            if xml[i..].starts_with("<!--") {
                i += xml[i..]
                    .find("-->")
                    .ok_or_else(|| unreadable(i, "unterminated comment"))?
                    + 3;
            } else if xml[i..].starts_with("<?") || xml[i..].starts_with("<!") {
                i += xml[i..]
                    .find('>')
                    .ok_or_else(|| unreadable(i, "unterminated declaration"))?
                    + 1;
            } else if xml[i..].starts_with("</") {
                let end = i
                    + xml[i..]
                        .find('>')
                        .ok_or_else(|| unreadable(i, "unterminated close tag"))?
                    + 1;
                let element = stack
                    .pop()
                    .ok_or_else(|| unreadable(i, "a close tag with no open element"))?;
                let parent = stack
                    .last_mut()
                    .ok_or_else(|| unreadable(i, "the document closes its root twice"))?;
                parent.children.push(element);
                i = end;
            } else {
                let end = i
                    + xml[i..]
                        .find('>')
                        .ok_or_else(|| unreadable(i, "unterminated tag"))?
                    + 1;
                let raw = &xml[i + 1..end - 1];
                let self_closing = raw.ends_with('/');
                let raw = raw.strip_suffix('/').unwrap_or(raw);
                let (name, attrs) = parse_tag(raw, i)?;
                let node = Node {
                    name,
                    attrs,
                    text: String::new(),
                    children: Vec::new(),
                };
                i = end;
                if self_closing {
                    let parent = stack
                        .last_mut()
                        .ok_or_else(|| unreadable(i, "the document carries no root"))?;
                    parent.children.push(node);
                } else {
                    stack.push(node);
                }
            }
        } else {
            let stop = xml[i..].find('<').map_or(bytes.len(), |at| i + at);
            let text = decode_entities(&xml[i..stop]).trim().to_owned();
            if !text.is_empty()
                && let Some(top) = stack.last_mut()
            {
                top.text.push_str(&text);
            }
            i = stop.max(i + 1);
        }
    }
    let mut root = stack.pop().ok_or_else(|| unreadable(i, "no root"))?;
    if !stack.is_empty() {
        return Err(unreadable(i, "the document ends with an open element"));
    }
    if root.children.is_empty() {
        return Err(unreadable(0, "the document carries no root element"));
    }
    if root.children.len() == 1 {
        // The single root element becomes the tree's root.
        root = root
            .children
            .pop()
            .ok_or_else(|| unreadable(0, "no root"))?;
    }
    Ok(root)
}

/// Parses one open tag's raw body into the lowercased name and its
/// attributes (`name="value"` pairs; single quotes too).
fn parse_tag(raw: &str, offset: usize) -> DeviceResult<(String, Vec<(String, String)>)> {
    let name = raw
        .split_whitespace()
        .next()
        .ok_or_else(|| unreadable(offset, "the tag carries no name"))?
        .to_lowercase();
    let mut attrs = Vec::new();
    let mut rest = raw[name.len()..].trim_start();
    while !rest.is_empty() {
        let eq = rest
            .find('=')
            .ok_or_else(|| unreadable(offset, "an attribute without a value"))?;
        let attr = rest[..eq].trim_end().to_lowercase();
        let after = rest[eq + 1..].trim_start();
        let quote = after
            .chars()
            .next()
            .filter(|c| *c == '"' || *c == '\'')
            .ok_or_else(|| unreadable(offset, "an unquoted attribute value"))?;
        let value_end = after[1..]
            .find(quote)
            .ok_or_else(|| unreadable(offset, "an unterminated attribute value"))?
            + 1;
        attrs.push((attr, decode_entities(&after[1..value_end])));
        rest = after[value_end + 1..].trim_start();
    }
    Ok((name, attrs))
}

/// Parses the address attribute (`0x…` hex or decimal).
fn parse_addr(value: &str) -> Option<u64> {
    let value = value.trim();
    if let Some(hex) = value.strip_prefix("0x") {
        u64::from_str_radix(hex, 16).ok()
    } else {
        value.parse::<u64>().ok()
    }
}

/// Parses one `<row>` into the sample (the documented shape): the
/// `sample-time` text is the nanoseconds, the `thread`'s `tid` child
/// carries the thread id, the process reference (the row's or the
/// thread's `<process ref>` child) resolves through the originals,
/// the weight resolves through its original when referenced, and the
/// `backtrace` carries the frames (post-14.3 `frame` children with
/// `name`/`addr` attributes; pre-14.3 `text-addresses` children
/// whose text is the raw address).
fn parse_row(
    row: &Node,
    processes: &BTreeMap<String, u32>,
    weights: &BTreeMap<String, u64>,
) -> DeviceResult<ProfileSample> {
    let time_ns = row
        .children_named("sample-time")
        .next()
        .and_then(|n| n.text.trim().parse::<u64>().ok())
        .ok_or_else(|| unreadable(0, "the row carries no readable sample-time"))?;

    let thread = row
        .children_named("thread")
        .next()
        .ok_or_else(|| unreadable(0, "the row carries no thread"))?;
    let tid = thread
        .children_named("tid")
        .next()
        .and_then(|n| n.text.trim().parse::<u32>().ok())
        .ok_or_else(|| unreadable(0, "the row's thread carries no readable tid"))?;

    // The process reference: the row's own `<process ref>` or the
    // thread's, resolved through the originals.
    let pid = row
        .children_named("process")
        .find_map(|n| n.attr("ref"))
        .or_else(|| thread.children_named("process").find_map(|n| n.attr("ref")))
        .and_then(|reference| processes.get(reference).copied())
        .unwrap_or(0);

    // The weight: a direct value, or the reference resolved through
    // the original weight node.
    let weight_ns = row.children_named("weight").next().and_then(|n| {
        if let Some(id) = n.attr("id") {
            return weights.get(id).copied();
        }
        if let Some(reference) = n.attr("ref") {
            return weights.get(reference).copied();
        }
        n.text.trim().parse::<u64>().ok()
    });

    let mut frames = Vec::new();
    if let Some(backtrace) = row.children_named("backtrace").next() {
        for child in &backtrace.children {
            match child.name.as_str() {
                "frame" => {
                    let addr = child.attr("addr").and_then(parse_addr);
                    let name = child.attr("name").map(str::to_owned);
                    frames.push(ProfileFrame { name, addr });
                }
                "text-addresses" => {
                    let addr = child.text.trim().parse::<u64>().ok();
                    frames.push(ProfileFrame { name: None, addr });
                }
                _ => {}
            }
        }
    }

    Ok(ProfileSample {
        time_ns,
        weight_ns,
        tid,
        pid,
        frames,
    })
}

/// Parses the recorded-shape Time Profiler export (HM-95 A2): the
/// document parses once into the element tree, the reference
/// originals (`<process id><pid>…</pid></process>`, the weight
/// originals) register first regardless of their document position,
/// then every `<row>` (at any depth — the envelope around them is
/// transparent) parses into the samples. Anything outside the
/// documented shape refuses typed.
///
/// # Errors
///
/// [`DeviceError::TraceExportUnreadable`] when the document does not
/// parse as the export's XML, a row carries no readable
/// `sample-time` or thread `tid`, or the document carries no rows.
pub fn parse_time_profile_export(xml: &str) -> DeviceResult<TimeProfile> {
    let root = parse_tree(xml)?;

    // The originals pass: every process/weight original registers
    // its value (the originals may follow the rows that reference
    // them).
    let mut processes: BTreeMap<String, u32> = BTreeMap::new();
    let mut weights: BTreeMap<String, u64> = BTreeMap::new();
    collect_originals(&root, &mut processes, &mut weights);

    // The rows pass: every `<row>` at any depth.
    let mut samples = Vec::new();
    collect_rows(&root, &mut samples, &processes, &weights)?;
    if samples.is_empty() {
        return Err(unreadable(0, "the export carries no time-profile rows"));
    }
    Ok(TimeProfile { samples })
}

/// The originals pass: the process/weight originals register their
/// values, depth-first in document order.
fn collect_originals(
    node: &Node,
    processes: &mut BTreeMap<String, u32>,
    weights: &mut BTreeMap<String, u64>,
) {
    match node.name.as_str() {
        "process" => {
            if let Some(id) = node.attr("id") {
                for pid_node in node.children_named("pid") {
                    if let Ok(pid) = pid_node.text.trim().parse::<u32>() {
                        processes.insert(id.to_owned(), pid);
                    }
                }
                // The plain original form carries the pid as the
                // direct text too.
                if let Ok(pid) = node.text.trim().parse::<u32>() {
                    processes.insert(id.to_owned(), pid);
                }
            }
        }
        "weight" => {
            if let Some(id) = node.attr("id")
                && let Ok(value) = node.text.trim().parse::<u64>()
            {
                weights.insert(id.to_owned(), value);
            }
        }
        _ => {}
    }
    for child in &node.children {
        collect_originals(child, processes, weights);
    }
}

/// The rows pass: every `<row>` at any depth parses into a sample.
fn collect_rows(
    node: &Node,
    samples: &mut Vec<ProfileSample>,
    processes: &BTreeMap<String, u32>,
    weights: &BTreeMap<String, u64>,
) -> DeviceResult<()> {
    if node.name == "row" {
        samples.push(parse_row(node, processes, weights)?);
    }
    for child in &node.children {
        collect_rows(child, samples, processes, weights)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------
// The speedscope conversion and its schema gate.
// ---------------------------------------------------------------------

/// The schema's value units (the file-format's `ValueUnit` enum).
const SPEEDSCOPE_UNITS: [&str; 6] = [
    "none",
    "nanoseconds",
    "microseconds",
    "milliseconds",
    "bytes",
    "gigabytes",
];

/// Converts the parsed Time Profiler table into the speedscope
/// file-format's sampled profiles (HM-95 A2): one profile per
/// (pid, tid) thread in the deterministic sorted order, the frames
/// root-first (the collapsed-stack convention speedscope's own
/// importers align with — the export's leaf-first backtraces
/// reverse), the weights in nanoseconds (a row without a weight
/// falls back to the gap to the thread's next sample — the sampling
/// interval — and the last sample reuses the previous gap), and the
/// unnamed-but-addressed frames render as their hex form.
///
/// # Errors
///
/// [`DeviceError::SpeedscopeProfileInvalid`] when the table carries
/// no samples (there is nothing to profile).
pub fn to_speedscope(profile: &TimeProfile) -> DeviceResult<serde_json::Value> {
    if profile.samples.is_empty() {
        return Err(DeviceError::SpeedscopeProfileInvalid {
            detail: "the Time Profiler table carries no samples".to_owned(),
        });
    }

    // The deterministic thread grouping: sorted by (pid, tid), the
    // samples within a thread sorted by time (stable, so equal
    // times keep the export order).
    let mut threads: BTreeMap<(u32, u32), Vec<&ProfileSample>> = BTreeMap::new();
    for sample in &profile.samples {
        threads
            .entry((sample.pid, sample.tid))
            .or_default()
            .push(sample);
    }

    // The frame pool: the root-first frames of every sample, in the
    // threads' order. The name is the exported symbol, the hex form
    // of the address when unnamed, and the honest placeholder when
    // the export carried neither.
    let mut frame_pool: Vec<serde_json::Value> = Vec::new();
    let mut frame_index: BTreeMap<String, usize> = BTreeMap::new();
    let mut intern = |name: String, pool: &mut Vec<serde_json::Value>| -> usize {
        if let Some(at) = frame_index.get(&name) {
            return *at;
        }
        let at = pool.len();
        pool.push(serde_json::json!({ "name": name.clone() }));
        frame_index.insert(name, at);
        at
    };

    let mut profiles = Vec::new();
    for (&(pid, tid), thread_samples) in &threads {
        let mut ordered: Vec<&ProfileSample> = thread_samples.clone();
        ordered.sort_by_key(|s| s.time_ns);

        // The weights: the row's own, else the gap to the next
        // sample (the sampling interval), else the previous gap,
        // else 1 ns (the schema wants a number per sample).
        let mut last_gap: u64 = 1;
        let mut weights: Vec<u64> = Vec::with_capacity(ordered.len());
        for (at, sample) in ordered.iter().enumerate() {
            if let Some(weight) = sample.weight_ns {
                weights.push(weight);
                last_gap = weight;
                continue;
            }
            let gap = ordered
                .get(at + 1)
                .map_or(last_gap, |next| next.time_ns.saturating_sub(sample.time_ns))
                .max(1);
            weights.push(gap);
            last_gap = gap;
        }

        let mut samples_json: Vec<serde_json::Value> = Vec::with_capacity(ordered.len());
        let mut weights_json: Vec<serde_json::Value> = Vec::with_capacity(ordered.len());
        let mut end_value: u64 = 0;
        for (at, sample) in ordered.iter().enumerate() {
            let mut stack = Vec::with_capacity(sample.frames.len());
            // Root-first: the export's leaf-first backtraces reverse.
            for frame in sample.frames.iter().rev() {
                let name = frame
                    .name
                    .clone()
                    .or_else(|| frame.addr.map(|addr| format!("0x{addr:x}")));
                let name = name.unwrap_or_else(|| "<unknown>".to_owned());
                let index = intern(name, &mut frame_pool);
                stack.push(serde_json::json!(index));
            }
            samples_json.push(serde_json::json!(stack));
            weights_json.push(serde_json::json!(weights[at]));
            end_value = end_value.max(sample.time_ns.saturating_add(weights[at]));
        }

        profiles.push(serde_json::json!({
            "type": "sampled",
            "name": format!("pid {pid} thread {tid}"),
            "unit": "nanoseconds",
            "startValue": 0,
            "endValue": end_value,
            "samples": samples_json,
            "weights": weights_json,
        }));
    }

    Ok(serde_json::json!({
        "$schema": SPEEDSCOPE_SCHEMA,
        "exporter": SPEEDSCOPE_EXPORTER,
        "activeProfileIndex": 0,
        "shared": { "frames": frame_pool },
        "profiles": profiles,
    }))
}

/// The speedscope file-format schema gate (HM-95 A2: the conversion
/// produces a VALID profile): the `$schema` marker, the shared frame
/// pool (every frame carries a name), the profiles' sampled fields
/// (unit in the schema's `ValueUnit` enum, samples and weights of
/// equal length, every frame index inside the pool, an end value not
/// below the start value), and the evented shape when a profile
/// rides that form instead.
///
/// # Errors
///
/// [`DeviceError::SpeedscopeProfileInvalid`] naming the first
/// violated rule.
pub fn validate_speedscope(value: &serde_json::Value) -> DeviceResult<()> {
    let invalid = |detail: String| DeviceError::SpeedscopeProfileInvalid { detail };
    if value.get("$schema").and_then(|v| v.as_str()) != Some(SPEEDSCOPE_SCHEMA) {
        return Err(invalid(format!(
            "the $schema marker must be {SPEEDSCOPE_SCHEMA}"
        )));
    }
    let frames = value
        .get("shared")
        .and_then(|shared: &serde_json::Value| shared.get("frames"))
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| invalid("the shared frame pool is missing".to_owned()))?;
    if frames.is_empty() {
        return Err(invalid("the shared frame pool is empty".to_owned()));
    }
    for frame in frames {
        if frame
            .get("name")
            .and_then(serde_json::Value::as_str)
            .is_none()
        {
            return Err(invalid("every frame carries a name".to_owned()));
        }
    }
    let profiles = value
        .get("profiles")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| invalid("the profiles list is missing".to_owned()))?;
    if profiles.is_empty() {
        return Err(invalid("the profiles list is empty".to_owned()));
    }
    for profile in profiles {
        let kind = profile
            .get("type")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| invalid("every profile carries a type".to_owned()))?;
        let unit = profile
            .get("unit")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| invalid("every profile carries a unit".to_owned()))?;
        if !SPEEDSCOPE_UNITS.contains(&unit) {
            return Err(invalid(format!("the unit `{unit}` is not a schema unit")));
        }
        let start = profile
            .get("startValue")
            .and_then(serde_json::Value::as_f64)
            .ok_or_else(|| invalid("every profile carries a startValue".to_owned()))?;
        let end = profile
            .get("endValue")
            .and_then(serde_json::Value::as_f64)
            .ok_or_else(|| invalid("every profile carries an endValue".to_owned()))?;
        if end < start {
            return Err(invalid("the end value is below the start value".to_owned()));
        }
        match kind {
            "sampled" => {
                let samples = profile
                    .get("samples")
                    .and_then(serde_json::Value::as_array)
                    .ok_or_else(|| invalid("the sampled profile carries samples".to_owned()))?;
                let weights = profile
                    .get("weights")
                    .and_then(serde_json::Value::as_array)
                    .ok_or_else(|| invalid("the sampled profile carries weights".to_owned()))?;
                if samples.len() != weights.len() {
                    return Err(invalid(format!(
                        "samples and weights disagree: {} vs {}",
                        samples.len(),
                        weights.len()
                    )));
                }
                for stack in samples {
                    let indices = stack
                        .as_array()
                        .ok_or_else(|| invalid("every sample is a frame list".to_owned()))?;
                    for index in indices {
                        let index = index
                            .as_u64()
                            .ok_or_else(|| invalid("every frame index is a number".to_owned()))?;
                        if usize::try_from(index).unwrap_or(usize::MAX) >= frames.len() {
                            return Err(invalid(format!(
                                "the frame index {index} is outside the pool ({} frames)",
                                frames.len()
                            )));
                        }
                    }
                }
            }
            "evented" => {
                let events = profile
                    .get("events")
                    .and_then(serde_json::Value::as_array)
                    .ok_or_else(|| invalid("the evented profile carries events".to_owned()))?;
                for event in events {
                    let index = event
                        .get("frame")
                        .and_then(serde_json::Value::as_u64)
                        .ok_or_else(|| invalid("every event carries a frame index".to_owned()))?;
                    if usize::try_from(index).unwrap_or(usize::MAX) >= frames.len() {
                        return Err(invalid(format!(
                            "the event's frame index {index} is outside the pool"
                        )));
                    }
                    let kind = event
                        .get("type")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default();
                    if kind != "O" && kind != "C" {
                        return Err(invalid(format!("the event type `{kind}` is not O or C")));
                    }
                }
            }
            other => {
                return Err(invalid(format!(
                    "the profile type `{other}` is not sampled or evented"
                )));
            }
        }
    }
    Ok(())
}
