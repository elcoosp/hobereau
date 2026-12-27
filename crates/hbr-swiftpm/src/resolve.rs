//! Version resolution (HM-51 scope: "`PubGrub` resolution over git tags
//! for from, ranges, exact, branch, revision, path"): the requirement
//! vocabulary, the version index, the incompatibility-driven search with
//! recorded derivation chains, and the real git edges — tags are listed
//! with `git ls-remote --tags` and candidate manifests read with
//! `git show <revision>:Package.swift`, both through the
//! [`hbr_exec::ToolDriver`] seam with a §A.6-scrubbed environment, so
//! every network-facing step rides the same contract as the HM-22 fetch
//! lane.
//!
//! The solver implements the `PubGrub` model: per-package version domains
//! narrowed by interval constraints, a deterministic fewest-candidates
//! decision rule with highest-first candidate order (the `SwiftPM`
//! maximal-version choice on the pin fixtures), chronological
//! backtracking, and a recorded derivation chain for every dead end —
//! an unsatisfiable graph yields the typed
//! [`SwiftpmError::ResolutionConflict`] (`HBR-0523`) whose message names
//! every conflicting requirement (HM-51 A2). Branch and revision
//! requirements never enter the solve: they record their tip or named
//! revision directly (and their transitive version requirements join
//! the root constraint set). Path dependencies never enter resolution at
//! all; they ride [`ResolutionPlan::paths`].
//!
//! The pure entry [`resolve_versions`] solves the version subproblem
//! over a caller-built [`PackageIndex`] (T1). The driving entry
//! [`resolve_package_graph`] walks the real graph: it lists tags and
//! loads candidate manifests eagerly (a deterministic work set; the
//! SAT problem is identical, only the work differs — the CLI tier
//! caches per-repo state, not the choice), feeds the index, resolves
//! branch/revision pins, and merges everything into a
//! [`ResolutionPlan`].

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use hbr_exec::{EnvPolicy, ToolDriver, ToolRequest};

use crate::config::{MirrorsConfig, registry_listing_url};
use crate::error::{SwiftpmError, SwiftpmResult};
use crate::manifest::{DependencyRequirementKind, PackageManifest, parse_manifest};
use crate::resolved::{PackageResolved, identity_for_url};
use crate::version::SemVer;

/// The tool tag recorded on every resolution git invocation (the journal
/// evidence that resolve rides the same seam contract as fetch, HM-22
/// A3's precedent).
const RESOLVE_TAG: &str = "swiftpm-resolve";

// ---------------------------------------------------------------------------
// Requirements
// ---------------------------------------------------------------------------

/// One dependency requirement of the HM-51 scope vocabulary: "from,
/// ranges, exact, branch, revision, path" (path dependencies never
/// become requests — they ride the plan unversioned).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VersionRequirement {
    /// `.upToNextMajor(from: "1.2.0")` / `from: "1.2.0"`: `[1.2.0, 2.0.0)`.
    UpToNextMajor(SemVer),
    /// `.upToNextMinor(from: "1.2.0")`: `[1.2.0, 1.3.0)`.
    UpToNextMinor(SemVer),
    /// `.range("1.0.0"..<"2.0.0")`: the half-open range `[lower, upper)`.
    Range(SemVer, SemVer),
    /// `.exact("1.2.3")`: the single version.
    Exact(SemVer),
    /// `branch: "main"`: tracks the branch tip, never version-solved.
    Branch(String),
    /// `revision: "<sha>"`: pins the named revision, never version-solved.
    Revision(String),
    /// No declared requirement (a remote `.package(url:)` without one):
    /// any version is acceptable; the solver picks the maximal one.
    Any,
}

impl VersionRequirement {
    /// Parses the requirement of a dumped dependency map
    /// (`DescriptionDependency::requirement`): the requirement kind is
    /// the map key, the value list carries the version text. Known keys
    /// with every alias real `dump-package` writers emit are honored;
    /// unknown keys fail closed (§A.2 P2: unknown input is refused, not
    /// dropped).
    ///
    /// # Errors
    ///
    /// [`SwiftpmError::RequirementInvalid`] (`HBR-0524`) when a known
    /// key carries an unparsable value or an unknown key is present.
    pub fn from_dump_requirement(
        map: &BTreeMap<String, Vec<String>>,
    ) -> SwiftpmResult<Option<Self>> {
        let requirement_for = |keys: &[&str]| -> Option<&String> {
            keys.iter()
                .find_map(|key| map.get(*key))
                .and_then(|values| values.first())
        };
        if let Some(value) = requirement_for(&["upToNextMajorVersions", "upToNextMajorVersion"]) {
            return Ok(Some(VersionRequirement::UpToNextMajor(parse_version(
                value,
            )?)));
        }
        if let Some(value) = requirement_for(&["upToNextMinorVersions", "upToNextMinorVersion"]) {
            return Ok(Some(VersionRequirement::UpToNextMinor(parse_version(
                value,
            )?)));
        }
        if let Some(value) = requirement_for(&["ranges", "range"]) {
            return Ok(Some(parse_range(value)?));
        }
        if let Some(value) = requirement_for(&["exact", "exactVersions"]) {
            return Ok(Some(VersionRequirement::Exact(parse_version(value)?)));
        }
        if let Some(value) = requirement_for(&["branch"]) {
            return Ok(Some(VersionRequirement::Branch(value.clone())));
        }
        if let Some(value) = requirement_for(&["revision"]) {
            return Ok(Some(VersionRequirement::Revision(value.clone())));
        }
        // Fail closed on unknown requirement kinds (P2): a requirement
        // map that carries values under none of the known keys names a
        // vocabulary the resolver refuses.
        if map.values().any(|values| !values.is_empty()) {
            let unknown = map
                .iter()
                .find(|(_, values)| !values.is_empty())
                .map_or("", |(key, _)| key.as_str());
            return Err(SwiftpmError::RequirementInvalid {
                detail: format!("the requirement kind {unknown:?} is unknown"),
            });
        }
        Ok(None)
    }

    /// Parses a requirement from the declarative manifest lane: the kind
    /// the parser recorded plus the rendered requirement value. `None`
    /// kind with a `Some` value is ambiguous (`from:` vs `exact:` render
    /// the same text) and fails closed.
    ///
    /// # Errors
    ///
    /// [`SwiftpmError::RequirementInvalid`] (`HBR-0524`) when the value
    /// does not parse for its kind or the kind is missing.
    pub fn from_manifest_requirement(
        kind: Option<DependencyRequirementKind>,
        value: Option<&str>,
    ) -> SwiftpmResult<Self> {
        match (kind, value) {
            (Some(DependencyRequirementKind::UpToNextMajor), Some(value)) => {
                Ok(VersionRequirement::UpToNextMajor(parse_version(value)?))
            }
            (Some(DependencyRequirementKind::UpToNextMinor), Some(value)) => {
                Ok(VersionRequirement::UpToNextMinor(parse_version(value)?))
            }
            (Some(DependencyRequirementKind::Exact), Some(value)) => {
                Ok(VersionRequirement::Exact(parse_version(value)?))
            }
            (Some(DependencyRequirementKind::Range), Some(value)) => Ok(parse_range(value)?),
            (Some(DependencyRequirementKind::Branch), Some(value)) => {
                Ok(VersionRequirement::Branch(value.to_owned()))
            }
            (Some(DependencyRequirementKind::Revision), Some(value)) => {
                Ok(VersionRequirement::Revision(value.to_owned()))
            }
            // A remote dependency declared without any requirement is
            // the unversioned `.package(url:)` form: any version.
            (None, None) => Ok(VersionRequirement::Any),
            (None, Some(value)) => Err(SwiftpmError::RequirementInvalid {
                detail: format!(
                    "the requirement {value:?} lacks its kind record; re-dump the manifest \
                     with a swift toolchain so `from:` and `exact:` are distinguishable"
                ),
            }),
            (Some(_), None) => Err(SwiftpmError::RequirementInvalid {
                detail: "the requirement kind is declared without a value".to_owned(),
            }),
        }
    }

    /// Whether `version` satisfies this requirement; `false` for the
    /// non-version forms (they never participate in the solve).
    #[must_use]
    pub fn contains(&self, version: &SemVer) -> bool {
        self.interval()
            .is_none_or(|interval| interval.contains(version))
    }

    /// The version interval this requirement admits, or `None` for the
    /// non-version forms (branch, revision).
    #[must_use]
    pub fn interval(&self) -> Option<Interval> {
        match self {
            VersionRequirement::UpToNextMajor(from) => Some(Interval {
                lower: Some((from.clone(), true)),
                upper: Some((SemVer::from_triple([from.major + 1, 0, 0]), false)),
            }),
            VersionRequirement::UpToNextMinor(from) => Some(Interval {
                lower: Some((from.clone(), true)),
                upper: Some((SemVer::from_triple([from.major, from.minor + 1, 0]), false)),
            }),
            VersionRequirement::Range(lower, upper) => Some(Interval {
                lower: Some((lower.clone(), true)),
                upper: Some((upper.clone(), false)),
            }),
            VersionRequirement::Exact(version) => Some(Interval {
                lower: Some((version.clone(), true)),
                // Inclusive upper: an exact requirement admits exactly the
                // one version.
                upper: Some((version.clone(), true)),
            }),
            VersionRequirement::Any => Some(Interval {
                lower: None,
                upper: None,
            }),
            VersionRequirement::Branch(_) | VersionRequirement::Revision(_) => None,
        }
    }

    /// The stable rendering used in plans, notes and conflict
    /// derivations.
    #[must_use]
    pub fn render(&self) -> String {
        match self {
            VersionRequirement::UpToNextMajor(from) => {
                format!("from {from} (up to next major)")
            }
            VersionRequirement::UpToNextMinor(from) => {
                format!("from {from} (up to next minor)")
            }
            VersionRequirement::Range(lower, upper) => format!("{lower}..<{upper}"),
            VersionRequirement::Exact(version) => format!("exact {version}"),
            VersionRequirement::Branch(branch) => format!("branch {branch:?}"),
            VersionRequirement::Revision(revision) => format!("revision {revision:?}"),
            VersionRequirement::Any => "any version".to_owned(),
        }
    }
}

/// Parses a version text, mapping failure onto `HBR-0524` with the
/// offending text named.
fn parse_version(text: &str) -> SwiftpmResult<SemVer> {
    SemVer::parse(text).ok_or_else(|| SwiftpmError::RequirementInvalid {
        detail: format!("{text:?} is not a semantic version"),
    })
}

/// Strips a leading requirement-kind word the dumped-manifest lane renders
/// (`range 1.1.0..<2.0.0`): the declarative parser already records the
/// kind in `requirement_kind`, and the version parser reads the bare value.
fn strip_requirement_kind(value: &str) -> &str {
    const KINDS: [&str; 8] = [
        "range",
        "ranges",
        "exact",
        "branch",
        "revision",
        "upToNextMajor",
        "upToNextMinor",
        "any",
    ];
    match value.split_once(' ') {
        Some((kind, rest)) if KINDS.contains(&kind) => rest.trim_start(),
        _ => value,
    }
}

/// Parses a `lower..<upper` range text into a
/// [`VersionRequirement::Range`].
fn parse_range(text: &str) -> SwiftpmResult<VersionRequirement> {
    let (lower, upper) =
        text.split_once("..<")
            .ok_or_else(|| SwiftpmError::RequirementInvalid {
                detail: format!("{text:?} is not a `lower..<upper` range"),
            })?;
    Ok(VersionRequirement::Range(
        parse_version(lower.trim())?,
        parse_version(upper.trim())?,
    ))
}

/// One version-solvable dependency request: the target identity, its
/// git location and the requirement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DependencyRequest {
    /// The lowercase package identity (`identity_for_url`).
    pub identity: String,
    /// The git URL the package is fetched from.
    pub location: String,
    /// The declared requirement.
    pub requirement: VersionRequirement,
}

/// The empty mirrors configuration the default options carry.
static EMPTY_MIRRORS: MirrorsConfig = MirrorsConfig { rules: Vec::new() };

/// The resolve-lane options (HM-51 scope: "Registry identities
/// (SE-0292 HTTP API), mirrors.json, netrc credentials, --offline"):
/// the mirrors configuration every fetch URL rides through, the
/// `--offline` mode that resolves from recorded pins with zero
/// network, and the recorded pins offline consumes.
#[derive(Clone, Copy, Debug)]
pub struct ResolveOptions<'a> {
    /// The mirrors configuration; empty means no remapping.
    pub mirrors: &'a MirrorsConfig,
    /// `--offline`: resolution comes from `pins` alone; any dependency
    /// without a recorded pin fails closed (`HBR-0508`) and no git
    /// invocation is made at all.
    pub offline: bool,
    /// The recorded pins: `--offline` consumes them exclusively, and
    /// online resolution reuses a pin whose version still satisfies the
    /// requirement (`SwiftPM`'s resolve keeps valid pins; only
    /// `--update`-named identities re-solve).
    pub pins: Option<&'a PackageResolved>,
    /// The identities `--update` names; only these re-solve when a pin
    /// exists.
    pub update: &'a [String],
}

impl ResolveOptions<'_> {
    /// The default options: no mirrors, online, no pin override.
    #[must_use]
    pub fn none() -> Self {
        ResolveOptions {
            mirrors: &EMPTY_MIRRORS,
            offline: false,
            pins: None,
            update: &[],
        }
    }
}

// ---------------------------------------------------------------------------
// The version index
// ---------------------------------------------------------------------------

/// The version metadata the solver consumes: the available versions per
/// package identity and the dependency requirements each version
/// carries. The driving entry builds it from the real git edges; tests
/// build it by hand (T1).
#[derive(Clone, Debug, Default)]
pub struct PackageIndex {
    /// Available versions per identity, sorted descending (candidates
    /// are tried highest-first).
    versions: BTreeMap<String, Vec<SemVer>>,
    /// Requirements per (identity, version), in declaration order.
    requirements: BTreeMap<(String, SemVer), Vec<DependencyRequest>>,
}

impl PackageIndex {
    /// Creates an empty index.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds candidate versions for one identity (duplicates collapse;
    /// the list stays sorted descending).
    pub fn add_versions(&mut self, identity: &str, versions: impl IntoIterator<Item = SemVer>) {
        let entry = self.versions.entry(identity.to_owned()).or_default();
        for version in versions {
            if !entry.contains(&version) {
                entry.push(version);
            }
        }
        entry.sort_unstable_by(|a, b| b.cmp(a));
    }

    /// Records the dependency requests one package version carries.
    pub fn add_requirements(
        &mut self,
        identity: &str,
        version: &SemVer,
        requests: Vec<DependencyRequest>,
    ) {
        self.requirements
            .insert((identity.to_owned(), version.clone()), requests);
    }

    /// Drops one candidate version (a revision whose manifest cannot be
    /// read or evaluated on this toolchain is not a candidate at all).
    pub fn drop_version(&mut self, identity: &str, version: &SemVer) {
        if let Some(entry) = self.versions.get_mut(identity) {
            entry.retain(|candidate| candidate != version);
        }
        self.requirements
            .remove(&(identity.to_owned(), version.clone()));
    }

    /// The available versions of one identity, descending.
    #[must_use]
    pub fn versions_of(&self, identity: &str) -> &[SemVer] {
        self.versions.get(identity).map_or(&[], Vec::as_slice)
    }

    /// The requests one (identity, version) carries.
    #[must_use]
    pub fn requirements_of(&self, identity: &str, version: &SemVer) -> &[DependencyRequest] {
        self.requirements
            .get(&(identity.to_owned(), version.clone()))
            .map_or(&[], Vec::as_slice)
    }

    /// Whether the index knows any versions for the identity at all.
    #[must_use]
    pub fn knows(&self, identity: &str) -> bool {
        self.versions.contains_key(identity)
    }
}

// ---------------------------------------------------------------------------
// Intervals and constraints
// ---------------------------------------------------------------------------

/// A half-open interval over the ordered [`SemVer`] space; `None` bounds
/// are unbounded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Interval {
    /// The lower bound with its inclusivity.
    pub lower: Option<(SemVer, bool)>,
    /// The upper bound with its inclusivity.
    pub upper: Option<(SemVer, bool)>,
}

impl Interval {
    /// Whether the version lies inside the interval.
    #[must_use]
    pub fn contains(&self, version: &SemVer) -> bool {
        let above_lower = self
            .lower
            .as_ref()
            .is_none_or(|(bound, inclusive)| version > bound || (*inclusive && version == bound));
        let below_upper = self
            .upper
            .as_ref()
            .is_none_or(|(bound, inclusive)| version < bound || (*inclusive && version == bound));
        above_lower && below_upper
    }
}

/// Where one constraint came from: the root package's own requirements
/// or one decided package version's dependency edge (the derivation
/// chain names both).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConstraintSource {
    /// The root package (or the folded transitive requirements of a
    /// branch/revision pin — the driving entry folds them at the root,
    /// see the module docs).
    Root,
    /// One decided package version.
    Package {
        /// The requiring package identity.
        identity: String,
        /// The decided version.
        version: SemVer,
    },
}

impl ConstraintSource {
    /// The stable rendering used in conflict derivations.
    #[must_use]
    pub fn render(&self) -> String {
        match self {
            ConstraintSource::Root => "the root package".to_owned(),
            ConstraintSource::Package { identity, version } => {
                format!("{identity} {version}")
            }
        }
    }
}

/// One link of a conflict derivation: who requires what, and with which
/// requirement. The A2 diagnostic renders the whole chain.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConflictLink {
    /// The requiring side (root or a package version).
    pub source: ConstraintSource,
    /// The required package identity.
    pub target: String,
    /// The requirement text (already rendered).
    pub requirement: String,
}

/// The recorded derivation of an unsatisfiable graph: the chain of
/// requirement edges that emptied a version domain, plus the failed
/// package.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConflictDerivation {
    /// The package whose version domain became empty.
    pub failed: String,
    /// The chain of conflicting requirement edges, in derivation order.
    pub chain: Vec<ConflictLink>,
}

impl ConflictDerivation {
    /// The single-line rendering the diagnostic detail carries: every
    /// link rendered, joined by `"; "`.
    #[must_use]
    pub fn render(&self) -> String {
        let mut rendered = String::new();
        for (index, link) in self.chain.iter().enumerate() {
            if index > 0 {
                rendered.push_str("; ");
            }
            let _ = write!(
                rendered,
                "{} depends on {} {}",
                link.source.render(),
                link.target,
                link.requirement
            );
        }
        rendered
    }
}

// ---------------------------------------------------------------------------
// The solver
// ---------------------------------------------------------------------------

/// The incompatibility-driven search state: decisions in order plus the
/// requirement constraints each decided edge adds.
struct Solver<'index> {
    index: &'index PackageIndex,
    /// Requirement constraints per package, in insertion order.
    constraints: BTreeMap<String, Vec<(ConstraintSource, VersionRequirement)>>,
    /// Decided packages in decision order (the backtrack stack).
    decisions: Vec<String>,
    /// The chosen version per decided package.
    chosen: BTreeMap<String, SemVer>,
    /// The last dead-end derivation observed (the failure explanation
    /// when the whole search exhausts).
    last_dead_end: Option<ConflictDerivation>,
}

impl<'index> Solver<'index> {
    /// Creates a solver over root-level version requests.
    fn new(index: &'index PackageIndex, root: &[DependencyRequest]) -> Self {
        let mut constraints: BTreeMap<String, Vec<(ConstraintSource, VersionRequirement)>> =
            BTreeMap::new();
        for request in root {
            constraints
                .entry(request.identity.clone())
                .or_default()
                .push((ConstraintSource::Root, request.requirement.clone()));
        }
        Solver {
            index,
            constraints,
            decisions: Vec::new(),
            chosen: BTreeMap::new(),
            last_dead_end: None,
        }
    }

    /// The versions of `identity` that satisfy every constraint on it
    /// (descending).
    fn domain(&self, identity: &str) -> Vec<&SemVer> {
        let Some(versions) = self.index.versions.get(identity) else {
            return Vec::new();
        };
        let empty: Vec<(ConstraintSource, VersionRequirement)> = Vec::new();
        let constraints = self.constraints.get(identity).unwrap_or(&empty);
        versions
            .iter()
            .filter(|version| {
                constraints
                    .iter()
                    .all(|(_, requirement)| requirement.contains(version))
            })
            .collect()
    }

    /// Whether every constraint on already-decided packages is still
    /// satisfied (cycle edges: a decided package may be constrained
    /// after the fact).
    fn decisions_consistent(&self) -> bool {
        for (identity, version) in &self.chosen {
            let empty: Vec<(ConstraintSource, VersionRequirement)> = Vec::new();
            let constraints = self.constraints.get(identity).unwrap_or(&empty);
            if constraints
                .iter()
                .any(|(_, requirement)| !requirement.contains(version))
            {
                return false;
            }
        }
        true
    }

    /// Adds one package version's dependency edges as constraints.
    fn expand(&mut self, identity: &str, version: &SemVer) {
        for request in self.index.requirements_of(identity, version) {
            self.constraints
                .entry(request.identity.clone())
                .or_default()
                .push((
                    ConstraintSource::Package {
                        identity: identity.to_owned(),
                        version: version.clone(),
                    },
                    request.requirement.clone(),
                ));
        }
    }

    /// Builds the derivation for a dead end at `failed`: the constraints
    /// on `failed` (the immediate conflicting requirements) plus, one
    /// level up, the root constraints that pinned each package requirer.
    fn derive(&self, failed: &str) -> ConflictDerivation {
        let mut chain = Vec::new();
        let mut seen = BTreeSet::new();
        let empty: Vec<(ConstraintSource, VersionRequirement)> = Vec::new();
        for (source, requirement) in self.constraints.get(failed).unwrap_or(&empty) {
            seen.insert((source.render(), failed.to_owned(), requirement.render()));
            chain.push(ConflictLink {
                source: source.clone(),
                target: failed.to_owned(),
                requirement: requirement.render(),
            });
        }
        // One level up: why each package requirer sits at its version.
        for link in chain.clone() {
            if let ConstraintSource::Package { identity, .. } = &link.source {
                for (source, requirement) in self.constraints.get(identity).unwrap_or(&empty) {
                    let key = (source.render(), identity.clone(), requirement.render());
                    if seen.insert(key) {
                        chain.push(ConflictLink {
                            source: source.clone(),
                            target: identity.clone(),
                            requirement: requirement.render(),
                        });
                    }
                }
            }
        }
        ConflictDerivation {
            failed: failed.to_owned(),
            chain,
        }
    }

    /// Runs the search: deterministic fewest-candidates-first decision
    /// rule, highest-first candidate order, chronological backtracking.
    /// The first complete assignment is the maximal one along the search
    /// path (the `SwiftPM` choice on the pin fixtures).
    fn search(&mut self) -> SwiftpmResult<BTreeMap<String, SemVer>> {
        // The undecided constrained packages with their domain sizes.
        let mut pending: Vec<(usize, &String)> = self
            .constraints
            .keys()
            .filter(|identity| !self.chosen.contains_key(*identity))
            .map(|identity| (self.domain(identity).len(), identity))
            .collect();
        if pending.is_empty() {
            return Ok(self.chosen.clone());
        }
        pending.sort_by_key(|(size, identity)| (*size, (*identity).clone()));
        let (size, identity) = pending[0];
        let identity = identity.clone();
        if size == 0 {
            let derivation = self.derive(&identity);
            self.last_dead_end = Some(derivation.clone());
            return Err(SwiftpmError::ResolutionConflict {
                detail: derivation.render(),
            });
        }
        let candidates: Vec<SemVer> = self.domain(&identity).into_iter().cloned().collect();
        for version in candidates {
            self.decisions.push(identity.clone());
            self.chosen.insert(identity.clone(), version.clone());
            self.expand(&identity, &version);
            if !self.decisions_consistent() {
                let derivation = self.derive(&identity);
                self.last_dead_end = Some(derivation.clone());
                self.undo(&identity);
                continue;
            }
            match self.search() {
                Ok(solution) => return Ok(solution),
                Err(_) => self.undo(&identity),
            }
        }
        // Every candidate of this package failed deeper down; the
        // surfaced explanation is the deepest dead end recorded.
        self.last_dead_end.clone().map_or_else(
            || {
                Err(SwiftpmError::RequirementInvalid {
                    detail: "the search exhausted without a recorded derivation".to_owned(),
                })
            },
            |derivation| {
                Err(SwiftpmError::ResolutionConflict {
                    detail: derivation.render(),
                })
            },
        )
    }

    /// Undoes one decision and the constraints its expansion added
    /// (exactly the entries the expansion pushed, even for duplicate
    /// targets inside one manifest).
    fn undo(&mut self, identity: &str) {
        let version = &self.chosen[identity];
        let mut removed_counts: BTreeMap<String, usize> = BTreeMap::new();
        for request in self.index.requirements_of(identity, version) {
            *removed_counts.entry(request.identity.clone()).or_default() += 1;
        }
        for (target, count) in removed_counts {
            if let Some(entries) = self.constraints.get_mut(&target) {
                let keep = entries.len().saturating_sub(count);
                entries.truncate(keep);
                if entries.is_empty() {
                    self.constraints.remove(&target);
                }
            }
        }
        self.chosen.remove(identity);
        self.decisions.pop();
    }
}

/// The resolved selection of one package: what was chosen and where it
/// comes from (the shape the `Package.resolved` writer consumes).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackageSelection {
    /// The package identity.
    pub identity: String,
    /// The git URL (remote pins) or the resolved location.
    pub location: String,
    /// The chosen version, when the pin is version-based.
    pub version: Option<SemVer>,
    /// The tracked branch, when the pin is branch-based.
    pub branch: Option<String>,
    /// The pinned revision: the commit the tag names, the branch tip, or
    /// the named revision.
    pub revision: String,
}

/// The outcome of resolution: version selections, branch/revision pins,
/// and the path dependencies that never entered the solve.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ResolutionPlan {
    /// The resolved selections keyed by package identity (sorted).
    pub selections: BTreeMap<String, PackageSelection>,
    /// The path dependencies keyed by identity, carrying the declared
    /// path as written in the requiring manifest.
    pub paths: BTreeMap<String, String>,
}

/// Resolves the version subproblem over a caller-built index (the pure
/// entry, T1): root-level version requirements plus every package
/// version's recorded requests. Branch/revision requests are refused
/// here — they never enter the solve; the driving entry records them
/// before calling.
///
/// # Errors
///
/// [`SwiftpmError::ResolutionConflict`] (`HBR-0523`) when no version
/// assignment satisfies every requirement (HM-51 A2: the diagnostic
/// names the conflicting requirements); [`SwiftpmError::RequirementInvalid`]
/// (`HBR-0524`) when the requests carry non-version requirements or
/// reference packages the index does not know.
pub fn resolve_versions(
    root: &[DependencyRequest],
    index: &PackageIndex,
) -> SwiftpmResult<ResolutionPlan> {
    for request in root {
        if matches!(
            request.requirement,
            VersionRequirement::Branch(_) | VersionRequirement::Revision(_)
        ) {
            return Err(SwiftpmError::RequirementInvalid {
                detail: format!(
                    "{} carries a non-version requirement ({}) that never enters the solve; \
                     record it through the driving entry instead",
                    request.identity,
                    request.requirement.render()
                ),
            });
        }
        if !index.knows(&request.identity) {
            return Err(SwiftpmError::RequirementInvalid {
                detail: format!("the index carries no versions for {}", request.identity),
            });
        }
    }
    let mut solver = Solver::new(index, root);
    let solution = solver.search()?;
    // Package locations come from the edges that point at them (root
    // requests first, then index edges in deterministic order).
    let mut locations = BTreeMap::new();
    for request in root {
        locations
            .entry(request.identity.clone())
            .or_insert_with(|| request.location.clone());
    }
    for requests in index.requirements.values() {
        for request in requests {
            locations
                .entry(request.identity.clone())
                .or_insert_with(|| request.location.clone());
        }
    }
    let mut selections = BTreeMap::new();
    // Post-check (belt and braces): every selected version satisfies
    // every constraint that references it.
    for (identity, version) in &solution {
        let empty: Vec<(ConstraintSource, VersionRequirement)> = Vec::new();
        let constraints = solver.constraints.get(identity).unwrap_or(&empty);
        for (source, requirement) in constraints {
            if !requirement.contains(version) {
                return Err(SwiftpmError::ResolutionConflict {
                    detail: format!(
                        "the solver chose {version} for {identity} violating {} ({}) — an \
                         internal invariant broke; please report",
                        source.render(),
                        requirement.render()
                    ),
                });
            }
        }
        selections.insert(
            identity.clone(),
            PackageSelection {
                identity: identity.clone(),
                location: locations.get(identity).cloned().unwrap_or_default(),
                version: Some(version.clone()),
                branch: None,
                revision: String::new(),
            },
        );
    }
    Ok(ResolutionPlan {
        selections,
        paths: BTreeMap::new(),
    })
}

// ---------------------------------------------------------------------------
// The driving entry: the real git seams
// ---------------------------------------------------------------------------
/// The §A.6-scrubbed spawn context for the resolution edges (the
/// `fetch.rs::GitSeam` shape): driver, package root and raw env ride
/// together.
struct ResolveSeam<'a> {
    driver: &'a dyn ToolDriver,
    package_root: &'a Path,
    raw_env: &'a BTreeMap<String, String>,
}

impl ResolveSeam<'_> {
    /// Runs one git invocation through the seam with the §A.6-scrubbed
    /// env (the fetch lane's contract: the child sees exactly the
    /// whitelist; TMPDIR is redirected under the package state root).
    fn run(&self, argv: &[&str]) -> SwiftpmResult<String> {
        self.run_in(argv, self.package_root)
    }

    /// Runs one git invocation through the seam from an explicit working
    /// directory (the dependency mirrors under `.hobereau/deps` read their
    /// own repository).
    fn run_in(&self, argv: &[&str], cwd: &Path) -> SwiftpmResult<String> {
        let tmp_dir = self.package_root.join(".hobereau").join("tmp");
        let env = EnvPolicy::from_env(self.raw_env, &tmp_dir).scrub();
        let request = ToolRequest {
            argv: argv.iter().map(ToString::to_string).collect(),
            env,
            cwd: cwd.to_path_buf(),
            tag: RESOLVE_TAG.to_owned(),
            ..ToolRequest::default()
        };
        let stage = argv.first().map_or("", |argv0| argv0.as_ref());
        let purpose = argv.iter().skip(1).copied().collect::<Vec<_>>().join(" ");
        let response =
            self.driver
                .run(&request)
                .map_err(|diagnostic| SwiftpmError::FetchFailed {
                    detail: format!(
                        "git {stage} {purpose}: the ToolDriver seam refused the invocation: \
                         {diagnostic:?}"
                    ),
                })?;
        if response.exit != 0 {
            return Err(SwiftpmError::FetchFailed {
                detail: format!(
                    "git {stage} {purpose} exited {} with stderr: {}",
                    response.exit,
                    String::from_utf8_lossy(&response.stderr).trim()
                ),
            });
        }
        Ok(String::from_utf8_lossy(&response.stdout).into_owned())
    }
}

/// Parses `git ls-remote --tags` output into `tag -> commit sha`. An
/// annotated tag appears twice (`refs/tags/1.2.3` pointing at the tag
/// object, `refs/tags/1.2.3^{}` peeled to the commit); the peeled commit
/// wins. Tags that are not plain version names stay in the map (the
/// caller decides what to do with them).
#[must_use]
pub fn parse_ls_remote_tags(stdout: &str) -> BTreeMap<String, String> {
    let mut tags = BTreeMap::new();
    for line in stdout.lines() {
        let mut parts = line.split_whitespace();
        let Some(sha) = parts.next() else {
            continue;
        };
        let Some(reference) = parts.next() else {
            continue;
        };
        let Some(tag) = reference.strip_prefix("refs/tags/") else {
            continue;
        };
        if let Some(peeled) = tag.strip_suffix("^{}") {
            tags.insert(peeled.to_owned(), sha.to_owned());
        } else {
            tags.entry(tag.to_owned()).or_insert_with(|| sha.to_owned());
        }
    }
    tags
}

/// Extracts the branch tip sha from `git ls-remote <url> <branch>`
/// output: the `refs/heads/<branch>` line, or the first line when git
/// matched by pattern.
#[must_use]
pub fn parse_ls_remote_branch(stdout: &str, branch: &str) -> Option<String> {
    let exact = format!("refs/heads/{branch}");
    let mut first = None;
    for line in stdout.lines() {
        let mut parts = line.split_whitespace();
        let Some(sha) = parts.next() else {
            continue;
        };
        let Some(reference) = parts.next() else {
            continue;
        };
        if reference == exact {
            return Some(sha.to_owned());
        }
        if first.is_none() {
            first = Some(sha.to_owned());
        }
    }
    first
}

/// One unit of the resolution worklist: list a package's tags, or load
/// one manifest at a revision.
enum Pending {
    /// List the tags of one (identity, url) pair.
    Tags {
        /// The package identity the URL resolves to.
        identity: String,
        /// The git URL.
        url: String,
    },
    /// Load the manifest of one package (or the root when `identity` is
    /// `None`) at one revision.
    Manifest {
        /// The owning package identity.
        identity: Option<String>,
        /// The owning package version, when the owner is version-pinned.
        version: Option<SemVer>,
        /// The revision to read `Package.swift` from.
        revision: String,
    },
}

/// The mutable graph-building state between the worklist phases: the
/// index under construction, the pins recorded so far, the discovery
/// bookkeeping and the root-level version requests.
struct GraphBuilder<'a> {
    /// The resolve-lane options (mirrors, offline, pins).
    options: ResolveOptions<'a>,
    /// The path dependencies discovered so far.
    paths: BTreeMap<String, String>,
    /// The version index under construction.
    index: PackageIndex,
    /// The branch/revision pins recorded so far.
    pinned: BTreeMap<String, PackageSelection>,
    /// The root-level version requests the solve consumes.
    version_requests: Vec<DependencyRequest>,
    /// The tag shas per identity (revision bookkeeping for version pins).
    tag_shas: BTreeMap<String, BTreeMap<String, String>>,
    /// Locations per identity (the URL each package is listed from).
    locations: BTreeMap<String, String>,
    /// Identities whose tags were already listed.
    listed: BTreeSet<String>,
    /// Revisions whose manifests were already loaded.
    manifest_shas: BTreeSet<String>,
    /// The pending work items.
    worklist: VecDeque<Pending>,
}

impl<'a> GraphBuilder<'a> {
    /// Creates a builder seeded with the root's path dependencies and
    /// the resolve-lane options.
    fn new(paths: BTreeMap<String, String>, options: ResolveOptions<'a>) -> Self {
        GraphBuilder {
            options,
            paths,
            index: PackageIndex::new(),
            pinned: BTreeMap::new(),
            version_requests: Vec::new(),
            tag_shas: BTreeMap::new(),
            locations: BTreeMap::new(),
            listed: BTreeSet::new(),
            manifest_shas: BTreeSet::new(),
            worklist: VecDeque::new(),
        }
    }

    /// Ingests one dependency request: branch/revision requirements pin
    /// directly (and queue a manifest load); version requirements either
    /// become root constraints (`is_root`) or only drive discovery —
    /// transitive version requirements enter the solve as edges of the
    /// decided package version that declares them, so the derivation
    /// names the requirer (HM-51 A2).
    fn ingest_request(
        &mut self,
        seam: &ResolveSeam<'_>,
        request: &DependencyRequest,
        is_root: bool,
    ) -> SwiftpmResult<()> {
        match &request.requirement {
            VersionRequirement::Branch(branch) => {
                // Mirrors remap the fetch URL only (HM-51 A4); the
                // recorded selection keeps the source URL.
                self.locations
                    .entry(request.identity.clone())
                    .or_insert_with(|| request.location.clone());
                let fetch = self.options.mirrors.fetch_url(&request.location);
                let tip = seam
                    .run(&["git", "ls-remote", fetch.as_ref(), branch])
                    .and_then(|stdout| {
                        parse_ls_remote_branch(&stdout, branch).ok_or_else(|| {
                            SwiftpmError::FetchFailed {
                                detail: format!(
                                    "git ls-remote {} {branch}: no matching ref in the output",
                                    request.location
                                ),
                            }
                        })
                    })?;
                self.pinned.insert(
                    request.identity.clone(),
                    PackageSelection {
                        identity: request.identity.clone(),
                        location: request.location.clone(),
                        version: None,
                        branch: Some(branch.clone()),
                        revision: tip.clone(),
                    },
                );
                self.worklist.push_back(Pending::Manifest {
                    identity: Some(request.identity.clone()),
                    version: None,
                    revision: tip,
                });
            }
            VersionRequirement::Revision(revision) => {
                self.locations
                    .entry(request.identity.clone())
                    .or_insert_with(|| request.location.clone());
                self.pinned.insert(
                    request.identity.clone(),
                    PackageSelection {
                        identity: request.identity.clone(),
                        location: request.location.clone(),
                        version: None,
                        branch: None,
                        revision: revision.clone(),
                    },
                );
                self.worklist.push_back(Pending::Manifest {
                    identity: Some(request.identity.clone()),
                    version: None,
                    revision: revision.clone(),
                });
            }
            VersionRequirement::Any
            | VersionRequirement::UpToNextMajor(_)
            | VersionRequirement::UpToNextMinor(_)
            | VersionRequirement::Range(_, _)
            | VersionRequirement::Exact(_) => {
                // Pin reuse (SwiftPM resolve keeps valid pins; only the
                // `--update`-named identities re-solve): a pin whose
                // version satisfies the requirement records the
                // selection directly, and its manifest at the pinned
                // revision still feeds the transitives.
                if self.reuse_pin(request) {
                    return Ok(());
                }
                if is_root {
                    self.version_requests.push(request.clone());
                }
                if self.listed.insert(request.identity.clone()) {
                    self.locations
                        .entry(request.identity.clone())
                        .or_insert_with(|| request.location.clone());
                    // Mirrors remap the listing URL only (HM-51 A4); the
                    // recorded selection keeps the source URL.
                    let fetch = self.options.mirrors.fetch_url(&request.location);
                    self.worklist.push_back(Pending::Tags {
                        identity: request.identity.clone(),
                        url: fetch.into_owned(),
                    });
                }
            }
        }
        Ok(())
    }

    /// Reuses a recorded pin for `request` when one applies: the pin
    /// exists, the identity is not `--update`-named, and the pinned
    /// version (when any) satisfies the requirement. Records the
    /// selection and queues the pinned revision's manifest for the
    /// transitives. Returns whether the pin was reused.
    fn reuse_pin(&mut self, request: &DependencyRequest) -> bool {
        let Some(pins) = self.options.pins else {
            return false;
        };
        if self
            .options
            .update
            .iter()
            .any(|identity| identity == &request.identity)
        {
            return false;
        }
        let Some(pin) = pins.pin_for(&request.identity) else {
            return false;
        };
        let version = match pin.version.as_deref() {
            Some(text) => match SemVer::parse(text) {
                Some(version) if request.requirement.contains(&version) => version,
                _ => return false,
            },
            // A branch/revision-backed pin still rides for a version
            // request? No: SwiftPM re-solves version requirements whose
            // pin carries no version.
            None => return false,
        };
        self.locations
            .entry(request.identity.clone())
            .or_insert_with(|| pin.location.clone());
        self.pinned.insert(
            request.identity.clone(),
            PackageSelection {
                identity: request.identity.clone(),
                location: pin.location.clone(),
                version: Some(version.clone()),
                branch: None,
                revision: pin.revision.clone().unwrap_or_default(),
            },
        );
        if self.listed.insert(request.identity.clone())
            && let Some(revision) = pin.revision.clone()
        {
            self.worklist.push_back(Pending::Manifest {
                identity: Some(request.identity.clone()),
                version: Some(version),
                revision,
            });
        }
        true
    }

    /// Processes one worklist item: list tags (then schedule every
    /// candidate version's manifest) or load one manifest (feeding new
    /// requests and index entries).
    fn process(&mut self, seam: &ResolveSeam<'_>, item: Pending) -> SwiftpmResult<()> {
        match item {
            Pending::Tags { identity, url } => {
                let stdout = seam.run(&["git", "ls-remote", "--tags", &url])?;
                let tags = parse_ls_remote_tags(&stdout);
                let mut versions = Vec::new();
                let mut shas = BTreeMap::new();
                for (tag, sha) in &tags {
                    if let Some(version) = SemVer::parse(tag) {
                        shas.insert(version.to_string(), sha.clone());
                        versions.push(version);
                    }
                }
                self.tag_shas.insert(identity.clone(), shas);
                self.index.add_versions(&identity, versions);
                for version in self.index.versions_of(&identity).to_vec() {
                    let sha = self.tag_shas[&identity]
                        .get(&version.to_string())
                        .cloned()
                        .ok_or_else(|| SwiftpmError::RequirementInvalid {
                            detail: format!("the tag {version} of {identity} has no recorded sha"),
                        })?;
                    self.worklist.push_back(Pending::Manifest {
                        identity: Some(identity.clone()),
                        version: Some(version),
                        revision: sha,
                    });
                }
                Ok(())
            }
            Pending::Manifest {
                identity,
                version,
                revision,
            } => {
                if !self.manifest_shas.insert(revision.clone()) {
                    return Ok(());
                }
                let url = identity
                    .as_ref()
                    .and_then(|identity| self.locations.get(identity))
                    .cloned();
                let manifest = match manifest_at_revision(
                    seam,
                    identity.as_deref(),
                    url.as_deref(),
                    &revision,
                ) {
                    Ok(manifest) => manifest,
                    // A candidate revision whose manifest cannot be read or
                    // evaluated on this toolchain (an imperative manifest
                    // needing a newer `swift-tools-version`) is not a
                    // candidate: drop it and keep solving, instead of
                    // failing the whole graph.
                    Err(error) => {
                        if let (Some(identity), Some(version)) = (&identity, &version) {
                            self.index.drop_version(identity, version);
                            return Ok(());
                        }
                        return Err(error);
                    }
                };
                let (requests, manifest_paths) = requests_from_manifest(&manifest, false)?;
                for (path_identity, path) in manifest_paths {
                    self.paths.entry(path_identity).or_insert(path);
                }
                if let (Some(owner), Some(owner_version)) = (&identity, &version) {
                    self.index
                        .add_requirements(owner, owner_version, requests.clone());
                }
                // A reused or directly pinned package never enters the
                // version solve, so its manifest's version requirements
                // join the root constraint set: an unpinned transitive
                // dependency of a pinned package (swift-docc-plugin's
                // swift-docc-symbolkit) is still resolved and pinned.
                let owner_is_pinned = identity
                    .as_ref()
                    .is_some_and(|owner| self.pinned.contains_key(owner));
                for request in &requests {
                    self.ingest_request(seam, request, owner_is_pinned)?;
                }
                Ok(())
            }
        }
    }
}

/// Extracts the resolution requests and path dependencies from one
/// parsed manifest (the real declarative-subset parser's output): path
/// dependencies ride [`ResolutionPlan::paths`], remote ones become
/// requests keyed by their `identity_for_url` identity.
fn requests_from_manifest(
    manifest: &PackageManifest,
    is_root: bool,
) -> SwiftpmResult<(Vec<DependencyRequest>, BTreeMap<String, String>)> {
    let mut requests = Vec::new();
    let mut paths = BTreeMap::new();
    for dependency in &manifest.dependencies {
        // SwiftPM prunes a package dependency the macOS build graph does
        // not require: the root manifest keeps its declared dependencies
        // except those only non-macOS target conditions reference
        // (`combine-schedulers`'s `opencombine`), while a dependency
        // package also drops dependencies unreachable from its products
        // (`swift-identified-collections`'s `swift-collections-benchmark`).
        let unused = if is_root {
            manifest.is_platform_excluded_on_macos(dependency)
        } else {
            manifest.is_unused_on_macos(dependency)
        };
        if unused {
            continue;
        }
        if let Some(path) = &dependency.path {
            paths.insert(identity_for_url(path), path.clone());
            continue;
        }
        let Some(url) = &dependency.url else {
            continue;
        };
        let requirement = VersionRequirement::from_manifest_requirement(
            dependency.requirement_kind,
            dependency
                .requirement
                .as_deref()
                .map(strip_requirement_kind),
        )?;
        requests.push(DependencyRequest {
            identity: identity_for_url(url),
            location: url.clone(),
            requirement,
        });
    }
    Ok((requests, paths))
}

/// Loads and parses one manifest at a revision through the real seam:
/// `git show <revision>:Package.swift`, then the declarative-subset
/// parser. A manifest outside the subset cannot feed resolution (there
/// is no checkout to dump from) and fails closed.
fn manifest_at_revision(
    seam: &ResolveSeam<'_>,
    identity: Option<&str>,
    url: Option<&str>,
    revision: &str,
) -> SwiftpmResult<PackageManifest> {
    let reference = format!("{revision}:Package.swift");
    let text = match (identity, url) {
        (Some(identity), Some(url)) => {
            // A remote dependency's revision object lives in its own
            // repository, not in the package root: when the root cannot
            // show it, mirror the dependency under the state root on first
            // use (blobless, so only the manifest blob is fetched) and read
            // the manifest from the mirror.
            if let Ok(text) = seam.run(&["git", "show", &reference]) {
                text
            } else {
                let mirror = dependency_mirror(seam, identity, url)?;
                seam.run_in(&["git", "show", &reference], &mirror)?
            }
        }
        _ => seam.run(&["git", "show", &reference])?,
    };
    match parse_manifest(&text) {
        Ok(manifest) => Ok(manifest),
        // An imperative manifest (SwiftPM's own `var`-based manifests) is
        // outside the declarative subset; the dump fallback reads its
        // requirements instead, so a candidate revision whose manifest
        // needs the toolchain to evaluate still feeds the solver.
        Err(reason) => dumped_manifest_at_revision(seam, revision, &text).map_err(|detail| {
            SwiftpmError::RequirementInvalid {
                detail: format!(
                    "the manifest at {revision} is outside the declarative subset: {} ({}): {} \
                     (dump fallback: {detail})",
                    reason.construct, reason.span.start, reason.detail
                ),
            }
        }),
    }
}

/// Evaluates an imperative manifest at a revision through the dump
/// fallback: the manifest text lands in a scratch package under the state
/// root and `swift package dump-package` returns the typed description.
fn dumped_manifest_at_revision(
    seam: &ResolveSeam<'_>,
    revision: &str,
    text: &str,
) -> Result<PackageManifest, String> {
    let scratch = seam
        .package_root
        .join(".hobereau")
        .join("manifest-probe")
        .join(revision);
    std::fs::create_dir_all(&scratch)
        .map_err(|error| format!("the manifest probe directory is not creatable: {error}"))?;
    std::fs::write(scratch.join("Package.swift"), text)
        .map_err(|error| format!("the manifest probe is not writable: {error}"))?;
    let tmp_dir = seam.package_root.join(".hobereau").join("tmp");
    std::fs::create_dir_all(&tmp_dir)
        .map_err(|error| format!("the dump scratch directory is not creatable: {error}"))?;
    let env = EnvPolicy::from_env(seam.raw_env, &tmp_dir).scrub();
    let request = ToolRequest {
        argv: vec![
            "swift".to_owned(),
            "package".to_owned(),
            "dump-package".to_owned(),
        ],
        env,
        cwd: scratch.clone(),
        tag: RESOLVE_TAG.to_owned(),
        ..ToolRequest::default()
    };
    let response = seam
        .driver
        .run(&request)
        .map_err(|diagnostic| format!("the dump-package probe was refused: {diagnostic:?}"))?;
    if response.exit != 0 {
        return Err(format!(
            "dump-package exited {} with stderr: {}",
            response.exit,
            String::from_utf8_lossy(&response.stderr).trim()
        ));
    }
    let stdout = String::from_utf8_lossy(&response.stdout);
    crate::dump::PackageDescription::from_json(&stdout)
        .and_then(crate::dump::PackageDescription::into_manifest)
        .map_err(|error| format!("{error:?}"))
}

/// The dependency mirror under `<package_root>/.hobereau/deps/<identity>`,
/// cloned blobless on first use so the manifests at candidate revisions
/// can be read without touching the package's own repository.
fn dependency_mirror(seam: &ResolveSeam<'_>, identity: &str, url: &str) -> SwiftpmResult<PathBuf> {
    let mirror = seam
        .package_root
        .join(".hobereau")
        .join("deps")
        .join(identity);
    if !mirror.join(".git").exists() {
        let mirror_dir = mirror.display().to_string();
        seam.run(&[
            "git",
            "clone",
            "--quiet",
            "--no-checkout",
            "--filter=blob:none",
            "--",
            url,
            &mirror_dir,
        ])?;
    }
    Ok(mirror)
}

/// Builds the offline resolution plan from the recorded pins (HM-51
/// scope: `--offline`): one selection per pinned request, the root path
/// dependencies ride unchanged, and every request without a pin fails
/// closed with `HBR-0508`. No network I/O happens on this path.
fn offline_plan(
    requests: &[DependencyRequest],
    paths: BTreeMap<String, String>,
    pins: Option<&PackageResolved>,
) -> SwiftpmResult<ResolutionPlan> {
    let mut selections = BTreeMap::new();
    let recorded = pins.ok_or_else(|| SwiftpmError::DependencyUnpinned {
        detail: "offline resolution requires a recorded Package.resolved".to_owned(),
    })?;
    for request in requests {
        let Some(pin) = recorded.pin_for(&request.identity) else {
            return Err(SwiftpmError::DependencyUnpinned {
                detail: format!(
                    "{} carries no recorded pin and --offline refuses network access",
                    request.identity
                ),
            });
        };
        let version = match pin.version.as_deref() {
            Some(text) => Some(SemVer::parse(text).ok_or_else(|| {
                SwiftpmError::RequirementInvalid {
                    detail: format!(
                        "the recorded pin for {} carries version {text:?}, not a semantic version",
                        request.identity
                    ),
                }
            })?),
            None => None,
        };
        selections.insert(
            request.identity.clone(),
            PackageSelection {
                identity: request.identity.clone(),
                location: pin.location.clone(),
                version,
                branch: pin.branch.clone(),
                revision: pin.revision.clone().unwrap_or_default(),
            },
        );
    }
    Ok(ResolutionPlan { selections, paths })
}

/// Resolves the whole dependency graph of one root package through the
/// real git seams (HM-51 A1/A4): tags are listed with
/// `git ls-remote --tags <url>`, candidate manifests are read with
/// `git show <revision>:Package.swift`, branch pins resolve their tip
/// with `git ls-remote <url> <branch>`, and every selection merges into
/// a [`ResolutionPlan`]. The root manifest arrives already parsed (the
/// load lane owns that step).
///
/// # Errors
///
/// [`SwiftpmError::FetchFailed`] (`HBR-0510`) when a git invocation
/// fails; [`SwiftpmError::ResolutionConflict`] (`HBR-0523`) for an
/// unsatisfiable graph (HM-51 A2); [`SwiftpmError::RequirementInvalid`]
/// (`HBR-0524`) for requirement texts that do not parse.
pub fn resolve_package_graph(
    driver: &impl ToolDriver,
    raw_env: &BTreeMap<String, String>,
    package_root: &Path,
    root: &PackageManifest,
    options: &ResolveOptions<'_>,
) -> SwiftpmResult<ResolutionPlan> {
    let (initial_requests, initial_paths) = requests_from_manifest(root, true)?;
    // --offline (HM-51 scope): the recorded pins ARE the graph — zero
    // git invocations, every unpinned dependency fails closed (P2).
    if options.offline {
        return offline_plan(&initial_requests, initial_paths, options.pins);
    }
    let seam = ResolveSeam {
        driver,
        package_root,
        raw_env,
    };
    let mut builder = GraphBuilder::new(
        initial_paths,
        ResolveOptions {
            mirrors: options.mirrors,
            offline: false,
            pins: options.pins,
            update: options.update,
        },
    );
    for request in &initial_requests {
        builder.ingest_request(&seam, request, true)?;
    }
    while let Some(item) = builder.worklist.pop_front() {
        builder.process(&seam, item)?;
    }

    // Solve the version subproblem, then merge the pinned and path
    // selections into the plan.
    let mut plan = resolve_versions(&builder.version_requests, &builder.index)?;
    for (identity, selection) in builder.pinned {
        plan.selections.insert(identity, selection);
    }
    for (identity, selection) in &mut plan.selections {
        if selection.location.is_empty()
            && let Some(location) = builder.locations.get(identity)
        {
            selection.location.clone_from(location);
        }
        if let Some(version) = &selection.version
            && selection.revision.is_empty()
        {
            selection.revision = builder
                .tag_shas
                .get(identity)
                .and_then(|shas| shas.get(&version.to_string()))
                .cloned()
                .unwrap_or_default();
        }
    }
    plan.paths = builder.paths;
    Ok(plan)
}

// ---------------------------------------------------------------------------
// The SE-0292 registry release listing (the HTTP edge)
// ---------------------------------------------------------------------------

/// One release of a registry package (SE-0292): the version, the release
/// archive URL and its declared SHA-256.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegistryRelease {
    /// The release version.
    pub version: String,
    /// The release archive URL the registry advertises.
    pub url: String,
    /// The declared SHA-256 of the release archive.
    pub sha256: String,
}

/// Fetches one package's release listing through the SE-0292 HTTP API
/// (HM-51 scope: "Registry identities (SE-0292 HTTP API)"): the
/// documented manifest endpoint `{registry-base-url}/{identity}.json`,
/// read with the same `curl` argv shape the HM-50 binary lane uses, on
/// the [`hbr_exec::ToolDriver`] seam with a §A.6-scrubbed env. A netrc
/// file rides as `--netrc-file` (curl consumes the credentials; they
/// never appear in the argv).
///
/// # Errors
///
/// [`SwiftpmError::FetchFailed`] (`HBR-0510`) when the curl invocation
/// fails or the body does not match the releases schema.
pub fn registry_release_listing(
    driver: &impl ToolDriver,
    raw_env: &BTreeMap<String, String>,
    package_root: &Path,
    base_url: &str,
    identity: &str,
    netrc_file: Option<&Path>,
) -> SwiftpmResult<Vec<RegistryRelease>> {
    let tmp_dir = package_root.join(".hobereau").join("tmp");
    let env = EnvPolicy::from_env(raw_env, &tmp_dir).scrub();
    let mut argv: Vec<String> = vec![
        "curl".to_owned(),
        "--fail".to_owned(),
        "--silent".to_owned(),
        "--show-error".to_owned(),
        "--location".to_owned(),
    ];
    if let Some(netrc) = netrc_file {
        argv.push("--netrc-file".to_owned());
        argv.push(netrc.display().to_string());
    }
    argv.push("--".to_owned());
    argv.push(registry_listing_url(base_url, identity));
    let request = ToolRequest {
        argv,
        env,
        cwd: package_root.to_path_buf(),
        tag: RESOLVE_TAG.to_owned(),
        ..ToolRequest::default()
    };
    let response = driver
        .run(&request)
        .map_err(|diagnostic| SwiftpmError::FetchFailed {
            detail: format!(
                "curl registry listing {identity}: the ToolDriver seam refused the \
                 invocation: {diagnostic:?}"
            ),
        })?;
    if response.exit != 0 {
        return Err(SwiftpmError::FetchFailed {
            detail: format!(
                "curl registry listing {identity} exited {} with stderr: {}",
                response.exit,
                String::from_utf8_lossy(&response.stderr).trim()
            ),
        });
    }
    let body: serde_json::Value =
        serde_json::from_slice(&response.stdout).map_err(|error| SwiftpmError::FetchFailed {
            detail: format!("the registry listing for {identity} is not JSON: {error}"),
        })?;
    let releases = body
        .get("releases")
        .ok_or_else(|| SwiftpmError::FetchFailed {
            detail: format!("the registry listing for {identity} carries no releases map"),
        })?;
    let mut parsed = Vec::new();
    if let Some(map) = releases.as_object() {
        for (version, release) in map {
            let url = release
                .get("url")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let sha256 = release
                .get("sha256")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            parsed.push(RegistryRelease {
                version: version.clone(),
                url: url.to_owned(),
                sha256: sha256.to_owned(),
            });
        }
    }
    parsed.sort_by(|a, b| a.version.cmp(&b.version));
    Ok(parsed)
}

#[cfg(test)]
mod tests {
    use super::{VersionRequirement, strip_requirement_kind};

    #[test]
    fn dropping_a_candidate_removes_its_requirements_too() {
        let mut index = super::PackageIndex::new();
        let one = super::SemVer::parse("1.2.0").expect("semver");
        let two = super::SemVer::parse("1.3.0").expect("semver");
        index.add_versions("pkg", [one.clone(), two.clone()]);
        index.add_requirements("pkg", &two, Vec::new());
        index.drop_version("pkg", &two);
        assert_eq!(index.versions_of("pkg"), &[one]);
        assert_eq!(index.requirements_of("pkg", &two).len(), 0);
    }

    #[test]
    fn the_dumped_kind_prefix_is_stripped_before_the_version_parse() {
        // The dump lane renders `{"range": [{"lowerBound": ..}]}` as
        // `range 1.1.0..<2.0.0`; the requirement parser reads the bare
        // value because the kind rides `requirement_kind`.
        assert_eq!(
            strip_requirement_kind("range 1.1.0..<2.0.0"),
            "1.1.0..<2.0.0"
        );
        assert_eq!(strip_requirement_kind("1.1.0..<2.0.0"), "1.1.0..<2.0.0");
        assert_eq!(strip_requirement_kind("exact 1.2.3"), "1.2.3");
        let parsed = VersionRequirement::from_manifest_requirement(
            Some(crate::manifest::DependencyRequirementKind::Range),
            Some(strip_requirement_kind("range 1.1.0..<2.0.0")),
        )
        .expect("the stripped range parses");
        assert_eq!(parsed.render(), "1.1.0..<2.0.0");
    }
}
