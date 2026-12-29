//! Property tests for the HM-19 settings expansion engine: expansion is
//! total (never panics) on arbitrary setting text and stacks, the result
//! is deterministic across repeated evaluations, and expanding a value
//! chunked across layers with `$(inherited)` equals expanding the whole
//! value at once (chunking never changes the expanded value).
//!
//! Invariant (quoted verbatim from the slice brief):
//! "(c) hbr-model settings expansion: expansion is total (never panics) on
//! random setting text and the expanded value is deterministic across
//! chunkings."
//!
//! Deterministic `SplitMix64` enumerator; no new dependency.

use std::collections::BTreeMap;

use hbr_model::{Platform, SettingsContext, SettingsStack};

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Rng(seed)
    }

    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        assert!(n > 0);
        let bound = u64::try_from(n).expect("small bound");
        usize::try_from(self.next() % bound).expect("remainder fits usize")
    }

    fn chance(&mut self, percent: u64) -> bool {
        self.next() % 100 < percent
    }

    /// Arbitrary setting text over an alphabet rich in expansion syntax.
    fn text(&mut self, max_len: usize) -> String {
        const ALPHABET: [char; 34] = [
            'a', 'B', '0', '_', '$', '(', ')', '{', '}', ':', '=', '[', ']', '*', '?', '/', '.',
            '-', ' ', '\n', '"', '\\', 'é', '😀', 'A', 'C', ',', '+', '!', '~', ';', '<', '>', '#',
        ];
        let len = self.below(max_len + 1);
        (0..len)
            .map(|_| ALPHABET[self.below(ALPHABET.len())])
            .collect()
    }

    fn pick<T: Copy>(&mut self, items: &[T]) -> T {
        items[self.below(items.len())]
    }
}

const NAMES: [&str; 4] = ["A", "B", "C", "D"];
const MODIFIERS: [&str; 10] = [
    ":identifier",
    ":c99extidentifier",
    ":rfc1034identifier",
    ":lower",
    ":upper",
    ":base",
    ":dir",
    ":file",
    ":suffix",
    ":standardizepath",
];

/// A macro-aware template: a mixture of `$(NAME)`, `${NAME:mod}`, nested
/// references, `$$`, unbracketed `$NAME` and literal noise.
fn template(rng: &mut Rng, depth: usize) -> String {
    let items = rng.below(5);
    let mut out = String::new();
    for _ in 0..items {
        match rng.below(10) {
            0..=2 => out.push_str(&rng.text(5)),
            3 => out.push_str("$$"),
            4 => out.push('$'),
            5 => {
                // Nested reference: $(A$(B)) style name expression.
                out.push_str("$(");
                out.push_str(rng.pick(&NAMES));
                if depth > 0 && rng.chance(30) {
                    out.push_str(&template(rng, depth - 1));
                }
                out.push(')');
            }
            6 => {
                out.push_str("$(");
                out.push_str(rng.pick(&NAMES));
                out.push_str(rng.pick(&MODIFIERS));
                if rng.chance(40) {
                    out.push(')');
                }
            }
            7 => {
                out.push_str("$(");
                out.push_str(rng.pick(&NAMES));
                out.push_str(":default=");
                out.push_str(&template(rng, depth.saturating_sub(1)));
                out.push(')');
            }
            8 => {
                out.push('$');
                out.push_str(rng.pick(&NAMES));
                if rng.chance(30) {
                    out.push_str("$(A)");
                }
            }
            _ => {
                out.push_str("${");
                out.push_str(rng.pick(&NAMES));
                out.push('}');
            }
        }
    }
    out
}

fn random_stack(rng: &mut Rng) -> SettingsStack {
    let mut stack = SettingsStack::new();
    let layers = 1 + rng.below(3);
    for layer_index in 0..layers {
        let mut values = BTreeMap::new();
        let entries = rng.below(5);
        for _ in 0..entries {
            let name = rng.pick(&NAMES);
            let key = match rng.below(6) {
                0 => format!("{name}[sdk=macosx]"),
                1 => format!("{name}[sdk=macos*]"),
                2 => format!("{name}[arch=arm64][sdk=*]"),
                3 => format!("{name}[platform=macos]"),
                4 => rng.text(5),
                _ => name.to_owned(),
            };
            let value = if rng.chance(60) {
                template(rng, 2)
            } else {
                rng.text(8)
            };
            values.insert(key, value);
        }
        stack.push_layer(format!("layer-{layer_index}"), values);
    }
    stack
}

fn context() -> SettingsContext {
    SettingsContext::new("App", "App", "Debug", Platform::MacOs)
        .with_sdk("macosx")
        .with_arch("arm64")
}

fn outcome(result: Result<String, hbr_model::ModelError>) -> Result<String, String> {
    result.map_err(|error| format!("{:?}", error.diagnostic()))
}

#[test]
fn expansion_is_total_and_deterministic_on_random_setting_text() {
    let mut cases = 0usize;
    let mut resolved_successes = 0usize;
    let ctx = context();
    for seed in 1..=4000u64 {
        let mut rng = Rng::new(seed);
        let stack = random_stack(&mut rng);
        let input = if rng.chance(50) {
            template(&mut rng, 2)
        } else {
            rng.text(16)
        };
        let first = outcome(stack.expand_for(&input, &ctx));
        let second = outcome(stack.expand_for(&input, &ctx));
        assert_eq!(first, second, "seed {seed}: expand is deterministic");
        let first = outcome(stack.expand(&input));
        let second = outcome(stack.expand(&input));
        assert_eq!(
            first, second,
            "seed {seed}: default-context expand is deterministic"
        );
        for name in NAMES {
            let a = outcome(stack.resolve_for(name, &ctx).map(Option::unwrap_or_default));
            let b = outcome(stack.resolve_for(name, &ctx).map(Option::unwrap_or_default));
            assert_eq!(a, b, "seed {seed}: resolve({name}) is deterministic");
            let via_expand = outcome(stack.expand_for(&format!("$({name})"), &ctx));
            match &a {
                Ok(value) if !value.is_empty() || stack.lookup(name).is_some() => {
                    // A defined non-empty resolution expands identically via
                    // the reference form; an empty resolution may be a
                    // defined empty value or an expansion error.
                    if let Ok(expanded) = &via_expand {
                        assert_eq!(
                            expanded, value,
                            "seed {seed}: resolve({name}) equals expand($({name}))"
                        );
                    }
                }
                _ => {}
            }
            let _ = stack.resolve(name);
            if a.is_ok() {
                resolved_successes += 1;
            }
        }
        cases += 1;
    }
    assert_eq!(cases, 4000);
    assert!(
        resolved_successes > 0,
        "the enumerator reaches successful resolutions"
    );
}

/// Builds a value as a list of unsplittable atoms (literal runs without
/// `$`, complete references, `$$` escapes) and returns the joined text.
fn atoms(rng: &mut Rng) -> Vec<String> {
    let count = rng.below(6);
    (0..count)
        .map(|_| match rng.below(8) {
            0..=1 => rng.text(2).replace('$', ""),
            2 => "$$".to_owned(),
            3 => format!("$({})", rng.pick(&NAMES)),
            4 => format!("${{{}:lower}}", rng.pick(&NAMES)),
            5 => format!("$({}:identifier)", rng.pick(&NAMES)),
            6 => format!("$({}:default=fallback)", rng.pick(&NAMES)),
            _ => "literal-text".to_owned(),
        })
        .collect()
}

#[test]
fn chunking_a_value_with_inherited_never_changes_the_expanded_value() {
    let ctx = context();
    let mut cases = 0usize;
    for seed in 1..=1500u64 {
        let mut rng = Rng::new(0x00C0_FFEE ^ seed);
        let mut base = SettingsStack::new();
        base.push_layer(
            "project",
            BTreeMap::from([
                ("A".to_owned(), "alpha".to_owned()),
                ("B".to_owned(), "BeTa".to_owned()),
                ("C".to_owned(), "$(A)-$(B)".to_owned()),
                ("D".to_owned(), rng.text(6)),
            ]),
        );
        let parts = atoms(&mut rng);
        let joined: String = parts.concat();
        let whole = outcome(base.expand_for(&joined, &ctx));

        let mut chunked = base.clone();
        let cuts = rng.below(parts.len().max(1));
        let mut chunk_index = 0usize;
        let mut start = 0usize;
        let mut chunk_starts: Vec<usize> = Vec::new();
        for _ in 0..cuts {
            if parts.is_empty() {
                break;
            }
            chunk_starts.push(rng.below(parts.len()));
        }
        chunk_starts.sort_unstable();
        chunk_starts.dedup();
        for end in chunk_starts.into_iter().chain(std::iter::once(parts.len())) {
            let chunk = parts[start..end].concat();
            let raw = if chunk_index == 0 {
                chunk
            } else {
                format!("$(inherited){chunk}")
            };
            chunked.push_layer(
                format!("chunk-{chunk_index}"),
                BTreeMap::from([("CHUNKED".to_owned(), raw)]),
            );
            chunk_index += 1;
            start = end;
        }
        if chunk_index == 0 {
            chunked.push_layer(
                "chunk-0",
                BTreeMap::from([("CHUNKED".to_owned(), String::new())]),
            );
        }
        if parts.is_empty() {
            chunked = base.clone();
            chunked.push_layer(
                "chunk-0",
                BTreeMap::from([("CHUNKED".to_owned(), String::new())]),
            );
        }
        let chunked_result = outcome(
            chunked
                .resolve_for("CHUNKED", &ctx)
                .map(Option::unwrap_or_default),
        );
        assert_eq!(
            chunked_result, whole,
            "seed {seed}: chunked value {parts:?} expands like the whole value {joined:?}"
        );
        cases += 1;
    }
    assert_eq!(cases, 1500);
}

#[test]
fn cycles_and_depth_are_typed_diagnostics_not_panics() {
    let mut stack = SettingsStack::new();
    stack.push_layer(
        "project",
        BTreeMap::from([
            ("A".to_owned(), "$(B)".to_owned()),
            ("B".to_owned(), "$(A)".to_owned()),
            ("SELF".to_owned(), "$(SELF)".to_owned()),
        ]),
    );
    assert!(stack.expand("$(A)").is_err());
    assert!(stack.expand("$(SELF)").is_err());
    // 80 nested references exceed the depth cap cleanly.
    let deep = "$(".repeat(80) + "A" + &")".repeat(80);
    assert!(stack.expand(&deep).is_err());
    // Ran out of a reference: unterminated, typed error.
    for broken in ["$(A", "${A", "$(", "$(A:", "$(A:default="] {
        assert!(stack.expand(broken).is_err(), "{broken} must fail closed");
    }
}

#[test]
fn exhaustive_small_templates_never_panic() {
    const ALPHABET: [char; 12] = ['$', '(', ')', '{', '}', ':', '=', 'A', 'B', '[', ']', ' '];
    let ctx = context();
    let mut stack = SettingsStack::new();
    stack.push_layer(
        "project",
        BTreeMap::from([
            ("A".to_owned(), "alpha".to_owned()),
            ("B".to_owned(), "$(A)-$(C:lower)".to_owned()),
            ("C".to_owned(), "BeTa".to_owned()),
            ("A[".to_owned(), "malformed-key".to_owned()),
        ]),
    );
    let mut tested = 0usize;
    for len in 0..=4usize {
        let total = ALPHABET.len().pow(u32::try_from(len).expect("small"));
        for mut code in 0..total {
            let mut template = String::with_capacity(len);
            for _ in 0..len {
                template.push(ALPHABET[code % ALPHABET.len()]);
                code /= ALPHABET.len();
            }
            let first = outcome(stack.expand_for(&template, &ctx));
            let second = outcome(stack.expand_for(&template, &ctx));
            assert_eq!(first, second, "template {template:?} is deterministic");
            let _ = outcome(stack.resolve_for("A", &ctx).map(Option::unwrap_or_default));
            tested += 1;
        }
    }
    assert_eq!(tested, 22_621);
}
