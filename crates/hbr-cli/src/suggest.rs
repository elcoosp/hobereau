//! The did-you-mean suggestions (HM-116 A2): a mistyped subcommand or
//! flag is matched against the real A.11 command tree — the same
//! `Cli::command()` definition clap parses — and the closest valid name
//! is suggested. The suggestion rides the usage-error path (exit 2), so
//! the surface contract stays `0/1/2` and nothing is ever executed for a
//! mistyped word.

/// The Damerau-Levenshtein (optimal string alignment) edit distance
/// between `a` and `b`, compared case-insensitively. Bounded-cost
/// dynamic program over the two words; the matrix stays small because
/// the candidates are command and flag names.
#[must_use]
pub fn edit_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.to_lowercase().chars().collect();
    let b: Vec<char> = b.to_lowercase().chars().collect();
    if a.is_empty() {
        return b.len();
    }
    if b.is_empty() {
        return a.len();
    }
    // d[i][j] = the distance between a[..i] and b[..j]. The transposition
    // arm reads the row two back, so the matrix is kept whole.
    let mut d: Vec<Vec<usize>> = vec![vec![0; b.len() + 1]; a.len() + 1];
    for (i, row) in d.iter_mut().enumerate() {
        row[0] = i;
    }
    let first_row = (0..=b.len()).collect::<Vec<usize>>();
    d[0] = first_row;
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut best = d[i - 1][j]
                .min(d[i][j - 1])
                .min(d[i - 1][j - 1])
                .saturating_add(cost);
            // The transposition arm that distinguishes Damerau-Levenshtein
            // from plain Levenshtein: `--dry-run` mistyped as `--dry-rnu`
            // is distance 1, not 2.
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(d[i - 2][j - 2] + 1);
            }
            d[i][j] = best;
        }
    }
    d[a.len()][b.len()]
}

/// The suggestion threshold: a candidate within this distance of the
/// mistyped word is suggested. Two edits cover the common typos
/// (transposition, dropped/doubled character, dash slip) without
/// suggesting absurd neighbors for three-letter words.
fn suggestion_threshold(word: &str) -> usize {
    usize::min(2, word.len().max(1))
}

/// The closest valid candidate for `input`, or `None` when nothing is
/// within the suggestion threshold. Ties resolve to the lexicographically
/// first candidate, so the suggestion is deterministic.
#[must_use]
pub fn closest(input: &str, candidates: &[&str]) -> Option<String> {
    let threshold = suggestion_threshold(input);
    let mut best: Option<(usize, &str)> = None;
    for candidate in candidates {
        let distance = edit_distance(input, candidate);
        if distance == 0 {
            return None;
        }
        if distance <= threshold
            && best.is_none_or(|(best_distance, best_candidate)| {
                distance < best_distance
                    || (distance == best_distance && candidate < &best_candidate)
            })
        {
            best = Some((distance, candidate));
        }
    }
    best.map(|(_, candidate)| candidate.to_owned())
}

/// The valid subcommand names of the A.11 surface, read from the real
/// `Cli::command()` tree (so a new subcommand is suggestible without
/// touching this module).
#[must_use]
pub fn subcommand_names() -> Vec<String> {
    let command = crate::cli::command_tree();
    command
        .get_subcommands()
        .map(|sub| sub.get_name().to_owned())
        .chain(std::iter::once("help".to_owned()))
        .collect()
}

/// The long flag names one command accepts: the subcommand's own flags
/// plus every global flag the root declares. `command` is `None` for the
/// root itself.
#[must_use]
pub fn long_flags(command: Option<&str>) -> Vec<String> {
    let mut tree = crate::cli::command_tree();
    let mut flags: Vec<String> = match command {
        Some(name) => {
            let Some(sub) = tree.find_subcommand_mut(name) else {
                return Vec::new();
            };
            sub.get_arguments()
                .filter_map(|argument| argument.get_long().map(str::to_owned))
                .collect()
        }
        None => tree
            .get_arguments()
            .filter_map(|argument| argument.get_long().map(str::to_owned))
            .collect(),
    };
    for global in tree.get_arguments() {
        if global.is_global_set()
            && let Some(long) = global.get_long()
        {
            flags.push(long.to_owned());
        }
    }
    flags.sort_unstable();
    flags.dedup();
    flags
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Distance is 0 for identical words and symmetric.
    #[test]
    fn identical_words_are_distance_zero() {
        assert_eq!(edit_distance("plan", "plan"), 0);
        assert_eq!(edit_distance("Build", "build"), 0, "case-insensitive");
    }

    /// The transposition arm: adjacent swaps are one edit.
    #[test]
    fn transposition_is_one_edit() {
        assert_eq!(edit_distance("dry-rnu", "dry-run"), 1);
        assert_eq!(edit_distance("ab", "ba"), 1);
    }

    /// `plam` → `plan` (one substitution); a nonsense word suggests
    /// nothing.
    #[test]
    fn closest_matches_the_milestone_typos() {
        let candidates = ["plan", "build", "doctor", "clean", "cache"];
        assert_eq!(
            closest("plam", &candidates).as_deref(),
            Some("plan"),
            "one substitution lands on plan"
        );
        assert_eq!(closest("zzzzz", &candidates), None, "nothing close");
        assert_eq!(
            closest("plan", &candidates),
            None,
            "exact match is not a typo"
        );
    }

    /// The command tree's names are the suggestion candidates and the
    /// long-flag walk reaches a subcommand's own flags.
    #[test]
    fn candidates_come_from_the_real_command_tree() {
        let names = subcommand_names();
        assert!(
            names.iter().any(|name| name == "build"),
            "build is a subcommand: {names:?}"
        );
        assert!(names.iter().any(|name| name == "help"));
        let build_flags = long_flags(Some("build"));
        assert!(
            build_flags.iter().any(|flag| flag == "print-commands"),
            "the build subcommand's own flag is listed: {build_flags:?}"
        );
        assert!(
            build_flags.iter().any(|flag| flag == "json"),
            "the global flags are listed too: {build_flags:?}"
        );
    }
}
