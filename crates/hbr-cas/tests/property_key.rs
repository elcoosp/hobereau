//! Property tests for the `ActionKey` purity contract (HM-09 A2, ADR-0002
//! D2): the key is a pure function of its declared preimage inputs —
//! two construction walks of the same inputs (in any insertion order)
//! yield the same key, and changing any single input yields a different
//! key.
//!
//! Invariant (quoted verbatim from the slice brief):
//! "(b) hbr-cas/hbr-graph: the action key is a pure function of its declared
//! inputs — any two walks that produce the same inputs produce the same
//! key, and changing any single input changes the key."
//!
//! Deterministic `SplitMix64` enumerator; no new dependency.

use hbr_cas::{ActionKey, ArgToken, DepOutput, Domain, KeyBuilder, KeyPreimage};
use hbr_fs::{Digest, PathToken};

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

    fn bytes(&mut self, max: usize) -> Vec<u8> {
        let len = self.below(max + 1);
        (0..len).map(|_| (self.next() & 0xFF) as u8).collect()
    }

    fn text(&mut self) -> String {
        const ALPHABET: [char; 18] = [
            'a', 'b', 'c', '0', '1', '/', '\\', ' ', '\n', '\0', '@', '-', '.', '_', '$', '[', '=',
            'é',
        ];
        let len = self.below(9);
        (0..len)
            .map(|_| ALPHABET[self.below(ALPHABET.len())])
            .collect()
    }

    fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            let j = self.below(i + 1);
            items.swap(i, j);
        }
    }
}

#[derive(Clone)]
struct Recipe {
    domain: Domain,
    toolchain: String,
    sdk: String,
    argv: Vec<ArgToken>,
    inputs: Vec<(PathToken, Digest)>,
    settings: Vec<(String, String)>,
    deps: Vec<DepOutput>,
}

fn random_token(rng: &mut Rng, index: usize) -> ArgToken {
    match rng.below(4) {
        0 => ArgToken::lit(rng.text()),
        1 => {
            let token = PathToken::new(format!("src/f{index}.swift")).expect("valid repo token");
            ArgToken::Path(token)
        }
        2 => ArgToken::Cas(Digest::of_bytes(&rng.bytes(8))),
        _ => ArgToken::OutputSlot(u32::try_from(rng.below(5)).expect("small slot")),
    }
}

fn random_recipe(seed: u64) -> (Rng, Recipe) {
    let mut rng = Rng::new(seed);
    let domains = Domain::all();
    let domain = domains[rng.below(domains.len())];
    let toolchain = rng.text();
    let sdk = rng.text();
    let argv_len = rng.below(5);
    let argv = (0..argv_len)
        .map(|index| random_token(&mut rng, index))
        .collect();
    let input_len = rng.below(4);
    let inputs = (0..input_len)
        .map(|index| {
            let token = PathToken::new(format!("src/in{index}.h")).expect("valid token");
            (token, Digest::of_bytes(&rng.bytes(8)))
        })
        .collect();
    let setting_len = rng.below(4);
    let settings = (0..setting_len)
        .map(|index| (format!("SETTING_{index}"), rng.text()))
        .collect();
    let dep_len = rng.below(3);
    let deps = (0..dep_len)
        .map(|index| {
            DepOutput::new(
                format!("producer-{index}"),
                u32::try_from(rng.below(4)).expect("small slot"),
                Digest::of_bytes(&rng.bytes(8)),
            )
        })
        .collect();
    (
        rng,
        Recipe {
            domain,
            toolchain,
            sdk,
            argv,
            inputs,
            settings,
            deps,
        },
    )
}

/// Builds the preimage with the inputs, settings and dep outputs inserted
/// in the order produced by `shuffle`.
fn build_shuffled(recipe: &Recipe, shuffle: &mut Rng) -> KeyPreimage {
    let mut inputs = recipe.inputs.clone();
    let mut settings = recipe.settings.clone();
    let mut deps = recipe.deps.clone();
    shuffle.shuffle(&mut inputs);
    shuffle.shuffle(&mut settings);
    shuffle.shuffle(&mut deps);

    let mut builder = KeyBuilder::new(recipe.domain)
        .toolchain_fingerprint(recipe.toolchain.clone())
        .sdk_fingerprint(recipe.sdk.clone())
        .args(recipe.argv.iter().cloned());
    for (token, digest) in inputs {
        builder = builder.input(token, digest);
    }
    for (key, value) in settings {
        builder = builder.setting(key, value);
    }
    builder.build().with_dep_outputs(deps)
}

fn build_direct(recipe: &Recipe) -> KeyPreimage {
    let mut builder = KeyBuilder::new(recipe.domain)
        .toolchain_fingerprint(recipe.toolchain.clone())
        .sdk_fingerprint(recipe.sdk.clone())
        .args(recipe.argv.iter().cloned());
    for (token, digest) in &recipe.inputs {
        builder = builder.input(token.clone(), *digest);
    }
    for (key, value) in &recipe.settings {
        builder = builder.setting(key.clone(), value.clone());
    }
    builder
        .build()
        .with_dep_outputs(recipe.deps.iter().cloned())
}

fn key_of(recipe: &Recipe) -> ActionKey {
    build_direct(recipe).key()
}

fn assert_changes(base: &Recipe, mutated: &Recipe, what: &str) {
    let before = build_direct(base);
    let after = build_direct(mutated);
    assert_ne!(
        before.encode(),
        after.encode(),
        "mutation {what} must change the canonical encoding"
    );
    assert_ne!(
        before.key(),
        after.key(),
        "mutation {what} must change the action key"
    );
}

#[test]
fn construction_order_is_irrelevant_to_the_key() {
    let mut cases = 0usize;
    for seed in 1..=1000u64 {
        let (base_rng, recipe) = random_recipe(seed);
        let direct = build_direct(&recipe);
        let direct_key = direct.key();
        let direct_encoding = direct.encode();
        for walk in 0..4u64 {
            let mut rng = Rng::new(base_rng.0 ^ (walk * 0xA5A5_5A5A));
            let shuffled = build_shuffled(&recipe, &mut rng);
            assert_eq!(
                shuffled.key(),
                direct_key,
                "seed {seed} walk {walk}: insertion order must not change the key"
            );
            assert_eq!(
                shuffled.encode(),
                direct_encoding,
                "seed {seed} walk {walk}: canonical TLV bytes are identical"
            );
        }
        // Discovering inputs or dep outputs after the fact is the same
        // pure function of the final input set.
        let mut base = KeyBuilder::new(recipe.domain)
            .toolchain_fingerprint(recipe.toolchain.clone())
            .sdk_fingerprint(recipe.sdk.clone())
            .args(recipe.argv.iter().cloned());
        for (key, value) in &recipe.settings {
            base = base.setting(key.clone(), value.clone());
        }
        let base = base
            .build()
            .with_discovered_inputs(recipe.inputs.iter().cloned())
            .with_dep_outputs(recipe.deps.iter().cloned());
        assert_eq!(base.key(), direct_key, "seed {seed}: builder vs extension");
        cases += 1;
    }
    assert_eq!(cases, 1000);
}

#[test]
fn changing_any_single_input_changes_the_key() {
    let mut mutations = 0usize;
    for seed in 1..=300u64 {
        let (mut rng, recipe) = random_recipe(seed);

        let mut changed = recipe.clone();
        let current = Domain::all()
            .iter()
            .position(|d| *d == recipe.domain)
            .expect("known domain");
        changed.domain = Domain::all()[(current + 1) % Domain::all().len()];
        assert_changes(&recipe, &changed, "domain");
        mutations += 1;

        let mut changed = recipe.clone();
        changed.toolchain.push('x');
        assert_changes(&recipe, &changed, "toolchain fingerprint");
        mutations += 1;

        let mut changed = recipe.clone();
        changed.sdk.push('x');
        assert_changes(&recipe, &changed, "sdk fingerprint");
        mutations += 1;

        for index in 0..recipe.argv.len() {
            let mut changed = recipe.clone();
            changed.argv[index] = match &recipe.argv[index] {
                ArgToken::Lit(text) => ArgToken::Lit(format!("{text}x")),
                ArgToken::Path(token) => ArgToken::lit(token.to_string()),
                ArgToken::Cas(digest) => ArgToken::Cas(Digest::of_bytes(&[
                    0xFF ^ digest.as_bytes()[0],
                    digest.as_bytes()[1],
                ])),
                ArgToken::OutputSlot(slot) => ArgToken::OutputSlot(slot.wrapping_add(1)),
            };
            assert_changes(&recipe, &changed, &format!("argv[{index}]"));
            mutations += 1;
        }
        {
            let mut changed = recipe.clone();
            changed.argv.push(ArgToken::lit("extra"));
            assert_changes(&recipe, &changed, "argv append");
            mutations += 1;
            if !recipe.argv.is_empty() {
                let mut changed = recipe.clone();
                changed.argv.remove(0);
                assert_changes(&recipe, &changed, "argv remove");
                mutations += 1;
            }
        }

        for index in 0..recipe.inputs.len() {
            let mut changed = recipe.clone();
            let (token, digest) = &recipe.inputs[index];
            let mut bytes = *digest.as_bytes();
            bytes[0] ^= 0xFF;
            changed.inputs[index] = (token.clone(), Digest::of_bytes(&bytes));
            assert_changes(&recipe, &changed, &format!("input digest {index}"));
            mutations += 1;

            let mut changed = recipe.clone();
            let (_, digest) = &recipe.inputs[index];
            changed.inputs[index] = (
                PathToken::new(format!("src/other{index}.h")).expect("valid token"),
                *digest,
            );
            assert_changes(&recipe, &changed, &format!("input token {index}"));
            mutations += 1;

            let mut changed = recipe.clone();
            changed.inputs.remove(index);
            assert_changes(&recipe, &changed, &format!("input remove {index}"));
            mutations += 1;
        }
        {
            let mut changed = recipe.clone();
            changed.inputs.push((
                PathToken::new("src/extra.h").expect("valid token"),
                Digest::of_bytes(&rng.bytes(6)),
            ));
            assert_changes(&recipe, &changed, "input add");
            mutations += 1;
        }

        for index in 0..recipe.settings.len() {
            let mut changed = recipe.clone();
            changed.settings[index].1.push('x');
            assert_changes(&recipe, &changed, &format!("setting value {index}"));
            mutations += 1;

            let mut changed = recipe.clone();
            changed.settings[index].0.push('x');
            assert_changes(&recipe, &changed, &format!("setting key {index}"));
            mutations += 1;

            let mut changed = recipe.clone();
            changed.settings.remove(index);
            assert_changes(&recipe, &changed, &format!("setting remove {index}"));
            mutations += 1;
        }
        {
            let mut changed = recipe.clone();
            changed
                .settings
                .push(("EXTRA_SETTING".to_owned(), String::new()));
            assert_changes(&recipe, &changed, "setting add");
            mutations += 1;
        }

        for index in 0..recipe.deps.len() {
            let mut changed = recipe.clone();
            changed.deps[index].digest = Digest::of_bytes(&rng.bytes(7));
            assert_changes(&recipe, &changed, &format!("dep digest {index}"));
            mutations += 1;

            let mut changed = recipe.clone();
            changed.deps[index].slot = changed.deps[index].slot.wrapping_add(1);
            assert_changes(&recipe, &changed, &format!("dep slot {index}"));
            mutations += 1;

            let mut changed = recipe.clone();
            changed.deps[index].action.push('x');
            assert_changes(&recipe, &changed, &format!("dep action {index}"));
            mutations += 1;

            let mut changed = recipe.clone();
            changed.deps.remove(index);
            assert_changes(&recipe, &changed, &format!("dep remove {index}"));
            mutations += 1;
        }
        {
            let mut changed = recipe.clone();
            changed.deps.push(DepOutput::new(
                "producer-extra",
                9,
                Digest::of_bytes(&rng.bytes(5)),
            ));
            assert_changes(&recipe, &changed, "dep add");
            mutations += 1;
        }
    }
    assert!(mutations > 500, "mutations enumerated: {mutations}");
}

#[test]
fn empty_preimage_and_domain_separation_are_stable() {
    let empty = KeyBuilder::new(Domain::Clang).build().key();
    for domain in Domain::all() {
        let key = KeyBuilder::new(domain).build().key();
        if domain == Domain::Clang {
            assert_eq!(key, empty);
        } else {
            assert_ne!(key, empty, "domain {domain} is separated");
        }
        assert!(key.to_string().starts_with(&format!("hbr:v1:{domain}:")));
    }
    // Two keys with different domains but identical remaining fields.
    for window in Domain::all().windows(2) {
        let left = KeyBuilder::new(window[0]).build().key();
        let right = KeyBuilder::new(window[1]).build().key();
        assert_ne!(left, right, "{} vs {}", window[0], window[1]);
    }
    // Repeated construction is deterministic.
    assert_eq!(key_of(&random_recipe(7).1), key_of(&random_recipe(7).1));
}

/// All permutations of `0..len` (a tiny Heap-style enumerator).
fn permutations(len: usize) -> Vec<Vec<usize>> {
    fn go(items: &mut Vec<usize>, at: usize, out: &mut Vec<Vec<usize>>) {
        if at == items.len() {
            out.push(items.clone());
            return;
        }
        for i in at..items.len() {
            items.swap(at, i);
            go(items, at + 1, out);
            items.swap(at, i);
        }
    }
    let mut items: Vec<usize> = (0..len).collect();
    let mut out = Vec::new();
    go(&mut items, 0, &mut out);
    out
}

#[test]
fn every_permutation_of_every_input_list_yields_the_same_key() {
    let recipe = Recipe {
        domain: Domain::Swiftc,
        toolchain: "tc".to_owned(),
        sdk: "sdk".to_owned(),
        argv: vec![
            ArgToken::lit("swiftc"),
            ArgToken::lit("-c"),
            ArgToken::OutputSlot(2),
        ],
        inputs: vec![
            (
                PathToken::new("Sources/A.swift").expect("valid token"),
                Digest::of_bytes(b"a"),
            ),
            (
                PathToken::new("Sources/B.swift").expect("valid token"),
                Digest::of_bytes(b"b"),
            ),
            (
                PathToken::new("Sources/C.swift").expect("valid token"),
                Digest::of_bytes(b"c"),
            ),
        ],
        settings: vec![
            ("SWIFT_VERSION".to_owned(), "5.9".to_owned()),
            ("module".to_owned(), "App".to_owned()),
            ("platform".to_owned(), "macos".to_owned()),
        ],
        deps: vec![
            DepOutput::new("a", 0, Digest::of_bytes(b"x")),
            DepOutput::new("b", 1, Digest::of_bytes(b"y")),
        ],
    };
    let expected = build_direct(&recipe).key();
    let mut walks = 0usize;
    for input_order in permutations(recipe.inputs.len()) {
        for setting_order in permutations(recipe.settings.len()) {
            for dep_order in permutations(recipe.deps.len()) {
                let mut builder = KeyBuilder::new(recipe.domain)
                    .toolchain_fingerprint(recipe.toolchain.clone())
                    .sdk_fingerprint(recipe.sdk.clone())
                    .args(recipe.argv.iter().cloned());
                for &index in &input_order {
                    let (token, digest) = &recipe.inputs[index];
                    builder = builder.input(token.clone(), *digest);
                }
                for &index in &setting_order {
                    let (key, value) = &recipe.settings[index];
                    builder = builder.setting(key.clone(), value.clone());
                }
                let deps: Vec<DepOutput> = dep_order
                    .iter()
                    .map(|&index| recipe.deps[index].clone())
                    .collect();
                let key = builder.build().with_dep_outputs(deps).key();
                assert_eq!(
                    key, expected,
                    "permutation inputs={input_order:?} settings={setting_order:?} deps={dep_order:?}"
                );
                walks += 1;
            }
        }
    }
    assert_eq!(
        walks,
        6 * 6 * 2,
        "every permutation of every list is walked"
    );
}
