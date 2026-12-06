//! Deterministic generator for the cross-game tag compatibility database.
//! It owns deriving the per-field verdicts and writing them; browsing them
//! belongs to Baboon's `app::help::tag_compat` and conversion policy to
//! `app::import::conversion`.
//!
//! ## Why this is a build step and not a runtime computation
//!
//! The answer is a pure function of the pinned `definitions/` submodule, so
//! computing it per launch would make every user pay for a result that cannot
//! change between bumps — and would leave nothing to review, pin, or diff. It
//! is not a `build.rs` step either: `build.rs` runs before the crate compiles
//! and so cannot call `blam-tags`. That leaves a helper binary, which is how
//! `docs/script_docs.sqlite3` is already produced.
//!
//! ## The two layers
//!
//! Everything here is *derived*: it is what the two schemas say, with no
//! judgement applied. Judgement lives in the converter's own reviewed catalog,
//! embedded in blam-tags and read here through
//! `blam_tags::convert::conversion_mapping_catalog`, so the database and the
//! converter cannot disagree about it; this reads it and never writes it. That
//! separation is what lets a reviewed rename show up as [`CompatVerdict::RenamedProvable`] instead of a field
//! dropped and an unrelated one gained.

use crate::artifacts::csv_row;
use crate::sqlite_artifact::write_sqlite_artifact;
use rusqlite::{Connection, Transaction, params};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use blam_tags::{
    AliasIndex, BlockReason, CompatSeverity, FieldVerdict, GroupComparison, StructComparison,
    TagFile,
};

use crate::artifacts::TAG_COMPAT_SCHEMA_VERSION as SCHEMA_VERSION;

/// The pair this database exists for. Others can be requested on the command
/// line; this is what a bare invocation produces.
pub const DEFAULT_PAIRS: &[(&str, &str)] = &[
    ("haloreach_mcc", "haloce_evolved"),
    ("haloce_evolved", "haloreach_mcc"),
];

/// What happens to one field when a tag crosses a profile pair.
///
/// Ordered worst-first so a struct's verdict is the `min` of its fields' and a
/// group's the `min` of its structs'. One ordering at all three levels means a
/// reader learns one legend rather than three.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum CompatVerdict {
    /// The converter refuses the pair outright.
    HardBlocked,
    /// Present in the source, nothing in the target claims it. Dropped.
    SourceOnly,
    /// Matched, but the target may not hold every source value: at least one
    /// enum or flag option has no target option, or the storage narrowed (a
    /// smaller integer or real, or an enum or flags field whose options all
    /// match but whose width shrank).
    OptionLoss,
    /// Names match; types differ but the value carries, possibly re-encoded
    /// (an equivalent type, a widening, or options that move ordinal). The
    /// bytes are not necessarily interchangeable.
    TypeChangedSafe,
    /// Names differ, matched by a rule that can be pointed at — a schema
    /// `{alias}` or a reviewed catalog entry. `rule` says which.
    RenamedProvable,
    /// Present in the target, nothing in the source fills it. Left at default.
    TargetOnly,
    /// Same cleaned name, same type, same size.
    Identical,
}

impl CompatVerdict {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::HardBlocked => "hard_blocked",
            Self::SourceOnly => "source_only",
            Self::OptionLoss => "option_loss",
            Self::TypeChangedSafe => "type_changed_safe",
            Self::RenamedProvable => "renamed_provable",
            Self::TargetOnly => "target_only",
            Self::Identical => "identical",
        }
    }
}

impl fmt::Display for CompatVerdict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Translate one engine field verdict into a catalogue verdict.
///
/// `ContainerDrift` deliberately becomes `Identical` here: a container's own
/// row carries no data, and the drift it names is reported by the child struct's
/// rows. Folding it in twice would double-count every nested difference.
fn verdict_of(field: &FieldVerdict) -> CompatVerdict {
    match field {
        FieldVerdict::Identical | FieldVerdict::ContainerDrift | FieldVerdict::StructuralOnly => {
            CompatVerdict::Identical
        }
        FieldVerdict::Renamed { .. } => CompatVerdict::RenamedProvable,
        FieldVerdict::TypeEquivalent { .. } => CompatVerdict::TypeChangedSafe,
        FieldVerdict::OptionsRemapped { .. } => CompatVerdict::TypeChangedSafe,
        // Widening carries the value intact; narrowing may not, and the
        // converter reports what it could not hold.
        FieldVerdict::Requantized {
            source_width,
            target_width,
        } => {
            if target_width >= source_width {
                CompatVerdict::TypeChangedSafe
            } else {
                CompatVerdict::OptionLoss
            }
        }
        // A block that can hold more carries every element; one that holds
        // fewer drops the excess, which the converter reports as truncated.
        FieldVerdict::BlockMaximum {
            source_max,
            target_max,
        } => {
            if target_max >= source_max {
                CompatVerdict::TypeChangedSafe
            } else {
                CompatVerdict::OptionLoss
            }
        }
        FieldVerdict::OptionsLost { .. } => CompatVerdict::OptionLoss,
        FieldVerdict::SourceOnly => CompatVerdict::SourceOnly,
        FieldVerdict::TargetOnly => CompatVerdict::TargetOnly,
        FieldVerdict::Blocked(_) => CompatVerdict::HardBlocked,
    }
}

/// A group's verdict: the worst of its fields', after the reviewed renames.
///
/// The engine's own severity is on a different scale (option loss and a
/// narrowing re-encode are `Lossy`, target-only fields and renames are
/// `Lossless`), so mixing it in labelled a group with only option losses
/// `source_only` and one with only renames `type_changed_safe`. It is kept for
/// one thing only: a comparison the engine blocked outright.
fn group_verdict(severity: CompatSeverity, fields: &[FieldRow]) -> CompatVerdict {
    if severity == CompatSeverity::Blocked {
        return CompatVerdict::HardBlocked;
    }
    fields.iter().map(|f| f.verdict).min().unwrap_or(CompatVerdict::Identical)
}

fn block_reason(reason: &BlockReason) -> String {
    match reason {
        BlockReason::TypeIncompatible { source, target } => {
            format!("{source} faces {target}")
        }
        BlockReason::ContainerShape { source, target } => {
            format!("{source} faces {target}")
        }
        BlockReason::DataDefinition { source, target } => {
            format!("data definition `{source}` faces `{target}`")
        }
        BlockReason::ApiInteropGuid => "different api-interop runtime types".to_owned(),
        BlockReason::OpaqueBytes => "opaque engine-bound bytes".to_owned(),
    }
}

/// The reviewed-override layer, read only for the parts that change a derived
/// verdict. Everything else in the catalog is conversion policy, not schema
/// fact, and is none of this generator's business.
///
/// The fields it does read are required exactly where the engine's
/// `ConversionMappingCatalog` requires them, so a file the converter would
/// refuse to load is refused here too: `--mappings` exists to review a draft
/// before it reaches the engine, and this is the only thing that checks one.
#[derive(Deserialize)]
pub struct ReviewedCatalog {
    version: u32,
    coverage: String,
    #[serde(default)]
    incompatible_pairs: Vec<ScopedReason>,
    #[serde(default)]
    unusable_schemas: Vec<UnusableSchema>,
    #[serde(default)]
    field_aliases: Vec<FieldAlias>,
    /// The catalog's reviewed drops, read and matched by the engine so a
    /// signed-off loss is recognised exactly as the converter recognises it.
    /// Filled by [`ReviewedCatalog::parse`] from the same text.
    #[serde(skip)]
    accepted_drops: Option<blam_tags::convert::AcceptedDrops>,
}

/// The `rule` of a source-only field the catalog accepts as dropped (its
/// `accepted_field_drops`, or `reference_drops` for a tag reference); the
/// row's `detail` holds the rule's reason. The verdict stays `source_only`:
/// the field is still lost, only reviewed.
pub const ACCEPTED_DROP_RULE: &str = "catalog:accepted_drops";

/// The scope lists have no default, as in the engine: a draft rule that
/// leaves them out would otherwise read as "every game" here while the
/// converter refused the whole catalog.
#[derive(Deserialize)]
struct ScopedReason {
    group: String,
    source_games: Vec<String>,
    target_games: Vec<String>,
    reason: String,
}

#[derive(Deserialize)]
struct UnusableSchema {
    group: String,
    games: Vec<String>,
    reason: String,
}

#[derive(Deserialize)]
struct FieldAlias {
    group: String,
    #[serde(default)]
    source_games: Vec<String>,
    #[serde(default)]
    target_games: Vec<String>,
    /// The struct the rule is scoped to on each side. The converter applies a
    /// rule only inside the struct it names, so this has to as well, or a
    /// same-named field in another struct is reported as renamed.
    #[serde(default)]
    source_struct_guid: Option<String>,
    #[serde(default)]
    target_struct_guid: Option<String>,
    source: String,
    target: String,
}

/// One reviewed rename, already turned to face the direction being built.
#[derive(Debug, Clone)]
struct Rename {
    source: String,
    target: String,
    source_struct_guid: Option<String>,
    target_struct_guid: Option<String>,
}

impl Rename {
    /// Whether the rule is scoped to (or not scoped away from) this struct pair.
    fn applies_to(&self, structure: &StructComparison) -> bool {
        let fits = |rule: &Option<String>, guid: [u8; 16]| {
            rule.as_deref().is_none_or(|rule| rule.eq_ignore_ascii_case(&hex(guid)))
        };
        fits(&self.source_struct_guid, structure.source_guid)
            && fits(&self.target_struct_guid, structure.target_guid)
    }
}

fn scope_matches(games: &[String], game: &str) -> bool {
    games.is_empty() || games.iter().any(|candidate| candidate == game)
}

/// `reason`, plus the converter's one exception when `group` is
/// `contrail_system`: a target kit holding a native `contrail_system` tag
/// starts the conversion from it, and the catalog rule does not apply.
fn with_native_contrail_exception(group: &str, reason: &str) -> String {
    if group.eq_ignore_ascii_case("contrail_system") {
        format!("{reason} (lifted when the target kit holds a native contrail_system tag to start from)")
    } else {
        reason.to_owned()
    }
}

impl ReviewedCatalog {
    /// Parse a catalog. A catalog that does not parse is an error, never an
    /// empty one: an empty catalog silently drops every reviewed refusal and
    /// rename from the database, and every check built on it still agrees.
    ///
    /// The version and coverage policy are checked as the engine checks them,
    /// so any JSON object that is not a catalog (`{}`, a `_meta.json`) fails
    /// on them rather than parsing as an empty one.
    fn parse(text: &str, origin: &str) -> Result<Self, String> {
        let mut catalog: Self =
            serde_json::from_str(text).map_err(|error| format!("{origin}: {error}"))?;
        if catalog.version != 1 {
            return Err(format!(
                "{origin}: unsupported conversion mapping catalog version {}",
                catalog.version
            ));
        }
        if catalog.coverage != "all_supported_groups" {
            return Err(format!(
                "{origin}: unsupported conversion mapping coverage policy {}",
                catalog.coverage
            ));
        }
        catalog.accepted_drops = Some(
            blam_tags::convert::AcceptedDrops::parse(text).map_err(|error| format!("{origin}: {error}"))?,
        );
        Ok(catalog)
    }

    /// Why dropping `source_path` (a field path from the tag root) from a
    /// `group` tag going `source -> target` is a reviewed loss, if it is.
    fn accepted_drop(&self, group: &str, source: &str, target: &str, source_path: &str) -> Option<&str> {
        self.accepted_drops.as_ref()?.reason(group, source, target, source_path)
    }

    /// A catalog from a file, for reviewing edits before they reach the engine.
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = fs::read_to_string(path)
            .map_err(|error| format!("{}: {error}", path.display()))?;
        Self::parse(&text, &path.display().to_string())
    }

    /// The catalog the converter itself applies, embedded in blam-tags.
    pub fn embedded() -> Result<Self, String> {
        Self::parse(
            blam_tags::convert::conversion_mapping_catalog(),
            "the converter's embedded mapping catalog",
        )
    }

    /// `path` when given, otherwise the embedded catalog.
    pub fn from_override(path: Option<&Path>) -> Result<Self, String> {
        match path {
            Some(path) => Self::load(path),
            None => Self::embedded(),
        }
    }

    /// Why the converter refuses this group for the pair, as
    /// `blam_tags::convert`'s `refuse_catalog_incompatibilities` decides it.
    ///
    /// An unusable schema refuses only when it is the *target's*: that is the
    /// schema a conversion builds, and the source tag is read without one. The
    /// converter skips both rules for `contrail_system` when the target kit
    /// holds a native tag to start from; this database is derived from
    /// definitions alone, so it reports the refusal and says when it lifts.
    fn refusal(&self, group: &str, source: &str, target: &str) -> Option<String> {
        if let Some(reason) = self.unusable_schema(group, target) {
            return Some(with_native_contrail_exception(group, reason));
        }
        self.incompatible_pairs
            .iter()
            .find(|rule| {
                rule.group.eq_ignore_ascii_case(group)
                    && ((scope_matches(&rule.source_games, source)
                        && scope_matches(&rule.target_games, target))
                        || (scope_matches(&rule.source_games, target)
                            && scope_matches(&rule.target_games, source)))
            })
            .map(|rule| with_native_contrail_exception(group, &rule.reason))
    }

    /// The catalog's reason this game's schema for `group` cannot be built.
    fn unusable_schema(&self, group: &str, game: &str) -> Option<&str> {
        self.unusable_schemas
            .iter()
            .find(|rule| rule.group.eq_ignore_ascii_case(group) && scope_matches(&rule.games, game))
            .map(|rule| rule.reason.as_str())
    }

    /// Reviewed renames for this group and direction, each facing
    /// `source -> target` with its struct scope turned to match.
    /// Bidirectional, matching how the converter reads them.
    fn renames(&self, group: &str, source: &str, target: &str) -> Vec<Rename> {
        let mut out = Vec::new();
        for rule in &self.field_aliases {
            if !rule.group.eq_ignore_ascii_case(group) {
                continue;
            }
            if scope_matches(&rule.source_games, source)
                && scope_matches(&rule.target_games, target)
            {
                out.push(Rename {
                    source: rule.source.clone(),
                    target: rule.target.clone(),
                    source_struct_guid: rule.source_struct_guid.clone(),
                    target_struct_guid: rule.target_struct_guid.clone(),
                });
            }
            if scope_matches(&rule.source_games, target)
                && scope_matches(&rule.target_games, source)
            {
                out.push(Rename {
                    source: rule.target.clone(),
                    target: rule.source.clone(),
                    source_struct_guid: rule.target_struct_guid.clone(),
                    target_struct_guid: rule.source_struct_guid.clone(),
                });
            }
        }
        out
    }
}

/// The canonical group names a profile defines, from its `_meta.json`.
fn groups_of(definitions: &Path, game: &str) -> Result<BTreeSet<String>, String> {
    let meta = definitions.join(game).join("_meta.json");
    let bytes = fs::read(&meta).map_err(|e| format!("read {}: {e}", meta.display()))?;
    let value: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|e| format!("parse {}: {e}", meta.display()))?;
    let index = value
        .get("tag_index")
        .and_then(serde_json::Value::as_object)
        .ok_or_else(|| format!("{} has no tag_index", meta.display()))?;
    Ok(index
        .values()
        .filter_map(serde_json::Value::as_str)
        .filter(|name| {
            definitions
                .join(game)
                .join(format!("{name}.json"))
                .is_file()
        })
        .map(str::to_owned)
        .collect())
}

/// Each group name a profile's `_meta.json` lists, with the first FOURCC
/// it is listed under. Read once per profile rather than once per group.
fn fourccs_of(definitions: &Path, game: &str) -> BTreeMap<String, String> {
    let meta = definitions.join(game).join("_meta.json");
    let value: Option<serde_json::Value> = fs::read(meta).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok());
    let mut fourccs = BTreeMap::new();
    if let Some(index) = value.as_ref().and_then(|value| value.get("tag_index")).and_then(serde_json::Value::as_object) {
        for (fourcc, name) in index {
            if let Some(name) = name.as_str() {
                fourccs.entry(name.to_owned()).or_insert_with(|| fourcc.clone());
            }
        }
    }
    fourccs
}

/// One row destined for the `fields` table.
struct FieldRow {
    struct_key: String,
    ordinal: usize,
    source_name: Option<String>,
    source_type: Option<String>,
    target_name: Option<String>,
    target_type: Option<String>,
    verdict: CompatVerdict,
    rule: &'static str,
    detail: String,
}

/// One row destined for the `structs` table.
struct StructRow {
    struct_key: String,
    first_path: String,
    source_struct: String,
    target_struct: String,
    source_guid: String,
    target_guid: String,
    source_size: usize,
    target_size: usize,
    pairing: &'static str,
    verdict: CompatVerdict,
}

fn hex(guid: [u8; 16]) -> String {
    guid.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// A stable, navigable address for each struct pair, so a struct reachable
/// from several parents gets one address rather than an arbitrary one. Paths
/// are found breadth first; a struct reached again by a shorter (or equally
/// long, lexicographically smaller) path takes that one, but structs beneath
/// it already queued keep the address they were built from. So an address is
/// deterministic and leads to its struct, but is not always the shortest.
fn first_paths(comparison: &GroupComparison) -> Vec<String> {
    let mut paths = vec![String::new(); comparison.structs.len()];
    paths[0].clone_from(&comparison.root().source_name);
    let mut queue = std::collections::VecDeque::from([0usize]);
    let mut seen = vec![false; comparison.structs.len()];
    seen[0] = true;
    while let Some(index) = queue.pop_front() {
        let here = paths[index].clone();
        for row in &comparison.structs[index].fields {
            let Some(child) = row.child else { continue };
            let name = row
                .source
                .as_ref()
                .or(row.target.as_ref())
                .map(|facts| facts.clean_name.as_str())
                .unwrap_or("?");
            let candidate = format!("{here}/{name}");
            if !seen[child.0] {
                seen[child.0] = true;
                paths[child.0] = candidate;
                queue.push_back(child.0);
            } else if candidate.len() < paths[child.0].len()
                || (candidate.len() == paths[child.0].len() && candidate < paths[child.0])
            {
                paths[child.0] = candidate;
            }
        }
    }
    paths
}

/// A field's path from the tag root, as the catalog's `source_path` is
/// written and the converter matches it: its struct's first path less the
/// root struct's own name, then the field.
fn field_path_from_root(struct_first_path: &str, field: &str) -> String {
    match struct_first_path.split_once('/') {
        Some((_, parent)) if !parent.is_empty() => format!("{parent}/{field}"),
        _ => field.to_owned(),
    }
}

/// Turn one group comparison into database rows. `accepted_drop` answers,
/// for a source-only field's path from the root, the catalog's reason for
/// accepting its loss.
fn rows_for<'c>(
    comparison: &GroupComparison,
    renames: &[Rename],
    accepted_drop: impl Fn(&str) -> Option<&'c str>,
) -> (Vec<StructRow>, Vec<FieldRow>) {
    let paths = first_paths(comparison);
    let mut structs = Vec::new();
    let mut fields = Vec::new();

    for (index, structure) in comparison.structs.iter().enumerate() {
        let key = struct_key(structure, index);
        let mut worst = CompatVerdict::Identical;
        // A reviewed rename rescues a pair the schemas alone report as one
        // field dropped and another gained -- both halves of it. It applies
        // as the converter applies it: inside the struct it is scoped to, and
        // only when the target struct has the field it names. This is the only
        // place the override layer changes a derived verdict, and it can only
        // ever improve one. Names compare without regard to letter case, as the
        // converter compares them: the catalog writes `a button pressed` for
        // the field Reach declares as `A button pressed`.
        let source_only = |name: &str| {
            structure.fields.iter().any(|row| {
                matches!(row.verdict, FieldVerdict::SourceOnly)
                    && row.source.as_ref().is_some_and(|f| f.clean_name.eq_ignore_ascii_case(name))
            })
        };
        let target_only = |name: &str| {
            structure.fields.iter().any(|row| {
                matches!(row.verdict, FieldVerdict::TargetOnly)
                    && row.target.as_ref().is_some_and(|f| f.clean_name.eq_ignore_ascii_case(name))
            })
        };
        let rescued: Vec<&Rename> = renames
            .iter()
            .filter(|rename| rename.applies_to(structure))
            .filter(|rename| source_only(&rename.source) && target_only(&rename.target))
            .collect();
        for (ordinal, row) in structure.fields.iter().enumerate() {
            let mut verdict = verdict_of(&row.verdict);
            // A rename the schema vouches for is recorded whatever else changed
            // about the field: its options or width decide the verdict.
            let mut rule = if row.renamed_from.is_some() { "schema_alias" } else { "schema" };

            let renamed = match verdict {
                CompatVerdict::SourceOnly => row.source.as_ref().is_some_and(|f| {
                    rescued.iter().any(|rename| rename.source.eq_ignore_ascii_case(&f.clean_name))
                }),
                CompatVerdict::TargetOnly => row.target.as_ref().is_some_and(|f| {
                    rescued.iter().any(|rename| rename.target.eq_ignore_ascii_case(&f.clean_name))
                }),
                _ => false,
            };
            if renamed {
                verdict = CompatVerdict::RenamedProvable;
                rule = "catalog:field_aliases";
            }
            let accepted_reason = if verdict == CompatVerdict::SourceOnly {
                row.source
                    .as_ref()
                    .and_then(|field| accepted_drop(&field_path_from_root(&paths[index], &field.clean_name)))
            } else {
                None
            };
            if accepted_reason.is_some() {
                rule = ACCEPTED_DROP_RULE;
            }

            let detail = match &row.verdict {
                FieldVerdict::Renamed { alias } => format!("was `{alias}`"),
                FieldVerdict::TypeEquivalent { reason } => type_equivalence_prose(*reason).to_owned(),
                FieldVerdict::Requantized {
                    source_width,
                    target_width,
                } => {
                    format!("re-encoded from {source_width} to {target_width} bytes")
                }
                FieldVerdict::OptionsLost { lost, .. } => {
                    format!("no counterpart for: {}", lost.join(", "))
                }
                FieldVerdict::OptionsRemapped { remap } => {
                    format!("{} option(s) move ordinal", remap.len())
                }
                FieldVerdict::BlockMaximum {
                    source_max,
                    target_max,
                } => {
                    format!("holds up to {target_max} elements, was {source_max}")
                }
                FieldVerdict::Blocked(reason) => block_reason(reason),
                _ => accepted_reason.map(str::to_owned).unwrap_or_default(),
            };
            let detail = match &row.renamed_from {
                Some(alias) if !matches!(row.verdict, FieldVerdict::Renamed { .. }) => {
                    if detail.is_empty() {
                        format!("was `{alias}`")
                    } else {
                        format!("was `{alias}`; {detail}")
                    }
                }
                _ => detail,
            };

            worst = worst.min(verdict);
            fields.push(FieldRow {
                struct_key: key.clone(),
                ordinal,
                source_name: row.source.as_ref().map(|f| f.clean_name.clone()),
                source_type: row.source.as_ref().map(|f| f.type_name.clone()),
                target_name: row.target.as_ref().map(|f| f.clean_name.clone()),
                target_type: row.target.as_ref().map(|f| f.type_name.clone()),
                verdict,
                rule,
                detail,
            });
        }

        structs.push(StructRow {
            struct_key: key,
            first_path: paths[index].clone(),
            source_struct: structure.source_name.clone(),
            target_struct: structure.target_name.clone(),
            source_guid: hex(structure.source_guid),
            target_guid: hex(structure.target_guid),
            source_size: structure.source_size,
            target_size: structure.target_size,
            pairing: pairing_of(structure),
            verdict: worst,
        });
    }
    (structs, fields)
}

/// Structs are keyed by declared source name. A group declares a couple of
/// hundred structs but its *tree* is unbounded, so keying by materialized path
/// would make the artifact grow without limit for no extra information.
///
/// The index suffix is a tie-breaker for the rare case where one source struct
/// pairs with two different target structs — reachable when a group reuses a
/// struct under two parents that themselves diverged.
fn struct_key(structure: &StructComparison, index: usize) -> String {
    if structure.source_name == structure.target_name {
        structure.source_name.clone()
    } else {
        format!("{}#{index}", structure.source_name)
    }
}

/// How this struct pair was matched. Recorded because GUID equality looks
/// authoritative and is not: `shared_model_animation_block` carries one GUID at
/// 212 bytes in Reach and 200 in Campaign Evolved, so any surprising row has to
/// be explicable without re-deriving the walk.
fn pairing_of(structure: &StructComparison) -> &'static str {
    if structure.source_name == structure.target_name {
        if structure.source_guid == structure.target_guid {
            "name+guid"
        } else {
            "name"
        }
    } else if structure.source_guid == structure.target_guid {
        "guid"
    } else {
        "parent_field"
    }
}

/// Everything one profile pair contributes.
pub struct PairReport {
    source_game: String,
    target_game: String,
    groups: Vec<GroupRow>,
}

struct GroupRow {
    group: String,
    source_fourcc: Option<String>,
    target_fourcc: Option<String>,
    verdict: CompatVerdict,
    shared_structs: usize,
    field_diff_structs: usize,
    size_diff_structs: usize,
    source_only_fields: usize,
    target_only_fields: usize,
    option_loss_fields: usize,
    blocked_reason: Option<String>,
    structs: Vec<StructRow>,
    fields: Vec<FieldRow>,
}

/// Derive the whole report for one ordered profile pair.
pub fn analyze_pair(
    definitions: &Path,
    catalog: &ReviewedCatalog,
    source_game: &str,
    target_game: &str,
) -> Result<PairReport, String> {
    let source_groups = groups_of(definitions, source_game)?;
    let target_groups = groups_of(definitions, target_game)?;
    let (source_fourccs, target_fourccs) = (fourccs_of(definitions, source_game), fourccs_of(definitions, target_game));

    let mut groups = Vec::new();
    // Every group either side defines, so the sheet is complete rather than
    // silently omitting what only one game has.
    for group in source_groups
        .union(&target_groups)
        .cloned()
        .collect::<BTreeSet<_>>()
    {
        let in_source = source_groups.contains(&group);
        let in_target = target_groups.contains(&group);
        let source_fourcc = source_fourccs.get(&group).cloned();
        let target_fourcc = target_fourccs.get(&group).cloned();

        if !in_source || !in_target {
            let missing = if in_source { target_game } else { source_game };
            groups.push(GroupRow {
                group,
                source_fourcc,
                target_fourcc,
                verdict: CompatVerdict::HardBlocked,
                shared_structs: 0,
                field_diff_structs: 0,
                size_diff_structs: 0,
                source_only_fields: 0,
                target_only_fields: 0,
                option_loss_fields: 0,
                blocked_reason: Some(format!("{missing} does not define this group")),
                structs: Vec::new(),
                fields: Vec::new(),
            });
            continue;
        }

        if let Some(reason) = catalog.refusal(&group, source_game, target_game) {
            groups.push(GroupRow {
                group,
                source_fourcc,
                target_fourcc,
                verdict: CompatVerdict::HardBlocked,
                shared_structs: 0,
                field_diff_structs: 0,
                size_diff_structs: 0,
                source_only_fields: 0,
                target_only_fields: 0,
                option_loss_fields: 0,
                blocked_reason: Some(reason),
                structs: Vec::new(),
                fields: Vec::new(),
            });
            continue;
        }

        // The converter reads the source tag without building its schema, so
        // an unusable source schema is no refusal; but this comparison does
        // build it, so the group cannot be compared here. Say so rather than
        // let the build panic or pass the catalog's reason off as a refusal.
        if let Some(reason) = catalog.unusable_schema(&group, source_game) {
            let reason = format!(
                "{source_game}'s schema cannot be built to compare (the converter does not refuse on it): {reason}"
            );
            groups.push(blocked_group(group, source_fourcc, target_fourcc, reason));
            continue;
        }

        // A malformed dumped definition can panic while the layout is built
        // or compared. Catch it and record the group as blocked rather than
        // losing the whole run to one bad schema.
        let path = |game: &str| definitions.join(game).join(format!("{group}.json"));
        let built = std::panic::catch_unwind(|| {
            let source = TagFile::new(path(source_game)).map_err(|e| e.to_string())?;
            let target = TagFile::new(path(target_game)).map_err(|e| e.to_string())?;
            let mut aliases = AliasIndex::from_schema_json(&path(source_game));
            aliases.extend(AliasIndex::from_schema_json(&path(target_game)));
            Ok::<_, String>(blam_tags::compare_group_layouts(
                source.definitions().root_struct(),
                target.definitions().root_struct(),
                &aliases,
            ))
        });
        let comparison = match built {
            Ok(Ok(comparison)) => comparison,
            Ok(Err(error)) => {
                groups.push(blocked_group(group, source_fourcc, target_fourcc, error));
                continue;
            }
            Err(_) => {
                groups.push(blocked_group(
                    group,
                    source_fourcc,
                    target_fourcc,
                    "the dumped definition cannot be built into a layout".to_owned(),
                ));
                continue;
            }
        };

        let renames = catalog.renames(&group, source_game, target_game);
        let (structs, fields) = rows_for(&comparison, &renames, |path| {
            catalog.accepted_drop(&group, source_game, target_game, path)
        });

        let size_diff_structs = structs
            .iter()
            .filter(|s| s.source_size != s.target_size)
            .count();
        let field_diff_structs = structs
            .iter()
            .filter(|s| s.verdict != CompatVerdict::Identical)
            .count();
        let count = |want: CompatVerdict| fields.iter().filter(|f| f.verdict == want).count();

        groups.push(GroupRow {
            group,
            source_fourcc,
            target_fourcc,
            verdict: group_verdict(comparison.severity, &fields),
            shared_structs: structs.len(),
            field_diff_structs,
            size_diff_structs,
            source_only_fields: count(CompatVerdict::SourceOnly),
            target_only_fields: count(CompatVerdict::TargetOnly),
            option_loss_fields: count(CompatVerdict::OptionLoss),
            blocked_reason: None,
            structs,
            fields,
        });
    }

    Ok(PairReport {
        source_game: source_game.to_owned(),
        target_game: target_game.to_owned(),
        groups,
    })
}

fn blocked_group(
    group: String,
    source_fourcc: Option<String>,
    target_fourcc: Option<String>,
    reason: String,
) -> GroupRow {
    GroupRow {
        group,
        source_fourcc,
        target_fourcc,
        verdict: CompatVerdict::HardBlocked,
        shared_structs: 0,
        field_diff_structs: 0,
        size_diff_structs: 0,
        source_only_fields: 0,
        target_only_fields: 0,
        option_loss_fields: 0,
        blocked_reason: Some(reason),
        structs: Vec::new(),
        fields: Vec::new(),
    }
}

/// The `detail` for a [`CompatVerdict::TypeChangedSafe`] field, in prose like
/// every other detail. Matched by variant rather than taken from the engine's
/// variant name, so a rename there cannot silently change shown text or the
/// content digest.
fn type_equivalence_prose(reason: blam_tags::TypeEquivalence) -> &'static str {
    match reason {
        blam_tags::TypeEquivalence::SameWidthInteger => "same-width integer, signedness differs",
        blam_tags::TypeEquivalence::SameWidthReal => "same-width real under another unit",
        blam_tags::TypeEquivalence::SameStringId => "the same string id under another spelling",
    }
}

/// A digest over the canonical row stream.
///
/// The staleness test compares on this rather than on the file, because SQLite
/// page allocation is not byte-reproducible — a file comparison would fail for
/// reasons that have nothing to do with the data.
///
/// Every column the database stores goes in, each length-prefixed so two
/// adjacent values cannot run together: a definitions bump that only renames a
/// type, or a catalog change that only moves a row's `rule`, has to make the
/// checked-in database stale as surely as a verdict change does.
pub fn content_digest(reports: &[PairReport]) -> String {
    fn put(hasher: &mut Sha256, value: &str) {
        hasher.update((value.len() as u64).to_le_bytes());
        hasher.update(value.as_bytes());
    }
    fn put_opt(hasher: &mut Sha256, value: Option<&str>) {
        match value {
            Some(value) => {
                hasher.update([1u8]);
                put(hasher, value);
            }
            None => hasher.update([0u8]),
        }
    }
    fn put_count(hasher: &mut Sha256, value: usize) {
        hasher.update((value as u64).to_le_bytes());
    }
    let mut hasher = Sha256::new();
    for report in reports {
        put(&mut hasher, &report.source_game);
        put(&mut hasher, &report.target_game);
        put_count(&mut hasher, report.groups.len());
        for group in &report.groups {
            put(&mut hasher, &group.group);
            put_opt(&mut hasher, group.source_fourcc.as_deref());
            put_opt(&mut hasher, group.target_fourcc.as_deref());
            put(&mut hasher, group.verdict.as_str());
            for count in [
                group.shared_structs,
                group.field_diff_structs,
                group.size_diff_structs,
                group.source_only_fields,
                group.target_only_fields,
                group.option_loss_fields,
            ] {
                put_count(&mut hasher, count);
            }
            put_opt(&mut hasher, group.blocked_reason.as_deref());
            put_count(&mut hasher, group.structs.len());
            for row in &group.structs {
                put(&mut hasher, &row.struct_key);
                put(&mut hasher, &row.first_path);
                put(&mut hasher, &row.source_struct);
                put(&mut hasher, &row.target_struct);
                put(&mut hasher, &row.source_guid);
                put(&mut hasher, &row.target_guid);
                put_count(&mut hasher, row.source_size);
                put_count(&mut hasher, row.target_size);
                put(&mut hasher, row.pairing);
                put(&mut hasher, row.verdict.as_str());
            }
            put_count(&mut hasher, group.fields.len());
            for row in &group.fields {
                put(&mut hasher, &row.struct_key);
                put_count(&mut hasher, row.ordinal);
                put_opt(&mut hasher, row.source_name.as_deref());
                put_opt(&mut hasher, row.source_type.as_deref());
                put_opt(&mut hasher, row.target_name.as_deref());
                put_opt(&mut hasher, row.target_type.as_deref());
                put(&mut hasher, row.verdict.as_str());
                put(&mut hasher, row.rule);
                put(&mut hasher, &row.detail);
            }
        }
    }
    format!("{:x}", hasher.finalize())
}

/// The compatibility database schema.
///
/// The Help window reads the verdicts, rules and details. Some columns are
/// provenance instead, kept so a person inspecting the database with SQL can
/// see what each row was derived from: `groups.source_fourcc`,
/// `groups.target_fourcc`, `groups.shared_structs`, `groups.field_diff_structs`,
/// `groups.option_loss_fields`, the `structs` columns naming each side's
/// struct (`source_struct`, `target_struct`, the GUIDs and sizes) and
/// `pairing`, and `meta.definitions_commit`. Nothing in Baboon reads them.
/// All but `definitions_commit` are part of the content digest, so a change
/// to them still makes the checked-in database stale.
pub fn create_schema(connection: &Connection) -> rusqlite::Result<()> {
    connection.execute_batch(
        "PRAGMA journal_mode=DELETE;
         CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
         CREATE TABLE pairs(pair_id INTEGER PRIMARY KEY, source_game TEXT NOT NULL, target_game TEXT NOT NULL, UNIQUE(source_game,target_game));
         CREATE TABLE groups(
            pair_id INTEGER NOT NULL, group_name TEXT NOT NULL,
            source_fourcc TEXT, target_fourcc TEXT,
            verdict TEXT NOT NULL,
            shared_structs INTEGER NOT NULL, field_diff_structs INTEGER NOT NULL,
            size_diff_structs INTEGER NOT NULL,
            source_only_fields INTEGER NOT NULL, target_only_fields INTEGER NOT NULL,
            option_loss_fields INTEGER NOT NULL,
            blocked_reason TEXT,
            PRIMARY KEY(pair_id, group_name));
         CREATE TABLE structs(
            pair_id INTEGER NOT NULL, group_name TEXT NOT NULL, struct_key TEXT NOT NULL,
            first_path TEXT NOT NULL,
            source_struct TEXT NOT NULL, target_struct TEXT NOT NULL,
            source_guid TEXT NOT NULL, target_guid TEXT NOT NULL,
            source_size INTEGER NOT NULL, target_size INTEGER NOT NULL,
            pairing TEXT NOT NULL, verdict TEXT NOT NULL,
            PRIMARY KEY(pair_id, group_name, struct_key));
         CREATE TABLE fields(
            pair_id INTEGER NOT NULL, group_name TEXT NOT NULL, struct_key TEXT NOT NULL,
            ordinal INTEGER NOT NULL,
            source_name TEXT, source_type TEXT, target_name TEXT, target_type TEXT,
            verdict TEXT NOT NULL, rule TEXT NOT NULL, detail TEXT NOT NULL,
            PRIMARY KEY(pair_id, group_name, struct_key, ordinal));
         CREATE INDEX groups_by_verdict ON groups(pair_id, verdict);
         CREATE INDEX fields_by_verdict ON fields(pair_id, verdict);
         CREATE INDEX fields_by_group ON fields(pair_id, group_name);",
    )
}

/// Build the database for `pairs` and write it to `output`.
/// Every pair's report, writing nothing: what `--suggest-drops` reads.
pub fn analyze(
    definitions: &Path,
    mappings: Option<&Path>,
    pairs: &[(String, String)],
) -> Result<Vec<PairReport>, String> {
    let catalog = ReviewedCatalog::from_override(mappings)?;
    let mut reports = Vec::new();
    for (source, target) in pairs {
        reports.push(analyze_pair(definitions, &catalog, source, target)?);
    }
    Ok(reports)
}

pub fn build_database(
    definitions: &Path,
    mappings: Option<&Path>,
    pairs: &[(String, String)],
    output: &Path,
) -> Result<Vec<PairReport>, String> {
    let reports = analyze(definitions, mappings, pairs)?;
    write_sqlite_artifact(output, create_schema, |transaction| fill_database(definitions, &reports, transaction), "")?;
    Ok(reports)
}

fn fill_database(definitions: &Path, reports: &[PairReport], transaction: &Transaction) -> Result<(), String> {
    for (key, value) in [
        ("schema_version", SCHEMA_VERSION.to_string()),
        ("content_digest", content_digest(reports)),
        ("definitions_commit", definitions_commit(definitions)),
    ] {
        transaction
            .execute(
                "INSERT INTO meta(key,value) VALUES(?1,?2)",
                params![key, value],
            )
            .map_err(|e| e.to_string())?;
    }

    for (pair_id, report) in reports.iter().enumerate() {
        let pair_id = pair_id as i64;
        transaction
            .execute(
                "INSERT INTO pairs(pair_id,source_game,target_game) VALUES(?1,?2,?3)",
                params![pair_id, report.source_game, report.target_game],
            )
            .map_err(|e| e.to_string())?;
        for group in &report.groups {
            transaction.execute(
                "INSERT INTO groups(pair_id,group_name,source_fourcc,target_fourcc,verdict,\
                 shared_structs,field_diff_structs,size_diff_structs,source_only_fields,\
                 target_only_fields,option_loss_fields,blocked_reason) \
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
                params![
                    pair_id, group.group, group.source_fourcc, group.target_fourcc,
                    group.verdict.as_str(), group.shared_structs as i64,
                    group.field_diff_structs as i64, group.size_diff_structs as i64,
                    group.source_only_fields as i64, group.target_only_fields as i64,
                    group.option_loss_fields as i64, group.blocked_reason,
                ],
            ).map_err(|e| e.to_string())?;
            for row in &group.structs {
                transaction.execute(
                    "INSERT INTO structs(pair_id,group_name,struct_key,first_path,source_struct,\
                     target_struct,source_guid,target_guid,source_size,target_size,pairing,verdict) \
                     VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
                    params![
                        pair_id, group.group, row.struct_key, row.first_path,
                        row.source_struct, row.target_struct, row.source_guid, row.target_guid,
                        row.source_size as i64, row.target_size as i64,
                        row.pairing, row.verdict.as_str(),
                    ],
                ).map_err(|e| e.to_string())?;
            }
            for row in &group.fields {
                transaction.execute(
                    "INSERT INTO fields(pair_id,group_name,struct_key,ordinal,source_name,\
                     source_type,target_name,target_type,verdict,rule,detail) \
                     VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
                    params![
                        pair_id, group.group, row.struct_key, row.ordinal as i64,
                        row.source_name, row.source_type, row.target_name, row.target_type,
                        row.verdict.as_str(), row.rule, row.detail,
                    ],
                ).map_err(|e| e.to_string())?;
            }
        }
    }
    Ok(())
}

/// Informational only — the digest is the real staleness check.
fn definitions_commit(definitions: &Path) -> String {
    std::process::Command::new("git")
        .args(["-C"])
        .arg(definitions)
        .args(["rev-parse", "HEAD"])
        .output()
        .ok()
        .filter(|out| out.status.success())
        .and_then(|out| String::from_utf8(out.stdout).ok())
        .map(|text| text.trim().to_owned())
        .unwrap_or_default()
}

/// Write the field-level sheet: one row per field, both directions, losses
/// first so the interesting part is at the top of the file.
pub fn write_csv(reports: &[PairReport], output: &Path) -> Result<(), String> {
    let mut out = String::from(
        "source_game,target_game,group,struct,source_field,source_type,target_field,target_type,verdict,rule,detail\n",
    );
    let mut rows: Vec<(CompatVerdict, String)> = Vec::new();
    for report in reports {
        for group in &report.groups {
            if let Some(reason) = &group.blocked_reason {
                rows.push((
                    CompatVerdict::HardBlocked,
                    csv_row(&[
                        &report.source_game,
                        &report.target_game,
                        &group.group,
                        "",
                        "",
                        "",
                        "",
                        "",
                        CompatVerdict::HardBlocked.as_str(),
                        "group",
                        reason,
                    ]),
                ));
                continue;
            }
            for row in &group.fields {
                rows.push((
                    row.verdict,
                    csv_row(&[
                        &report.source_game,
                        &report.target_game,
                        &group.group,
                        &row.struct_key,
                        row.source_name.as_deref().unwrap_or(""),
                        row.source_type.as_deref().unwrap_or(""),
                        row.target_name.as_deref().unwrap_or(""),
                        row.target_type.as_deref().unwrap_or(""),
                        row.verdict.as_str(),
                        row.rule,
                        &row.detail,
                    ]),
                ));
            }
        }
    }
    rows.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    for (_, row) in rows {
        out.push_str(&row);
        out.push('\n');
    }
    if let Some(parent) = output.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::write(output, out).map_err(|e| e.to_string())
}

/// Candidate `accepted_field_drops` entries for the reviewer.
///
/// Every field a conversion would silently drop and the catalog does not
/// already accept, in the shape `conversion_mappings.json` expects, so the
/// review that unblocks a fail-closed group is an edit rather than a
/// transcription exercise.
///
/// A group named that matches nothing, or only groups that are blocked, is
/// an error: an empty list would read as "nothing to review".
pub fn suggest_drops(reports: &[PairReport], group_filter: Option<&str>) -> Result<String, String> {
    let mut entries = Vec::new();
    let mut matched = false;
    let mut blocked = Vec::new();
    for report in reports {
        for group in &report.groups {
            if group_filter.is_some_and(|want| !group.group.eq_ignore_ascii_case(want)) {
                continue;
            }
            if let Some(reason) = &group.blocked_reason {
                blocked.push(format!("{} to {}: {reason}", report.source_game, report.target_game));
                continue;
            }
            matched = true;
            // The converter reads `source_path` as a field path from the tag
            // root and matches it by ancestry, so a bare field name covers
            // nothing below the root. Each drop is written as its path from
            // the root and keyed by it, so same-named fields of different
            // structs stay apart. A drop the catalog already accepts is not
            // suggested again.
            let struct_paths: BTreeMap<&str, &str> = group
                .structs
                .iter()
                .map(|row| (row.struct_key.as_str(), row.first_path.as_str()))
                .collect();
            let paths: BTreeMap<String, (&str, &str)> = group
                .fields
                .iter()
                .filter(|row| row.verdict == CompatVerdict::SourceOnly && row.rule != ACCEPTED_DROP_RULE)
                .filter_map(|row| {
                    let field = row.source_name.as_deref()?;
                    let first_path = struct_paths.get(row.struct_key.as_str()).copied().unwrap_or("");
                    Some((field_path_from_root(first_path, field), (field, row.struct_key.as_str())))
                })
                .collect();
            for (path, (field, structure)) in paths {
                entries.push(serde_json::json!({
                    "group": group.group,
                    "source_games": [report.source_game],
                    "target_games": [report.target_game],
                    "source_path": path,
                    "reason": format!(
                        "{} does not define `{field}` on {structure}; REVIEW: confirm the value is not needed.",
                        report.target_game,
                    ),
                }));
            }
        }
    }
    if let Some(want) = group_filter
        && !matched
    {
        return Err(if blocked.is_empty() {
            format!("no group named {want} in any compared pair")
        } else {
            format!("{want} is blocked, so nothing is compared: {}", blocked.join("; "))
        });
    }
    serde_json::to_string_pretty(&serde_json::json!({ "accepted_field_drops": entries }))
        .map_err(|error| error.to_string())
}

/// The repository paths a bare invocation uses: definitions, the database,
/// and the CSV. The reviewed catalog is the engine's embedded one unless a
/// file is given with `--mappings`.
pub fn default_paths() -> (PathBuf, PathBuf, PathBuf) {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    (
        // The folder build.rs found and copied: the submodule, or the sibling
        // checkout beside the repo when the submodule is empty. Looking only
        // at `<manifest>/definitions` failed in the layout build.rs accepts.
        PathBuf::from(env!("BABOON_DEFINITIONS_ROOT")),
        root.join("docs/tag_compat.sqlite3"),
        root.join("docs/tag-compat-reach-ce.csv"),
    )
}

#[cfg(test)]
mod tests {
    //! The compatibility database, checked against the definitions it is derived
    //! from.
    //!
    //! These run for real on CI rather than self-skipping: `build.rs` fails the
    //! build when it finds no definitions (the submodule, or a sibling
    //! checkout beside the repo), and hands the one it found to
    //! [`default_paths`], so they read the same folder the build copied.

    use super::*;

    #[test]
    fn a_cell_holding_a_carriage_return_is_quoted() {
        assert_eq!(csv_row(&["a\rb", "c"]), "\"a\rb\",c");
    }

    fn definitions() -> PathBuf {
        default_paths().0
    }

    fn catalog() -> ReviewedCatalog {
        ReviewedCatalog::embedded().expect("the engine's mapping catalog parses")
    }

    /// Reach to Campaign Evolved, analysed afresh for a test that changes it.
    fn analyze_reach_to_ce() -> Vec<PairReport> {
        let catalog = catalog();
        vec![
            analyze_pair(&definitions(), &catalog, "haloreach_mcc", "haloce_evolved")
                .expect("analyze Reach to Campaign Evolved"),
        ]
    }

    /// [`analyze_reach_to_ce`], once for every test that only reads it: each
    /// analysis rebuilds both games' layouts for every shared group.
    fn reach_to_ce() -> &'static [PairReport] {
        static REPORTS: std::sync::OnceLock<Vec<PairReport>> = std::sync::OnceLock::new();
        REPORTS.get_or_init(analyze_reach_to_ce)
    }

    /// Regenerating from the pinned submodule must reproduce the checked-in
    /// artifact.
    ///
    /// Compared on the generator's own content digest rather than on the file:
    /// SQLite page allocation is not byte-reproducible, so a file comparison would
    /// fail for reasons that have nothing to do with the data.
    #[test]
    fn the_checked_in_database_matches_the_definitions_it_was_built_from() {
        let (definitions, output, csv) = default_paths();
        // The database is committed, so a missing one is a failure, not a skip.
        assert!(
            output.exists(),
            "{} is missing — run `cargo run --bin build_tag_compat`",
            output.display(),
        );
        let pairs: Vec<(String, String)> = DEFAULT_PAIRS
            .iter()
            .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
            .collect();
        let catalog = catalog();
        let reports: Vec<_> = pairs
            .iter()
            .map(|(source, target)| {
                analyze_pair(&definitions, &catalog, source, target).expect("analyze pair")
            })
            .collect();

        // Read-only: a read-write open would create an empty file in `docs/`.
        let connection =
            rusqlite::Connection::open_with_flags(&output, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                .expect("open the checked-in database");
        let stored: String = connection
            .query_row(
                "SELECT value FROM meta WHERE key='content_digest'",
                [],
                |row| row.get(0),
            )
            .expect("the database records a content digest");
        assert_eq!(
            stored,
            content_digest(&reports),
            "{} is stale — run `cargo run --bin build_tag_compat`",
            output.display(),
        );

        // The committed CSV is written from the same reports, and nothing else
        // would notice it drifting from the database (`--suggest-drops`, a failed
        // CSV write, or a commit of the database alone). Unlike the database it
        // is plain, sorted text, so it compares byte for byte.
        let directory = unique_scratch("baboon-tag-compat-csv-staleness");
        let regenerated = directory.join("sheet.csv");
        write_csv(&reports, &regenerated).expect("regenerate the sheet");
        let fresh = std::fs::read(&regenerated).expect("read the regenerated sheet");
        let _ = std::fs::remove_dir_all(&directory);
        let committed = std::fs::read(&csv)
            .unwrap_or_else(|error| panic!("{} is missing ({error}) — run `cargo run --bin build_tag_compat`", csv.display()));
        assert!(
            committed == fresh,
            "{} is stale — run `cargo run --bin build_tag_compat`",
            csv.display(),
        );
    }

    /// A scratch folder no other test (or a parallel run) shares.
    fn unique_scratch(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("{name}-{}", std::process::id()))
    }

    /// The database has to agree with the engine about `model_animation_graph`,
    /// since the conversion gate and the sheet a user reads must not tell two
    /// different stories.
    #[test]
    fn the_animation_graph_reports_its_four_size_changed_structs() {
        let reports = reach_to_ce();
        let report = &reports[0];
        let jmad = report
            .groups
            .iter()
            .find(|group| group.group == "model_animation_graph")
            .expect("both games define model_animation_graph");

        assert_eq!(jmad.size_diff_structs, 4);
        assert_eq!(
            jmad.verdict,
            CompatVerdict::SourceOnly,
            "Reach carries node flags Campaign Evolved does not, so the group is lossy",
        );
        assert!(
            jmad.blocked_reason.is_none(),
            "it converts, it is not refused"
        );
        assert!(
            jmad.source_only_fields >= 2,
            "at least the two node-flag bytes"
        );
    }

    /// The alias rescue has to survive the trip into the database, or the sheet
    /// overstates the loss exactly where a reader most needs it accurate.
    #[test]
    fn the_blend_screen_rename_reaches_the_database_as_a_rename() {
        let reports = reach_to_ce();
        let report = &reports[0];
        let jmad = report
            .groups
            .iter()
            .find(|group| group.group == "model_animation_graph")
            .expect("model_animation_graph");

        let renamed = jmad
            .fields
            .iter()
            .find(|row| row.source_name.as_deref() == Some("weight source"))
            .expect("Reach declares a blend-screen weight source");
        assert_eq!(renamed.verdict, CompatVerdict::RenamedProvable);
        assert_eq!(
            renamed.target_name.as_deref(),
            Some("primary weight source")
        );
        assert_eq!(renamed.rule, "schema_alias");
    }

    /// A group both games declare identically must produce no losses at all —
    /// otherwise the "only losses" filter is useless and the sheet is noise.
    #[test]
    fn an_identical_group_reports_nothing_to_review() {
        let reports = reach_to_ce();
        let report = &reports[0];
        let looping = report
            .groups
            .iter()
            .find(|group| group.group == "sound_looping")
            .expect("both games define sound_looping");
        assert_eq!(looping.verdict, CompatVerdict::Identical);
        assert_eq!(looping.source_only_fields, 0);
        assert_eq!(looping.size_diff_structs, 0);
    }

    /// Groups only one game defines are listed and explained rather than silently
    /// omitted. A sheet that quietly drops rows cannot be used to answer "what
    /// about X?".
    #[test]
    fn a_group_only_one_game_defines_is_listed_with_a_reason() {
        let reports = reach_to_ce();
        let report = &reports[0];

        // Campaign Evolved ships these; Reach does not.
        let ce_only = report
            .groups
            .iter()
            .find(|group| group.group == "skull_globals")
            .expect("skull_globals must be listed even though Reach lacks it");
        assert_eq!(ce_only.verdict, CompatVerdict::HardBlocked);
        assert!(
            ce_only
                .blocked_reason
                .as_deref()
                .is_some_and(|r| r.contains("haloreach_mcc")),
            "the reason must name the game that lacks it: {:?}",
            ce_only.blocked_reason,
        );
    }

    /// The measured shape of the two games' overlap, pinned so a definitions bump
    /// that changes it is noticed here.
    #[test]
    fn the_two_games_share_the_expected_number_of_groups() {
        let reports = reach_to_ce();
        let report = &reports[0];
        let shared = report
            .groups
            .iter()
            .filter(|group| group.blocked_reason.is_none())
            .count();
        // 131 groups exist in both games; the reviewed catalog refuses `sound`
        // between every pair, which leaves 130 that can cross.
        assert_eq!(
            shared, 130,
            "Reach and Campaign Evolved share 130 tag groups that can cross"
        );
    }

    /// Every reviewed rename has to actually fire. A rule written for a field
    /// name the schemas no longer carry reads as coverage and provides none.
    ///
    /// Reach to Campaign Evolved has no renames at all, so checking only that
    /// pair checked nothing. This takes the pairs the catalog's renames are
    /// scoped to as well, and asks for the rename itself, in a struct the
    /// rule's scope fits: either the rule rescued both halves (the source-only
    /// row for its source and the target-only row for its target, each marked
    /// `catalog:field_aliases`, which is how [`rows_for`] records it), or one
    /// row already pairs the two names (a schema `{alias}` says the same). A
    /// name merely present on either side, or in another struct, is not the
    /// rule firing. Names compare without regard to case, as the converter's.
    ///
    /// Groups the catalog re-maps for a pair are left out: this database
    /// compares a group with the same-named group, struct with struct, and
    /// reads neither `group_aliases` (Reach's `shader` family lands in Halo
    /// 4's `material`) nor `struct_mappings` (Reach's `light` root is Halo 4's
    /// `midnight_light_parameters`), so a rename written for the re-mapped
    /// layout has no row to fire in here.
    #[test]
    fn every_reviewed_rename_for_these_pairs_renames_a_field() {
        let catalog = catalog();
        let remapped = remapped_groups();
        let pairs = DEFAULT_PAIRS
            .iter()
            .copied()
            .chain([("halo3_mcc", "haloreach_mcc"), ("haloreach_mcc", "halo4_mcc")]);

        let mut checked = 0usize;
        let mut stale = Vec::new();
        for (source_game, target_game) in pairs {
            let report = analyze_pair(&definitions(), &catalog, source_game, target_game)
                .unwrap_or_else(|error| panic!("analyze {source_game} to {target_game}: {error}"));
            // A refused group has no field rows for a rename to show up in.
            for group in report.groups.iter().filter(|group| group.blocked_reason.is_none()) {
                if remapped(&group.group, source_game, target_game) {
                    continue;
                }
                for rename in catalog.renames(&group.group, source_game, target_game) {
                    checked += 1;
                    let scoped = |rule: &Option<String>, guid: &str| {
                        rule.as_deref().is_none_or(|rule| rule.eq_ignore_ascii_case(guid))
                    };
                    let is = |name: &Option<String>, want: &str| {
                        name.as_deref().is_some_and(|name| name.eq_ignore_ascii_case(want))
                    };
                    let fired = group
                        .structs
                        .iter()
                        .filter(|structure| {
                            scoped(&rename.source_struct_guid, &structure.source_guid)
                                && scoped(&rename.target_struct_guid, &structure.target_guid)
                        })
                        .any(|structure| {
                            let mut rows =
                                group.fields.iter().filter(|row| row.struct_key == structure.struct_key);
                            let rescued = |name: fn(&FieldRow) -> &Option<String>, want: &str| {
                                group.fields.iter().any(|row| {
                                    row.struct_key == structure.struct_key
                                        && row.rule == "catalog:field_aliases"
                                        && is(name(row), want)
                                })
                            };
                            rows.any(|row| is(&row.source_name, &rename.source) && is(&row.target_name, &rename.target))
                                || (rescued(|row| &row.source_name, &rename.source)
                                    && rescued(|row| &row.target_name, &rename.target))
                        });
                    if !fired {
                        stale.push(format!(
                            "{source_game}->{target_game} {}: {} -> {}",
                            group.group, rename.source, rename.target
                        ));
                    }
                }
            }
        }
        assert!(checked > 0, "no reviewed rename was checked, so this test cannot fail");
        assert!(stale.is_empty(), "reviewed renames that rename nothing: {stale:?}");
    }

    /// Whether the embedded catalog re-maps a group for a pair, in either
    /// direction: a group alias sends it to another group, or a struct mapping
    /// reparents its fields. Read from the raw JSON, since the generator itself
    /// applies neither.
    fn remapped_groups() -> impl Fn(&str, &str, &str) -> bool {
        let catalog: serde_json::Value =
            serde_json::from_str(blam_tags::convert::conversion_mapping_catalog()).expect("parse the catalog");
        let games = |rule: &serde_json::Value, key: &str| -> Vec<String> {
            rule.get(key)
                .and_then(serde_json::Value::as_array)
                .map(|games| games.iter().filter_map(|game| game.as_str().map(str::to_owned)).collect())
                .unwrap_or_default()
        };
        let text = |rule: &serde_json::Value, key: &str| {
            rule.get(key).and_then(serde_json::Value::as_str).unwrap_or_default().to_owned()
        };
        // (groups the rule covers, its source games, its target games)
        let mut rules: Vec<(Vec<String>, Vec<String>, Vec<String>)> = Vec::new();
        for (kind, group_keys) in [("struct_mappings", &["group"][..]), ("group_aliases", &["source", "target"][..])] {
            for rule in catalog.get(kind).and_then(serde_json::Value::as_array).into_iter().flatten() {
                let groups = group_keys.iter().map(|key| text(rule, key)).collect();
                rules.push((groups, games(rule, "source_games"), games(rule, "target_games")));
            }
        }
        move |group: &str, source: &str, target: &str| {
            rules.iter().any(|(groups, sources, targets)| {
                groups.iter().any(|name| name.eq_ignore_ascii_case(group))
                    && ((scope_matches(sources, source) && scope_matches(targets, target))
                        || (scope_matches(sources, target) && scope_matches(targets, source)))
            })
        }
    }

    /// The exclusion above has to exclude only what it names: the re-mapped
    /// groups are re-mapped, and a group the catalog maps within itself is not.
    #[test]
    fn only_groups_the_catalog_remaps_are_left_out_of_the_rename_check() {
        let remapped = remapped_groups();
        assert!(remapped("shader", "haloreach_mcc", "halo4_mcc"));
        assert!(remapped("light", "haloreach_mcc", "halo4_mcc"));
        assert!(!remapped("cookie_purchase_globals", "haloreach_mcc", "halo4_mcc"));
        assert!(!remapped("user_interface_sounds_definition", "halo3_mcc", "haloreach_mcc"));
    }

    /// The reviewed layer must actually be read. It was silently empty once: the
    /// generator read a catalog file that had been deleted, turned the missing
    /// file into an empty catalog, and every test above still passed over zero
    /// rules — so the database said a sound tag crosses from Reach to Campaign
    /// Evolved. The catalog refuses `sound` between every pair of games (a sound
    /// tag is a header for audio that lives elsewhere); that refusal has to reach
    /// this pair.
    #[test]
    fn the_reviewed_sound_refusal_reaches_reach_to_campaign_evolved() {
        let reports = reach_to_ce();
        let report = &reports[0];
        let sound = report
            .groups
            .iter()
            .find(|group| group.group == "sound")
            .expect("both games define sound");
        let reason = sound
            .blocked_reason
            .as_deref()
            .expect("sound is refused by the reviewed catalog");
        assert!(
            reason.contains("A sound tag is a header"),
            "sound is blocked, but not by the reviewed refusal: {reason}"
        );
    }

    /// A catalog file that is missing or does not parse is an error, not an empty
    /// catalog.
    #[test]
    fn a_missing_or_malformed_catalog_file_is_an_error() {
        let missing = std::env::temp_dir().join(format!(
            "baboon-no-such-catalog-{}.json",
            std::process::id()
        ));
        assert!(ReviewedCatalog::load(&missing).is_err());
        let malformed = std::env::temp_dir().join(format!(
            "baboon-malformed-catalog-{}.json",
            std::process::id()
        ));
        std::fs::write(&malformed, b"{ not json").expect("write the malformed catalog");
        let result = ReviewedCatalog::load(&malformed);
        let _ = std::fs::remove_file(&malformed);
        assert!(result.is_err());
    }

    /// JSON that parses but is not a catalog is refused, as the engine refuses
    /// it, rather than read as a catalog with no rules in it.
    #[test]
    fn json_that_is_not_a_catalog_is_refused_rather_than_read_as_empty() {
        let origin = "test";
        assert!(ReviewedCatalog::parse("{}", origin).is_err(), "an empty object");
        let meta = std::fs::read_to_string(definitions().join("haloreach_mcc").join("_meta.json"))
            .expect("read a _meta.json");
        assert!(ReviewedCatalog::parse(&meta, origin).is_err(), "a definitions _meta.json");
        let header = r#""version": 1, "coverage": "all_supported_groups""#;
        assert!(ReviewedCatalog::parse(&format!("{{{header}}}"), origin).is_ok());
        assert!(
            ReviewedCatalog::parse(r#"{"version": 2, "coverage": "all_supported_groups"}"#, origin)
                .is_err(),
            "a version the engine does not read"
        );
        // A draft rule with no scope would otherwise read as a wildcard here
        // while the engine refused to load the catalog at all.
        let unscoped = format!(
            r#"{{{header}, "unusable_schemas": [{{"group": "sound", "reason": "draft"}}]}}"#
        );
        assert!(ReviewedCatalog::parse(&unscoped, origin).is_err(), "an unscoped unusable schema");
        let unscoped = format!(
            r#"{{{header}, "incompatible_pairs": [{{"group": "sound", "reason": "draft"}}]}}"#
        );
        assert!(ReviewedCatalog::parse(&unscoped, origin).is_err(), "an unscoped incompatible pair");
    }

    /// A type-equivalent field's detail is prose, as every other detail is,
    /// never the engine's variant name.
    #[test]
    fn a_type_equivalent_field_reads_as_prose() {
        let details: Vec<&str> = reach_to_ce()
            .iter()
            .flat_map(|report| &report.groups)
            .flat_map(|group| &group.fields)
            .filter(|row| row.verdict == CompatVerdict::TypeChangedSafe && row.rule == "schema")
            .map(|row| row.detail.as_str())
            .filter(|detail| !detail.is_empty() && !detail.contains(' '))
            .collect();
        assert!(details.is_empty(), "variant names left as details: {details:?}");
        assert_eq!(
            type_equivalence_prose(blam_tags::TypeEquivalence::SameWidthInteger),
            "same-width integer, signedness differs"
        );
    }

    /// An unusable schema refuses a conversion only when it is the target's,
    /// as the converter decides it; the source's is read without one. The
    /// `contrail_system` refusal says the native-tag exception lifts it.
    #[test]
    fn an_unusable_schema_refuses_only_as_the_target() {
        let header = r#""version": 1, "coverage": "all_supported_groups""#;
        let text = format!(
            r#"{{{header}, "unusable_schemas": [
                {{"group": "sound", "games": ["haloreach_mcc"], "reason": "draft"}},
                {{"group": "contrail_system", "games": ["haloreach_mcc"], "reason": "bad layout"}}
            ]}}"#
        );
        let catalog = ReviewedCatalog::parse(&text, "test").expect("the test catalog parses");
        assert_eq!(catalog.refusal("sound", "halo4_mcc", "haloreach_mcc").as_deref(), Some("draft"));
        assert_eq!(catalog.refusal("sound", "haloreach_mcc", "halo4_mcc"), None, "the source's schema");
        assert_eq!(catalog.unusable_schema("sound", "haloreach_mcc"), Some("draft"));
        let contrail = catalog
            .refusal("contrail_system", "halo4_mcc", "haloreach_mcc")
            .expect("the target's contrail_system schema is refused");
        assert!(contrail.starts_with("bad layout") && contrail.contains("native contrail_system"), "{contrail}");
        assert_eq!(catalog.refusal("contrail_system", "haloreach_mcc", "halo4_mcc"), None);
    }

    /// `--suggest-drops` has to emit something a reviewer can paste, for the group
    /// whose review actually blocks the import, and must not re-suggest a drop
    /// the catalog already accepts.
    #[test]
    fn suggested_drops_name_the_animation_graph_losses() {
        let suggested_paths = |reports: &[PairReport]| -> Vec<String> {
            let suggestion = suggest_drops(reports, Some("model_animation_graph")).expect("jmad is compared");
            let parsed: serde_json::Value =
                serde_json::from_str(&suggestion).expect("the suggestion is valid JSON");
            let entries = parsed["accepted_field_drops"]
                .as_array()
                .expect("an accepted_field_drops array");
            for entry in entries {
                assert_eq!(entry["group"], "model_animation_graph");
                assert!(
                    entry["reason"].as_str().is_some_and(|r| r.contains("REVIEW")),
                    "a suggestion is a prompt to review, not a decision",
                );
            }
            entries
                .iter()
                .filter_map(|entry| entry["source_path"].as_str().map(str::to_owned))
                .collect()
        };
        assert!(suggest_drops(reach_to_ce(), Some("no_such_group")).is_err(), "a misspelt group is an error");

        // The catalog accepts both node-flag drops, so they are not suggested.
        let paths = suggested_paths(reach_to_ce());
        assert!(
            !paths.iter().any(|path| path.ends_with("/node joint flags") || path.ends_with("/additional flags")),
            "an accepted drop is not suggested again: {paths:?}"
        );

        // The same losses with the catalog's acceptance taken away are
        // suggested, by full path from the root, which is what the
        // converter's matcher reads; a bare name would cover nothing below
        // the root.
        let mut unreviewed = analyze_reach_to_ce();
        for group in &mut unreviewed[0].groups {
            for row in &mut group.fields {
                if row.rule == ACCEPTED_DROP_RULE {
                    row.rule = "schema";
                }
            }
        }
        let paths = suggested_paths(&unreviewed);
        assert!(
            paths.iter().any(|path| path == "definitions/skeleton nodes/node joint flags"),
            "the node joint flags drop should be suggested by full path: {paths:?}"
        );
        assert!(
            paths.iter().any(|path| path.ends_with("/additional flags")),
            "additional flags should be suggested by full path: {paths:?}"
        );
    }

    /// A drop the catalog accepts is tagged with the catalog rule and its
    /// reason in the database, and keeps its `source_only` verdict: the
    /// field is still lost, only reviewed. An unreviewed loss keeps `schema`.
    #[test]
    fn an_accepted_drop_is_tagged_with_the_catalogs_rule_and_reason() {
        let reports = reach_to_ce();
        let jmad = reports[0]
            .groups
            .iter()
            .find(|group| group.group == "model_animation_graph")
            .expect("jmad is compared");
        let joint_flags = jmad
            .fields
            .iter()
            .find(|row| row.source_name.as_deref() == Some("node joint flags"))
            .expect("Reach's node joint flags row");
        assert_eq!(joint_flags.verdict, CompatVerdict::SourceOnly);
        assert_eq!(joint_flags.rule, ACCEPTED_DROP_RULE);
        let catalog = catalog();
        let reason = catalog
            .accepted_drop(
                "model_animation_graph",
                "haloreach_mcc",
                "haloce_evolved",
                "definitions/skeleton nodes/node joint flags",
            )
            .expect("the catalog accepts the drop");
        assert_eq!(joint_flags.detail, reason);

        // A catalog that accepts nothing tags nothing.
        let header = r#"{"version": 1, "coverage": "all_supported_groups"}"#;
        let bare = ReviewedCatalog::parse(header, "test").expect("the bare catalog parses");
        assert_eq!(
            bare.accepted_drop(
                "model_animation_graph",
                "haloreach_mcc",
                "haloce_evolved",
                "definitions/skeleton nodes/node joint flags",
            ),
            None
        );
    }

    #[test]
    fn a_field_path_from_the_root_drops_the_root_structs_name() {
        assert_eq!(field_path_from_root("model_animation_graph", "a"), "a");
        assert_eq!(
            field_path_from_root("model_animation_graph/definitions/skeleton nodes", "node joint flags"),
            "definitions/skeleton nodes/node joint flags"
        );
    }

    /// The CSV is the deliverable a reader opens outside the app, so it has to be
    /// well-formed and lead with the losses.
    #[test]
    fn the_csv_leads_with_losses_and_quotes_correctly() {
        let reports = reach_to_ce();
        let directory = unique_scratch("baboon-tag-compat-csv-test");
        let path = directory.join("sheet.csv");
        write_csv(reports, &path).expect("write the sheet");
        let text = std::fs::read_to_string(&path).expect("read it back");
        let _ = std::fs::remove_dir_all(&directory);

        let mut lines = text.lines();
        assert!(
            lines
                .next()
                .is_some_and(|header| header.starts_with("source_game,"))
        );
        let first = lines.next().expect("at least one row");
        assert!(
            first.contains("hard_blocked") || first.contains("source_only"),
            "losses sort first, got: {first}",
        );
        // Every record, read the way a spreadsheet reads it, has the header's
        // eleven cells. A `detail` such as "no counterpart for: a, b" holds a
        // comma, so a row written without quoting would split into more.
        let records = parse_csv(&text);
        assert!(records.len() > 1);
        for record in &records {
            assert_eq!(record.len(), 11, "a record with the wrong number of cells: {record:?}");
        }
        assert!(
            records.iter().any(|record| record[10].contains(',')),
            "the sheet has a comma-bearing cell, so the quoting is exercised"
        );
    }

    /// Reads RFC 4180 CSV into records of cells: a quoted cell may hold commas,
    /// line breaks and doubled quotes.
    fn parse_csv(text: &str) -> Vec<Vec<String>> {
        let mut records = Vec::new();
        let mut record = Vec::new();
        let mut cell = String::new();
        let mut quoted = false;
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            match (quoted, c) {
                (true, '"') if chars.peek() == Some(&'"') => {
                    chars.next();
                    cell.push('"');
                }
                (true, '"') => quoted = false,
                (true, c) => cell.push(c),
                (false, '"') => quoted = true,
                (false, ',') => record.push(std::mem::take(&mut cell)),
                (false, '\n') => {
                    record.push(std::mem::take(&mut cell));
                    records.push(std::mem::take(&mut record));
                }
                (false, c) => cell.push(c),
            }
        }
        if !cell.is_empty() || !record.is_empty() {
            record.push(cell);
            records.push(record);
        }
        records
    }

    /// A cell holding a comma, a quote or a line break round-trips through one
    /// row as one cell.
    #[test]
    fn a_csv_row_keeps_commas_quotes_and_line_breaks_inside_their_cell() {
        let cells = ["plain", "a, b", "say \"hi\"", "two\nlines", ""];
        let row = csv_row(&cells);
        assert_eq!(row, "plain,\"a, b\",\"say \"\"hi\"\"\",\"two\nlines\",");
        let records = parse_csv(&format!("{row}\n"));
        assert_eq!(records, vec![cells.iter().map(|cell| (*cell).to_owned()).collect::<Vec<_>>()]);
    }

    /// A group's verdict is the worst of its fields' verdicts, never the
    /// engine's severity on its own scale.
    #[test]
    fn every_groups_verdict_is_the_worst_of_its_fields() {
        let reports = reach_to_ce();
        let report = &reports[0];
        for group in report.groups.iter().filter(|group| group.blocked_reason.is_none()) {
            let worst = group.fields.iter().map(|f| f.verdict).min().unwrap_or(CompatVerdict::Identical);
            assert!(
                group.verdict == worst || group.verdict == CompatVerdict::HardBlocked,
                "{}: labelled {} but its worst field is {}",
                group.group,
                group.verdict,
                worst
            );
            if group.verdict == CompatVerdict::SourceOnly {
                assert!(group.source_only_fields > 0, "{} is source_only with no source-only field", group.group);
            }
        }
    }

    /// A reviewed rename is scoped to the struct its GUIDs name, and only
    /// rescues a field when the target struct has the field it names.
    #[test]
    fn a_reviewed_rename_applies_only_inside_the_struct_it_names() {
        let reports = reach_to_ce();
        let catalog = catalog();
        let report = &reports[0];
        for group in &report.groups {
            let renames = catalog.renames(&group.group, &report.source_game, &report.target_game);
            for row in group.fields.iter().filter(|row| row.rule == "catalog:field_aliases") {
                let structure = group
                    .structs
                    .iter()
                    .find(|s| s.struct_key == row.struct_key)
                    .expect("every field row has its struct");
                let scoped = |rule: &Option<String>, guid: &str| {
                    rule.as_deref().is_none_or(|rule| rule.eq_ignore_ascii_case(guid))
                };
                assert!(
                    renames.iter().any(|rename| {
                        scoped(&rename.source_struct_guid, &structure.source_guid)
                            && scoped(&rename.target_struct_guid, &structure.target_guid)
                            && (row.source_name.as_deref() == Some(rename.source.as_str())
                                || row.target_name.as_deref() == Some(rename.target.as_str()))
                    }),
                    "{}/{}: rescued by a rule scoped to another struct",
                    group.group,
                    row.struct_key
                );
            }
        }
    }

    /// The digest covers every stored column, so a change to one the old
    /// digest left out still makes the checked-in database stale.
    #[test]
    fn the_digest_changes_when_any_stored_column_does() {
        let mut reports = analyze_reach_to_ce();
        let before = content_digest(&reports);
        let report = &mut reports[0];
        let group = report
            .groups
            .iter_mut()
            .find(|group| !group.fields.is_empty() && !group.structs.is_empty())
            .expect("a group with rows");
        group.fields[0].rule = "changed";
        let after_rule = content_digest(&reports);
        assert_ne!(before, after_rule, "the rule column is not in the digest");
        let report = &mut reports[0];
        let group = report
            .groups
            .iter_mut()
            .find(|group| !group.structs.is_empty())
            .expect("a group with structs");
        group.structs[0].first_path.push_str("/changed");
        assert_ne!(after_rule, content_digest(&reports), "the first path is not in the digest");
    }
}
