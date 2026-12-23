//! Exact field matching and Find-dialog navigation.

use super::*;
use std::fmt::Write as _;
use std::ops::ControlFlow;
use std::sync::OnceLock;

use blam_sim::tag_files::TagKit;
use blam_tags::TagVersion;

use super::find_grids::collect_grid_occurrences;
use crate::app::editor::shader::grid_forms::load_grid_forms;
use crate::app::editor::{
    ShaderEditorModel, build_h2_shader_editor_model, build_material_editor_model, build_shader_editor_model,
    format_foundation_api_interop_summary, format_foundation_data_summary, shader_grid_find_root,
    uses_shader_grid,
};
use crate::app::help::{TagGroupTable, bundled_group_hierarchy};
use crate::app::ui_kit::pace;
use crate::core::game_cache::bundled_definitions_root;
use crate::core::source::read_entry_scan;
use crate::core::source::rows::{scan_entries, text_is_searched};
use crate::core::source::values::KitValuesSnapshot;

/// Temporary egui-memory key for the Find data shared with field widgets.
pub(in crate::app) fn find_render_snapshot_id() -> egui::Id {
    egui::Id::unique("find_render_snapshot")
}

/// Temporary egui-memory key identifying the Foundation cell being rendered.
pub(in crate::app) fn find_render_cell_id() -> egui::Id {
    egui::Id::unique("find_render_cell")
}

/// Record the field a row is about to draw, for its text to look up Find's
/// matches against. Only while Find has matches to show: the record is read
/// nowhere else, and writing it cost two string copies per row per frame.
pub(in crate::app) fn mark_find_render_cell(ui: &egui::Ui, tag_key: &str, field_path: &str) {
    let finding = ui.data(|data| {
        data.get_temp::<std::sync::Arc<FindRenderSnapshot>>(find_render_snapshot_id())
            .is_some()
    });
    if finding {
        ui.data_mut(|data| {
            data.insert_temp(
                find_render_cell_id(),
                FindRenderCell {
                    tag_key: tag_key.into(),
                    field_path: field_path.into(),
                },
            )
        });
    }
}

/// Forget the field row last marked, before drawing widgets that belong to
/// no row (a tag's summaries and players): they would otherwise look up
/// Find's matches against whichever row was drawn last.
pub(in crate::app) fn clear_find_render_cell(ui: &egui::Ui) {
    ui.data_mut(|data| data.remove::<FindRenderCell>(find_render_cell_id()));
}

/// Return non-overlapping byte ranges matching `query` in `text`.
pub(in crate::app) fn find_text_ranges(
    text: &str,
    query: &str,
    match_case: bool,
    whole_word: bool,
) -> Vec<std::ops::Range<usize>> {
    find_text_matches(text, query, match_case, whole_word).collect()
}

/// Whether `query` matches anywhere in `text`, without allocating.
pub(in crate::app) fn find_text_has_match(
    text: &str,
    query: &str,
    match_case: bool,
    whole_word: bool,
) -> bool {
    find_text_matches(text, query, match_case, whole_word)
        .next()
        .is_some()
}

/// The matches behind [`find_text_ranges`], found lazily and without copying
/// either string: Find tests every field of a tag against the query, and
/// lowercasing each candidate cost more than the whole tree traversal.
///
/// Case folding is ASCII-only, so a match's byte range is the same in the
/// folded and original text. Accepted matches don't overlap, but a match
/// rejected by `whole_word` consumes only its first byte: a whole word can
/// start inside it (`a a` in `aa a a`). Every match starts at a char
/// boundary, since the needle's first byte is never a continuation byte.
pub(super) fn find_text_matches<'a>(
    text: &'a str,
    query: &'a str,
    match_case: bool,
    whole_word: bool,
) -> impl Iterator<Item = std::ops::Range<usize>> + 'a {
    let haystack = text.as_bytes();
    let needle = query.as_bytes();
    let mut offset = 0;
    std::iter::from_fn(move || {
        if needle.is_empty() {
            return None;
        }
        loop {
            let found = haystack
                .get(offset..)?
                .windows(needle.len())
                .position(|window| {
                    if match_case {
                        window == needle
                    } else {
                        window.eq_ignore_ascii_case(needle)
                    }
                })?;
            let start = offset + found;
            let end = start + needle.len();
            let boundary_ok = !whole_word
                || (!text[..start]
                    .chars()
                    .next_back()
                    .is_some_and(is_find_word_char)
                    && !text[end..].chars().next().is_some_and(is_find_word_char));
            if boundary_ok {
                offset = end;
                return Some(start..end);
            }
            offset = start + 1;
        }
    })
}

/// Whether `source` is a loose folder whose full scan has not finished, so
/// only the folders browsed so far are listed. A scan that finished and found
/// no tags leaves `all_entries` empty too; taking that for "not scanned"
/// started the scan again every frame, and listings waited for it forever.
pub(in crate::app) fn loose_folder_unscanned(source: &LoadedSourceData) -> bool {
    source.source.is_loose_folder()
        && !source.complete_scan
        && source.all_entries.is_empty()
}

fn is_find_word_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

/// What Find needs from one struct definition: its fields' labels and path
/// segments, where its injected documentation falls, and whether each of
/// those matches the query. None of it depends on the element being visited,
/// and a scenario repeats a few thousand definitions across millions of
/// fields, so a walk builds each plan once and reuses it for every instance.
pub(in crate::app) struct FindStructPlan {
    pub(in crate::app) fields: Vec<FindFieldPlan>,
    /// The struct's documentation entries, copied once when the plan is made,
    /// so a plan outlives the walk that made it (a sliced Find keeps them).
    pub(in crate::app) entries: std::rc::Rc<[DefEntry]>,
    /// Documentation entries rendered after the last field.
    pub(in crate::app) trailing_docs: std::ops::Range<usize>,
    /// Per documentation entry: whether its cleaned title / body match.
    pub(in crate::app) doc_title_matches: Vec<bool>,
    pub(in crate::app) doc_body_matches: Vec<bool>,
}

pub(in crate::app) struct FindFieldPlan {
    /// Documentation entries rendered just before this field.
    pub(in crate::app) docs_before: std::ops::Range<usize>,
    /// Markup-free name: the canonical path segment, and the renderer
    /// segment of an inherited-parent wrapper.
    pub(in crate::app) clean: Box<str>,
    /// Renderer path segment, `clean#ordinal` (see `append_field_path_for`).
    pub(in crate::app) segment: Box<str>,
    /// The label Find matches: the block title for blocks and arrays, the
    /// clean name otherwise.
    pub(in crate::app) label: Box<str>,
    pub(in crate::app) label_matches: bool,
    pub(in crate::app) inherited_parent: bool,
    pub(in crate::app) is_block: bool,
    /// A `!` field: the editor draws it, and everything under it, only in
    /// expert mode. The marker comes from the definition, as the editor's does.
    pub(in crate::app) hidden: bool,
    pub(in crate::app) read_only: bool,
    /// Whether this field's value text could hold the query at all. A
    /// number's text has only a few characters, so a query with any other
    /// skips formatting it: most of a large tag's fields are numbers.
    pub(in crate::app) value_can_match: bool,
    /// A flags field's options whose label holds the query, in bit order.
    pub(in crate::app) flag_matches: Box<[FindFlagOption]>,
    /// How many options a flags field declares, matching or not.
    pub(in crate::app) flag_option_count: usize,
    /// A block-flags field: its options are its target block's element
    /// labels, which hold any text, whatever its mask's alphabet.
    pub(in crate::app) block_flags: bool,
}

/// One option of a flags field that Find matches: its bit, whether it is a
/// `!` option the panel lists only in expert mode, and the label the panel
/// paints for it.
pub(in crate::app) struct FindFlagOption {
    pub(in crate::app) bit: u32,
    pub(in crate::app) advanced: bool,
    pub(in crate::app) label: Box<str>,
}

/// The characters of the values that are not words (see
/// [`value_text_alphabet`]).
mod alphabet {
    pub(super) const INTEGER: &[u8] = b"-0123456789";
    pub(super) const HEX: &[u8] = b"x0123456789ABCDEF";
    pub(super) const INDEX: &[u8] = b"-0123456789NOE";
    pub(super) const REAL: &[u8] = b"-.0123456789infNa";
    pub(super) const ANGLE: &[u8] = b"-.0123456789infNae";
    pub(super) const POINT: &[u8] = b"-.0123456789infNaxyz=, ";
    pub(super) const VECTOR: &[u8] = b"-.0123456789infNaijkwd=, ";
    pub(super) const EULER: &[u8] = b"-.0123456789infNayawpitchrol=, ";
    pub(super) const COLOR: &[u8] = b"-.0123456789infNargbhsv ";
    /// Each of them.
    pub(super) const ALL: [&[u8]; 9] = [INTEGER, HEX, INDEX, REAL, ANGLE, POINT, VECTOR, EULER, COLOR];
}

/// Every character a value of `field_type` can show as Find text (see
/// `format_foundation_scalar_value`), or `None` when any can. `f32`s
/// print without exponents, and as `inf` or `NaN` when not finite, except
/// a lone angle under 1e-4 degrees, which `fmt_angle` writes as `1.5e-6`.
fn value_text_alphabet(field_type: TagFieldType) -> Option<&'static [u8]> {
    use alphabet::*;
    use TagFieldType as T;
    Some(match field_type {
        T::CharInteger | T::ShortInteger | T::LongInteger | T::Int64Integer
        | T::ByteInteger | T::WordInteger | T::DwordInteger | T::QwordInteger => INTEGER,
        T::Point2d | T::Rectangle2d => b"-0123456789, ",
        T::ShortIntegerBounds => b"-.0123456789",
        T::RgbColor | T::ArgbColor
        | T::ByteBlockFlags | T::WordBlockFlags | T::LongBlockFlags => HEX,
        T::CharBlockIndex | T::CustomCharBlockIndex | T::ShortBlockIndex
        | T::CustomShortBlockIndex | T::LongBlockIndex | T::CustomLongBlockIndex => INDEX,
        T::Angle => ANGLE,
        T::Real | T::RealSlider | T::RealFraction
        | T::AngleBounds | T::RealBounds | T::FractionBounds => REAL,
        T::RealPoint2d | T::RealPoint3d => POINT,
        T::RealVector2d | T::RealVector3d | T::RealQuaternion
        | T::RealPlane2d | T::RealPlane3d => VECTOR,
        T::RealEulerAngles2d | T::RealEulerAngles3d => EULER,
        T::RealRgbColor | T::RealArgbColor | T::RealHsvColor | T::RealAhsvColor => COLOR,
        _ => return None,
    })
}

/// Whether text of `alphabet`'s characters could contain `query`, folding
/// case as [`find_text_matches`] does.
fn query_fits_alphabet(query: &str, alphabet: &[u8], match_case: bool) -> bool {
    query.bytes().all(|byte| {
        alphabet.iter().any(|&letter| {
            if match_case { letter == byte } else { letter.eq_ignore_ascii_case(&byte) }
        })
    })
}

/// Plans for one walk, keyed by struct definition index within the tag's layout.
pub(in crate::app) struct FindPlans<'a> {
    docs: Option<&'a DefDocs>,
    query: &'a str,
    match_case: bool,
    whole_word: bool,
    by_definition: FindPlanCache,
}

/// Struct plans by definition index, for one tag and one query.
pub(in crate::app) type FindPlanCache = HashMap<usize, std::rc::Rc<FindStructPlan>>;

impl<'a> FindPlans<'a> {
    pub(in crate::app) fn new(
        docs: Option<&'a DefDocs>,
        query: &'a str,
        match_case: bool,
        whole_word: bool,
    ) -> Self {
        Self {
            docs,
            query,
            match_case,
            whole_word,
            by_definition: HashMap::new(),
        }
    }

    pub(in crate::app) fn matches(&self, text: &str) -> bool {
        find_text_has_match(text, self.query, self.match_case, self.whole_word)
    }

    /// Start from plans an earlier walk of the same tag and query made.
    pub(in crate::app) fn with_cache(mut self, cache: FindPlanCache) -> Self {
        self.by_definition = cache;
        self
    }

    /// The plans made, for a later walk of the same tag and query.
    pub(in crate::app) fn into_cache(self) -> FindPlanCache {
        self.by_definition
    }

    pub(in crate::app) fn plan(&mut self, tag_struct: &TagStruct<'_>) -> std::rc::Rc<FindStructPlan> {
        let index = tag_struct.definition().index();
        if let Some(plan) = self.by_definition.get(&index) {
            return plan.clone();
        }
        let plan = std::rc::Rc::new(self.build(tag_struct));
        self.by_definition.insert(index, plan.clone());
        plan
    }

    fn build(&self, tag_struct: &TagStruct<'_>) -> FindStructPlan {
        let entries: std::rc::Rc<[DefEntry]> = self
            .docs
            .map(|docs| docs.entries_for_struct(tag_struct))
            .unwrap_or(&[])
            .into();
        let mut doc_title_matches = Vec::with_capacity(entries.len());
        let mut doc_body_matches = Vec::with_capacity(entries.len());
        for entry in entries.iter() {
            let (title, body) = match entry {
                DefEntry::Explanation { title, body } => (
                    self.matches(&clean_field_name(title)),
                    self.matches(body.trim_end()),
                ),
                _ => (false, false),
            };
            doc_title_matches.push(title);
            doc_body_matches.push(body);
        }
        let mut doc_cursor = 0usize;
        let fields = tag_struct
            .fields()
            .map(|field| {
                let mut docs_before = 0..0;
                let meta = crate::app::editor::field_display_meta(field.name());
                let mut hidden = meta.advanced;
                let mut read_only = meta.read_only;
                if let Some(match_idx) = (doc_cursor..entries.len()).find(|&index| {
                    matches!(&entries[index], DefEntry::Field { clean_name, .. } if clean_name == field.name())
                }) {
                    docs_before = doc_cursor..match_idx;
                    doc_cursor = match_idx + 1;
                    if let DefEntry::Field { hidden: marked_hidden, read_only: marked_read_only, .. } = &entries[match_idx] {
                        hidden |= marked_hidden;
                        read_only |= marked_read_only;
                    }
                }
                let clean = field.clean_name().into_owned();
                let is_block = field.as_block().is_some() || field.as_array().is_some();
                // A flags field's options are labelled as the flags panel
                // labels them, each its own match.
                let flag_options = match field.field_type() {
                    TagFieldType::ByteFlags | TagFieldType::WordFlags | TagFieldType::LongFlags => {
                        match field.options() {
                            Some(blam_tags::TagOptions::Flags(options)) => options,
                            _ => Vec::new(),
                        }
                    }
                    _ => Vec::new(),
                };
                let flag_option_count = flag_options.len();
                let flag_matches = flag_options
                    .iter()
                    .filter_map(|option| {
                        let meta = crate::app::editor::field_display_meta(option.name);
                        self.matches(&meta.label).then(|| FindFlagOption {
                            bit: option.bit,
                            advanced: meta.advanced,
                            label: Box::from(&*meta.label),
                        })
                    })
                    .collect();
                // What the editor shows, so a match is where it's painted.
                let label = if is_block {
                    foundation_block_title(field.name())
                } else {
                    crate::app::editor::display_field_name(field.name())
                };
                FindFieldPlan {
                    docs_before,
                    segment: format!("{clean}#{}", field.ordinal()).into(),
                    label_matches: self.matches(&label),
                    inherited_parent: field.as_struct().is_some()
                        && is_inherited_parent_name(field.name()),
                    is_block,
                    hidden,
                    read_only,
                    value_can_match: value_text_alphabet(field.field_type()).is_none_or(
                        |alphabet| query_fits_alphabet(self.query, alphabet, self.match_case),
                    ),
                    label: label.into(),
                    clean: clean.into(),
                    flag_matches,
                    flag_option_count,
                    block_flags: matches!(
                        field.field_type(),
                        TagFieldType::ByteBlockFlags | TagFieldType::WordBlockFlags | TagFieldType::LongBlockFlags
                    ),
                }
            })
            .collect();
        FindStructPlan {
            fields,
            trailing_docs: doc_cursor..entries.len(),
            entries,
            doc_title_matches,
            doc_body_matches,
        }
    }
}

/// Collect exact label/value occurrences from a parsed tag in render order.
pub(in crate::app) fn collect_find_occurrences(
    source: FindSource<'_>,
    search: &FindSearch<'_>,
) -> Vec<FindOccurrence> {
    let mut out = Vec::new();
    collect_find_occurrences_slice(source, search, &mut FindCursor::default(), &mut FindPlanCache::new(), None, &mut out);
    out
}

/// The tag a walk searches: the parsed tag, its key, the names its
/// references resolve against, and the definition docs Find also searches.
#[derive(Clone, Copy)]
pub(in crate::app) struct FindSource<'a> {
    pub(in crate::app) tag: &'a TagFile,
    pub(in crate::app) tag_key: &'a str,
    pub(in crate::app) names: &'a TagNameIndex,
    pub(in crate::app) docs: Option<&'a DefDocs>,
    /// Where the editor labels the tag's block elements from, so a
    /// block-flags field's options are searched as its panel names them.
    /// `None` searches only such a field's mask.
    pub(in crate::app) labels: Option<FindLabels<'a>>,
}

/// The source a tag's editor labels its block elements from: the kit's
/// definitions folder (`None` for the bundled one) and its game. A
/// block-flags field's bits are its target block's elements, found and
/// labelled as the flags panel finds and labels them.
#[derive(Clone, Copy)]
pub(in crate::app) struct FindLabels<'a> {
    pub(in crate::app) definitions_root: Option<&'a std::path::Path>,
    pub(in crate::app) game: Option<GameId>,
    /// Leave the shaders the tag embeds to be searched as their grids: the walk marks
    /// each with a [`FindTargetKind::GridPlaceholder`] rather than walking its fields.
    /// Only for a walk whose results come back to the UI thread, which builds the grids
    /// ([`Baboon::search_find_grids`]).
    pub(in crate::app) grids: bool,
}

/// Which shader grid a [`FindTargetKind::GridPlaceholder`] stands for: its text.
pub(in crate::app) struct GridPlaceholder;

impl GridPlaceholder {
    /// A shader page's own grid, at the tag's root.
    pub(in crate::app) const PAGE: &'static str = "page";
    /// The render method or material a struct embeds, at its path.
    pub(in crate::app) const STRUCT: &'static str = "struct";
    /// A Halo 2 particle's `shader template`, where its grid is drawn.
    pub(in crate::app) const H2_TEMPLATE: &'static str = "h2 template";
    /// A Halo 2 particle's `shader parameters`, which its grid shows.
    pub(in crate::app) const H2_PARAMETERS: &'static str = "h2 parameters";
}

/// A block-flags field's element labels, each with its bit, shared among the
/// fields whose target block and width match.
type ElementLabels = std::rc::Rc<[(u32, String)]>;

/// What a walk labels block-flags fields with: the tag's root, the
/// index-target table that finds a field's target block, the editor's
/// element labeller, and the labels already built for each target block.
struct FindBlockFlags<'a> {
    root: TagStruct<'a>,
    targets: std::sync::Arc<blam_tags::tag_files::tag_group_editing::block_index_targets::IndexTargets>,
    labeler: crate::app::editor::BlockLabeler<'a>,
    built: HashMap<(String, u8), ElementLabels>,
}

/// What a walk looks for, as one value: [`collect_find_occurrences`]'s
/// options.
pub(in crate::app) struct FindSearch<'a> {
    pub(in crate::app) query: &'a str,
    pub(in crate::app) look_in: FindLookIn,
    pub(in crate::app) match_case: bool,
    pub(in crate::app) whole_word: bool,
    pub(in crate::app) expert_mode: bool,
    /// Stop once the results hold this many matches (counting any already
    /// in them): the walk then stops as at a deadline.
    pub(in crate::app) limit: Option<usize>,
}

/// Where a sliced walk of a tag stands: for each struct from the root down,
/// the field it had reached and, in a block or array, the element. A walk
/// stops between elements at any depth: a scenario's few zones each hold
/// thousands of firing positions.
#[derive(Clone, Debug, Default, PartialEq)]
pub(in crate::app) struct FindCursor(Vec<(usize, usize)>);

/// [`collect_find_occurrences`] from `cursor`, appending to `out`, until
/// the walk ends (`true`) or passes `deadline` (`false`, with `cursor`
/// where to pick up). Matches come in the same order either way.
pub(in crate::app) fn collect_find_occurrences_slice(
    source: FindSource<'_>,
    search: &FindSearch<'_>,
    cursor: &mut FindCursor,
    plans: &mut FindPlanCache,
    deadline: Option<std::time::Instant>,
    out: &mut Vec<FindOccurrence>,
) -> bool {
    let FindSource { tag, tag_key, names, docs, labels } = source;
    // A failed index-target load leaves the editor's block-flags rows
    // unlabelled too: only their masks are searched then.
    let block_flags = labels.and_then(|labels| {
        let targets = crate::core::index_targets::load(labels.definitions_root, labels.game, tag.is_halo5()).ok()?;
        Some(FindBlockFlags {
            root: tag.root(),
            targets,
            labeler: crate::app::editor::BlockLabeler::for_tag(
                labels.definitions_root,
                labels.game,
                tag.group().tag,
                Some(tag.root()),
                names,
            ),
            built: HashMap::new(),
        })
    });
    // The struct plans an earlier slice of this tag made: each is a name parse
    // and three matcher runs per field, made once per definition per run
    // rather than again every slice.
    let mut walk = FindWalk {
        tag_key,
        names,
        plans: FindPlans::new(docs, search.query, search.match_case, search.whole_word)
            .with_cache(std::mem::take(plans)),
        query: search.query,
        look_in: search.look_in,
        match_case: search.match_case,
        whole_word: search.whole_word,
        expert_mode: search.expert_mode,
        path: String::new(),
        out,
        deadline: None,
        limit: search.limit,
        block_flags,
        grids: labels.filter(|labels| labels.grids).map(|labels| (labels.game, tag.group().tag)),
    };
    walk.deadline = deadline;
    let finished = match walk.collect_struct_from(tag.root(), true, &cursor.0) {
        Some(stop) => {
            cursor.0 = stop;
            false
        }
        None => true,
    };
    *plans = walk.plans.into_cache();
    finished
}

/// One occurrence walk. `path` is the renderer path of the node being
/// visited, grown and truncated in place: a scenario has millions of fields,
/// and only the few that match need a path of their own.
struct FindWalk<'a> {
    tag_key: &'a str,
    names: &'a TagNameIndex,
    plans: FindPlans<'a>,
    query: &'a str,
    look_in: FindLookIn,
    match_case: bool,
    whole_word: bool,
    /// Outside expert mode the editor doesn't draw `!` fields, so Find skips
    /// them rather than count matches nothing on screen shows.
    expert_mode: bool,
    path: String,
    out: &'a mut Vec<FindOccurrence>,
    /// Where a sliced walk stops, between fields or elements.
    deadline: Option<std::time::Instant>,
    /// Stop there too once `out` holds this many matches.
    limit: Option<usize>,
    /// How block-flags fields are labelled; `None` searches only their masks.
    block_flags: Option<FindBlockFlags<'a>>,
    /// The game and the tag's group, when the shaders it embeds are left to be searched
    /// as their grids ([`FindLabels::grids`]).
    grids: Option<(Option<GameId>, u32)>,
}

impl FindWalk<'_> {
    /// Time to stop: past the deadline, or holding one match more than were
    /// asked for. The one more is what says there are more: stopping at
    /// exactly the limit could not tell "more" from "that was all".
    fn past_deadline(&self) -> bool {
        self.limit.is_some_and(|limit| self.out.len() > limit)
            || self.deadline.is_some_and(|deadline| std::time::Instant::now() >= deadline)
    }

    /// A struct's fields from `resume` (empty: from the start), or where
    /// the walk stopped at its deadline: this struct's field and element,
    /// then the cursor inside that element.
    fn collect_struct_from(
        &mut self,
        tag_struct: TagStruct<'_>,
        following_inherited_chain: bool,
        resume: &[(usize, usize)],
    ) -> Option<Vec<(usize, usize)>> {
        let plan = self.plans.plan(&tag_struct);
        let (first, element, inner) = match resume.split_first() {
            Some((&(field, element), inner)) => (field, element, inner),
            None => (0, 0, &[][..]),
        };
        let count = plan.fields.len();
        for (index, (field, field_plan)) in tag_struct.fields().zip(&plan.fields).enumerate().skip(first) {
            let (element, inner) = if index == first { (element, inner) } else { (0, &[][..]) };
            if let Some((element, mut stop)) =
                self.collect_field(&plan, field_plan, field, following_inherited_chain, element, inner)
            {
                stop.insert(0, (index, element));
                return Some(stop);
            }
            // Between fields, once at least one is done.
            if index + 1 < count && self.past_deadline() {
                return Some(vec![(index + 1, 0)]);
            }
        }
        self.documentation(&plan, plan.trailing_docs.clone());
        None
    }

    /// One field of a struct, resuming at `element` of its block or array
    /// and `inner` within it. Its documentation and label come only when it
    /// starts afresh. `Some` where the walk stopped: the element, and the
    /// cursor inside it.
    fn collect_field(
        &mut self,
        plan: &FindStructPlan,
        field_plan: &FindFieldPlan,
        field: TagField<'_>,
        following_inherited_chain: bool,
        element: usize,
        inner: &[(usize, usize)],
    ) -> Option<(usize, Vec<(usize, usize)>)> {
        let resuming = element > 0 || !inner.is_empty();
        if !resuming {
            self.documentation(plan, field_plan.docs_before.clone());
        }
        if field_plan.hidden && !self.expert_mode {
            return None;
        }
        let inherited_wrapper = following_inherited_chain && field_plan.inherited_parent;
        let parent_len = self.path.len();
        if parent_len > 0 {
            self.path.push('/');
        }
        self.path.push_str(if inherited_wrapper {
            &field_plan.clean
        } else {
            &field_plan.segment
        });
        // A shader the page draws as its grid is searched as that grid, later; one it
        // hides is not searched.
        if !resuming && let Some(grid) = self.embedded_grid(&field, parent_len == 0) {
            if let Some(which) = grid {
                self.out.push(FindOccurrence {
                    tag_key: self.tag_key.to_owned(),
                    field_path: self.path.clone(),
                    kind: FindTargetKind::GridPlaceholder,
                    text: which.into(),
                    range: 0..0,
                });
            }
            self.path.truncate(parent_len);
            return None;
        }
        // TODO(find-phantom-results): these schema entries can inflate the counter
        // with matches that have no corresponding rendered widget. Audit
        // advanced/internal fields hidden by the editor, and inline function
        // structures rendered as one consolidated row (inherited parent wrapper
        // labels are skipped below).
        // Plans come from `TagStruct::fields`, which skips explanation
        // fields: the only documentation Find sees is the injected docs.
        let label_kind = if field_plan.is_block {
            FindTargetKind::Block
        } else {
            FindTargetKind::Label
        };
        let include_label = if field_plan.is_block {
            self.look_in.includes_blocks()
        } else {
            self.look_in.includes_field_names()
        };
        // An inherited wrapper (`item`, `unit`...) draws no row of its own,
        // only its fields inline: a match on its name had nowhere to land,
        // and the jump to it never landed, keeping the pane's rows unculled.
        if include_label && !resuming && !inherited_wrapper
            && field_plan.label_matches {
                self.append(label_kind, &field_plan.label);
            }
        let stop = if let Some(block) = field.as_block() {
            self.collect_elements(block.len(), |index| block.element(index), element, inner)
        } else if let Some(array) = field.as_array() {
            self.collect_elements(array.len(), |index| array.element(index), element, inner)
        // An exploded resource's header struct is searched where the editor
        // draws it: inline, under the resource field's own path.
        } else if let Some(child) = crate::app::references::struct_or_resource(&field) {
            self.collect_struct_from(child, inherited_wrapper, inner).map(|stop| (0, stop))
        } else {
            if self.look_in.includes_values()
                && (field_plan.value_can_match || (field_plan.block_flags && self.block_flags.is_some()))
            {
                self.collect_value(field_plan, &field, parent_len);
            }
            None
        };
        self.path.truncate(parent_len);
        stop
    }

    fn collect_value(&mut self, field_plan: &FindFieldPlan, field: &TagField<'_>, parent_len: usize) {
        // Binary summaries only need the stored length or the first three words.
        let text = match field.field_type() {
            TagFieldType::Data => field.as_data().map(|bytes| format_foundation_data_summary(bytes.len())),
            TagFieldType::ApiInterop => field.as_api_interop().map(|(bytes, endian)| {
                format_foundation_api_interop_summary(bytes, endian)
            }),
            _ => {
                let Some(value) = field.value() else { return };
                if let Some((raw, _)) = crate::app::editor::flag_value_parts(&value) {
                    let element_labels = if field_plan.block_flags {
                        // Owned: the labeller borrows `self` mutably.
                        let struct_path = self.path[..parent_len].to_owned();
                        self.block_flags_labels(field, &struct_path, &value)
                    } else {
                        None
                    };
                    self.flags(field_plan, element_labels.as_deref(), &value, raw);
                    return;
                }
                Some(format_foundation_scalar_value(self.names, &value))
            }
        };
        if let Some(text) = text {
            self.append(FindTargetKind::Value, &text);
        }
    }

    /// A block's or array's elements from `start` (and `inner` within it),
    /// stopping between elements at the deadline once one is done.
    fn collect_elements<'s>(
        &mut self,
        len: usize,
        element: impl Fn(usize) -> Option<TagStruct<'s>>,
        start: usize,
        inner: &[(usize, usize)],
    ) -> Option<(usize, Vec<(usize, usize)>)> {
        for index in start..len {
            if index > start && self.past_deadline() {
                return Some((index, Vec::new()));
            }
            let Some(child) = element(index) else { continue };
            let resume = if index == start { inner } else { &[] };
            let len = self.path.len();
            let _ = write!(self.path, "[{index}]");
            let stop = self.collect_struct_from(child, false, resume);
            self.path.truncate(len);
            if let Some(stop) = stop {
                return Some((index, stop));
            }
        }
        None
    }

    /// Injected documentation rows, addressed like `documentation_path`.
    fn documentation(&mut self, plan: &FindStructPlan, range: std::ops::Range<usize>) {
        if !self.look_in.includes_blocks() {
            return;
        }
        for index in range {
            let (title_hit, body_hit) = (plan.doc_title_matches[index], plan.doc_body_matches[index]);
            if !(title_hit || body_hit) {
                continue;
            }
            let DefEntry::Explanation { title, body } = &plan.entries[index] else {
                continue;
            };
            let len = self.path.len();
            if len > 0 {
                self.path.push('/');
            }
            let _ = write!(self.path, "@documentation {index}");
            if title_hit {
                self.append(FindTargetKind::Documentation, &clean_field_name(title));
            }
            if body_hit {
                self.append(FindTargetKind::Documentation, body.trim_end());
            }
            self.path.truncate(len);
        }
    }

    /// A block-flags field's options: its target block's element labels,
    /// bit `n` element `n`, as the flags panel names them. Built once per
    /// target block and width in a walk. `None` when the walk has no labels
    /// or the field's target block isn't found, as the panel then has none.
    fn block_flags_labels(
        &mut self,
        field: &TagField<'_>,
        struct_path: &str,
        value: &TagFieldData,
    ) -> Option<ElementLabels> {
        let labels = self.block_flags.as_mut()?;
        let target = crate::app::editor::block_index_target_options(
            &labels.root,
            field,
            Some(labels.root),
            struct_path,
            &labels.targets,
        )?;
        let width = match value {
            TagFieldData::ByteBlockFlags(_) => 8,
            TagFieldData::WordBlockFlags(_) => 16,
            _ => 32,
        };
        let key = (target.path.clone(), width);
        if let Some(built) = labels.built.get(&key) {
            return Some(built.clone());
        }
        let built: ElementLabels =
            crate::app::editor::block_flags_labels(Some(labels.root), &labels.labeler, &target, value).into();
        labels.built.insert(key, built.clone());
        Some(built)
    }

    /// A flags field's matches, as the flags panel paints the field: one
    /// target per option whose label matches (a `!` option only in expert
    /// mode), and in expert mode the mask written under the options. A
    /// block-flags field's options are `element_labels`, its target block's
    /// element labels; without them only its mask is searched.
    fn flags(
        &mut self,
        field_plan: &FindFieldPlan,
        element_labels: Option<&[(u32, String)]>,
        value: &TagFieldData,
        raw: u64,
    ) {
        for option in field_plan.flag_matches.iter() {
            if option.advanced && !self.expert_mode {
                continue;
            }
            self.append(FindTargetKind::FlagOption(option.bit), &option.label);
        }
        for (bit, label) in element_labels.unwrap_or_default() {
            self.append(FindTargetKind::FlagOption(*bit), label);
        }
        if self.expert_mode {
            let block_flags = matches!(
                value,
                TagFieldData::ByteBlockFlags(_) | TagFieldData::WordBlockFlags(_) | TagFieldData::LongBlockFlags(_)
            );
            // The panel says what an option-less mask means; a block-flags
            // field's options are its elements, which a walk without labels
            // can't count, so it searches the bare mask.
            let no_options = if block_flags {
                element_labels.is_some_and(|labels| labels.is_empty())
            } else {
                field_plan.flag_option_count == 0
            };
            let text = if no_options {
                crate::app::editor::unnamed_flags_text(raw)
            } else {
                crate::app::editor::flags_mask_text(raw)
            };
            self.append(FindTargetKind::Value, &text);
        }
    }

    /// Whether the tag page draws `field` (`at_root`: one of the tag's own) as a shader
    /// grid, as `draw_field` decides: `Some(Some(which))` for the
    /// [`GridPlaceholder`] it stands for, `Some(None)` for a render method Halo 4 and
    /// H2A keep beside their material, hidden outside expert mode. `None` for a field
    /// walked as it is, and for every field when the walk is not leaving grids.
    fn embedded_grid(&self, field: &TagField<'_>, at_root: bool) -> Option<Option<&'static str>> {
        let (game, group) = self.grids?;
        if let Some(child) = field.as_struct() {
            if !self.expert_mode && crate::app::editor::is_unused_render_method(child, game) {
                return Some(None);
            }
            return crate::app::editor::embedded_shader_in(child, game).map(|_| Some(GridPlaceholder::STRUCT));
        }
        if !at_root || game != Some(GameId::Halo2) || group != u32::from_be_bytes(*b"prt3") {
            return None;
        }
        let fields = crate::app::editor::H2ShaderFields::PARTICLE;
        let name = field.name();
        if name.eq_ignore_ascii_case(fields.template) {
            Some(Some(GridPlaceholder::H2_TEMPLATE))
        } else if name.eq_ignore_ascii_case(fields.parameters) {
            Some(Some(GridPlaceholder::H2_PARAMETERS))
        } else {
            None
        }
    }

    /// Record every match of the query in `text` at the current path.
    fn append(&mut self, kind: FindTargetKind, text: &str) {
        let mut shared: Option<std::sync::Arc<str>> = None;
        for range in find_text_matches(text, self.query, self.match_case, self.whole_word) {
            let text = shared.get_or_insert_with(|| text.into()).clone();
            self.out.push(FindOccurrence {
                tag_key: self.tag_key.to_owned(),
                field_path: self.path.clone(),
                kind,
                text,
                range,
            });
        }
    }
}

/// How many recent searches Find keeps the results of, and the most matches
/// it keeps for one: enough to go back over a few typed letters.
const FIND_RECENT_SEARCHES: usize = 8;
const FIND_RECENT_MATCHES: usize = 100_000;
/// The most matches the recent searches hold between them; the oldest go first.
/// Eight full searches were up to 800,000 matches held while Find was open.
const FIND_RECENT_TOTAL_MATCHES: usize = 200_000;

/// The most matches a search while typing keeps. A letter or two in a large
/// tag matches hundreds of thousands of fields; stepping through the
/// matches searches for all of them.
pub(in crate::app) const FIND_TYPING_LIMIT: usize = 10_000;

/// Results for `key` without walking any tag: kept from a recent search
/// with the same query, or narrowed from one whose query this one
/// contains. Any text holding the longer query holds the shorter one, so
/// rechecking the shorter one's matches finds every match, in walk order.
/// Not with Whole Word, where "rifle" can be a word in text whose "rif"
/// isn't one.
///
/// `limit` is the most matches wanted, if not all: results cut short at it
/// answer only a search with one. The bool says whether they were cut short.
fn recall_find_results(
    find: &mut FindDialogState,
    key: &FindResultsKey,
    limit: Option<usize>,
) -> Option<(std::sync::Arc<Vec<FindOccurrence>>, bool)> {
    let (base, query) = (key.base, key.query.as_str());
    if let Some(index) = find
        .progress
        .recent
        .iter()
        .position(|recent| recent.key == *key && (recent.complete || limit.is_some()))
    {
        let recent = find.progress.recent.remove(index);
        let found = (recent.occurrences.clone(), !recent.complete);
        find.progress.recent.push(recent);
        return Some(found);
    }
    if find.query.whole_word {
        return None;
    }
    let fold = |text: &str| if find.query.match_case { text.to_owned() } else { text.to_ascii_lowercase() };
    let folded = fold(query);
    let wider = find
        .progress
        .recent
        .iter()
        .filter_map(|recent| {
            let (recent_base, recent_query) = (recent.key.base, recent.key.query.as_str());
            (recent.complete
                && recent_base == base
                && !recent_query.is_empty()
                && folded.contains(&fold(recent_query)))
            .then_some((recent_query.len(), recent))
        })
        .max_by_key(|(len, _)| *len)?
        .1;
    let mut occurrences = narrow_find_occurrences(&wider.occurrences, query, find.query.match_case);
    let capped = limit.is_some_and(|limit| occurrences.len() > limit);
    if let Some(limit) = limit.filter(|_| capped) {
        occurrences.truncate(limit);
    }
    let occurrences = std::sync::Arc::new(occurrences);
    remember_find_results(find, key, &occurrences, !capped);
    Some((occurrences, capped))
}

fn remember_find_results(
    find: &mut FindDialogState,
    key: &FindResultsKey,
    occurrences: &std::sync::Arc<Vec<FindOccurrence>>,
    complete: bool,
) {
    find.progress.recent.retain(|recent| recent.key != *key);
    if occurrences.len() > FIND_RECENT_MATCHES {
        return;
    }
    if find.progress.recent.len() >= FIND_RECENT_SEARCHES {
        find.progress.recent.remove(0);
    }
    // Held, not copied: the results shown share this list.
    find.progress.recent.push(FindRecent { key: key.clone(), occurrences: occurrences.clone(), complete });
    let mut held: usize = find.progress.recent.iter().map(|recent| recent.occurrences.len()).sum();
    while held > FIND_RECENT_TOTAL_MATCHES && find.progress.recent.len() > 1 {
        held -= find.progress.recent.remove(0).occurrences.len();
    }
}

/// The matches of `query` within the texts `wider` matched, in order. One
/// text's matches are consecutive, their starts rising, so each text is
/// searched once.
fn narrow_find_occurrences(wider: &[FindOccurrence], query: &str, match_case: bool) -> Vec<FindOccurrence> {
    let mut out = Vec::new();
    let mut last: Option<&FindOccurrence> = None;
    for hit in wider {
        let same_text = last.is_some_and(|last| {
            last.range.start < hit.range.start
                && last.kind == hit.kind
                && last.text == hit.text
                && last.field_path == hit.field_path
                && last.tag_key == hit.tag_key
        });
        last = Some(hit);
        if same_text {
            continue;
        }
        for range in find_text_matches(&hit.text, query, match_case, false) {
            out.push(FindOccurrence { range, ..hit.clone() });
        }
    }
    out
}

/// How long a frame spends on a Current Tag or Open Tags search.
pub(super) const FIND_SLICE: std::time::Duration = std::time::Duration::from_millis(8);

/// How long typing must pause, in a tag whose last search took more than a
/// slice, before the next search starts (seconds).
const FIND_TYPING_PAUSE: f64 = 0.2;

impl Baboon {
    /// Whether a reply from the all-tag Find scan answers the search Find is
    /// showing: for the active kit, with Find open on All Tags and this
    /// request the latest one asked for. The kit's list may have changed
    /// since: what is new in it is searched by itself.
    fn find_all_reply_is_current(&self, stamp: KitStamp, request_id: u64) -> bool {
        stamp.kit == self.model.active_kit_id()
            && self.search.find.open && self.search.find.all_requested
            && self.search.find.query.within == FindWithin::AllTags && request_id == self.search.find.all_request_id
    }

    pub(in crate::app) fn handle_find_all_progress(
        &mut self,
        stamp: KitStamp,
        request_id: u64,
        processed: usize,
        total: usize,
    ) {
        if self.find_all_reply_is_current(stamp, request_id) {
            self.search.find.progress.counts = Some((processed, total));
            self.model.info(format!("Find: searching all tags… {processed}/{total}"));
        }
    }

    pub(in crate::app) fn handle_find_all_finished(
        &mut self,
        stamp: KitStamp,
        request_id: u64,
        occurrences: Vec<FindOccurrence>,
        unreadable: usize,
        error: Option<String>,
    ) {
        if ClosedHits::is_of_some_tags(request_id) {
            // Tags that changed since the kit was searched. They join its
            // results, and the status line keeps what it says.
            let closed = &mut self.search.find.all_closed;
            if closed.kit != Some(stamp.kit) || !closed.expects(request_id) {
                return;
            }
            closed.take(Some(request_id), occurrences);
            if let Some(error) = error {
                self.model.error(format!("Find stopped: {error}"));
            }
            return;
        }
        if self.find_all_reply_is_current(stamp, request_id) {
            self.search.find.all_closed.take(None, occurrences);
            // The worker read open tags too; theirs are counted
            // from their documents, as they are shown.
            let parsed_tags = &self.model.kits[self.model.active].parsed_tags;
            let open_hits = self.search.find.occurrences.iter().filter(|hit|
                parsed_tags.contains_key(&hit.tag_key)).count();
            let closed_hits = self.search.find.all_closed.iter().filter(|hit|
                !parsed_tags.contains_key(&hit.tag_key)).count();
            let matches = open_hits + closed_hits;
            self.model.info(format!("Find: {matches} {}", if matches == 1 { "match" } else { "matches" }));
            if unreadable > 0 {
                let _ = write!(self.model.status, "; {unreadable} {} could not be read", if unreadable == 1 { "tag" } else { "tags" });
                self.model.status.escalate(StatusKind::Warning);
            }
            if let Some(error) = error {
                self.model.error(format!("Find stopped: {error}"));
            }
            self.search.find.progress.all_tags = None;
            self.search.find.progress.searching = false;
            self.search.find.progress.counts = None;
        } else if request_id == self.search.find.all_request_id {
            // The search this Find is waiting on ended for a kit
            // that is no longer the active one. Left as it was, Find
            // stayed "in progress" for good and, back on that kit,
            // its unchanged signature never started a new search.
            self.search.find.progress.all_tags = None;
            self.search.find.progress.searching = false;
            self.search.find.progress.counts = None;
            self.search.find.all_signature = None;
        }
    }
}

impl Baboon {
    /// Refresh synchronous Current/Open Tag results and publish render highlights.
    ///
    /// Called every frame. The walk behind the results is far slower than a
    /// frame on a large tag, so it reruns only when [`Self::find_results_key`]
    /// changes; otherwise only the cheap render snapshot is republished.
    pub(in crate::app) fn refresh_find(&mut self, ctx: &egui::Context) {
        self.drop_passes_of_closed_sources();
        self.refresh_find_results(ctx);
        if std::mem::take(&mut self.search.find.reveal_restored_active)
            && self.search.find.open && self.search.find.replace_mode
            && !self.search.find.replace_needs_refresh()
            && let Some(hit) = self.search.find.active_occurrence().cloned()
        {
            self.activate_find_occurrence(ctx, hit);
        }
    }

    fn refresh_find_results(&mut self, ctx: &egui::Context) {
        // Searches of open documents run over frames (`step_find_run_over`):
        // Current Tag, Open Tags, All Tags' open half, and a Replace pass
        // that Find was pressed for. When anything else answers this refresh
        // -- Replace with nothing pending, a String Find -- a run still waiting
        // is for a search nobody is asking for, and left behind it kept Find
        // on "Searching…" for good:
        // `busy()` stayed true, Enter did nothing, the step arrows stayed off.
        let find = &self.search.find;
        let steps_over_frames = (!find.replace_mode || find.replace_pending.is_some())
            && find.query.strings.is_none();
        if !steps_over_frames {
            self.search.find.progress.run = None;
            self.search.find.progress.jump_on_results = false;
        }
        if let Some(context) = &self.search.find.string_context
            && let Some(latest) = string_find_context(ctx, context.kit, &context.tag_key) {
                self.search.find.string_context = Some(latest);
            }
        if self.search.find.open && self.search.find.replace_mode {
            if self.search.find.replace_pending.is_some() {
                self.step_replace_find(ctx);
                return;
            }
            if !self.refresh_replace_capture(ctx) { return; }
        }
        if self.search.find.open && self.search.find.query.strings.as_ref().is_some_and(|options| options.selected_rows || self.search.find.replace_mode) {
            if self.search.find.selection_run.as_ref().is_some_and(|run| run.query != self.search.find.query()) {
                self.search.find.selection_run = None;
                self.search.find.occurrences.clear();
                self.search.find.active = None;
                self.search.find.matching_cells = Default::default();
            }
            // Preserve explicit result membership until Find is pressed again.
            // Known edits already rebase indices; undo and whole-tag changes
            // use unique row identities, never an old index by itself.
            let current = self.search.find.selection_run.as_ref().and_then(|run| {
                let same_context = self.search.find.string_context.as_ref().is_some_and(|context|
                    context.kit == run.context.kit && context.tag_key == run.context.tag_key && context.scope == run.context.scope);
                if !same_context || run.context.kit != self.model.active_kit_id() { return None; }
                let doc = self.model.kits[self.model.active].parsed_tags.get(&run.context.tag_key)?;
                if doc.id != run.document_id { return None; }
                let stamp = doc.content_stamp();
                if stamp == run.document_stamp { Some((stamp, None)) }
                else {
                    blam_tags::string_list::read_string_list(doc.tag()).map(|list| {
                        let hud_messages = list.storage == blam_tags::string_list::Storage::HudMessages;
                        (stamp, Some((list.entries, hud_messages)))
                    })
                }
            });
            if let Some((stamp, rows)) = current {
                if let Some((rows, hud_messages)) = rows { self.rebase_selected_string_find(rows, hud_messages, None, stamp); }
            } else {
                if self.search.find.selection_run.is_some() { self.search.find.filter_results = false; }
                self.search.find.selection_run = None;
                self.search.find.occurrences.clear();
                self.search.find.active = None;
                self.search.find.matching_cells = Default::default();
            }
            self.publish_find_snapshot(ctx);
            return;
        }
        if self.search.find.query.within == FindWithin::AllTags && !self.search.find.all_requested {
            // All Tags searches only when asked; a run still waiting from the
            // scope before it would keep Find on "Searching…" for good.
            self.search.find.progress.run = None;
            self.search.find.progress.jump_on_results = false;
            self.search.find.occurrences.clear();
            self.search.find.active = None;
            self.search.find.matching_cells = Default::default();
            self.publish_find_snapshot(ctx);
            return;
        }
        let nothing = self.search.find.query.strings.as_ref().map_or_else(|| self.search.find.query.look_in.is_empty(), |options| !options.ids && !options.text);
        if !self.search.find.open || self.search.find.query.text.is_empty() || nothing {
            self.search.find.progress.run = None;
            self.search.find.occurrences.clear();
            self.search.find.progress.capped = false;
            self.search.find.active = None;
            self.search.find.results_key = None;
            self.search.find.matching_cells = Default::default();
            ctx.data_mut(|data| data.remove::<std::sync::Arc<FindRenderSnapshot>>(find_render_snapshot_id()));
            return;
        }
        let key = self.find_results_key();
        if key.is_some() && key == self.search.find.results_key {
            // Back to what the results already show: a search started since
            // is for something no longer asked.
            self.search.find.progress.run = None;
            self.publish_find_snapshot(ctx);
            return;
        }
        let old_active = self.search.find.active_occurrence().cloned();
        if self.search.find.query.strings.is_some() {
            self.search.find.progress.capped = false;
            self.refresh_string_find();
        } else if self.search.find.query.within == FindWithin::AllTags {
            self.search.find.progress.capped = false;
            if !self.refresh_all_tag_find(ctx) {
                self.publish_find_snapshot(ctx);
                return;
            }
        } else if !self.step_find_run(ctx, key) {
            self.publish_find_snapshot(ctx);
            return;
        }
        // Taken after the refresh: starting an All Tags search moves the
        // request id and `searching`, both part of the key.
        self.search.find.results_key = self.find_results_key();
        self.finish_find_refresh(ctx, old_active);
        if std::mem::take(&mut self.search.find.progress.jump_on_results)
            && let Some(hit) = self.search.find.active_occurrence().cloned()
        {
            self.activate_find_occurrence(ctx, hit);
        }
    }

    /// Walk the Current Tag or Open Tags search for `key` a slice further,
    /// starting it if it is new. `true` once it has finished and
    /// `occurrences` holds its results; a small tag finishes in its first
    /// slice, the same frame.
    fn step_find_run(&mut self, ctx: &egui::Context, key: Option<FindResultsKey>) -> bool {
        let Some(key) = key else {
            self.search.find.progress.run = None;
            self.search.find.occurrences.clear();
            self.search.find.progress.capped = false;
            return true;
        };
        let limit = (!self.search.find.progress.full_results)
            .then(|| self.search.find.typing_limit());
        let tags = self.find_run_tags();
        self.step_find_run_over(ctx, key, tags, limit)
    }

    /// The open documents a search walks, in order: the selected tag, the
    /// open tabs, or for All Tags every loaded document (the worker reads
    /// the rest from disk).
    pub(super) fn find_run_tags(&self) -> Vec<String> {
        let kit = &self.model.kits[self.model.active];
        match self.search.find.query.within {
            FindWithin::CurrentTag => kit.selected_key.iter().cloned().collect(),
            FindWithin::OpenTags => kit.open_tabs.clone(),
            FindWithin::AllTags => {
                let mut keys = kit.parsed_tags.keys().cloned().collect::<Vec<_>>();
                keys.sort();
                keys
            }
        }
    }

    /// [`Self::step_find_run`] over `tags`, keeping at most `limit` matches.
    pub(super) fn step_find_run_over(
        &mut self,
        ctx: &egui::Context,
        key: FindResultsKey,
        tags: Vec<String>,
        limit: Option<usize>,
    ) -> bool {
        let now = ctx.input(|input| input.time);
        if self.search.find.progress.run.as_ref().is_none_or(|run| run.key != key || run.limit != limit) {
            // Searched a moment ago, or narrowing what an earlier query
            // found: no walk needed.
            if let Some((occurrences, capped)) = recall_find_results(&mut self.search.find, &key, limit) {
                self.search.find.progress.run = None;
                self.search.find.occurrences.set(Some(self.model.active_kit_id()), occurrences);
                self.search.find.progress.capped = capped;
                return true;
            }
            // Typing in a tag too large to search within a frame: wait for a
            // pause, rather than walk it again for every letter.
            let typing = limit.is_some() && self.search.find.progress.slow_search;
            let start_at = if typing { now + FIND_TYPING_PAUSE } else { now };
            self.search.find.progress.run = Some(FindRun {
                key,
                limit,
                start_at,
                tags,
                tag: 0,
                cursor: FindCursor::default(),
                plans: FindPlanCache::new(),
                slices: 0,
                occurrences: Vec::new(),
                worker: None,
            });
        }
        let Some(mut run) = self.search.find.progress.run.take() else {
            return false;
        };
        if now < run.start_at {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(run.start_at - now));
            self.search.find.progress.run = Some(run);
            return false;
        }
        if let Some(worker) = run.worker.as_mut() {
            // Its answer wakes the UI when it comes.
            let Some((occurrences, capped)) = worker.done.take() else {
                self.search.find.progress.run = Some(run);
                return false;
            };
            run.occurrences = occurrences;
            self.finish_find_run(run, capped);
            return true;
        }
        let deadline = std::time::Instant::now() + self.search.find.slice();
        run.slices += 1;
        let groups = self.active_group_hierarchy();
        let query = self.search.find.query.text.clone();
        let look_in = self.search.find.query.look_in;
        let match_case = self.search.find.query.match_case;
        let whole_word = self.search.find.query.whole_word;
        let expert_mode = self.model.prefs.expert_mode;
        let search = FindSearch { query: &query, look_in, match_case, whole_word, expert_mode, limit: run.limit };
        let mut capped = false;
        let label_source = self.model.kits[self.model.active].source.as_ref();
        let label_root = label_source
            .and_then(|source| source.source.definitions_root())
            .map(std::path::Path::to_path_buf);
        let label_game = label_source.and_then(|source| source.game);
        let labels = FindLabels { definitions_root: label_root.as_deref(), game: label_game, grids: true };
        while let Some(tag_key) = run.tags.get(run.tag).cloned() {
            let entry = self.model.entry_for_key(&tag_key).filter(|entry| findable_page(entry, &groups)).cloned();
            let grid_page = entry.as_ref().is_some_and(|entry| crate::app::editor::uses_shader_grid(entry, &groups));
            let docs = entry
                .as_ref()
                .filter(|_| !grid_page)
                .and_then(|entry| self.def_docs_for_entry(self.model.active, entry));
            let finished = match (&entry, self.model.kits[self.model.active].parsed_tags.get(&tag_key)) {
                (Some(_), Some(_)) if grid_page => {
                    run.occurrences.push(grid_page_placeholder(&tag_key));
                    true
                }
                (Some(_), Some(doc)) => collect_find_occurrences_slice(
                    FindSource { tag: doc.tag(), tag_key: &tag_key, names: self.model.names(), docs: docs.as_deref(), labels: Some(labels) },
                    &search,
                    &mut run.cursor,
                    &mut run.plans,
                    Some(deadline),
                    &mut run.occurrences,
                ),
                _ => true,
            };
            if run.limit.is_some_and(|limit| cap_find_occurrences(&mut run.occurrences, limit)) {
                // Enough for now, and at least one more exists; the rest are
                // searched for on request.
                capped = true;
                break;
            }
            if !finished {
                // Too large for a frame: the rest goes to a worker, over the
                // documents shared, and this frame goes on.
                self.hand_find_run_to_worker(ctx, run, &groups, labels.definitions_root.map(std::path::Path::to_path_buf), labels.game);
                return false;
            }
            run.tag += 1;
            run.cursor = FindCursor::default();
            // A plan is for one tag's definitions.
            run.plans.clear();
        }
        self.finish_find_run(run, capped);
        true
    }

    /// Put a finished run's matches up as Find's results and remember them.
    fn finish_find_run(&mut self, run: FindRun, capped: bool) {
        // A search that needed more than one frame's slice, here or on a
        // worker, waits for a pause in typing next time.
        self.search.find.progress.slow_search = run.slices > 1 || run.worker.is_some();
        let mut occurrences = self.search_find_grids(run.occurrences);
        // Grids add their matches only now, so the cap is checked again.
        let capped = capped || run.limit.is_some_and(|limit| cap_find_occurrences(&mut occurrences, limit));
        let occurrences = std::sync::Arc::new(occurrences);
        remember_find_results(&mut self.search.find, &run.key, &occurrences, !capped);
        self.search.find.occurrences.set(Some(self.model.active_kit_id()), occurrences);
        self.search.find.progress.capped = capped;
    }

    /// Walk the rest of `run` on a worker: each tag still to search goes as
    /// its document shared with the stamp it had (part of the run's key, so
    /// an edit meanwhile makes a new run and drops this one's answer), its
    /// documentation, and where the walk stood. The worker stops when the run
    /// is dropped, letting go of the documents.
    fn hand_find_run_to_worker(
        &mut self,
        ctx: &egui::Context,
        mut run: FindRun,
        groups: &TagGroupTable,
        label_root: Option<std::path::PathBuf>,
        label_game: Option<crate::core::game::GameId>,
    ) {
        let mut tags = Vec::new();
        for tag_key in run.tags.iter().skip(run.tag) {
            let entry = self.model.entry_for_key(tag_key).filter(|entry| findable_page(entry, groups)).cloned();
            // A shader page is searched as its grid, back on this thread.
            if entry.as_ref().is_some_and(|entry| crate::app::editor::uses_shader_grid(entry, groups)) {
                tags.push((tag_key.clone(), None, true));
                continue;
            }
            let shared = match entry {
                Some(entry) => {
                    let docs = self.def_docs_for_entry(self.model.active, &entry);
                    self.model.kits[self.model.active].parsed_tags.get(tag_key).map(|doc| (doc.share().0, docs))
                }
                None => None,
            };
            tags.push((tag_key.clone(), shared, false));
        }
        static NEXT_RUN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let id = NEXT_RUN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop = std::sync::Arc::clone(&cancel);
        let names = self.model.names().clone();
        let query = self.search.find.query.text.clone();
        let look_in = self.search.find.query.look_in;
        let match_case = self.search.find.query.match_case;
        let whole_word = self.search.find.query.whole_word;
        let expert_mode = self.model.prefs.expert_mode;
        let limit = run.limit;
        let mut cursor = std::mem::take(&mut run.cursor);
        let mut occurrences = std::mem::take(&mut run.occurrences);
        let kit = self.model.active_kit_id();
        let (key, panic_key) = (run.key.clone(), run.key.clone());
        run.tags = Vec::new();
        run.plans.clear();
        run.worker = Some(FindRunWorker { id, done: None, _cancel: StopOnDrop(cancel) });
        self.search.find.progress.run = Some(run);
        spawn_worker(
            &self.tx,
            ctx,
            move || {
                let search = FindSearch { query: &query, look_in, match_case, whole_word, expert_mode, limit };
                let labels = FindLabels { definitions_root: label_root.as_deref(), game: label_game, grids: true };
                let mut plans = FindPlanCache::new();
                let mut capped = false;
                'tags: for (tag_key, shared, grid_page) in tags {
                    if grid_page {
                        occurrences.push(grid_page_placeholder(&tag_key));
                    }
                    if let Some((tag, docs)) = shared {
                        loop {
                            if stop.load(std::sync::atomic::Ordering::Relaxed) {
                                break 'tags;
                            }
                            // In slices, so a dropped run stops within one.
                            let finished = collect_find_occurrences_slice(
                                FindSource { tag: &tag, tag_key: &tag_key, names: &names, docs: docs.as_deref(), labels: Some(labels) },
                                &search,
                                &mut cursor,
                                &mut plans,
                                Some(std::time::Instant::now() + FIND_SLICE),
                                &mut occurrences,
                            );
                            if limit.is_some_and(|limit| cap_find_occurrences(&mut occurrences, limit)) {
                                capped = true;
                                break 'tags;
                            }
                            if finished {
                                break;
                            }
                        }
                    }
                    cursor = FindCursor::default();
                    plans.clear();
                }
                WorkerMessage::FindRunFinished { kit, id, key, occurrences, capped }
            },
            move |_| WorkerMessage::FindRunFinished { kit, id, key: panic_key, occurrences: Vec::new(), capped: false },
        );
    }

    /// Applies `WorkerMessage::FindRunFinished`: the worker half of a run
    /// over open documents answered. Kept only by the run it was handed off
    /// from, still waiting in the same kit.
    pub(in crate::app) fn handle_find_run_finished(
        &mut self,
        kit: KitId,
        id: u64,
        key: &FindResultsKey,
        occurrences: Vec<FindOccurrence>,
        capped: bool,
    ) {
        if kit != self.model.active_kit_id() {
            return;
        }
        let Some(worker) = self.search.find.progress.run.as_mut()
            .filter(|run| run.key == *key)
            .and_then(|run| run.worker.as_mut())
            .filter(|worker| worker.id == id)
        else {
            return;
        };
        worker.done = Some((occurrences, capped));
    }

    /// Everything Find's results depend on, or `None` while they cannot be
    /// cached (All Tags waiting on the tag index). The query is kept apart
    /// from the rest, so searches of the same tags with other queries can be
    /// told apart from the rest (see [`recall_find_results`]). Built every
    /// frame Find is open, so the rest is hashed rather than written out.
    pub(super) fn find_results_key(&self) -> Option<FindResultsKey> {
        Some(FindResultsKey {
            base: self.find_results_base(true)?,
            query: self.search.find.query.text.clone(),
        })
    }

    /// The key of the open-document half of an All Tags search: the same as
    /// [`Self::find_results_key`] without the worker's request, which moves
    /// as the closed half starts and ends while the open half goes on.
    fn find_open_half_key(&self) -> Option<FindResultsKey> {
        Some(FindResultsKey {
            base: self.find_results_base(false)?,
            query: self.search.find.query.text.clone(),
        })
    }

    fn find_results_base(&self, with_all_request: bool) -> Option<u64> {
        use std::hash::{Hash, Hasher};
        let kit = &self.model.kits[self.model.active];
        let find = &self.search.find;
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        // Hidden (`!`) fields are searched only in expert mode, and angle
        // values are matched as the text the unit setting formats them in.
        // The kit's generation is All Tags' alone: it moves on every index
        // refresh, and Current or Open Tags results depend only on their
        // documents, whose content stamps are hashed below. In their key it
        // restarted a running search and emptied the remembered results.
        (kit.id, find.query.within, find.query.look_in, find.query.match_case, find.query.whole_word, self.model.prefs.expert_mode, self.model.prefs.angles_in_degrees)
            .hash(&mut hasher);
        // An explicit rerun clears the signature before it gets a new request
        // id. That alone makes the displayed results stale, even if the
        // query and documents still match.
        if find.query.within == FindWithin::AllTags && with_all_request {
            (find.all_signature, find.all_request_id, find.progress.searching, find.all_closed.revision())
                .hash(&mut hasher);
        }
        if let Some(options) = &find.query.strings {
            let context = find.string_context.as_ref()?;
            let current = if options.language == StringFindLanguage::Current { context.language } else { 0 };
            (1u8, options, context.kit, &context.tag_key, current, &context.scope).hash(&mut hasher);
            kit.parsed_tags.get(&context.tag_key).map(|doc| doc.content_stamp()).hash(&mut hasher);
            return Some(hasher.finish());
        }
        // A shader page's texts are its grid's, which other tags have a part
        // in: by the number of what is loaded of them.
        let grids = &self.views[kit.id].caches.grids;
        let content = |tag_key: &str, doc: &TagDocument| {
            (doc.content_stamp(), grids.get(tag_key).map_or(0, |grid| grid.number))
        };
        let mut hash_tag = |tag_key: &String| {
            tag_key.hash(&mut hasher);
            kit.parsed_tags.get(tag_key).map(|doc| content(tag_key, doc)).hash(&mut hasher);
        };
        match find.query.within {
            FindWithin::CurrentTag => kit.selected_key.iter().for_each(&mut hash_tag),
            FindWithin::OpenTags => kit.open_tabs.iter().for_each(&mut hash_tag),
            FindWithin::AllTags => {
                let source = kit.source.as_ref()?;
                if loose_folder_unscanned(source) {
                    return None;
                }
                // Every loaded document, in no particular order: each is
                // hashed alone and the hashes summed, which the map's order
                // cannot move, rather than collecting and sorting every key
                // each frame.
                let documents = kit.parsed_tags.iter().fold(0u64, |sum, (tag_key, doc)| {
                    let mut tag = std::collections::hash_map::DefaultHasher::new();
                    (tag_key, content(tag_key, doc)).hash(&mut tag);
                    sum.wrapping_add(tag.finish())
                });
                (kit.parsed_tags.len(), documents).hash(&mut hasher);
                (kit.generation, source.entries.len(), source.all_entries.len()).hash(&mut hasher);
            }
        }
        Some(hasher.finish())
    }

    pub(super) fn finish_find_refresh(&mut self, ctx: &egui::Context, old_active: Option<FindOccurrence>) {
        self.search.find.active = old_active
            .and_then(|active| self.search.find.occurrences.iter().position(|hit| *hit == active))
            .or_else(|| (!self.search.find.occurrences.is_empty()).then_some(0));
        // A step that waited for every match takes them now, and shows where it
        // lands as the refresh's jump does.
        let len = self.search.find.occurrences.len() as isize;
        if !self.search.find.progress.capped
            && len > 0
            && let Some(delta) = self.search.find.progress.step_when_complete.take()
        {
            let current = self.search.find.active.unwrap_or(0) as isize;
            self.search.find.active = Some((current + delta).rem_euclid(len) as usize);
            self.search.find.progress.jump_on_results = true;
        }
        let parsed_tags = &self.model.kits[self.model.active].parsed_tags;
        // A field's matches come together: copy its names once, not per match.
        let mut last: Option<&FindOccurrence> = None;
        self.search.find.matching_cells = std::sync::Arc::new(
            self.search.find
                .occurrences
                .iter()
                .filter(|hit| {
                    let repeat = last.is_some_and(|last| {
                        last.kind == hit.kind && last.field_path == hit.field_path && last.tag_key == hit.tag_key
                    });
                    last = Some(hit);
                    !repeat
                })
                .filter(|hit| parsed_tags.contains_key(&hit.tag_key))
                .map(|hit| (hit.tag_key.clone(), hit.field_path.clone(), hit.kind))
                .collect(),
        );
        if self.search.find.query.within == FindWithin::AllTags && self.search.find.all_requested {
            self.capture_find_filter();
        }
        self.publish_find_snapshot(ctx);
    }

    pub(super) fn capture_find_filter(&mut self) {
        let find = &self.search.find;
        self.search.find.filter_run = Some(FindFilterRun {
            query: find.query(), kit: self.model.active_kit_id(),
            selected_tag: self.model.kits[self.model.active].selected_key.clone(),
            cells: find.replace_run.as_ref().map_or_else(|| find.matching_cells.clone(), |run| run.matching_cells.clone()),
            context: find.string_context.clone(),
        });
    }

    /// Install the render snapshot. Cheap: the match set is shared, and the
    /// active occurrence is re-read because stepping moves it between walks.
    pub(super) fn publish_find_snapshot(&self, ctx: &egui::Context) {
        let filter = self.search.find.filter_run.as_ref().filter(|run|
            self.search.find.explicit_find() && self.search.find.filter_results && run.kit == self.model.active_kit_id());
        let run = self.search.find.selection_run.as_ref()
            .filter(|_| self.search.find.query.strings.as_ref().is_some_and(|options| options.selected_rows));
        // This runs every frame Find is open. egui keeps temp data between
        // frames, so a snapshot equal to the installed one is left in place
        // rather than rebuilt, which cloned the query, the active occurrence
        // and the string context each time.
        let find = &self.search.find;
        let query = filter.map_or_else(|| run.map_or(find.query.text.as_str(), |run| run.query.text.as_str()), |run| run.query.text.as_str());
        let match_case = filter.map_or_else(|| run.map_or(find.query.match_case, |run| run.query.match_case), |run| run.query.match_case);
        let whole_word = filter.map_or_else(|| run.map_or(find.query.whole_word, |run| run.query.whole_word), |run| run.query.whole_word);
        let matching_cells = filter.map_or_else(|| find.replace_run.as_ref().filter(|_| find.replace_mode)
            .map_or(&find.matching_cells, |run| &run.matching_cells), |run| &run.cells);
        let string_context = filter.map_or(find.string_context.as_ref(), |run| run.context.as_ref());
        let active = find.active_occurrence();
        let installed = ctx.data(|data| data.get_temp::<std::sync::Arc<FindRenderSnapshot>>(find_render_snapshot_id()));
        if installed.is_some_and(|shown| {
            shown.query == query
                && shown.match_case == match_case
                && shown.whole_word == whole_word
                && shown.filter_results == find.filter_results
                && shown.active.as_ref() == active
                && std::sync::Arc::ptr_eq(&shown.matching_cells, matching_cells)
                && shown.string_context.as_ref() == string_context
        }) {
            return;
        }
        let snapshot = std::sync::Arc::new(FindRenderSnapshot {
            query: query.to_owned(),
            match_case,
            whole_word,
            active: active.cloned(),
            matching_cells: matching_cells.clone(),
            string_context: string_context.cloned(),
            filter_results: find.filter_results,
        });
        ctx.data_mut(|data| data.insert_temp(find_render_snapshot_id(), snapshot));
    }

    /// The All Tags results: the worker's matches for tags that are not
    /// loaded, and the loaded documents' own, walked a slice a frame like any
    /// other search of open tags. `false` while that walk is still going, and
    /// the results shown are left as they were.
    fn refresh_all_tag_find(&mut self, ctx: &egui::Context) -> bool {
        let needs_full_scan = self.model.source().is_some_and(loose_folder_unscanned);
        // A scan that failed at this generation is not started again every
        // frame: Find shows its error until the kit refreshes or reloads.
        let kit = &self.model.kits[self.model.active];
        if needs_full_scan && !kit.scanning_entries
            && let Some(error) = kit.index_jobs.scan_failure_at(kit.generation)
        {
            self.model.error(format!("Find: could not index the tags: {error}"));
            self.search.find.progress.searching = false;
            self.search.find.progress.counts = None;
            self.search.find.occurrences.clear();
            return true;
        }
        if needs_full_scan {
            if !self.model.kits[self.model.active].scanning_entries {
                self.begin_scan_all_entries_with_label(&ctx.clone(), "Indexing tags for Find...");
            }
            // What a search before this scan found was of another list.
            self.search.find.all_signature = None;
            self.search.find.progress.all_tags = None;
            self.search.find.progress.searching = true;
            self.search.find.progress.counts = self.model.kits[self.model.active]
                .index_jobs
                .entry_progress
                .as_ref()
                .map(|progress| (progress.processed, progress.total));
            self.model.info(self.search.find.progress.counts.map_or_else(|| "Find: preparing all-tag search…".to_owned(),
                |(done, total)| format!("Find: indexing tags… {done}/{total}")));
            self.search.find.occurrences.clear();
            return true;
        }
        if self.model.source().is_none() {
            let find = &mut self.search.find;
            find.occurrences.clear();
            find.all_closed.clear();
            find.all_signature = None;
            find.progress.all_tags = None;
            find.progress.searching = false;
            find.progress.counts = None;
            return true;
        }
        // What needs the whole kit searched again: another source, another
        // query, or values shown otherwise. Which tags are open is no part of
        // it: the worker reads every tag, and an open one's matches come from
        // its document instead, so opening or closing a tab re-reads nothing
        // from disk. Neither is which tags the kit lists or what a tag holds:
        // those that came or changed are searched alone
        // (`find_results_changed`).
        let (signature, listing) = {
            use std::hash::{Hash, Hasher};
            let kit = &self.model.kits[self.model.active];
            let Some(source) = kit.source.as_ref() else {
                return true;
            };
            let find = &self.search.find;
            // Hashed, as the results key is, rather than written out.
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            (kit.id, kit.source_session, find.query.look_in, find.query.match_case, find.query.whole_word)
                .hash(&mut hasher);
            (self.model.prefs.expert_mode, self.model.prefs.angles_in_degrees, &find.query.text).hash(&mut hasher);
            (hasher.finish(), source.shared_full_entry_set())
        };
        if self.search.find.all_signature != Some(signature) {
            self.search.find.all_signature = Some(signature);
            self.begin_all_tag_find(ctx, listing);
        } else if !Arc::ptr_eq(&self.search.find.all_closed.listing, &listing) {
            self.take_new_listing(listing);
        }

        let Some(open_key) = self.find_open_half_key() else {
            return true;
        };
        let tags = self.find_run_tags();
        if !self.step_find_run_over(ctx, open_key, tags, None) {
            return false;
        }
        let parsed_tags = &self.model.kits[self.model.active].parsed_tags;
        let find = &self.search.find;
        let merged = order_find_occurrences(&find.all_closed.listing, &find.occurrences, &find.all_closed, |key| {
            parsed_tags.contains_key(key)
        });
        self.search.find.occurrences.set(Some(self.model.active_kit_id()), merged);
        true
    }

    /// The active kit's group hierarchy, for telling which tags Find can
    /// filter.
    fn active_group_hierarchy(&self) -> std::sync::Arc<TagGroupTable> {
        let game = self.model.kits[self.model.active]
            .source
            .as_ref()
            .and_then(|source| source.game);
        bundled_group_hierarchy(game)
    }

    /// The search Find asks for, over saved tags of a kit; `None` for a kit
    /// without a source.
    fn saved_tag_search(&self, kit_index: usize) -> Option<SavedTagSearch> {
        let tags = self.saved_tags(kit_index)?;
        let kit = &self.model.kits[kit_index];
        let source = kit.source.as_ref()?;
        let query = self.search.find.query.clone();
        Some(SavedTagSearch {
            tags,
            source: source.source.clone(),
            game: source.game,
            groups: bundled_group_hierarchy(source.game),
            names: kit.names.clone(),
            values: kit.values.snapshot(),
            folded: query.text.to_ascii_lowercase(),
            query,
            expert_mode: self.model.prefs.expert_mode,
            words: OnceLock::new(),
            by_group: Mutex::default(),
        })
    }

    /// Search every tag in `entries`, the active kit's, on a worker. The
    /// search before it, if one still runs, is stopped.
    fn begin_all_tag_find(&mut self, ctx: &egui::Context, entries: Arc<Vec<TagEntry>>) {
        let Some(search) = self.saved_tag_search(self.model.active) else {
            return;
        };
        let stamp = self.model.kit_stamp();
        let total = entries.len();
        let stop = Arc::new(AtomicBool::new(false));
        let find = &mut self.search.find;
        find.all_request_id = find.all_request_id.wrapping_add(1);
        let request_id = find.all_request_id;
        find.all_closed.start(stamp.kit, entries.clone());
        find.progress.all_tags = Some(StopOnDrop(stop.clone()));
        find.progress.searching = true;
        find.progress.counts = Some((0, total));
        self.model.info(format!("Find: searching all tags… 0/{total}"));
        let (tx, worker_ctx) = (self.tx.clone(), ctx.clone());
        spawn_worker(
            &self.tx,
            ctx,
            move || {
                let progress = |processed: usize, total: usize| {
                    if processed == total || processed.is_multiple_of(32) {
                        let _ = tx.send(WorkerMessage::FindAllProgress { stamp, request_id, processed, total });
                        pace::answer(&worker_ctx);
                    }
                };
                let (occurrences, unreadable) = search.run(&entries, &stop, &progress);
                WorkerMessage::FindAllFinished { stamp, request_id, occurrences, unreadable, error: None }
            },
            // A crashed search ends, so Find stops waiting, but says it
            // stopped rather than reading as a search that found nothing.
            move |error| WorkerMessage::FindAllFinished {
                stamp,
                request_id,
                occurrences: Vec::new(),
                unreadable: 0,
                error: Some(error),
            },
        );
    }

    /// The matches All Tags has in the saved tags at `dropped` no longer
    /// hold: forget them, and search `listed` again, on a worker. The rest of
    /// the results stays.
    fn search_saved_tags_again(&mut self, kit_index: usize, dropped: &[&str], listed: Vec<TagEntry>) {
        let keys = dropped.iter().copied().chain(listed.iter().map(|entry| entry.key.as_str()));
        let (request_id, stop) = self.search.find.all_closed.ask_again(keys);
        if listed.is_empty() {
            return;
        }
        let Some(search) = self.saved_tag_search(kit_index) else {
            return;
        };
        let kit = &self.model.kits[kit_index];
        let stamp = KitStamp { kit: kit.id, generation: kit.generation };
        spawn_worker(
            &self.tx,
            &self.egui_ctx,
            move || {
                let (occurrences, unreadable) = search.run(&listed, &stop, &|_, _| {});
                WorkerMessage::FindAllFinished { stamp, request_id, occurrences, unreadable, error: None }
            },
            move |error| WorkerMessage::FindAllFinished {
                stamp,
                request_id,
                occurrences: Vec::new(),
                unreadable: 0,
                error: Some(error),
            },
        );
    }

    /// The active kit lists other tags than those All Tags went through:
    /// search the ones that came, and leave out the ones that went.
    fn take_new_listing(&mut self, listing: Arc<Vec<TagEntry>>) {
        let stored = &mut self.search.find.all_closed.listing;
        let before = std::mem::replace(stored, listing);
        let listing = &*stored;
        let searched: HashSet<&str> = before.iter().map(|entry| entry.key.as_str()).collect();
        let current: HashSet<&str> = listing.iter().map(|entry| entry.key.as_str()).collect();
        let gone: Vec<&str> = before.iter().map(|entry| entry.key.as_str()).filter(|key| !current.contains(key)).collect();
        let came: Vec<TagEntry> =
            listing.iter().filter(|entry| !searched.contains(entry.key.as_str())).cloned().collect();
        if !came.is_empty() || !gone.is_empty() {
            self.search_saved_tags_again(self.model.active, &gone, came);
        }
    }

    /// The listener of the published changes. What All Tags found in a saved
    /// tag, and what a pass read of it, is of the tag as it was: the tag is
    /// searched again, alone, and the pass keeps nothing of it. An edit
    /// leaves the saved tag as it is; an open tag's matches come from its
    /// document.
    pub(in crate::app) fn find_results_changed(&mut self, batch: &ChangeBatch) {
        self.reference_occurrences_changed(batch);
        let saved: Vec<&str> = batch
            .changes
            .iter()
            .zip(&batch.entries)
            .filter(|(change, _)| !matches!(change.to, TagVersion::Document { .. }))
            .filter_map(|(_, entry)| entry.as_deref())
            .collect();
        for key in &saved {
            self.note_changed_under_passes(batch.kit, key);
        }
        let find = &self.search.find;
        if saved.is_empty() || find.all_signature.is_none() || find.all_closed.kit != Some(batch.kit) {
            return;
        }
        let Some(kit_index) = self.model.kit_index(batch.kit) else {
            return;
        };
        let kit = &self.model.kits[kit_index];
        let listed = saved.iter().filter_map(|key| kit.entry_for_key(key)).cloned().collect();
        self.search_saved_tags_again(kit_index, &saved, listed);
    }

    /// Stop the All Tags search under way; what is shown stays.
    pub(super) fn stop_all_tag_find(&mut self) {
        let find = &mut self.search.find;
        if !find.progress.searching {
            return;
        }
        if find.progress.all_tags.take().is_none() {
            // It still waits for the folder's tags to be listed, and would
            // start once they are.
            find.all_requested = false;
        }
        find.progress.searching = false;
        find.progress.counts = None;
        // Its last messages may be on their way.
        find.all_request_id = find.all_request_id.wrapping_add(1);
        self.model.info("Find stopped.");
    }

    /// Move the active Find occurrence with wraparound and reveal its field.
    pub(in crate::app) fn step_find(&mut self, ctx: &egui::Context, delta: isize) {
        if self.search.find.progress.capped {
            // Stepping wants every match: search for the rest, keeping
            // this one active once they arrive.
            self.search.find.progress.full_results = true;
            self.search.find.results_key = None;
            ctx.request_repaint();
        }
        let len = self.search.find.occurrences.len();
        if len == 0 {
            self.search.find.active = None;
            return;
        }
        let current = self.search.find.active.unwrap_or(0) as isize;
        // Past either end of a capped list is not the end of the matches:
        // wrapping there put Shift+Enter from the first match on the
        // 10,000th, and Enter from the 10,000th on the first. The step waits
        // for every match instead (`finish_find_refresh` takes it).
        if self.search.find.progress.capped && !(0..len as isize).contains(&(current + delta)) {
            self.search.find.progress.step_when_complete = Some(delta);
            return;
        }
        self.search.find.active = Some((current + delta).rem_euclid(len as isize) as usize);
        let Some(hit) = self.search.find.active_occurrence().cloned() else {
            return;
        };
        self.activate_find_occurrence(ctx, hit);
    }

    /// Select a Find result's tag and navigate immediately or after its load completes.
    pub(in crate::app) fn activate_find_occurrence(&mut self, ctx: &egui::Context, hit: FindOccurrence) {
        if hit.kind.string_row().is_some() {
            if let Some(context) = self.search.find.string_context.clone()
                && context.kit == self.model.active_kit_id() {
                    if self.model.kits[self.model.active].selected_key.as_deref() != Some(hit.tag_key.as_str()) {
                        self.select_entry(hit.tag_key.clone(), &ctx.clone());
                    }
                    ctx.data_mut(|data| data.insert_temp(string_find_jump_id(&context.scope, &hit.tag_key), hit));
                    self.publish_find_snapshot(ctx);
                }
            return;
        }
        if self.model.kits[self.model.active].selected_key.as_deref() != Some(hit.tag_key.as_str()) {
            self.select_entry(hit.tag_key.clone(), &ctx.clone());
        }
        if !self.model.kits[self.model.active]
            .parsed_tags
            .contains_key(&hit.tag_key)
        {
            self.search.pending_find_jump = Some((self.model.active_kit_id(), hit));
            return;
        }
        if let Some(entry) = self.model.entry_for_key(&hit.tag_key) {
            let source_game = self.model.kits[self.model.active]
                .source
                .as_ref()
                .and_then(|source| source.game);
            if is_previewable_geometry_group_for_game(entry.group_tag, self.model.names(), source_game) {
                self.views[self.model.kits[self.model.active].id]
                    .caches.model_previews
                    .entry(hit.tag_key.clone())
                    .or_default()
                    .active_tab = ModelTagPanelTab::Fields;
            }
        }
        self.search.pending_find_jump = None;
        self.navigate_to_field(ctx, &hit.tag_key, &hit.field_path);
        // A value or a flag option shows its own highlight; anything else
        // marks the field it landed on.
        if !matches!(hit.kind, FindTargetKind::Value | FindTargetKind::FlagOption(_)) {
            ctx.data_mut(|data| data.insert_temp(jump_target_id(&hit.tag_key), hit.field_path));
        }
    }
}

/// The [`FindTargetKind::GridPlaceholder`] for the shader page `tag_key` draws.
fn grid_page_placeholder(tag_key: &str) -> FindOccurrence {
    FindOccurrence {
        tag_key: tag_key.to_owned(),
        field_path: String::new(),
        kind: FindTargetKind::GridPlaceholder,
        text: GridPlaceholder::PAGE.into(),
        range: 0..0,
    }
}

/// The matches of an All Tags search in the order of `listing`: an open tag's
/// from `in_documents`, any other tag's as it is saved.
fn order_find_occurrences(
    listing: &[TagEntry],
    in_documents: &[FindOccurrence],
    saved: &ClosedHits,
    is_open: impl Fn(&str) -> bool,
) -> Vec<FindOccurrence> {
    let mut by_key: HashMap<&str, Vec<&FindOccurrence>> = HashMap::new();
    for hit in in_documents {
        by_key.entry(hit.tag_key.as_str()).or_default().push(hit);
    }
    let mut ordered = Vec::new();
    for entry in listing {
        if is_open(&entry.key) {
            ordered.extend(by_key.get(entry.key.as_str()).into_iter().flatten().copied().cloned());
        } else {
            ordered.extend_from_slice(saved.of(&entry.key));
        }
    }
    ordered
}

/// Cut `occurrences` to `limit` matches when it holds more, and say whether it did. A
/// grid placeholder is no match yet (it becomes its grid's matches once the run
/// finishes), so it neither counts toward the limit nor is cut ahead of a match kept.
fn cap_find_occurrences(occurrences: &mut Vec<FindOccurrence>, limit: usize) -> bool {
    if occurrences.len() <= limit {
        return false;
    }
    let mut matches = 0;
    let cut = occurrences.iter().position(|hit| {
        if hit.kind != FindTargetKind::GridPlaceholder {
            matches += 1;
        }
        matches > limit
    });
    cut.inspect(|&cut| occurrences.truncate(cut)).is_some()
}

/// Whether Find searches `entry`'s page: one drawn as fields, or as a shader
/// grid. A `material_shader` page is neither, and stays unsearched.
fn findable_page(entry: &TagEntry, groups: &TagGroupTable) -> bool {
    supports_field_search(entry, groups) || uses_shader_grid(entry, groups)
}

/// One Find over saved tags, for a worker: a kit's, or those of them that
/// changed since. Everything it needs of the app goes with it.
struct SavedTagSearch {
    tags: TagKit,
    source: TagSource,
    game: Option<GameId>,
    groups: Arc<TagGroupTable>,
    names: Arc<TagNameIndex>,
    /// The tags' texts, as far as they are known: a tag that cannot hold a
    /// match is not opened.
    values: KitValuesSnapshot,
    query: FindQuery,
    /// The query as the texts are kept, in lower case.
    folded: String,
    expert_mode: bool,
    /// See [`Self::words`].
    words: OnceLock<Option<String>>,
    /// Made by the first tag of each group.
    by_group: Mutex<HashMap<u32, Arc<OnceLock<GroupSearch>>>>,
}

/// What a search needs to know of a tag group.
struct GroupSearch {
    docs: Option<DefDocs>,
    /// Whether a tag whose kept text does not hold the query holds no match.
    text_decides: bool,
}

impl SavedTagSearch {
    /// The matches in `entries`, in their order, and how many of them could
    /// not be read. Raised, `stop` ends it early.
    fn run(
        &self,
        entries: &[TagEntry],
        stop: &AtomicBool,
        progress: &(dyn Fn(usize, usize) + Sync),
    ) -> (Vec<FindOccurrence>, usize) {
        let mut occurrences = Vec::new();
        let mut unreadable = 0;
        scan_entries(entries, stop, progress, &|entry: &TagEntry| self.search_tag(entry), &mut |_, found| {
            match found {
                Ok(found) => occurrences.extend(found),
                Err(_) => unreadable += 1,
            }
            ControlFlow::Continue(())
        });
        (occurrences, unreadable)
    }

    /// The matches in the tag at `entry`, found where its page shows them.
    fn search_tag(&self, entry: &TagEntry) -> anyhow::Result<Vec<FindOccurrence>> {
        if !findable_page(entry, &self.groups) {
            return Ok(Vec::new());
        }
        let group = self.of_group(entry.group_tag);
        let group = group.get_or_init(|| self.group_search(entry));
        if group.text_decides && self.values.may_contain(&entry.key, &self.folded) == Some(false) {
            return Ok(Vec::new());
        }
        let tag = read_entry_scan(&self.source, entry)?;
        if uses_shader_grid(entry, &self.groups)
            && let Some(model) = self.page_grid(&tag, entry.group_tag)
        {
            let mut found = Vec::new();
            let query = (&self.query, self.expert_mode);
            collect_grid_occurrences(&model, &shader_grid_find_root(""), &entry.key, query, &mut found);
            return Ok(found);
        }
        // The shaders that other tags embed are searched as fields here:
        // their grids are built on the UI thread, for open tags.
        let labels =
            FindLabels { definitions_root: self.source.definitions_root(), game: self.game, grids: false };
        Ok(collect_find_occurrences(
            FindSource {
                tag: &tag,
                tag_key: &entry.key,
                names: &self.names,
                docs: group.docs.as_ref(),
                labels: Some(labels),
            },
            &FindSearch {
                query: &self.query.text,
                look_in: self.query.look_in,
                match_case: self.query.match_case,
                whole_word: self.query.whole_word,
                expert_mode: self.expert_mode,
                limit: None,
            },
        ))
    }

    /// The grid the page of the shader or material `tag` draws, from the
    /// saved tags it refers to; `None` where the page shows its fields.
    fn page_grid(&self, tag: &TagFile, group: u32) -> Option<ShaderEditorModel> {
        let tags = self.tags.tags();
        let forms = load_grid_forms(&tags, tag, group);
        let _ = tags.finish();
        build_material_editor_model(tag, group, &forms)
            .or_else(|| build_h2_shader_editor_model(tag, group, &forms))
            .or_else(|| build_shader_editor_model(tag, group, &forms))
    }

    /// The place for what is known of `group`. Only the threads that need the
    /// same group wait for it.
    fn of_group(&self, group: u32) -> Arc<OnceLock<GroupSearch>> {
        let mut by_group = self.by_group.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        by_group.entry(group).or_default().clone()
    }

    fn group_search(&self, entry: &TagEntry) -> GroupSearch {
        let docs = self.source.definitions_root().zip(self.game).and_then(|(root, game)| {
            let group = crate::app::references::group_extension(&self.names, entry.group_tag)?;
            Some(build_def_docs(root, game, group))
        });
        let text_decides = !uses_shader_grid(entry, &self.groups)
            && text_is_searched(entry.group_tag, self.game)
            && self.words().is_some_and(|words| self.definition_lacks(entry.group_tag, words));
        GroupSearch { docs, text_decides }
    }

    /// The query's letters, if only a tag's kept text or its group's
    /// definition can hold it: not a number, nor anything else Find shows
    /// that is in neither of them.
    fn words(&self) -> Option<&str> {
        self.words
            .get_or_init(|| {
                words_of_query(&self.query.text).filter(|words| {
                    !SHOWN_BESIDE_TEXT.iter().any(|shown| shown.contains(words.as_str()))
                        && !self.is_in_a_group_name(words)
                })
            })
            .as_deref()
    }

    /// Whether the name of a tag group holds `words`: a reference shows its
    /// tag's after the path, and its text is only the path. Of every game, as
    /// a tag can refer to a group its own game does not have.
    fn is_in_a_group_name(&self, words: &str) -> bool {
        let holds = |name: &str| letters_of(name).contains(words);
        GameId::ALL.iter().any(|&game| {
            bundled_group_hierarchy(Some(game)).groups().any(|group| {
                holds(&group.name) || self.names.name_for(group.tag).is_some_and(holds)
            })
        })
    }

    /// Whether `words` are nowhere in the definition of `group` and the
    /// groups it inherits from: in no name of a field, block, option or flag,
    /// and in no documentation. Asked of the files as they stand, which holds
    /// more than is shown and never less. Where a definition cannot be read,
    /// or the group labels flags by a block's elements, nothing is lacking
    /// for sure.
    fn definition_lacks(&self, group: u32, words: &str) -> bool {
        let Some(game) = self.game else {
            return false;
        };
        let root = self.source.definitions_root().unwrap_or_else(|| bundled_definitions_root());
        let table = TagGroupTable::for_definitions(root, game);
        std::iter::once(group).chain(table.ancestors(group)).all(|group| {
            table
                .name(group)
                .and_then(|name| fs::read_to_string(root.join(game.as_str()).join(format!("{name}.json"))).ok())
                .is_some_and(|text| !text.contains("_block_flags\"") && !letters_of(&text).contains(words))
        })
    }
}

/// What Find shows of values that are neither text nor a number, in letters:
/// data and what an engine field holds, and a mask without options.
const SHOWN_BESIDE_TEXT: [&str; 7] =
    ["databytes", "custombytes", "apiinteropbytes", "descriptor", "definitionaddress", "noneset", "bitswithoutnames"];

/// `query`'s letters, if a value that shows it is one whose text is kept.
/// `None` for one that may be a number, a color, a mask or the four
/// characters of a group, or that holds a character names are marked up with.
fn words_of_query(query: &str) -> Option<String> {
    let is_plain = |byte: u8| byte.is_ascii_alphanumeric() || b"_ -\\/".contains(&byte);
    if query.len() <= 4
        || !query.bytes().all(is_plain)
        || alphabet::ALL.iter().any(|alphabet| query_fits_alphabet(query, alphabet, false))
    {
        return None;
    }
    Some(letters_of(query)).filter(|letters| !letters.is_empty())
}

/// `text` as far as it is letters, in lower case: a name is shown with other
/// spaces, capitals and marks than its definition spells it with.
fn letters_of(text: &str) -> String {
    text.bytes().filter(u8::is_ascii_alphabetic).map(|letter| letter.to_ascii_lowercase() as char).collect()
}

#[cfg(test)]
mod tests {
    use crate::core::format::TagNameIndexExt as _;
    use super::*;

    /// Grid placeholders are not matches: they don't count toward the cap, and one
    /// before the last match kept stays, to become its grid's matches.
    #[test]
    fn grid_placeholders_do_not_count_toward_the_find_cap() {
        let hit = |key: &str| FindOccurrence {
            tag_key: key.to_owned(),
            field_path: String::new(),
            kind: FindTargetKind::Value,
            text: "x".into(),
            range: 0..1,
        };
        let mut occurrences = vec![hit("a"), grid_page_placeholder("b"), hit("c"), grid_page_placeholder("d")];
        assert!(!cap_find_occurrences(&mut occurrences, 2), "two matches fit a cap of 2");
        assert_eq!(occurrences.len(), 4);

        occurrences.push(hit("e"));
        assert!(cap_find_occurrences(&mut occurrences, 2));
        let keys: Vec<_> = occurrences.iter().map(|hit| hit.tag_key.as_str()).collect();
        assert_eq!(keys, ["a", "b", "c", "d"]);
    }

    #[test]
    fn widgets_outside_a_row_see_no_marked_cell_once_it_is_cleared() {
        let ctx = egui::Context::default();
        let _ = crate::app::run_ui_test(&ctx, Default::default(), |ui| {
            ui.data_mut(|data| data.insert_temp(find_render_cell_id(), FindRenderCell { tag_key: "tag".into(), field_path: "row".into() }));
            clear_find_render_cell(ui);
            assert!(ui.data(|data| data.get_temp::<FindRenderCell>(find_render_cell_id())).is_none());
        });
    }
    use crate::app::loose_fixture::{LooseKit, pump_until};
    use crate::core::document::apply::apply_model_variant_ops;
    use crate::core::document::value::append_field_path_for;

    #[test]
    fn all_tag_search_reports_progress_and_unreadable_tags_in_the_status_bar() {
        let mut app = Baboon::for_test();
        let ctx = egui::Context::default();
        app.open_find();
        app.search.find.query.within = FindWithin::AllTags;
        app.search.find.query.text = "needle".into();
        app.search.find.all_requested = true;
        app.search.find.progress.searching = true;
        let stamp = app.model.kit_stamp();
        let request_id = app.search.find.all_request_id;
        app.apply_worker_message(WorkerMessage::FindAllProgress { stamp, request_id, processed: 2, total: 3 }, &ctx);
        assert_eq!(app.model.status, "Find: searching all tags… 2/3");
        app.apply_worker_message(WorkerMessage::FindAllFinished { stamp, request_id, unreadable: 2, error: None,
            occurrences: vec![FindOccurrence { tag_key: "closed-tag".into(), field_path: "field".into(),
                kind: FindTargetKind::Value, text: "needle".into(), range: 0..6 }] }, &ctx);
        assert_eq!(app.model.status, "Find: 1 match; 2 tags could not be read");
        assert!(!app.search.find.progress.searching);
        app.search.find.close();
        app.apply_worker_message(WorkerMessage::FindAllProgress { stamp, request_id, processed: 3, total: 3 }, &ctx);
        assert_eq!(app.model.status, "Find: 1 match; 2 tags could not be read", "late progress cannot overwrite status after Find closes");
    }

    /// An index refresh moves the kit's generation without touching an open
    /// document, so a Current Tag search keeps its key and its results.
    #[test]
    fn an_index_refresh_keeps_the_current_tag_find_key() {
        let mut app = Baboon::for_test();
        app.open_find();
        app.search.find.query.within = FindWithin::CurrentTag;
        app.search.find.query.text = "x".into();
        let before = app.find_results_key().map(|key| key.base);
        app.model.kits[0].generation = app.model.kits[0].generation.wrapping_add(1);
        assert!(before.is_some());
        assert_eq!(app.find_results_key().map(|key| key.base), before);
    }

    /// Angle values are matched as formatted text, so switching the unit is
    /// a different search: the results found in the old unit are not kept.
    #[test]
    fn switching_the_angle_unit_changes_the_find_results_key() {
        let mut app = Baboon::for_test();
        app.open_find();
        app.search.find.query.text = "90".into();
        let before = app.find_results_key();
        app.model.prefs.angles_in_degrees = !app.model.prefs.angles_in_degrees;
        let after = app.find_results_key();
        assert!(before.is_some());
        assert_ne!(before.map(|key| key.base), after.map(|key| key.base));
    }

    /// A crashed All Tags search says it stopped, not that it found nothing.
    #[test]
    fn a_crashed_all_tag_search_says_it_stopped() {
        let mut app = Baboon::for_test();
        let ctx = egui::Context::default();
        app.open_find();
        app.search.find.query.within = FindWithin::AllTags;
        app.search.find.query.text = "needle".into();
        app.search.find.all_requested = true;
        app.search.find.progress.searching = true;
        let stamp = app.model.kit_stamp();
        let request_id = app.search.find.all_request_id;
        app.apply_worker_message(WorkerMessage::FindAllFinished { stamp, request_id, unreadable: 0,
            error: Some("index out of bounds".to_owned()), occurrences: Vec::new() }, &ctx);
        assert_eq!(app.model.status, "Find stopped: index out of bounds");
        assert!(!app.search.find.progress.searching);
    }

    /// An All Tags result that lands after a switch to another kit is not
    /// shown, but it ends the search it answered: Find stayed "in progress"
    /// and, back on the first kit, never searched again.
    #[test]
    fn a_search_answered_for_another_kit_still_ends() {
        let mut app = Baboon::for_test();
        let ctx = egui::Context::default();
        app.open_find();
        app.search.find.query.within = FindWithin::AllTags;
        app.search.find.query.text = "needle".into();
        app.search.find.all_requested = true;
        app.search.find.progress.searching = true;
        app.search.find.all_signature = Some(1);
        let stamp = app.model.kit_stamp();
        let other = app.add_kit();
        app.model.active = app.model.kit_index(other).unwrap();
        let request_id = app.search.find.all_request_id;
        app.apply_worker_message(WorkerMessage::FindAllFinished { stamp, request_id, unreadable: 0, error: None,
            occurrences: Vec::new() }, &ctx);
        assert!(!app.search.find.progress.searching);
        assert_eq!(app.search.find.all_signature, None, "the next refresh searches again");
    }

    /// A Campaign Evolved container set at `root` with no containers and no
    /// tags, part-scanned: a kit Find's All Tags search can run over.
    fn empty_container_set(root: &str) -> LoadedSourceData {
        LoadedSourceData {
            label: "Campaign Evolved".to_owned(),
            complete_scan: false,
            ..LoadedSourceData::for_test(TagSource::IoStoreContainerSet {
                root: PathBuf::from(root),
                containers: Vec::new(),
                index: Arc::new(crate::core::source::ContainerTagIndex::default()),
                packages: Arc::new(crate::core::source::ContainerPackageIndex::default()),
                shipped: Arc::new(crate::core::source::ShippedTagIndex::default()),
            }, Vec::new())
        }
    }

    /// Two kits of the same shape are still two kits. Find's "All Tags"
    /// signature used to leave the kit out, so switching to a kit with the same
    /// generation, entry count, first entry and open tags kept the other kit's
    /// closed-tag hits instead of searching again.
    #[test]
    fn find_all_tags_searches_again_in_another_kit_of_the_same_shape() {
        let container = || empty_container_set("C:/find-signature-test/Paks");
        let mut app = Baboon::for_test();
        app.install_loaded_source(container());
        app.add_kit();
        app.install_loaded_source(container());
        assert_eq!(app.model.kits[0].generation, app.model.kits[1].generation);
        app.search.find.query.text = "marine".to_owned();
        let ctx = egui::Context::default();

        app.model.active = 0;
        app.refresh_all_tag_find(&ctx);
        let first = app.search.find.all_signature;
        app.model.active = 1;
        app.refresh_all_tag_find(&ctx);

        assert!(first.is_some());
        assert_ne!(app.search.find.all_signature, first, "the other kit is searched");
    }

    /// Opening a tab while All Tags results are shown searches that tag's
    /// document, not the whole kit again: which tags are open is no part of
    /// the worker's signature.
    #[test]
    fn opening_a_tag_does_not_send_the_whole_kit_back_through_the_worker() {
        let mut app = Baboon::for_test();
        app.install_loaded_source(empty_container_set("C:/find-open-tab-test/Paks"));
        app.search.find.query.text = "marine".to_owned();
        let ctx = egui::Context::default();
        app.refresh_all_tag_find(&ctx);
        let request = app.search.find.all_request_id;
        let signature = app.search.find.all_signature;

        let tag = TagFile::new(crate::core::test_kits::definitions().join("halo3_mcc/test_tag.json")).unwrap();
        app.model.kits[0]
            .parsed_tags
            .insert("file:opened.test_tag".to_owned(), TagDocument::modified(tag));
        app.refresh_all_tag_find(&ctx);

        assert!(signature.is_some());
        assert_eq!(app.search.find.all_signature, signature);
        assert_eq!(app.search.find.all_request_id, request, "no new worker search was started");

        // A new query does need the kit read again.
        app.search.find.query.text = "elite".to_owned();
        app.refresh_all_tag_find(&ctx);
        assert_ne!(app.search.find.all_signature, signature);
        assert_ne!(app.search.find.all_request_id, request, "a new worker search was started");
    }

    /// A full scan that failed is not restarted by Find every frame at the
    /// same generation; Find reports its error instead.
    #[test]
    fn find_all_tags_shows_a_failed_scan_instead_of_scanning_again() {
        let kit = crate::app::loose_fixture::LooseKit::new("find-scan-failed", "halo3_mcc");
        let mut source = kit.source();
        source.complete_scan = false;
        source.all_entries.clear();
        let mut app = Baboon::for_test();
        app.install_loaded_source(source);
        app.model.kits[0].scanning_entries = false;
        let generation = app.model.kits[0].generation;
        app.model.kits[0].index_jobs.scan_failed = Some((generation, "access denied".to_owned()));
        app.search.find.query.text = "marine".to_owned();

        assert!(app.refresh_all_tag_find(&egui::Context::default()));

        assert!(!app.model.kits[0].scanning_entries, "no new scan");
        assert_eq!(app.model.kits[0].generation, generation);
        assert!(!app.search.find.progress.searching);
        assert!(app.model.status.text().contains("access denied"), "{}", app.model.status);
    }

    /// Toggling expert mode changes which fields Find searches, so the
    /// cached results must not survive it.
    #[test]
    fn expert_mode_is_part_of_the_find_results_key() {
        let mut app = Baboon::for_test();
        app.search.find.open = true;
        app.search.find.query.text = "needle".to_owned();
        app.model.prefs.expert_mode = false;
        let normal = app.find_results_key();
        app.model.prefs.expert_mode = true;
        let expert = app.find_results_key();
        assert!(normal.is_some() && expert.is_some());
        assert_ne!(normal, expert);
    }

    /// The editor draws a `!` field only in expert mode, so outside it Find
    /// doesn't count a match there. The marker comes from the definition: the
    /// tag's own field name has lost it.
    #[test]
    fn find_skips_hidden_fields_outside_expert_mode() {
        let root = crate::core::test_kits::unique_temp_path("find-hidden-definitions");
        let game = root.join("haloreach_mcc");
        std::fs::create_dir_all(&game).unwrap();
        std::fs::write(
            game.join("marker_test.json"),
            r#"{"name":"marker_test","tag":"mrkt","version":1,"flags":0,"block":"marker_test_block",
                "blocks":{"marker_test_block":{"max_count":1,"struct":"marker_test_struct"}},
                "structs":{"marker_test_struct":{"guid":"0123456789abcdef0123456789abcdef","size":8,
                  "fields":[{"type":"long_integer","name":"shown needle"},
                            {"type":"long_integer","name":"hidden needle!"},{"type":"terminator","name":null}]}}}"#,
        )
        .unwrap();
        let tag = TagFile::new(game.join("marker_test.json")).unwrap();
        let docs = build_def_docs(&root, GameId::HaloReach, "marker_test");
        let hits = |expert_mode: bool| -> Vec<String> {
            collect_find_occurrences(
                FindSource { tag: &tag, tag_key: "test.marker_test", names: &TagNameIndex::default(), docs: Some(&docs), labels: None },
                &FindSearch { query: "needle", look_in: field_names_only(), match_case: false, whole_word: false, expert_mode, limit: None },
            )
            .into_iter()
            .map(|hit| hit.text.to_string())
            .collect()
        };
        assert_eq!(hits(false), ["shown needle"]);
        assert_eq!(hits(true), ["shown needle", "hidden needle"]);
        let _ = std::fs::remove_dir_all(&root);
    }

    fn field_names_only() -> FindLookIn {
        FindLookIn {
            field_names: true,
            field_values: false,
            blocks: false,
        }
    }

    fn tag_with_one_ai_properties_element() -> TagFile {
        let mut tag = TagFile::new(test_definition_path("halo2_mcc/object.json")).unwrap();
        let field_index = tag
            .root()
            .fields()
            .enumerate()
            .find(|(_, field)| clean_field_name(field.name()) == "ai properties")
            .expect("object schema has ai properties")
            .0;
        tag.root_mut()
            .field_at_mut(field_index)
            .unwrap()
            .as_block_mut()
            .unwrap()
            .add_element();
        tag
    }

    fn ai_type_name_render_path(tag: &TagFile) -> String {
        let root = tag.root();
        let ai_properties = root
            .fields()
            .find(|field| clean_field_name(field.name()) == "ai properties")
            .expect("object schema has ai properties");
        let block_path = append_field_path_for("", &ai_properties);
        let element = ai_properties
            .as_block()
            .unwrap()
            .element(0)
            .expect("test block has one element");
        let ai_type_name = element
            .fields()
            .find(|field| clean_field_name(field.name()) == "ai type name")
            .expect("ai properties has ai type name");
        append_field_path_for(&format!("{block_path}[0]"), &ai_type_name)
    }

    fn biped_with_one_inherited_ai_properties_element() -> TagFile {
        let mut tag = TagFile::new(test_definition_path("halo3_mcc/biped.json")).unwrap();
        tag.root_mut()
            .field_path_mut("unit/object/ai properties")
            .expect("biped inherits the object ai properties block")
            .as_block_mut()
            .unwrap()
            .add_element();
        tag
    }

    fn inherited_ai_type_name_render_path(tag: &TagFile) -> String {
        let unit = tag
            .root()
            .fields()
            .find(|field| is_inherited_parent_name(field.name()))
            .expect("biped has an inherited unit wrapper");
        let unit_struct = unit.as_struct().unwrap();
        let object = unit_struct
            .fields()
            .find(|field| is_inherited_parent_name(field.name()))
            .expect("unit has an inherited object wrapper");
        let object_struct = object.as_struct().unwrap();
        let ai_properties = object_struct
            .fields()
            .find(|field| clean_field_name(field.name()) == "ai properties")
            .expect("object has ai properties");
        let block_path = append_field_path_for("unit/object", &ai_properties);
        let element = ai_properties
            .as_block()
            .unwrap()
            .element(0)
            .expect("test block has one element");
        let ai_type_name = element
            .fields()
            .find(|field| clean_field_name(field.name()) == "ai type name")
            .expect("ai properties has ai type name");
        append_field_path_for(&format!("{block_path}[0]"), &ai_type_name)
    }

    #[test]
    fn collected_nested_path_matches_renderer_ordinal_path() {
        let tag = tag_with_one_ai_properties_element();
        let expected = ai_type_name_render_path(&tag);
        let occurrences = collect_find_occurrences(
            FindSource { tag: &tag, tag_key: "test.object", names: &TagNameIndex::default(), docs: None, labels: None },
            &FindSearch { query: "ai type name", look_in: field_names_only(), match_case: false, whole_word: false, expert_mode: true, limit: None },
        );
        let hit = occurrences
            .iter()
            .find(|hit| &*hit.text == "ai type name")
            .expect("nested label should be collected");
        assert_eq!(hit.field_path, expected);
    }

    /// The cells Find collects are the ones the field widgets' own lookup
    /// accepts: a frame marks the rendered cell the way the editor does and
    /// asks the widget lookup, rather than rebuilding its probe here.
    #[test]
    fn collected_match_identity_is_accepted_by_widget_lookup() {
        let tag = tag_with_one_ai_properties_element();
        let rendered_path = ai_type_name_render_path(&tag);
        let occurrences = collect_find_occurrences(
            FindSource { tag: &tag, tag_key: "test.object", names: &TagNameIndex::default(), docs: None, labels: None },
            &FindSearch { query: "ai type name", look_in: field_names_only(), match_case: false, whole_word: false, expert_mode: true, limit: None },
        );
        let mut matching_cells = FindMatchingCells::default();
        for hit in &occurrences {
            matching_cells.insert(hit.tag_key.clone(), hit.field_path.clone(), hit.kind);
        }
        let ctx = egui::Context::default();
        ctx.data_mut(|data| {
            data.insert_temp(
                find_render_snapshot_id(),
                std::sync::Arc::new(FindRenderSnapshot {
                    query: "ai type name".to_owned(),
                    match_case: false,
                    whole_word: false,
                    active: None,
                    matching_cells: std::sync::Arc::new(matching_cells),
                    string_context: None,
                    filter_results: false,
                }),
            )
        });
        let mut accepted = None;
        let _ = crate::app::run_ui_test(&ctx, Default::default(), |ui| {
            mark_find_render_cell(ui, "test.object", &rendered_path);
            accepted = Some(crate::app::editor::findable_text_has_match(ui, "ai type name", FindTargetKind::Label));
        });
        assert_eq!(accepted, Some(true), "the rendered label's cell was not accepted");
    }

    #[test]
    fn block_targets_are_independent_from_field_names() {
        let tag = tag_with_one_ai_properties_element();
        let blocks_only = FindLookIn {
            field_names: false,
            field_values: false,
            blocks: true,
        };
        let block_hits = collect_find_occurrences(
            FindSource { tag: &tag, tag_key: "test.object", names: &TagNameIndex::default(), docs: None, labels: None },
            &FindSearch { query: "ai properties", look_in: blocks_only, match_case: false, whole_word: false, expert_mode: true, limit: None },
        );
        assert!(
            block_hits
                .iter()
                .any(|hit| hit.kind == FindTargetKind::Block)
        );

        let field_hits = collect_find_occurrences(
            FindSource { tag: &tag, tag_key: "test.object", names: &TagNameIndex::default(), docs: None, labels: None },
            &FindSearch { query: "ai properties", look_in: field_names_only(), match_case: false, whole_word: false, expert_mode: true, limit: None },
        );
        assert!(
            field_hits
                .iter()
                .all(|hit| hit.kind != FindTargetKind::Block)
        );
    }

    #[test]
    fn block_search_includes_injected_documentation_titles_and_bodies() {
        let tag = TagFile::new(test_definition_path("halo3_mcc/model.json"))
            .expect("model test definition");
        let docs = build_def_docs(crate::core::test_kits::definitions(), GameId::Halo3, "model");
        let blocks_only = FindLookIn {
            field_names: false,
            field_values: false,
            blocks: true,
        };

        let title_hits = collect_find_occurrences(
            FindSource { tag: &tag, tag_key: "test.model", names: &TagNameIndex::default(), docs: Some(&docs), labels: None },
            &FindSearch { query: "level of detail", look_in: blocks_only, match_case: false, whole_word: false, expert_mode: true, limit: None },
        );
        assert!(
            title_hits
                .iter()
                .any(|hit| hit.kind == FindTargetKind::Documentation)
        );

        let body_hits = collect_find_occurrences(
            FindSource { tag: &tag, tag_key: "test.model", names: &TagNameIndex::default(), docs: Some(&docs), labels: None },
            &FindSearch { query: "descending order", look_in: blocks_only, match_case: false, whole_word: false, expert_mode: true, limit: None },
        );
        assert!(
            body_hits
                .iter()
                .any(|hit| hit.kind == FindTargetKind::Documentation)
        );
    }

    /// Inheritance wrappers are presentation-only path segments: unlike ordinary
    /// fields, `unit/object` intentionally carry no `#ordinal` in Foundation.
    #[test]
    fn collected_biped_inherited_path_matches_plain_wrapper_renderer_path() {
        let tag = biped_with_one_inherited_ai_properties_element();
        let expected = inherited_ai_type_name_render_path(&tag);
        let occurrences = collect_find_occurrences(
            FindSource { tag: &tag, tag_key: "test.biped", names: &TagNameIndex::default(), docs: None, labels: None },
            &FindSearch { query: "ai type name", look_in: field_names_only(), match_case: false, whole_word: false, expert_mode: true, limit: None },
        );
        let hit = occurrences
            .iter()
            .find(|hit| &*hit.text == "ai type name")
            .expect("inherited nested label should be collected");
        assert_eq!(hit.field_path, expected);
        assert!(expected.starts_with("unit/object/ai properties#"));
    }

    /// An inheritance wrapper draws no row of its own, so its name is no
    /// match: Find for "object" in a biped lists no `unit/object` label,
    /// while the fields inside it whose names hold "object" still match (the
    /// disagreeing case).
    #[test]
    fn an_inherited_wrapper_is_not_a_name_match() {
        let tag = biped_with_one_inherited_ai_properties_element();
        let occurrences = collect_find_occurrences(
            FindSource { tag: &tag, tag_key: "test.biped", names: &TagNameIndex::default(), docs: None, labels: None },
            &FindSearch { query: "object", look_in: field_names_only(), match_case: false, whole_word: false, expert_mode: true, limit: None },
        );
        assert!(
            occurrences.iter().all(|hit| hit.field_path != "unit" && hit.field_path != "unit/object"),
            "{:?}",
            occurrences.iter().map(|hit| &hit.field_path).collect::<Vec<_>>()
        );
        assert!(
            occurrences.iter().any(|hit| hit.field_path.starts_with("unit/object/")),
            "a field inside the wrapper still matches"
        );
    }

    #[test]
    fn ranges_honor_case_and_word_boundaries() {
        assert_eq!(
            find_text_ranges("Brute brute", "brute", false, false),
            vec![0..5, 6..11]
        );
        assert_eq!(
            find_text_ranges("Brute brute", "brute", true, false),
            vec![6..11]
        );
        assert_eq!(
            find_text_ranges("brute brute_captain", "brute", false, true),
            vec![0..5]
        );
    }

    #[test]
    fn ranges_are_non_overlapping_and_empty_query_is_safe() {
        assert_eq!(
            find_text_ranges("aaaa", "aa", true, false),
            vec![0..2, 2..4]
        );
        assert!(find_text_ranges("abc", "", false, false).is_empty());
    }

    #[test]
    fn appending_keeps_label_then_value_occurrence_order() {
        let mut out = Vec::new();
        let names = TagNameIndex::default();
        let mut walk = FindWalk {
            tag_key: "tag",
            names: &names,
            plans: FindPlans::new(None, "needle", false, false),
            query: "needle",
            look_in: FindLookIn::default(),
            match_case: false,
            whole_word: false,
            expert_mode: true,
            path: "field".to_owned(),
            out: &mut out,
            deadline: None,
            limit: None,
            block_flags: None,
            grids: None,
        };
        walk.append(FindTargetKind::Label, "needle label");
        walk.append(FindTargetKind::Value, "needle value");
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].kind, FindTargetKind::Label);
        assert_eq!(out[0].field_path, "field");
        assert_eq!(out[1].kind, FindTargetKind::Value);
    }

    /// A match rejected as a partial word gives way to a whole word that
    /// starts inside it.
    #[test]
    fn a_rejected_word_match_does_not_hide_a_whole_word_inside_it() {
        assert_eq!(find_text_ranges("aa a a", "a a", false, true), vec![3..6]);
        assert_eq!(find_text_ranges("aaa a", "aa", false, true), Vec::<std::ops::Range<usize>>::new());
        assert_eq!(find_text_ranges("xaa aa", "aa", false, true), vec![4..6]);
        assert_eq!(find_text_ranges("Ünit UNIT", "unit", false, false), vec![6..10]);
        assert!(find_text_has_match("Needle", "needle", false, false));
        assert!(!find_text_has_match("Needle", "needle", true, false));
    }

    /// Every block of `tag_struct`, `depth` levels down, given three
    /// elements: nested blocks for a sliced walk to stop inside.
    fn fill_blocks(tag_struct: &mut blam_tags::TagStructMut<'_>, depth: usize) {
        let mut ordinal = 0;
        while let Some(mut field) = tag_struct.field_at_mut(ordinal) {
            if let Some(mut block) = field.as_block_mut() {
                if depth > 0 {
                    for _ in 0..3 {
                        block.add_element();
                    }
                    for index in 0..block.len() {
                        if let Some(mut element) = block.element_mut(index) {
                            fill_blocks(&mut element, depth - 1);
                        }
                    }
                }
            } else if let Some(mut child) = field.as_struct_mut() {
                fill_blocks(&mut child, depth);
            }
            ordinal += 1;
        }
    }

    /// An exploded resource's header struct is searched, under the resource
    /// field's own path as the editor draws it.
    #[test]
    fn find_searches_inside_an_exploded_resource() {
        let mut tag = TagFile::new(test_definition_path("halo3_mcc/bink.json")).unwrap();
        tag.root_mut().field_mut("bink resource").unwrap().init_resource().unwrap();
        let names = TagNameIndex::default();
        let look_in = FindLookIn { field_names: true, field_values: false, blocks: false };
        let found = collect_find_occurrences(FindSource { tag: &tag, tag_key: "k", names: &names, docs: None, labels: None }, &FindSearch { query: "bink data", look_in, match_case: false, whole_word: false, expert_mode: true, limit: None });
        let [hit] = found.as_slice() else {
            panic!("one match inside the resource: {found:?}");
        };
        assert!(hit.field_path.starts_with("bink resource"), "under the resource's own path: {}", hit.field_path);
        assert!(hit.field_path.contains("/bink data"), "{}", hit.field_path);
    }

    /// A walk stopped at every chance (its deadline already passed) and
    /// resumed each time finds what one unbroken walk does, in its order:
    /// labels, values, blocks and documentation, at every depth.
    #[test]
    fn a_sliced_walk_finds_what_an_unbroken_one_does() {
        let mut tag = TagFile::new(test_definition_path("halo3_mcc/scenario.json")).unwrap();
        fill_blocks(&mut tag.root_mut(), 2);
        let names = TagNameIndex::load_game(crate::core::test_kits::definitions(), GameId::Halo3).unwrap();
        let docs = build_def_docs(crate::core::test_kits::definitions(), GameId::Halo3, "scenario");
        let look_in = FindLookIn { field_names: true, field_values: true, blocks: true };
        for query in ["e", "point", "0"] {
            let whole = collect_find_occurrences(FindSource { tag: &tag, tag_key: "k", names: &names, docs: Some(&docs), labels: None }, &FindSearch { query, look_in, match_case: false, whole_word: false, expert_mode: true, limit: None });
            assert!(whole.len() > 100, "{query}: the fixture has matches to find ({})", whole.len());
            let search = FindSearch { query, look_in, match_case: false, whole_word: false, expert_mode: true, limit: None };
            let mut cursor = FindCursor::default();
            let mut plans = FindPlanCache::new();
            let mut sliced = Vec::new();
            let mut slices = 0;
            while !collect_find_occurrences_slice(
                FindSource { tag: &tag, tag_key: "k", names: &names, docs: Some(&docs), labels: None },
                &search,
                &mut cursor,
                &mut plans,
                Some(std::time::Instant::now()),
                &mut sliced,
            ) {
                assert!(!plans.is_empty() || slices == 0, "a slice kept the plans it made");
                slices += 1;
                assert!(slices < 1_000_000, "the walk moves forward");
            }
            assert!(slices > 50, "{query}: stopped often ({slices})");
            assert_eq!(sliced, whole, "{query}");
        }
    }

    /// Every number kind's Find text, at its extremes (negative, tiny,
    /// huge, infinite, not a number, `NONE`), stays within the characters
    /// [`value_text_alphabet`] gives it, so a query outside them can skip
    /// formatting without missing a match.
    #[test]
    fn number_values_show_only_their_alphabets_characters() {
        use blam_tags::math::*;
        let names = TagNameIndex::default();
        let mut values = Vec::new();
        for v in [0.0, -0.0, -1.5, 1e-7, -3.4e38, f32::MIN_POSITIVE, f32::INFINITY, f32::NEG_INFINITY, f32::NAN, 0.1234567, 720.0] {
            values.extend([
                TagFieldData::Angle(v),
                TagFieldData::Real(v),
                TagFieldData::RealSlider(v),
                TagFieldData::RealFraction(v),
                TagFieldData::RealPoint2d(RealPoint2d { x: v, y: v }),
                TagFieldData::RealPoint3d(RealPoint3d { x: v, y: v, z: v }),
                TagFieldData::RealVector2d(RealVector2d { i: v, j: v }),
                TagFieldData::RealVector3d(RealVector3d { i: v, j: v, k: v }),
                TagFieldData::RealQuaternion(RealQuaternion { i: v, j: v, k: v, w: v }),
                TagFieldData::RealEulerAngles2d(RealEulerAngles2d { yaw: v, pitch: v }),
                TagFieldData::RealEulerAngles3d(RealEulerAngles3d { yaw: v, pitch: v, roll: v }),
                TagFieldData::RealPlane2d(RealPlane2d { i: v, j: v, d: v }),
                TagFieldData::RealPlane3d(RealPlane3d { i: v, j: v, k: v, d: v }),
                TagFieldData::RealRgbColor(RealRgbColor { red: v, green: v, blue: v }),
                TagFieldData::RealArgbColor(RealArgbColor { alpha: v, red: v, green: v, blue: v }),
                TagFieldData::RealHsvColor(RealHsvColor { hue: v, saturation: v, value: v }),
                TagFieldData::RealAhsvColor(RealAhsvColor { alpha: v, hue: v, saturation: v, value: v }),
                TagFieldData::AngleBounds(Bounds { lower: v, upper: v }),
                TagFieldData::RealBounds(Bounds { lower: v, upper: v }),
                TagFieldData::FractionBounds(Bounds { lower: v, upper: v }),
            ]);
        }
        for v in [0i64, -1, 1, i64::MIN, i64::MAX, -129, 255] {
            values.extend([
                TagFieldData::CharInteger(v as i8),
                TagFieldData::ShortInteger(v as i16),
                TagFieldData::LongInteger(v as i32),
                TagFieldData::Int64Integer(v),
                TagFieldData::ByteInteger(v as u8),
                TagFieldData::WordInteger(v as u16),
                TagFieldData::DwordInteger(v as u32),
                TagFieldData::QwordInteger(v as u64),
                TagFieldData::Point2d(Point2d { x: v as i16, y: v as i16 }),
                TagFieldData::Rectangle2d(Rectangle2d { top: v as i16, left: v as i16, bottom: v as i16, right: v as i16 }),
                TagFieldData::ShortIntegerBounds(Bounds { lower: v as i16, upper: v as i16 }),
                TagFieldData::RgbColor(RgbColor(v as u32)),
                TagFieldData::ArgbColor(ArgbColor(v as u32)),
                TagFieldData::ByteBlockFlags(v as u8),
                TagFieldData::WordBlockFlags(v as u16),
                TagFieldData::LongBlockFlags(v as u32),
                TagFieldData::CharBlockIndex(v as i8),
                TagFieldData::CustomCharBlockIndex(v as i8),
                TagFieldData::ShortBlockIndex(v as i16),
                TagFieldData::CustomShortBlockIndex(v as i16),
                TagFieldData::LongBlockIndex(v as i32),
                TagFieldData::CustomLongBlockIndex(v as i32),
            ]);
        }
        for value in &values {
            let alphabet = value_text_alphabet(value.field_type()).expect("a number kind");
            let text = format_foundation_scalar_value(&names, value);
            assert!(
                text.bytes().all(|byte| alphabet.contains(&byte)),
                "{:?} shows {text:?}", value.field_type()
            );
        }
        assert!(value_text_alphabet(TagFieldType::String).is_none());
        assert!(query_fits_alphabet("NONE", b"-0123456789NOE", true));
        assert!(query_fits_alphabet("none", b"-0123456789NOE", false));
        assert!(!query_fits_alphabet("none", b"-0123456789NOE", true));
        assert!(!query_fits_alphabet("marine", b"-.0123456789infNa", false));
    }

    #[test]
    fn find_matches_binary_summaries_at_their_display_ranges() {
        let interop = |raw| {
            TagFieldData::ApiInterop(blam_tags::ApiInteropData { raw, endian: blam_tags::Endian::Le })
        };
        let cases = [
            (
                "halo3_mcc/test_tag.json",
                "data",
                TagFieldData::Data(Vec::new()),
                "bytes",
                "data [0 bytes]",
            ),
            (
                "halo3_mcc/test_tag.json",
                "data",
                TagFieldData::Data(vec![b'Z'; 4096]),
                "4096",
                "data [4096 bytes]",
            ),
            (
                "halo4_mcc/polyart_asset.json",
                "vertex buffer interop",
                interop(vec![0; 11]),
                "bytes",
                "api_interop [11 bytes]",
            ),
            (
                "halo4_mcc/polyart_asset.json",
                "vertex buffer interop",
                interop(vec![0x78, 0x56, 0x34, 0x12, 0xff, 0xff, 0xff, 0xff, 0xef, 0xcd, 0xab, 0x90]),
                "0x90ABCDEF",
                "api_interop { descriptor=0x12345678, address=0xFFFFFFFF, definition_address=0x90ABCDEF }",
            ),
        ];
        let names = TagNameIndex::default();
        let look_in = FindLookIn { field_names: false, field_values: true, blocks: false };
        for (definition, name, value, query, text) in cases {
            let mut tag = TagFile::new(test_definition_path(definition)).unwrap();
            tag.root_mut().field_mut(name).unwrap().set(value).unwrap();
            let path = append_field_path_for("", &tag.root().field(name).unwrap());
            let hits: Vec<_> = collect_find_occurrences(
                FindSource { tag: &tag, tag_key: "k", names: &names, docs: None, labels: None },
                &FindSearch { query, look_in, match_case: true, whole_word: true, expert_mode: true, limit: None },
            )
            .into_iter()
            .filter(|hit| hit.field_path == path)
            .collect();
            let start = text.find(query).unwrap();
            assert_eq!(hits, [FindOccurrence {
                tag_key: "k".into(),
                field_path: path,
                kind: FindTargetKind::Value,
                text: text.into(),
                range: start..start + query.len(),
            }]);
        }
    }

    /// A flags option: its bit, stored name and label.
    type FlagOption = (u32, String, String);

    /// A weapon's first root flags field with two options the panel lists
    /// outside expert mode: its stored name, its path segment, and the bit
    /// and label of those two options.
    fn weapon_flags_field(tag: &TagFile) -> (String, String, FlagOption, FlagOption) {
        tag.root()
            .fields()
            .find_map(|field| {
                if !matches!(
                    field.field_type(),
                    TagFieldType::ByteFlags | TagFieldType::WordFlags | TagFieldType::LongFlags
                ) || crate::app::editor::field_display_meta(field.name()).advanced
                {
                    return None;
                }
                let Some(blam_tags::TagOptions::Flags(options)) = field.options() else { return None };
                let shown: Vec<(u32, String, String)> = options
                    .iter()
                    .map(|option| (option.bit, option.name.to_owned(), crate::app::editor::field_display_meta(option.name)))
                    .filter(|(_, _, meta)| !meta.advanced)
                    .map(|(bit, name, meta)| (bit, name, meta.label.to_string()))
                    .collect();
                (shown.len() >= 2).then(|| {
                    (
                        field.name().to_owned(),
                        format!("{}#{}", field.clean_name(), field.ordinal()),
                        shown[0].clone(),
                        shown[1].clone(),
                    )
                })
            })
            .expect("a weapon has a flags field with two options")
    }

    /// Each option of a flags field is a match of its own, set or not, and
    /// says which option it is, as the panel paints every option: an unset
    /// option was not found at all while Find matched only the value text,
    /// which names set bits only. The mask is searched in expert mode only,
    /// in the width the panel writes it.
    #[test]
    fn each_flag_option_is_a_match_of_its_own_set_or_not() {
        let mut tag = TagFile::new(test_definition_path("halo3_mcc/weapon.json")).unwrap();
        let (name, segment, (set_bit, set_name, set_label), (unset_bit, _, unset_label)) = weapon_flags_field(&tag);
        assert_eq!(tag.root_mut().set_flags(&name, &[set_name.as_str()], true), 1);
        let names = TagNameIndex::default();
        let values_only = FindLookIn { field_names: false, field_values: true, blocks: false };
        let find = |query: &str, expert_mode: bool| {
            collect_find_occurrences(
                FindSource { tag: &tag, tag_key: "k", names: &names, docs: None, labels: None },
                &FindSearch { query, look_in: values_only, match_case: true, whole_word: false, expert_mode, limit: None },
            )
        };
        for (bit, label) in [(set_bit, &set_label), (unset_bit, &unset_label)] {
            let found = find(label, false);
            let here: Vec<&FindOccurrence> = found.iter().filter(|hit| hit.field_path == segment).collect();
            assert!(
                here.iter().any(|hit| hit.kind == FindTargetKind::FlagOption(bit) && *hit.text == **label),
                "{label}: {here:?}"
            );
            assert!(
                here.iter().all(|hit| matches!(hit.kind, FindTargetKind::FlagOption(_))),
                "outside expert mode a flags field is only its options: {here:?}"
            );
        }
        let mask = crate::app::editor::flags_mask_text(1u64 << set_bit);
        let at_field = |expert_mode: bool| {
            find(&mask, expert_mode).into_iter().filter(|hit| hit.field_path == segment && hit.kind == FindTargetKind::Value).count()
        };
        assert_eq!(at_field(true), 1, "the expert mask {mask}");
        assert_eq!(at_field(false), 0, "no mask is painted outside expert mode");
    }

    /// A block-flags field's options are its target block's elements,
    /// labelled as the flags panel labels them (`block_flags_labels`): each
    /// is a match of its own, set or not. A walk without labels searches
    /// only the mask, and found none of them.
    #[test]
    fn a_block_flags_fields_element_labels_are_found_as_its_options() {
        let mut tag = TagFile::new(test_definition_path("haloreach_mcc/test_tag.json")).unwrap();
        for _ in 0..3 {
            crate::core::document::apply::apply_one_block_op(
                &mut tag,
                &crate::core::document::ops::BlockOp {
                    path: "basic block".to_owned(),
                    kind: crate::core::document::ops::BlockEdit::Add,
                },
            )
            .unwrap();
        }
        // Named, so each element's label (its `name^`) is text to find.
        for (index, name) in ["alpha", "beta", "gamma"].into_iter().enumerate() {
            crate::core::document::apply::apply_field_edit(&mut tag, &format!("basic block[{index}]/name"), name).unwrap();
        }
        // Element 0 set, element 1 (the one searched for) not.
        crate::core::document::apply::apply_field_edit(&mut tag, "byte block flags", "1").unwrap();
        let names = TagNameIndex::default();
        let game = Some(GameId::HaloReach);
        let field = tag.root().fields().find(|field| field.name() == "byte block flags").unwrap();
        let segment = format!("{}#{}", field.clean_name(), field.ordinal());
        let value = field.value().unwrap();
        let targets = crate::core::index_targets::load(None, game, false).unwrap();
        let target = crate::app::editor::block_index_target_options(&tag.root(), &field, Some(tag.root()), "", &targets)
            .expect("the field's target block");
        let labeler = crate::app::editor::BlockLabeler::for_tag(None, game, tag.group().tag, Some(tag.root()), &names);
        let labels = crate::app::editor::block_flags_labels(Some(tag.root()), &labeler, &target, &value);
        assert_eq!(labels.len(), 3, "one option per element: {labels:?}");
        let query = labels[1].1.clone();
        let expected: Vec<u32> = labels.iter().filter(|(_, label)| label.contains(&query)).map(|(bit, _)| *bit).collect();
        let values_only = FindLookIn { field_names: false, field_values: true, blocks: false };
        let find = |labels: Option<FindLabels<'_>>| {
            collect_find_occurrences(
                FindSource { tag: &tag, tag_key: "k", names: &names, docs: None, labels },
                &FindSearch { query: &query, look_in: values_only, match_case: true, whole_word: false, expert_mode: false, limit: None },
            )
            .into_iter()
            .filter(|hit| hit.field_path == segment)
            .collect::<Vec<_>>()
        };
        let found = find(Some(FindLabels { definitions_root: None, game, grids: false }));
        assert!(
            found.iter().any(|hit| hit.kind == FindTargetKind::FlagOption(1) && *hit.text == *query),
            "{query}: {found:?}"
        );
        let bits: Vec<u32> = found
            .iter()
            .filter_map(|hit| match hit.kind {
                FindTargetKind::FlagOption(bit) => Some(bit),
                _ => None,
            })
            .collect();
        assert_eq!(bits, expected, "every element whose label holds the query, once each");
        assert!(find(None).is_empty(), "without labels only the mask is searched");
    }

    /// The panel highlights exactly the option Find matched: a cell holding
    /// one option's match does not light up another option with the same
    /// text in it.
    #[test]
    fn a_flag_options_match_lights_only_that_option() {
        let mut matching_cells = FindMatchingCells::default();
        matching_cells.insert("k".to_owned(), "flags#0".to_owned(), FindTargetKind::FlagOption(3));
        let ctx = egui::Context::default();
        ctx.data_mut(|data| {
            data.insert_temp(
                find_render_snapshot_id(),
                std::sync::Arc::new(FindRenderSnapshot {
                    query: "fire".to_owned(),
                    match_case: false,
                    whole_word: false,
                    active: None,
                    matching_cells: std::sync::Arc::new(matching_cells),
                    string_context: None,
                    filter_results: false,
                }),
            )
        });
        let mut lit = None;
        let _ = crate::app::run_ui_test(&ctx, Default::default(), |ui| {
            mark_find_render_cell(ui, "k", "flags#0");
            lit = Some([
                crate::app::editor::findable_text_has_match(ui, "fire on spawn", FindTargetKind::FlagOption(3)),
                crate::app::editor::findable_text_has_match(ui, "fire twice", FindTargetKind::FlagOption(4)),
                crate::app::editor::findable_text_has_match(ui, "fire on spawn", FindTargetKind::Value),
            ]);
        });
        assert_eq!(lit, Some([true, false, false]));
    }

    /// Searches that skip numbers they can't match find what formatting
    /// every value would: the scenario's many number fields included.
    #[test]
    fn skipping_numbers_finds_every_value_match() {
        let mut tag = TagFile::new(test_definition_path("halo3_mcc/scenario.json")).unwrap();
        fill_blocks(&mut tag.root_mut(), 1);
        let names = TagNameIndex::load_game(crate::core::test_kits::definitions(), GameId::Halo3).unwrap();
        let look_in = FindLookIn { field_names: false, field_values: true, blocks: false };
        fn every_value(tag_struct: TagStruct<'_>, names: &TagNameIndex, query: &str, count: &mut usize) {
            for field in tag_struct.fields() {
                if let Some(block) = field.as_block() {
                    for index in 0..block.len() {
                        every_value(block.element(index).unwrap(), names, query, count);
                    }
                } else if let Some(array) = field.as_array() {
                    for index in 0..array.len() {
                        every_value(array.element(index).unwrap(), names, query, count);
                    }
                } else if let Some(child) = field.as_struct() {
                    every_value(child, names, query, count);
                } else if let Some(value) = field.value() {
                    // A flags field is searched as its panel paints it: each
                    // option's label, then (in expert mode) the mask.
                    if let Some((raw, _)) = crate::app::editor::flag_value_parts(&value) {
                        let options = match field.options() {
                            Some(blam_tags::TagOptions::Flags(options)) => options,
                            _ => Vec::new(),
                        };
                        for option in &options {
                            let label = crate::app::editor::field_display_meta(option.name).label;
                            *count += find_text_ranges(&label, query, false, false).len();
                        }
                        let block_flags = matches!(
                            value,
                            TagFieldData::ByteBlockFlags(_) | TagFieldData::WordBlockFlags(_) | TagFieldData::LongBlockFlags(_)
                        );
                        let mask = if options.is_empty() && !block_flags {
                            crate::app::editor::unnamed_flags_text(raw)
                        } else {
                            crate::app::editor::flags_mask_text(raw)
                        };
                        *count += find_text_ranges(&mask, query, false, false).len();
                        continue;
                    }
                    let text = format_foundation_scalar_value(names, &value);
                    *count += find_text_ranges(&text, query, false, false).len();
                }
            }
        }
        for query in ["0", "-1", "NONE", "none", "x=", "0x", "inf", "e", "marine", "0.5", " "] {
            let found = collect_find_occurrences(FindSource { tag: &tag, tag_key: "k", names: &names, docs: None, labels: None }, &FindSearch { query, look_in, match_case: false, whole_word: false, expert_mode: true, limit: None });
            let mut expected = 0;
            every_value(tag.root(), &names, query, &mut expected);
            assert_eq!(found.len(), expected, "{query}");
        }
    }

    /// Typing more of a query narrows the last results rather than walk
    /// the tag again, and finds just what a fresh walk does: labels,
    /// values, blocks and documentation, with and without Match Case.
    #[test]
    fn narrowing_finds_what_a_fresh_walk_does() {
        let mut tag = TagFile::new(test_definition_path("halo3_mcc/scenario.json")).unwrap();
        fill_blocks(&mut tag.root_mut(), 1);
        let names = TagNameIndex::load_game(crate::core::test_kits::definitions(), GameId::Halo3).unwrap();
        let docs = build_def_docs(crate::core::test_kits::definitions(), GameId::Halo3, "scenario");
        let look_in = FindLookIn { field_names: true, field_values: true, blocks: true };
        let walk = |query: &str, match_case: bool| {
            collect_find_occurrences(FindSource { tag: &tag, tag_key: "k", names: &names, docs: Some(&docs), labels: None }, &FindSearch { query, look_in, match_case, whole_word: false, expert_mode: true, limit: None })
        };
        for (wider, query, match_case) in [
            ("e", "en", false), ("o", "point", false), ("0", "0, 0", false),
            ("P", "Po", true), ("p", "Point", false), ("a", "a", false), ("x=", "x=0", false),
        ] {
            let previous = walk(wider, match_case);
            assert!(previous.len() > 50, "{wider}: matches to narrow ({})", previous.len());
            let fresh = walk(query, match_case);
            assert_eq!(narrow_find_occurrences(&previous, query, match_case), fresh, "{wider} -> {query}");
        }
    }

    /// Searches come back from the recent ones: the same query at once,
    /// and a longer one by narrowing, but never across other tags or
    /// options, nor with Whole Word.
    #[test]
    fn recent_results_answer_the_same_or_a_longer_query() {
        let hit = |text: &str, start: usize, end: usize| FindOccurrence {
            tag_key: "t".to_owned(),
            field_path: "f".to_owned(),
            kind: FindTargetKind::Value,
            text: text.into(),
            range: start..end,
        };
        // Distinct bases stand for distinct tags and options.
        let key = |base: &str, query: &str| FindResultsKey {
            base: u64::from(base.as_bytes()[0]),
            query: query.to_owned(),
        };
        let mut find = FindDialogState::default();
        let recall = |find: &mut FindDialogState, base: &str, query: &str, limit: Option<usize>| {
            recall_find_results(find, &key(base, query), limit).map(|(hits, capped)| (hits.to_vec(), capped))
        };
        assert_eq!(recall(&mut find, "a", "ri", None), None);
        remember_find_results(&mut find, &key("a", "ri"), &std::sync::Arc::new(vec![hit("rifle rig", 0, 2), hit("rifle rig", 6, 8)]), true);
        assert_eq!(recall(&mut find, "a", "ri", None).map(|(hits, capped)| (hits.len(), capped)), Some((2, false)));
        assert_eq!(recall(&mut find, "a", "RIF", None), Some((vec![hit("rifle rig", 0, 3)], false)));
        assert_eq!(recall(&mut find, "b", "rif", None), None, "another tag");
        assert_eq!(recall(&mut find, "a", "r", None), None, "a shorter query can match more");
        // Every match answers a search with a limit too.
        assert_eq!(recall(&mut find, "a", "ri", Some(1)).map(|(hits, capped)| (hits.len(), capped)), Some((2, false)));
        let mut find = FindDialogState::default();
        remember_find_results(&mut find, &key("a", "i"), &std::sync::Arc::new(vec![hit("rifle rig", 1, 2), hit("rifle rig", 7, 8)]), true);
        assert_eq!(recall(&mut find, "a", "ri", Some(1)), Some((vec![hit("rifle rig", 0, 2)], true)));
        // Results cut short answer only another search with a limit, and
        // aren't narrowed: matches past the limit are missing from them.
        assert_eq!(recall(&mut find, "a", "ri", Some(1)), Some((vec![hit("rifle rig", 0, 2)], true)));
        assert_eq!(
            recall(&mut find, "a", "ri", None),
            Some((vec![hit("rifle rig", 0, 2), hit("rifle rig", 6, 8)], false)),
            "from the whole \"i\" instead"
        );
        assert_eq!(recall(&mut find, "a", "rif", Some(1)), Some((vec![hit("rifle rig", 0, 3)], false)), "from the whole \"i\"");
        let mut find = FindDialogState::default();
        remember_find_results(&mut find, &key("a", "i"), &std::sync::Arc::new(vec![hit("rifle rig", 1, 2)]), false);
        assert_eq!(recall(&mut find, "a", "rig", Some(5)), None);
        find.query.match_case = true;
        remember_find_results(&mut find, &key("a", "RI"), &std::sync::Arc::new(vec![]), true);
        assert_eq!(recall(&mut find, "a", "RIFL", None), Some((Vec::new(), false)));
        assert_eq!(recall(&mut find, "a", "rif", None), None, "Match Case: \"rif\" doesn't hold \"RI\"");
        find.query.whole_word = true;
        assert_eq!(recall(&mut find, "a", "rifle", None), None);
        for index in 0..FIND_RECENT_SEARCHES {
            remember_find_results(&mut find, &key("c", &index.to_string()), &std::sync::Arc::new(Vec::new()), true);
        }
        assert_eq!(find.progress.recent.len(), FIND_RECENT_SEARCHES);
        assert!(find.progress.recent.iter().all(|recent| recent.key.base == key("c", "").base), "the oldest go first");
    }

    /// A remembered search holds the list it was given, not a copy, and its
    /// recall hands that same list back; the searches held keep to a total.
    #[test]
    fn remembered_results_are_shared_and_kept_to_a_total() {
        let hit = FindOccurrence {
            tag_key: "t".to_owned(),
            field_path: "f".to_owned(),
            kind: FindTargetKind::Value,
            text: "rifle".into(),
            range: 0..1,
        };
        let key = |name: &str| FindResultsKey { base: 1, query: name.to_owned() };
        let mut find = FindDialogState::default();
        let found = std::sync::Arc::new(vec![hit.clone(); 3]);
        remember_find_results(&mut find, &key("r"), &found, true);
        let (recalled, _) = recall_find_results(&mut find, &key("r"), None).expect("recalled");
        assert!(std::sync::Arc::ptr_eq(&found, &recalled), "the recall copied the list");

        let many = FIND_RECENT_TOTAL_MATCHES / 2 - 1;
        for name in ["x", "y", "z"] {
            remember_find_results(&mut find, &key(name), &std::sync::Arc::new(vec![hit.clone(); many]), true);
        }
        let held: usize = find.progress.recent.iter().map(|recent| recent.occurrences.len()).sum();
        assert!(held <= FIND_RECENT_TOTAL_MATCHES, "{held} matches held");
        assert!(find.progress.recent.iter().all(|recent| recent.key != key("r") && recent.key != key("x")), "the oldest go first");
    }

    #[test]
    fn all_tag_merge_uses_source_order() {
        let occurrence = |key: &str| FindOccurrence {
            tag_key: key.to_owned(),
            field_path: "field".to_owned(),
            kind: FindTargetKind::Value,
            text: "hit".into(),
            range: 0..3,
        };
        let entry = |key: &str| crate::core::test_kits::loose_entry(key, key, 0, None);
        let listing = Arc::new(vec![entry("a"), entry("b"), entry("c")]);
        let mut saved = ClosedHits::default();
        saved.start(KitId(1), listing.clone());
        saved.take(None, vec![occurrence("c"), occurrence("b"), occurrence("a"), occurrence("a")]);

        // An open tag's matches are its document's, not the saved tag's.
        let ordered = order_find_occurrences(&listing, &[occurrence("a")], &saved, |key| key == "a" || key == "c");
        let keys: Vec<&str> = ordered.iter().map(|hit| hit.tag_key.as_str()).collect();
        assert_eq!(keys, ["a", "b"]);
    }

    /// A Halo 3 kit of models with one variant each, named after `names`,
    /// installed and ready to be searched in All Tags.
    fn kit_of_variants(name: &str, names: &[&str]) -> (LooseKit, Baboon) {
        let kit = LooseKit::new(name, "halo3_mcc");
        for (index, variant) in names.iter().enumerate() {
            write_variant(&kit, index, variant);
        }
        let mut app = Baboon::for_test();
        kit.install(&mut app);
        app.open_find();
        app.search.find.query.within = FindWithin::AllTags;
        (kit, app)
    }

    /// The `index`th model of [`kit_of_variants`], its variant named `variant`.
    fn write_variant(kit: &LooseKit, index: usize, variant: &str) -> PathBuf {
        kit.write_mcc(&format!("objects\\model_{index}"), "model", |tag| {
            let create = ModelVariantOp::Create { name: variant.to_owned(), regions: Vec::new() };
            apply_model_variant_ops(tag, vec![create], &mut Dirty::default());
        })
    }

    fn find_in_all_tags(app: &mut Baboon, query: &str) {
        app.search.find.query.text = query.to_owned();
        app.search.find.all_requested = true;
        let ctx = egui::Context::default();
        app.refresh_find(&ctx);
        pump_until(app, "the search of all tags", |app| !app.search.find.progress.searching);
        app.refresh_find(&ctx);
    }

    fn tags_with_hits(app: &Baboon) -> Vec<String> {
        let mut keys: Vec<String> = app.search.find.occurrences.iter().map(|hit| hit.tag_key.clone()).collect();
        keys.dedup();
        keys
    }

    /// A saved tag that changes is searched again alone: its old matches go,
    /// its new ones come, and the rest of the kit is not read for it.
    #[test]
    fn a_changed_tag_is_searched_again_without_the_others() {
        let (kit, mut app) = kit_of_variants("find-changed-tag", &["myhero", "other", "myhero"]);
        find_in_all_tags(&mut app, "myhero");
        let key = |index: usize| kit.key(&format!("objects\\model_{index}.model"));
        assert_eq!(tags_with_hits(&app), [key(0), key(2)]);
        let request = app.search.find.all_request_id;

        // The third is gone from the disk, but nobody said so: it is not read.
        fs::remove_file(kit.path("objects\\model_2.model")).unwrap();
        let files = [write_variant(&kit, 0, "someone"), write_variant(&kit, 1, "myhero")];
        app.files_written(0, &files, blam_tags::ChangeCause::Disk);
        let ctx = egui::Context::default();
        app.publish_changes(&ctx);
        let listing = app.search.find.all_closed.listing.clone();
        pump_until(&mut app, "the changed tags", |app| !app.search.find.all_closed.of(&listing[1].key).is_empty());
        app.refresh_find(&ctx);

        assert_eq!(tags_with_hits(&app), [listing[1].key.clone(), listing[2].key.clone()]);
        assert_eq!(app.search.find.all_request_id, request, "the kit is not searched again");
    }

    /// Stopped, a search leaves Find ready for the next one: its worker is
    /// told, and what it still sends is not taken.
    #[test]
    fn a_stopped_search_of_all_tags_ends_at_once() {
        let (_kit, mut app) = kit_of_variants("find-stopped", &["myhero", "other"]);
        app.search.find.query.text = "myhero".to_owned();
        app.search.find.all_requested = true;
        let ctx = egui::Context::default();
        app.refresh_find(&ctx);
        let stop = app.search.find.progress.all_tags.as_ref().expect("a search").0.clone();
        let (stamp, request_id) = (app.model.kit_stamp(), app.search.find.all_request_id);

        app.apply_search_command(SearchCommand::FindStop, &ctx);
        assert!(stop.load(Ordering::Relaxed), "the worker is told");
        assert!(!app.search.find.progress.searching);
        assert_eq!(app.model.status, "Find stopped.");
        app.apply_worker_message(WorkerMessage::FindAllProgress { stamp, request_id, processed: 1, total: 2 }, &ctx);
        app.refresh_find(&ctx);
        assert_eq!(app.model.status, "Find stopped.", "it is not started again");

        app.search.find.all_signature = None;
        find_in_all_tags(&mut app, "myhero");
        assert_eq!(tags_with_hits(&app).len(), 1, "asked for again, it runs to its end");
    }

    /// Texts that are known spare tags the reading, and never a match: a
    /// query that Find also shows elsewhere than in a tag's text opens it.
    #[test]
    fn known_texts_hide_no_match() {
        let (_kit, mut app) = kit_of_variants("find-known-texts", &["myhero", "other"]);
        let ctx = egui::Context::default();
        app.begin_read_values(0, None, &ctx);
        pump_until(&mut app, "the values", |app| app.search.value_passes.is_empty());
        let entries = app.model.kits[0].source.as_ref().unwrap().shared_full_entry_set();
        assert!(app.model.kits[0].values.is_complete(&entries));
        let nothing_known = crate::core::source::values::KitValues::default();

        for (query, decides) in [
            ("myhero", true),
            ("zzunheard", true),
            // A block and its fields, a group's name, numbers, a mask.
            ("variants", false),
            ("Variant", false),
            ("biped", false),
            ("-12.5", false),
            ("0x00FF", false),
            ("hero", false),
        ] {
            app.search.find.query.text = query.to_owned();
            let mut search = app.saved_tag_search(0).expect("a search");
            assert_eq!(search.group_search(&entries[0]).text_decides, decides, "{query}");
            let stop = AtomicBool::new(false);
            let (known, _) = search.run(&entries, &stop, &|_, _| {});
            search.values = nothing_known.snapshot();
            let (read, unreadable) = search.run(&entries, &stop, &|_, _| {});
            assert_eq!(known, read, "{query}");
            assert_eq!(unreadable, 0);
        }
    }

    /// The render snapshot is installed again only when what it holds
    /// changes, not every frame Find is open.
    #[test]
    fn an_unchanged_find_snapshot_is_left_in_place() {
        let mut app = Baboon::for_test();
        let ctx = egui::Context::default();
        let installed = || {
            ctx.data(|data| data.get_temp::<std::sync::Arc<FindRenderSnapshot>>(find_render_snapshot_id()))
                .expect("a snapshot")
        };
        app.search.find.query.text = "grass".to_owned();
        app.publish_find_snapshot(&ctx);
        let first = installed();
        app.publish_find_snapshot(&ctx);
        assert!(std::sync::Arc::ptr_eq(&first, &installed()), "an unchanged snapshot was rebuilt");

        app.search.find.query.text = "dirt".to_owned();
        app.publish_find_snapshot(&ctx);
        assert_eq!(installed().query, "dirt");
    }
}
