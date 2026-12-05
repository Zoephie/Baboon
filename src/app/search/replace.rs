//! Staged, validated replacement and coordinated undo for open documents.
use super::*;
use blam_tags::string_list::{self as strings, StringListEdit};
use std::fmt::Write as _;

/// What a locked-field confirmation agreed to. The documents are pinned by
/// id and content stamp, which is what a real change moves; the kit's
/// generation is not here, as an index refresh moves it without touching an
/// open document and would refuse the confirmation for nothing. The matches
/// are pinned by their list's generation, which any write to the list moves,
/// and the current match (a single Replace's), rather than by a copy of them.
#[derive(PartialEq)]
struct ReplaceApproval {
    kit: KitId,
    query: FindQuery,
    replacement: String,
    /// The generation of the Find results the replacement was worked out from.
    results: u64,
    /// The current match, which a single Replace replaces.
    active: Option<usize>,
    /// How many matches the replacement replaces.
    hit_count: usize,
    documents: Vec<(String, u64, crate::core::document::ContentStamp)>,
    locked_fields: usize,
    all: bool,
}

struct LockedReplaceConfirm { approval: ReplaceApproval }
struct LockedReplaceNotice { title: &'static str, message: String }

impl Dialog for LockedReplaceConfirm {
    fn show(&mut self, cx: &Ctx, _: &AppReads) -> bool {
        let mut cancel = false;
        let mut confirm = false;
        let response = egui::Modal::new(egui::Id::unique("locked_replace_confirm")).show(cx.egui, |ui| {
            ui.set_width(420.0);
            ui.heading("Replace Normally Locked Fields?");
            ui.label(format!("This replacement includes {} normally locked field(s). Expert mode allows these fields to be edited. Replace {} matching occurrence(s)?",
                self.approval.locked_fields, self.approval.hit_count));
            ui.horizontal(|ui| {
                confirm = ui.button(if self.approval.all { "Replace All" } else { "Replace" }).clicked();
                cancel = ui.button("Cancel").clicked();
            });
        });
        if confirm { cx.send(SearchCommand::ConfirmLockedReplace); }
        !cancel && !response.should_close()
    }
}

impl Dialog for LockedReplaceNotice {
    fn show(&mut self, cx: &Ctx, _: &AppReads) -> bool {
        let mut close = false;
        let response = egui::Modal::new(egui::Id::unique("locked_replace_notice")).show(cx.egui, |ui| {
            ui.set_width(420.0);
            ui.heading(self.title);
            ui.label(&self.message);
            close = ui.button("OK").clicked();
        });
        !close && !response.should_close()
    }
}

/// Whether the field at `path` is locked to expert mode. `plans` is the
/// tag's, shared by every hit in it: Replace All over many hits built every
/// ancestor's struct plan again for each one.
fn field_requires_expert(tag: &TagFile, plans: &mut FindPlans<'_>, path: &str) -> Result<bool, String> {
    let path = blam_tags::TagFieldPath::parse(path);
    let mut node = tag.root();
    let mut hidden = false;
    for (index, segment) in path.segments.iter().enumerate() {
        let mut address = segment.clone();
        address.index = None;
        let field = node.field_path(&address.to_string()).ok_or("A matching field no longer exists. Run Find again.")?;
        let plan = plans.plan(&node);
        // The plan has one entry per visible field (`fields()` skips pads and
        // explanations), while `ordinal()` counts every field. Index the plan
        // by the field's position among the visible ones, or a struct with
        // padding reads another field's flags or runs off the end.
        let visible = node.fields().position(|candidate| candidate.ordinal() == field.ordinal());
        let field_plan = visible
            .and_then(|visible| plan.fields.get(visible))
            .ok_or("The matching field definition changed. Run Find again.")?;
        hidden |= field_plan.hidden;
        if index + 1 == path.segments.len() { return Ok(hidden || field_plan.read_only); }
        node = if let Some(index) = segment.index {
            field.as_block().and_then(|block| block.element(index))
                .or_else(|| field.as_array().and_then(|array| array.element(index)))
        } else { field.as_struct() }.ok_or("The matching field path changed. Run Find again.")?;
    }
    Err("The matching field path is empty.".into())
}

#[derive(Clone)]
pub(in crate::app) struct ReplaceLink {
    label: &'static str,
    documents: Vec<(KitId, String, u64)>,
    steps: Vec<u64>,
    redo: bool,
    capture: Arc<FindMatchingCells>,
    before: Arc<ReplaceMatches>,
    after: Arc<ReplaceMatches>,
    drafts: Vec<ReplaceDraft>,
}

#[derive(Clone)]
struct ReplaceDraft {
    tag_key: String,
    key: String,
    kind: FindTargetKind,
    original: String,
    input: String,
    syntax: Arc<strings::TextSyntax>,
    game: Option<GameId>,
}

impl ReplaceDraft {
    fn apply(&self, buffers: &mut crate::app::editor::EditDrafts) {
        use crate::app::editor::DraftCommit;
        use crate::core::document::{apply::DeferredOps, ops::StringListOp};
        let FindTargetKind::StringText { index, language } = self.kind else { return; };
        let draft = buffers.draft_mut_exact(&self.key, &self.original);
        draft.text.clone_from(&self.input);
        draft.changed = true;
        let (tag_key, key, syntax, game) = (self.tag_key.clone(), self.key.clone(), self.syntax.clone(), self.game);
        draft.keep_commit(|| DraftCommit::new(&tag_key, vec![key], move |texts| {
            let text = strings::parse_shown(texts[0], &syntax)
                .map_err(|_| "Correct the string text marked in red before committing it. A glyph must be a known &name or &U+XXXX.".to_owned())?;
            Ok(DeferredOps { string_list_ops: vec![StringListOp { game,
                edit: StringListEdit::SetText { index, language, text } }], ..Default::default() })
        }));
    }
}

/// The Find results on one side of a replacement, shared with the list they
/// were taken from rather than copied.
struct ReplaceMatches {
    occurrences: Arc<Vec<FindOccurrence>>,
    active: Option<usize>,
}

impl ReplaceMatches {
    fn capture(find: &FindDialogState) -> Arc<Self> {
        Arc::new(Self { occurrences: find.occurrences.shared(), active: find.active })
    }
}

/// All ranges refer to the original text. Never search inserted text.
fn replace_ranges(
    text: &str,
    hits: &[FindOccurrence],
    replacement: &str,
) -> Result<String, String> {
    let mut ranges: Vec<_> = hits.iter().map(|hit| hit.range.clone()).collect();
    ranges.sort_by_key(|range| range.start);
    ranges.dedup();
    let mut result = String::new();
    let mut cursor = 0;
    for range in ranges {
        if range.start < cursor || range.is_empty() {
            return Err("Search results changed. Run Find again.".to_owned());
        }
        result.push_str(
            text.get(cursor..range.start)
                .ok_or("Search results changed. Run Find again.")?,
        );
        text.get(range.clone())
            .ok_or("Search results changed. Run Find again.")?;
        result.push_str(replacement);
        cursor = range.end;
    }
    result.push_str(
        text.get(cursor..)
            .ok_or("Search results changed. Run Find again.")?,
    );
    Ok(result)
}

impl Baboon {
    /// Seed the confirmation for the shared window-rendering smoke tests.
    #[cfg(test)]
    pub(in crate::app) fn open_locked_replace_smoke_confirm(&mut self, all: bool) {
        let kit = &self.model.kits[self.model.active];
        self.dialogs.open(LockedReplaceConfirm { approval: ReplaceApproval {
            kit: kit.id,
            query: self.search.find.query(),
            replacement: "replacement".to_owned(),
            results: self.search.find.occurrences.generation(),
            active: None,
            hit_count: 1,
            documents: Vec::new(), locked_fields: 1, all,
        }});
    }

    pub(in crate::app) fn set_find_mode(&mut self, replace: bool, ctx: &egui::Context) {
        if replace
            && let Some(context) = &self.search.find.string_context
                && let Some(latest) = string_find_context(ctx, context.kit, &context.tag_key) {
                    self.search.find.string_context = Some(latest);
                }
        let default_selection = replace && self.search.find.query.strings.is_some()
            && self.search.find.string_context.as_ref().is_some_and(|context|
                context.editor_active && context.kit == self.model.active_kit_id() && context.selected.len() > 1);
        let change_scope = default_selection && self.search.find.query.strings.as_ref().is_some_and(|options| !options.selected_rows);
        if self.search.find.replace_mode == replace && !change_scope { return; }
        // A capped list is the first matches typing kept, not every match: carried
        // into Replace, Replace All would quietly skip the rest. It waits for
        // Replace's own Find instead, which walks every match.
        let has_results = replace && self.search.find.open && !self.search.find.progress.searching
            && !self.search.find.progress.capped
            && self.search.find.query.within != FindWithin::AllTags && !self.search.find.query.text.is_empty()
            && self.search.find.occurrences.iter().any(|hit| hit.kind.is_replaceable());
        // Validate the existing Find results before capturing them. Opening
        // Replace on its own must still wait for an explicit Find.
        if has_results { self.refresh_find(ctx); }
        let carry_results = has_results && (!self.search.find.replace_mode || !self.search.find.replace_needs_refresh())
            && self.search.find.occurrences.iter().any(|hit| hit.kind.is_replaceable())
            && (!self.search.find.query.strings.as_ref().is_some_and(|options| options.selected_rows)
                || !self.search.find.selection_needs_refresh());
        let active = carry_results.then(|| self.search.find.active_occurrence().cloned()).flatten();
        let find = &mut self.search.find;
        let entering_replace = replace && !find.replace_mode;
        find.replace_mode = replace;
        find.replace_run = None;
        if replace {
            if entering_replace { find.find_look_in = Some(find.query.look_in); }
            if default_selection {
                find.query.strings.as_mut().unwrap().selected_rows = true;
            }
            find.query.look_in = FindLookIn {
                field_names: false,
                field_values: true,
                blocks: false,
            };
            if find.query.within == FindWithin::AllTags {
                find.query.within = FindWithin::CurrentTag;
            }
        } else if let Some(options) = find.find_look_in.take() {
            find.query.look_in = options;
        }
        find.results_key = None;
        find.replace_pending = None;
        if !carry_results { find.selection_run = None; find.filter_run = None; }
        find.all_requested = false;
        find.all_request_id += 1;
        find.all_signature = None;
        find.all_closed_occurrences.clear();
        find.progress.stop();
        if carry_results {
            find.occurrences.retain(|hit| hit.kind.is_replaceable());
            if change_scope {
                let selected = &find.string_context.as_ref().unwrap().selected;
                find.occurrences.retain(|hit| hit.kind.string_row().is_some_and(|index| selected.contains(&index)));
            }
        } else {
            find.occurrences.clear();
            find.active = None;
        }
        find.replace_status = None;
        self.search.pending_find_jump = None;
        if carry_results {
            let query = self.search.find.query();
            let context = self.search.find.string_context.clone();
            if let Some(run) = &mut self.search.find.selection_run {
                run.query = query;
                if change_scope { run.context = context.unwrap(); }
            } else if let Some(context) = self.search.find.string_context.clone()
                && let Some(doc) = self.model.kits[self.model.active].parsed_tags.get(&context.tag_key)
                    && let Some(list) = strings::read_string_list(doc.tag()) {
                    self.search.find.selection_run = Some(StringSelectionRun {
                        query, context, document_stamp: doc.content_stamp(),
                        document_id: doc.id, rows: list.entries, changed: false,
                    });
                }
            self.capture_replace_results(ctx, active);
        }
        self.refresh_find(ctx);
    }

    pub(super) fn run_replace_find(&mut self, ctx: &egui::Context) {
        self.search.find.replace_run = None;
        self.search.find.selection_run = None;
        self.search.find.replace_status = None;
        self.search.find.replace_pending = None;
        if self.search.find.query.text.is_empty() || self.search.find.query.within == FindWithin::AllTags {
            self.refresh_find(ctx);
            return;
        }
        if self.search.find.query.strings.is_some() {
            self.run_selected_string_find(ctx);
            if self.search.find.selection_run.is_none() { return; }
            self.capture_replace_results(ctx, None);
            if let Some(hit) = self.search.find.active_occurrence().cloned() { self.activate_find_occurrence(ctx, hit); }
            return;
        }
        // The tags are walked a slice a frame, as Find's own search is: in
        // one go, a large scenario held the window still until it was done.
        // The results are captured for replacing when the walk finishes; a
        // small tag finishes in this first slice.
        let Some(key) = self.find_results_key() else { return; };
        self.search.find.results_key = None;
        self.search.find.replace_pending = Some(key);
        self.step_replace_find(ctx);
    }

    /// Walk a Replace pass's search a slice further, and capture its results
    /// once it is done. Changing the query, the options or the tags searched
    /// drops it: what was pressed for is no longer what would be found.
    pub(super) fn step_replace_find(&mut self, ctx: &egui::Context) {
        let Some(pending) = self.search.find.replace_pending.clone() else { return; };
        let key = self.find_results_key();
        if key.as_ref() != Some(&pending) {
            self.search.find.replace_pending = None;
            self.search.find.progress.run = None;
            self.search.find.occurrences.clear();
            self.search.find.active = None;
            self.search.find.matching_cells = Default::default();
            self.publish_find_snapshot(ctx);
            return;
        }
        let tags = self.find_run_tags();
        if !self.step_find_run_over(ctx, pending, tags, None) {
            self.publish_find_snapshot(ctx);
            return;
        }
        self.search.find.replace_pending = None;
        self.capture_replace_results(ctx, None);
        if let Some(hit) = self.search.find.active_occurrence().cloned() { self.activate_find_occurrence(ctx, hit); }
    }

    fn capture_replace_results(&mut self, ctx: &egui::Context, active: Option<FindOccurrence>) {
        self.finish_find_refresh(ctx, active);
        let kit = &self.model.kits[self.model.active];
        let keys: std::collections::BTreeSet<_> = self.search.find.occurrences.iter().map(|hit| hit.tag_key.clone()).collect();
        let documents = keys.into_iter().filter_map(|key| {
            let doc = kit.parsed_tags.get(&key)?;
            Some(CapturedDocument { id: doc.id, layout: doc.layout_stamp(), content: doc.content_stamp(), key })
        }).collect();
        self.search.find.replace_run = Some(ReplaceRun {
            query: self.search.find.query(), kit: kit.id,
            selected_tag: (self.search.find.query.within == FindWithin::CurrentTag).then(|| kit.selected_key.clone()).flatten(),
            documents, matching_cells: self.search.find.matching_cells.clone(), changed: false,
        });
        self.capture_find_filter();
        self.publish_find_snapshot(ctx);
    }

    /// Return true only when the string capture still needs its row-identity
    /// rebasing. Standard results remain fixed, even after their values change.
    pub(super) fn refresh_replace_capture(&mut self, ctx: &egui::Context) -> bool {
        let kit = &self.model.kits[self.model.active];
        let strings = self.search.find.query.strings.is_some();
        // Index refreshes change the kit generation without replacing its
        // open documents. Captures belong to those documents, not the index.
        let valid = self.search.find.replace_run.as_ref().is_some_and(|run|
            self.search.find.query_is(&run.query) && run.kit == kit.id
            && run.selected_tag.as_ref().is_none_or(|key| kit.selected_key.as_ref() == Some(key))
            && run.documents.iter().all(|captured| kit.parsed_tags.get(&captured.key).is_some_and(|doc|
                doc.id == captured.id && (strings || doc.layout_stamp() == captured.layout))));
        if !valid {
            if self.search.find.replace_run.is_some() { self.search.find.filter_results = false; }
            self.search.find.replace_run = None;
            self.search.find.selection_run = None;
            self.search.find.occurrences.clear();
            self.search.find.active = None;
            self.search.find.matching_cells = Default::default();
            self.publish_find_snapshot(ctx);
            return false;
        }
        let run = self.search.find.replace_run.as_mut().unwrap();
        let changed_keys: std::collections::HashSet<_> = run.documents.iter().filter_map(|captured| {
            (kit.parsed_tags[&captured.key].content_stamp() != captured.content).then_some(captured.key.clone())
        }).collect();
        if !changed_keys.is_empty() {
            run.changed = true;
            if !strings {
                for hit in self.search.find.occurrences.iter_mut() {
                    if changed_keys.contains(&hit.tag_key) { hit.range = 0..0; }
                }
            }
        }
        self.search.find.matching_cells = run.matching_cells.clone();
        if strings { true } else { self.publish_find_snapshot(ctx); false }
    }

    fn parse_replace_tag(&self, index: usize, key: &str, bytes: &[u8]) -> Result<TagFile, String> {
        let kit = &self.model.kits[index];
        let source = kit.source.as_ref();
        let definitions = source.and_then(|source| source.source.definitions_root());
        crate::core::source::read_tag_from_bytes(
            bytes,
            source.and_then(|source| source.game),
            definitions,
            kit.parsed_tags[key].tag().group().tag,
        )
        .map_err(|error| error.to_string())
    }

    pub(in crate::app) fn replace_find_matches(&mut self, all: bool, ctx: &egui::Context) {
        if let Err(error) = self.try_replace_find_matches(all, ctx, None) {
            self.model.error(error.clone());
            self.search.find.replace_status = Some(error.clone());
            self.dialogs.open(LockedReplaceNotice { title: "Replacement Could Not Be Completed", message: error });
        }
        ctx.request_repaint();
    }

    pub(in crate::app) fn confirm_locked_replace(&mut self, ctx: &egui::Context) {
        let Some(prompt) = self.dialogs.close::<LockedReplaceConfirm>() else { return; };
        if let Err(error) = self.try_replace_find_matches(prompt.approval.all, ctx, Some(&prompt.approval)) {
            self.model.error(error.clone());
            self.search.find.replace_status = Some(error.clone());
            self.dialogs.open(LockedReplaceNotice { title: "Replacement Could Not Be Completed", message: error });
        }
        ctx.request_repaint();
    }

    fn try_replace_find_matches(&mut self, all: bool, ctx: &egui::Context, approved: Option<&ReplaceApproval>) -> Result<(), String> {
        let index = self.model.active;
        if self.model.editing_kit_is_read_only(index) {
            return Err("This workspace is read-only.".to_owned());
        }
        self.refresh_find(ctx);
        let find = &self.search.find;
        if !find.open
            || !find.replace_mode
            || find.query.text.is_empty()
            || find.query.within == FindWithin::AllTags
            || find.progress.searching
        {
            return Err("Run Find in an editable scope before replacing.".to_owned());
        }
        if find.replace_needs_refresh() {
            return Err("Press Find to refresh the results before replacing.".to_owned());
        }
        if find.progress.capped {
            return Err("Press Find to search every match before replacing.".to_owned());
        }
        let mut hits = if all {
            find.occurrences.clone()
        } else {
            find.active_occurrence().cloned().into_iter().collect()
        };
        if hits.is_empty() {
            return Err("No matches to replace.".to_owned());
        }
        // A tag reading again from disk is not written: its dirty document
        // would drop the fresh read, and Save would write the old contents
        // back.
        if let Some(hit) = hits.iter().find(|hit| self.model.kits[index].loading_tags.contains(&hit.tag_key)) {
            return Err(format!(
                "{}: {}",
                self.model.tag_path_label(&hit.tag_key),
                crate::app::documents::undo::RELOADING_REFUSAL
            ));
        }
        let total = hits.len();
        // The hits in locked fields, by index, and how many fields those are:
        // each field is asked once, keyed by the hit's own strings.
        let mut locked_hits = std::collections::HashSet::new();
        let mut locked_fields = 0;
        {
            let mut checked: HashMap<(&str, &str), bool> = HashMap::new();
            let mut tags: Vec<&str> = Vec::new();
            for hit in hits.iter().filter(|hit| hit.kind == FindTargetKind::Value) {
                if !tags.contains(&hit.tag_key.as_str()) {
                    tags.push(&hit.tag_key);
                }
            }
            for tag_key in tags {
                let entry = self.model.entry_for_key(tag_key).cloned().ok_or("A matching tag is no longer open.")?;
                let docs = self.def_docs_for_entry(index, &entry);
                let doc = self.model.kits[index].parsed_tags.get(tag_key).ok_or("A matching tag is no longer open.")?;
                let mut plans = FindPlans::new(docs.as_deref(), "", false, false);
                for (hit_index, hit) in hits.iter().enumerate() {
                    if hit.kind != FindTargetKind::Value || hit.tag_key != tag_key {
                        continue;
                    }
                    let is_locked = match checked.entry((hit.tag_key.as_str(), hit.field_path.as_str())) {
                        std::collections::hash_map::Entry::Occupied(known) => *known.get(),
                        std::collections::hash_map::Entry::Vacant(slot) => {
                            let is_locked = field_requires_expert(doc.tag(), &mut plans, &hit.field_path)?;
                            locked_fields += usize::from(is_locked);
                            *slot.insert(is_locked)
                        }
                    };
                    if is_locked {
                        locked_hits.insert(hit_index);
                    }
                }
            }
        }
        let skipped = if self.model.prefs.expert_mode { 0 } else {
            let mut hit_index = 0;
            hits.retain(|_| {
                let keep = !locked_hits.contains(&hit_index);
                hit_index += 1;
                keep
            });
            total - hits.len()
        };
        let notice = (skipped > 0).then(|| format!("{skipped} out of {total} matching occurrence(s) could not be replaced because Expert mode is off. These matches are in {locked_fields} normally locked field(s). {} editable occurrence(s) replaced.", hits.len()));
        if hits.is_empty() {
            let message = notice.unwrap();
            self.search.find.replace_status = Some(message.clone());
            self.model.warning(message.clone());
            self.dialogs.open(LockedReplaceNotice { title: "Some Matches Could Not Be Replaced", message });
            if !all { self.step_find(ctx, 1); }
            return Ok(());
        }
        let mut documents = Vec::new();
        for hit in &hits {
            if documents.iter().any(|(key, _, _)| key == &hit.tag_key) { continue; }
            let doc = &self.model.kits[index].parsed_tags[&hit.tag_key];
            documents.push((hit.tag_key.clone(), doc.id, doc.content_stamp()));
        }
        let approval = ReplaceApproval { kit: self.model.active_kit_id(),
            query: self.search.find.query(), replacement: self.search.find.replacement.clone(),
            results: self.search.find.occurrences.generation(), active: if all { None } else { self.search.find.active },
            hit_count: hits.len(), documents, locked_fields, all };
        if approved.is_some_and(|approved| approved != &approval) || (approved.is_some() && !self.model.prefs.expert_mode) {
            return Err("The search, replacement, or matching fields changed. Review the replacement again.".into());
        }
        let find = &self.search.find;
        let replacement = find.replacement.clone();
        let previous = find.active_occurrence().cloned();
        let original_occurrences = find.occurrences.shared();
        let next_order: Vec<_> = if all {
            Vec::new()
        } else {
            let after = find.active.map_or(0, |index| index + 1);
            find.occurrences[after..]
                .iter()
                .chain(&find.occurrences[..after])
                .cloned()
                .collect()
        };
        let mut groups: Vec<Vec<FindOccurrence>> = Vec::new();
        let mut group_indices = HashMap::new();
        for hit in &hits {
            if !hit.kind.is_replaceable() {
                return Err(
                    "Only field values, string text and string IDs can be replaced.".to_owned(),
                );
            }
            let identity = (hit.tag_key.clone(), hit.field_path.clone(), hit.kind);
            let group = *group_indices.entry(identity).or_insert_with(|| {
                groups.push(Vec::new());
                groups.len() - 1
            });
            groups[group].push(hit.clone());
        }
        // Serialize originals, then edit independent candidates. No journal,
        // draft, or live value changes until every candidate has succeeded.
        let mut candidates: Vec<(String, TagFile)> = Vec::new();
        // Each document's bytes before and after, serialized once each: they
        // also say whether the replacement changed anything.
        let mut original_bytes: HashMap<String, Vec<u8>> = HashMap::new();
        let mut candidate_bytes: HashMap<String, Vec<u8>> = HashMap::new();
        let mut drafts = Vec::new();
        for group in &groups {
            let hit = &group[0];
            if !candidates.iter().any(|(key, _)| key == &hit.tag_key) {
                let doc = self.model.kits[index]
                    .parsed_tags
                    .get(&hit.tag_key)
                    .ok_or("A matching tag is no longer open. Run Find again.")?;
                if self.views[self.model.kits[index].id]
                    .edit_buffers
                    .has_changed_prefix(&format!("{}|", hit.tag_key))
                {
                    return Err(format!(
                        "{}: finish or cancel the current field edit before replacing.",
                        hit.tag_key
                    ));
                }
                // The bytes stay as the baseline "unchanged" is asked of
                // (what Save would write); the candidate is a clone.
                let bytes = doc
                    .tag()
                    .write_to_bytes()
                    .map_err(|error| format!("{}: {error}", hit.tag_key))?;
                candidates.push((hit.tag_key.clone(), doc.tag().clone()));
                original_bytes.insert(hit.tag_key.clone(), bytes);
            }
        }
        for (key, candidate) in &mut candidates {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<Vec<u8>, String> {
                let mut edits = Vec::new();
                let string_list = self.search.find.query.strings.as_ref().and_then(|_| strings::read_string_list(candidate));
                for group in groups.iter().filter(|group| group[0].tag_key == *key) {
                    let hit = &group[0];
                    let label = if hit.field_path.is_empty() { format!("{:?}", hit.kind) } else { hit.field_path.clone() };
                    let mut apply = || -> Result<(), String> {
                        match hit.kind {
                            FindTargetKind::Value => {
                                let current = candidate.root().field_path(&hit.field_path).and_then(|field| field.value())
                                    .map(|value| format_foundation_scalar_value(self.model.names(), &value))
                                    .ok_or("The field is no longer editable.")?;
                                if *current != *hit.text { return Err("Search results changed. Run Find again.".to_owned()); }
                                let input = replace_ranges(&current, group, &replacement)?;
                                // The kit's game, not a process-wide guess: the
                                // text being parsed came from this tag, and an
                                // extension like `shader` means Halo 2's `shad`
                                // and Halo 3's `rmsh`. Replacing text in a search
                                // across several kits used to resolve every one of
                                // them the same way, and write that group in.
                                let game = self
                                    .model
                                    .kits[index]
                                    .source
                                    .as_ref()
                                    .and_then(|source| source.game);
                                crate::core::document::apply::apply_field_edit_in_game(
                                    candidate,
                                    &hit.field_path,
                                    &input,
                                    game,
                                )?;
                            }
                            FindTargetKind::StringId(row) | FindTargetKind::StringText { index: row, .. } => {
                                let context = self.search.find.string_context.as_ref().ok_or("The string context has closed.")?;
                                if context.kit != self.model.kits[index].id || context.tag_key != *key { return Err("The string context changed. Run Find again.".to_owned()); }
                                let list = string_list.as_ref().ok_or("The string list is unavailable.")?;
                                let entry = list.entries.get(row).ok_or("The string row has changed.")?;
                                let syntax = crate::app::strings_syntax::text_syntax(context.definitions_root.as_deref(), context.game)
                                    .with_hud_messages(list.storage == strings::Storage::HudMessages);
                                let current = match hit.kind {
                                    FindTargetKind::StringId(_) => entry.id.clone().ok_or("This list has no string IDs.")?,
                                    FindTargetKind::StringText { language, .. } => strings::format_shown(entry.texts.get(language).and_then(Option::as_deref).unwrap_or_default(), &syntax),
                                    _ => unreachable!(),
                                };
                                if *current != *hit.text { return Err("Search results changed. Run Find again.".to_owned()); }
                                let input = replace_ranges(&current, group, &replacement)?;
                                edits.push(match hit.kind {
                                    FindTargetKind::StringId(_) => {
                                        if input.is_empty() || input.trim() != input { return Err("An ID cannot be empty or have surrounding whitespace.".to_owned()); }
                                        StringListEdit::SetId { index: row, id: input }
                                    }
                                    FindTargetKind::StringText { language, .. } => {
                                        let text = match strings::parse_shown(&input, &syntax) {
                                            Ok(text) => text,
                                            Err(_) => {
                                                drafts.push(ReplaceDraft { tag_key: key.clone(),
                                                    key: crate::app::editor::string_list::string_cell_key(key, row, crate::app::editor::string_list::StringCell::Text(language)), kind: hit.kind,
                                                    original: current, input, syntax: Arc::new(syntax), game: context.game });
                                                return Ok(());
                                            }
                                        };
                                        StringListEdit::SetText { index: row, language, text }
                                    },
                                    _ => unreachable!(),
                                });
                            }
                            _ => unreachable!(),
                        }
                        Ok(())
                    };
                    apply().map_err(|error| format!("{label}: {error}"))?;
                }
                if !edits.is_empty() {
                    strings::apply_string_list_edits(candidate, self.search.find.string_context.as_ref().and_then(|context| context.game), &edits)?;
                }
                candidate.write_to_bytes().map_err(|error| error.to_string())
            })).map_err(|_| format!("{key}: the editor could not apply the replacement."))?;
            candidate_bytes.insert(key.clone(), result.map_err(|error| format!("{key}: {error}"))?);
        }
        let mut updated_text = HashMap::new();
        for (key, candidate) in &candidates {
            let context = self.search.find.string_context.as_ref();
            let list = context.and_then(|_| strings::read_string_list(candidate));
            let syntax = context.map(|context| {
                crate::app::strings_syntax::text_syntax(context.definitions_root.as_deref(), context.game)
                    .with_hud_messages(list.as_ref().is_some_and(|list| list.storage == strings::Storage::HudMessages))
            });
            for group in groups.iter().filter(|group| group[0].tag_key == *key) {
                let hit = &group[0];
                let text = match hit.kind {
                    FindTargetKind::Value => candidate.root().field_path(&hit.field_path).and_then(|field| field.value())
                        .map(|value| format_foundation_scalar_value(self.model.names(), &value)).ok_or("The replacement field is unavailable.")?,
                    FindTargetKind::StringId(row) => list.as_ref().and_then(|list| list.entries.get(row)).and_then(|row| row.id.clone()).ok_or("The replacement ID is unavailable.")?,
                    FindTargetKind::StringText { index, language } => if let Some(draft) = drafts.iter().find(|draft| draft.tag_key == *key && draft.kind == hit.kind) {
                        draft.input.clone()
                    } else { strings::format_shown(
                        list.as_ref().and_then(|list| list.entries.get(index)).and_then(|row| row.texts.get(language)).and_then(Option::as_deref).unwrap_or_default(),
                        syntax.as_ref().ok_or("The string syntax is unavailable.")?) },
                    _ => unreachable!(),
                };
                updated_text.insert((key.clone(), hit.field_path.clone(), hit.kind), text);
            }
        }
        let kit = self.model.kits[index].id;
        if self.model.prefs.expert_mode && locked_fields > 0 && approved.is_none() {
            self.dialogs.open(LockedReplaceConfirm { approval });
            return Ok(());
        }
        let before = ReplaceMatches::capture(&self.search.find);
        let mut link = ReplaceLink {
            label: if all { "Replace All" } else { "Replace" },
            documents: Vec::new(),
            steps: Vec::new(),
            redo: false,
            capture: self.search.find.replace_run.as_ref().unwrap().matching_cells.clone(),
            before: before.clone(),
            after: before,
            drafts: drafts.clone(),
        };
        for (key, candidate) in candidates {
            let doc = self.model.kits[index].parsed_tags.get_mut(&key).unwrap();
            if original_bytes.get(&key) == candidate_bytes.get(&key)
                && !drafts.iter().any(|draft| draft.tag_key == key) {
                continue;
            }
            doc.journal.end_edit_window();
            doc.journal_begin_edit(if all { "Replace All" } else { "Replace" });
            doc.journal.end_edit_window();
            doc.replace(candidate);
            doc.dirty.touch();
            if self.search.find.query.strings.is_some() {
                doc.note_layout_change();
            }
            link.documents.push((kit, key.clone(), doc.id));
            link.steps
                .push(doc.journal.top_id().expect("original was serializable"));
            self.views[kit].edit_buffers.forget_tag(&key);
            self.invalidate_tag_caches_in(index, &key);
        }
        for draft in &drafts { draft.apply(&mut self.views[kit].edit_buffers); }
        if let Some(run) = &mut self.search.find.replace_run {
            for captured in &mut run.documents {
                let doc = &self.model.kits[index].parsed_tags[&captured.key];
                captured.layout = doc.layout_stamp();
                captured.content = doc.content_stamp();
            }
        }
        if let Some(run) = &mut self.search.find.selection_run {
            let doc = &self.model.kits[index].parsed_tags[&run.context.tag_key];
            if let Some(list) = strings::read_string_list(doc.tag()) { run.rows = list.entries; }
            run.document_stamp = doc.content_stamp();
            run.changed = false;
        }
        // Preserve captured filter membership. Only retire processed matches
        // and shift the other original ranges; never run a new query here.
        // The snapshots taken above share the list: it is copied here once.
        let original_occurrences = Arc::unwrap_or_clone(original_occurrences);
        self.search.find.occurrences.set(self.search.find.occurrences.kit(), original_occurrences.into_iter().filter_map(|mut hit| {
            let identity = (hit.tag_key.clone(), hit.field_path.clone(), hit.kind);
            let Some(text) = updated_text.get(&identity) else { return Some(hit); };
            if all || previous.as_ref() == Some(&hit) { return None; }
            let previous = previous.as_ref()?;
            let old_range = hit.range.clone();
            if hit.range.start >= previous.range.end {
                let end = text.len().saturating_sub(previous.text.len() - previous.range.end);
                hit.range = (end + hit.range.start - previous.range.end)..(end + hit.range.end - previous.range.end);
            }
            if text.get(hit.range.clone()) != hit.text.get(old_range) { return None; }
            hit.text = text.as_str().into();
            Some(hit)
        }).collect::<Vec<_>>());
        self.finish_find_refresh(ctx, None);
        if !all && let Some(previous) = previous {
            // Continue after the inserted span, excluding it when wrapping.
            let same = |hit: &FindOccurrence| {
                hit.tag_key == previous.tag_key
                    && hit.field_path == previous.field_path
                    && hit.kind == previous.kind
            };
            // Glyph notation and typed values can normalize on commit. Derive
            // the cursor from the resulting display, not the input's byte count.
            let end = updated_text.get(&(previous.tag_key.clone(), previous.field_path.clone(), previous.kind))
                .map(|text| text.len().saturating_sub(previous.text.len() - previous.range.end))
                .unwrap_or(previous.range.start + replacement.len());
            let next = self
                .search
                .find
                .occurrences
                .iter()
                .enumerate()
                .find(|(_, hit)| same(hit) && hit.range.start >= end)
                .or_else(|| {
                    next_order.iter().filter(|hit| !same(hit)).find_map(|old| {
                        self.search
                            .find
                            .occurrences
                            .iter()
                            .enumerate()
                            .find(|(_, hit)| {
                                hit.tag_key == old.tag_key
                                    && hit.field_path == old.field_path
                                    && hit.kind == old.kind
                            })
                    })
                })
                .or_else(|| {
                    self.search
                        .find
                        .occurrences
                        .iter()
                        .enumerate()
                        .find(|(_, hit)| same(hit) && hit.range.end <= previous.range.start)
                })
                .map(|(index, _)| index);
            self.search.find.active = next;
            self.finish_find_refresh(ctx, self.search.find.active_occurrence().cloned());
            if let Some(hit) = self.search.find.active_occurrence().cloned() {
                self.activate_find_occurrence(ctx, hit);
            }
        }
        // Bind the search states to this exact captured pass and history step.
        // Undo restores its original ranges rather than searching inserted text.
        if !link.documents.is_empty() {
            link.after = ReplaceMatches::capture(&self.search.find);
            // A new edit discards Redo, and journals evict old steps. Do not
            // retain their potentially large match snapshots indefinitely.
            let model = &self.model;
            self.search.replace_links.retain(|link| link.documents.iter().zip(&link.steps).all(|((kit, key, id), step)| {
                model.kit_index(*kit).and_then(|index| model.kits[index].parsed_tags.get(key)).is_some_and(|doc| {
                    let (undo, redo) = doc.journal.stacks();
                    doc.id == *id && undo.iter().chain(redo).any(|snapshot| snapshot.id == *step)
                })
            }));
            self.search.replace_links.push(link);
        }
        let mut status = format!(
            "Replaced {} occurrence{}.",
            hits.len(),
            if hits.len() == 1 { "" } else { "s" }
        );
        if !drafts.is_empty() {
            let _ = write!(status, " {} cell(s) contain invalid text marked in red; correct them before committing.", drafts.len());
        }
        let kind = if drafts.is_empty() { StatusKind::Info } else { StatusKind::Warning };
        self.model.set_status(Status::new(kind, status));
        self.search.find.replace_status = None;
        if let Some(message) = notice { self.dialogs.open(LockedReplaceNotice { title: "Some Matches Could Not Be Replaced", message }); }
        Ok(())
    }

    /// Preserve captured identities across a known value-only history step.
    fn preserve_replace_capture_after_history(&mut self, kit: KitId, key: &str, previous_layout: crate::core::document::LayoutStamp) {
        let Some(index) = self.model.kit_index(kit) else { return; };
        let doc = &self.model.kits[index].parsed_tags[key];
        let Some(run) = self.search.find.replace_run.as_mut().filter(|run| run.kit == kit) else { return; };
        let Some(captured) = run.documents.iter_mut()
            .find(|captured| captured.key == key && captured.id == doc.id && captured.layout == previous_layout)
        else { return; };
        captured.layout = doc.layout_stamp();
        captured.content = doc.content_stamp();
        run.changed = true;
        // A recorded replacement edits values only. Its inverse has the same
        // field paths and row order, even if it restores a String ID or CE text.
        if self.search.find.query.strings.is_some() {
            if let Some(list) = strings::read_string_list(doc.tag()) {
                let mapping = (0..list.entries.len()).map(Some).collect();
                let stamp = doc.content_stamp();
                let hud_messages = list.storage == strings::Storage::HudMessages;
                self.rebase_selected_string_find(list.entries, hud_messages, Some(mapping), stamp);
            }
        } else {
            for hit in self.search.find.occurrences.iter_mut() {
                if hit.tag_key == key { hit.range = 0..0; }
            }
        }
    }

    /// All peers must have this action at the top. Stage every restored tag
    /// before moving any journal, so a failed undo cannot partially apply.
    pub(in crate::app) fn step_linked_replace(&mut self, key: &str, redo: bool) -> bool {
        let kit = &self.model.kits[self.model.active];
        let Some(doc) = kit.parsed_tags.get(key) else {
            return false;
        };
        let stack = if redo {
            doc.journal.stacks().1
        } else {
            doc.journal.stacks().0
        };
        let Some(step) = stack.last().map(|snapshot| snapshot.id) else {
            return false;
        };
        let Some(link_index) =
            self.search.replace_links.iter().position(|link| {
                link.redo == redo
                    && link.documents.iter().zip(&link.steps).any(
                        |((id, path, document), expected)| {
                            *id == kit.id && path == key && *document == doc.id && *expected == step
                        },
                    )
            })
        else {
            return false;
        };
        let link = self.search.replace_links[link_index].clone();
        let expected_matches = if redo { &link.before } else { &link.after };
        let restore_matches = self.search.find.open && self.search.find.replace_mode
            && !self.search.find.replace_needs_refresh()
            && (Arc::ptr_eq(&self.search.find.occurrences.shared(), &expected_matches.occurrences)
                || *self.search.find.occurrences == *expected_matches.occurrences)
            && self.search.find.replace_run.as_ref().is_some_and(|run|
                run.kit == kit.id && Arc::ptr_eq(&run.matching_cells, &link.capture)
                && run.selected_tag.as_ref().is_none_or(|key| kit.selected_key.as_ref() == Some(key))
                && run.documents.iter().all(|captured| kit.parsed_tags.get(&captured.key).is_some_and(|doc|
                    doc.id == captured.id && doc.layout_stamp() == captured.layout
                    && doc.content_stamp() == captured.content)));
        let mut restored = Vec::new();
        for ((kit, key, document), expected) in link.documents.iter().zip(&link.steps) {
            let Some(index) = self.model.kit_index(*kit).filter(|&index| {
                self.model.kits[index]
                    .parsed_tags
                    .get(key)
                    .is_some_and(|doc| doc.id == *document)
            }) else {
                // Closed or reloaded documents have their own save/discard
                // lifecycle. Preserve the surviving documents' local history.
                self.search.replace_links.remove(link_index);
                return false;
            };
            let doc = &self.model.kits[index].parsed_tags[key];
            let stack = if redo {
                doc.journal.stacks().1
            } else {
                doc.journal.stacks().0
            };
            if self.model.editing_kit_is_read_only(index)
                || stack.last().is_none_or(|snapshot| snapshot.id != *expected)
                || doc.tag().check_writable().is_err()
                || self.views[*kit]
                    .edit_buffers
                    .has_changed_prefix_except(&format!("{key}|"), |key, text|
                        !redo && link.drafts.iter().any(|draft| draft.key == key && draft.input == text))
            {
                self.model.warning("Finish current edits and step newer history in the affected tags before undoing or redoing Replace All.");
                return true;
            }
            match self.parse_replace_tag(index, key, &stack.last().unwrap().bytes) {
                Ok(tag) => restored.push((index, tag)),
                Err(error) => {
                    self.model.error(format!("Could not restore Replace All: {error}"));
                    return true;
                }
            }
        }
        let mut steps = Vec::new();
        for (((kit, key, _), _), (index, tag)) in
            link.documents.iter().zip(&link.steps).zip(restored)
        {
            let doc = self.model.kits[index].parsed_tags.get_mut(key).unwrap();
            let previous_layout = doc.layout_stamp();
            if redo {
                doc.journal_redo();
            } else {
                doc.journal_undo();
            }
            doc.replace(tag);
            doc.dirty.touch();
            doc.note_layout_change();
            doc.settle_after_step();
            crate::app::editor::string_list::bump_history_epoch(&self.egui_ctx,doc.id);
            let opposite = if redo {
                doc.journal.stacks().0
            } else {
                doc.journal.stacks().1
            };
            steps.push(opposite.last().unwrap().id);
            self.preserve_replace_capture_after_history(*kit, key, previous_layout);
            self.views[*kit].edit_buffers.forget_tag(key);
            if redo {
                for draft in link.drafts.iter().filter(|draft| draft.tag_key == *key) {
                    draft.apply(&mut self.views[*kit].edit_buffers);
                }
            }
            self.invalidate_tag_caches_in(index, key);
        }
        self.search.replace_links[link_index].steps = steps;
        self.search.replace_links[link_index].redo = !redo;
        if restore_matches {
            let find = &mut self.search.find;
            let matches = if redo { &link.after } else { &link.before };
            find.occurrences.set(find.occurrences.kit(), matches.occurrences.clone());
            find.active = matches.active;
            find.reveal_restored_active = true;
            find.matching_cells = link.capture.clone();
            let run = find.replace_run.as_mut().unwrap();
            run.matching_cells = link.capture.clone();
            run.changed = false;
            if let Some(run) = &mut find.selection_run { run.changed = false; }
            find.replace_status = None;
        }
        self.model.info(format!("{}: {}", if redo { "Redo" } else { "Undo" }, link.label));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::loose_fixture::LooseKit;

    /// A struct with padding before a field must still find that field's
    /// plan: the plan lists visible fields, the ordinal counts them all.
    #[test]
    fn the_expert_gate_finds_every_visible_field_past_padding() {
        let tag = TagFile::new(crate::app::loose_fixture::definition("halo3_mcc", "weapon")).unwrap();
        let root = tag.root();
        let visible: Vec<_> = root.fields().collect();
        assert!(
            root.fields_all().count() > visible.len(),
            "the weapon root needs padding for this test to mean anything"
        );
        for field in visible {
            let path = crate::core::document::value::append_field_path_for("", &field);
            assert!(field_requires_expert(&tag, &mut FindPlans::new(None, "", false, false), &path).is_ok(), "{path}");
        }
    }

    fn halo2_keywords_fixture() -> (Baboon, LooseKit, egui::Context, String) {
            let fixture = LooseKit::new("h2-keyword-repro", "halo2_mcc");
            let mut tag = TagFile::new_classic(crate::core::bundled::locate_definitions_root()
                .join("halo2_mcc/multilingual_unicode_string_list.json"), blam_tags::classic::ClassicEngine::Halo2V4).unwrap();
            let mut row = strings::read_string_list(&tag).unwrap().new_entry();
            row.id = Some("sword".into());
            row.texts[0] = Some("Hold this: \u{E11F}".into());
            let mut second = row.clone();
            second.id = Some("another_sword".into());
            strings::apply_string_list_edits(&mut tag, Some(GameId::Halo2),
                &[StringListEdit::Insert { at: 0, entries: vec![row, second] }]).unwrap();
            std::fs::write(fixture.path("hud_messages.multilingual_unicode_string_list"), tag.write_to_bytes().unwrap()).unwrap();
            let mut app = Baboon::for_test();
            fixture.install(&mut app);
            let key = fixture.open(&mut app, "hud_messages.multilingual_unicode_string_list");
            let ctx = egui::Context::default();
            let list = strings::read_string_list(app.model.kits[0].parsed_tags[&key].tag()).unwrap();
            app.search.find.string_context = Some(std::sync::Arc::new(StringFindContext {
                selected: Default::default(), kit: app.model.active_kit_id(), tag_key: key.clone(), scope: "h2-repro".into(),
                game: Some(GameId::Halo2), definitions_root: None, language: 0,
                languages: list.languages.iter().map(|language| language.name.clone()).collect(), has_ids: true, editor_active: true,
            }));
            app.search.find.query.strings = Some(StringFindOptions { ids: false, ..Default::default() });
            app.search.find.query.text = "&plasma_sword".into();
            app.open_find();
            app.set_find_mode(true, &ctx);
            (app, fixture, ctx, key)
    }


    /// Find & Replace must not change which group a reference names.
    ///
    /// The search replaces text, and the text a reference is replaced *in* is its
    /// formatted form: `path.extension`, where the extension is this game's name
    /// for that group. Campaign Evolved spells its `shdr` group `shader`; Halo 2
    /// spells `shad` that way and Halo 3, ODST, Reach and Halo 4 spell `rmsh` so.
    /// The parser used to settle that question with one table shared by the whole
    /// process — filled from every loaded game's `_meta.json` in folder order,
    /// first write wins, and `halo2_mcc` sorts first. So renaming a shader in a CE
    /// flag wrote Halo 2's `shad` into the tag: a group Halo 2 owns and Campaign
    /// Evolved has never heard of, from an edit that only meant to rename a file
    /// (the audit's WP01a-01).
    #[test]
    fn replacing_text_in_a_reference_keeps_the_group_this_game_gives_that_extension() {
        use crate::app::loose_fixture::{definition, edit_field, group_tag, set_reference};

        let shader = group_tag("haloce_mcc", "shader");
        assert_eq!(
            shader,
            u32::from_be_bytes(*b"shdr"),
            "Campaign Evolved's shader group is `shdr`"
        );
        let mut tag = blam_tags::TagFile::new_classic(
            definition("haloce_mcc", "flag"),
            blam_tags::classic::ClassicEngine::HaloCe,
        )
        .unwrap();
        set_reference(&mut tag, "red flag shader", shader, "shaders\\capture_the_flag");
        let fixture = LooseKit::new("ce-flag-shader-replace", "haloce_mcc");
        fs::write(
            fixture.path("capture_the_flag.flag"),
            tag.write_to_bytes().unwrap(),
        )
        .unwrap();

        let mut app = Baboon::for_test();
        fixture.install(&mut app);
        let key = fixture.open(&mut app, "capture_the_flag.flag");
        let held = |app: &Baboon| {
            let value = app.model.kits[0].parsed_tags[&key]
                .tag()
                .root()
                .field_path("red flag shader")
                .and_then(|field| field.value())
                .expect("the field is there");
            match value {
                blam_tags::TagFieldData::TagReference(reference) => {
                    reference.group_tag_and_name
                }
                other => panic!("the field stopped being a reference: {other:?}"),
            }
        };
        assert_eq!(held(&app), Some((shader, "shaders\\capture_the_flag".into())));

        // What the replace loop works on: the formatted value, which is where the
        // ambiguity lives. `model.names()` is the app-wide index, so the name it
        // prints is CE's `shader` — the same text Halo 2 uses for `shad`.
        let current = format_foundation_scalar_value(
            app.model.names(),
            &app.model.kits[0].parsed_tags[&key]
                .tag()
                .root()
                .field_path("red flag shader")
                .and_then(|field| field.value())
                .unwrap(),
        );
        assert!(
            current.ends_with(".shader"),
            "the reference was not formatted as an extension-typed path: {current}"
        );

        edit_field(&mut app, &key, "red flag shader", &current.replace("capture_the_flag", "wave"));
        assert_eq!(
            held(&app),
            Some((shader, "shaders\\wave".to_owned())),
            "renaming the target changed the group: CE's `shdr` became {:?} — Halo 2's `shad` is {:?}, Halo 3's `rmsh` is {:?}",
            held(&app).map(|(group, _)| group),
            u32::from_be_bytes(*b"shad"),
            u32::from_be_bytes(*b"rmsh"),
        );
    }

    /// The same edit in the other direction: Halo 2's `shader` is `shad`, and the
    /// no-game answer — the curated table, whose entry is the majority one — says
    /// `rmsh`. A reference in a Halo 2 kit has to come back as Halo 2's group
    /// whether or not any other game is loaded.
    #[test]
    fn a_replaced_halo_2_reference_keeps_halos_2_group() {
        use crate::app::loose_fixture::{edit_field, group_tag, set_reference};

        let shader = group_tag("halo2_mcc", "shader");
        assert_eq!(shader, u32::from_be_bytes(*b"shad"), "Halo 2's `shad`");
        let fixture = LooseKit::new("h2-light-shader-replace", "halo2_mcc");
        fixture.write_mcc("effects\\beam", "light", |tag| {
            set_reference(tag, "shader", shader, "effects\\beam")
        });

        let mut app = Baboon::for_test();
        fixture.install(&mut app);
        let key = fixture.open(&mut app, "effects\\beam.light");
        let value = app.model.kits[0].parsed_tags[&key]
            .tag()
            .root()
            .field_path("shader")
            .and_then(|field| field.value())
            .expect("a light has a shader");
        let current = format_foundation_scalar_value(app.model.names(), &value);
        assert!(current.ends_with(".shader"), "{current}");

        edit_field(&mut app, &key, "shader", &current.replace("beam", "lance"));
        let after = app.model.kits[0].parsed_tags[&key]
            .tag()
            .root()
            .field_path("shader")
            .and_then(|field| field.value())
            .unwrap();
        let blam_tags::TagFieldData::TagReference(reference) = &after else {
            panic!("the field stopped being a reference: {after:?}");
        };
        let held = reference.group_tag_and_name.clone();
        let group = held.as_ref().map(|(group, _)| *group);
        assert_eq!(
            held,
            Some((shader, "effects\\lance".to_owned())),
            "a Halo 2 `shader` reference was re-parsed as {group:?}; Halo 3's `rmsh` is {:?}",
            u32::from_be_bytes(*b"rmsh"),
        );
    }

    #[test]
    fn halo2_keyword_replacements_accept_known_names_and_unicode() {
        for (replacement, expected) in [("&plasma_rifle", "\u{E11E}"), ("\u{E11E}", "\u{E11E}"), ("&U+E11E", "\u{E11E}"), ("&U+0123", "\u{0123}")] {
            let (mut app, _fixture, ctx, key) = halo2_keywords_fixture();
            app.search.find.replacement = replacement.into();
            app.run_replace_find(&ctx);
            assert!(!app.search.find.occurrences.is_empty());
            app.replace_find_matches(false, &ctx);
            assert!(app.search.find.replace_status.is_none(), "{replacement}: {:?}", app.search.find.replace_status);
            assert_eq!(app.model.status, "Replaced 1 occurrence.");
            assert_eq!(strings::read_string_list(app.model.kits[0].parsed_tags[&key].tag()).unwrap().entries[0].texts[0].as_deref(), Some(format!("Hold this: {expected}").as_str()));
        }
    }

    #[test]
    fn hud_find_replace_validates_percent_tokens_and_undoes() {
        let fixture=LooseKit::new("hud-replace","haloce_mcc");
        let mut tag=TagFile::new_classic(crate::core::bundled::locate_definitions_root().join("haloce_mcc/hud_message_text.json"),blam_tags::classic::ClassicEngine::HaloCe).unwrap();
        strings::apply_string_list_edits(&mut tag,Some(GameId::HaloCe),&[strings::StringListEdit::Insert {at:0,entries:vec![strings::StringEntry {id:Some("pickup".into()),texts:vec![Some("Hold %{18} %{32}".into())]}]}]).unwrap();
        std::fs::write(fixture.path("messages.hud_message_text"),tag.write_to_bytes().unwrap()).unwrap();
        let mut app=Baboon::for_test(); fixture.install(&mut app); let key=fixture.open(&mut app,"messages.hud_message_text"); let ctx=egui::Context::default();
        app.search.find.string_context=Some(std::sync::Arc::new(StringFindContext {selected:Default::default(),kit:app.model.active_kit_id(),tag_key:key.clone(),scope:"hud-test".into(),game:Some(GameId::HaloCe),definitions_root:None,language:0,languages:vec!["Text".into()],has_ids:true,editor_active:true}));
        app.search.find.query.strings=Some(StringFindOptions {ids:false,..Default::default()}); app.search.find.query.text="%action".into(); app.search.find.replacement="%jump".into();
        app.open_find(); app.set_find_mode(true,&ctx);
        let before=app.model.kits[0].parsed_tags[&key].tag().write_to_bytes().unwrap();
        app.run_replace_find(&ctx); assert_eq!(app.search.find.occurrences.len(),1); app.replace_find_matches(true,&ctx);
        assert_eq!(strings::read_string_list(app.model.kits[0].parsed_tags[&key].tag()).unwrap().entries[0].texts[0].as_deref(),Some("Hold %{22} %{32}"));
        app.undo_current_tag(); assert_eq!(app.model.kits[0].parsed_tags[&key].tag().write_to_bytes().unwrap(),before);
        app.search.find.replacement="%bogus".into(); app.run_replace_find(&ctx); app.replace_find_matches(true,&ctx);
        assert_eq!(app.model.kits[0].parsed_tags[&key].tag().write_to_bytes().unwrap(),before);
        assert!(app.views[app.model.active_kit_id()].edit_buffers.has_changed_prefix(&format!("{key}|")));
    }

    #[test]
    fn invalid_keyword_replacements_remain_visible_as_red_editable_drafts() {
        for replacement in ["&lightsaber", "&U+123"] {
            for all in [false, true] {
                let (mut app, _fixture, ctx, key) = halo2_keywords_fixture();
                ctx.set_fonts(crate::app::ui_kit::foundation_fonts());
                app.search.find.replacement = replacement.into();
                app.run_replace_find(&ctx);
                app.search.find.filter_results = true;
                let before = app.model.kits[0].parsed_tags[&key].tag().write_to_bytes().unwrap();
                app.replace_find_matches(all, &ctx);
                let expected = format!("Hold this: {replacement}");
                assert!(app.search.find.replace_status.is_none(), "invalid notation should become an editable draft");
                let output = rendered_pane_output(&mut app, &ctx, &key, "h2-repro");
                assert!(output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == expected)));
                assert!(output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Rect(rect) if rect.fill == crate::app::ui_kit::invalid_value_fill())), "the affected cell is visibly marked red");
                assert_eq!(app.search.replace_links.last().unwrap().drafts.len(), if all { 2 } else { 1 });
                assert_eq!(app.model.kits[0].parsed_tags[&key].tag().write_to_bytes().unwrap(), before, "invalid text is not committed to the tag");
                assert!(app.views[app.model.active_kit_id()].edit_buffers.has_changed_prefix(&format!("{key}|")));
                app.undo_current_tag();
                app.refresh_find(&ctx);
                assert!(!app.views[app.model.active_kit_id()].edit_buffers.has_changed_prefix(&format!("{key}|")));
                assert!(!app.search.find.replace_needs_refresh());
                app.redo_current_tag();
                app.refresh_find(&ctx);
                assert!(rendered_pane_texts(&mut app, &ctx, &key, "h2-repro").iter().any(|text| text == &expected));
                let commits = app.views[app.model.active_kit_id()].edit_buffers.take_uncommitted(crate::app::editor::DraftFlush::All);
                assert_eq!(commits.len(), if all { 2 } else { 1 });
                assert!(commits.iter().all(|(_, result)| result.is_err()), "invalid drafts cannot be committed");
            }
        }
    }

    #[test]
    fn invalid_replacement_draft_can_be_corrected_before_the_row_is_drawn() {
        let (mut app, _fixture, ctx, key) = halo2_keywords_fixture();
        app.search.find.replacement = "&lightsaber".into();
        app.run_replace_find(&ctx);
        app.replace_find_matches(false, &ctx);
        let buffer_key = format!("{key}|strings|0|0");
        let draft = app.views[app.model.active_kit_id()].edit_buffers.draft_mut_exact(&buffer_key, "Hold this: &plasma_sword");
        draft.text = "Hold this: &plasma_rifle".into();
        assert!(app.commit_drafts(crate::app::editor::DraftFlush::All));
        assert_eq!(strings::read_string_list(app.model.kits[0].parsed_tags[&key].tag()).unwrap().entries[0].texts[0].as_deref(), Some("Hold this: \u{E11E}"));
    }

    #[test]
    fn replacement_history_does_not_discard_subsequent_draft_edits() {
        let (mut app, _fixture, ctx, key) = halo2_keywords_fixture();
        app.search.find.replacement = "&lightsaber".into();
        app.run_replace_find(&ctx);
        app.replace_find_matches(false, &ctx);
        let buffer_key = format!("{key}|strings|0|0");
        let draft = app.views[app.model.active_kit_id()].edit_buffers.draft_mut_exact(&buffer_key, "Hold this: &plasma_sword");
        draft.text = "Hold this: &other_invalid_name".into();
        app.undo_current_tag();
        assert!(app.model.status.text().contains("Finish current edits"));
        assert_eq!(app.views[app.model.active_kit_id()].edit_buffers.draft_mut_exact(&buffer_key, "Hold this: &plasma_sword").text, "Hold this: &other_invalid_name");
    }

    fn locked_fields_fixture(expert: bool) -> (Baboon, LooseKit, egui::Context, String) {
        let fixture = LooseKit::new("replace-locked-fields", "halo3_mcc");
        fixture.write_mcc("model", "render_model", |tag| {
            for field in ["node list checksum", "runtime import info checksum", "don't draw over camera cosine angle"] {
                crate::core::document::apply::apply_field_edit(tag, field, "17").unwrap();
            }
        });
        let mut app = Baboon::for_test();
        fixture.install(&mut app);
        let key = fixture.open(&mut app, "model.render_model");
        app.model.prefs.expert_mode = expert;
        let ctx = egui::Context::default();
        app.open_find();
        app.search.find.query.text = "17".into();
        app.set_find_mode(true, &ctx);
        app.search.find.replacement = "18".into();
        app.run_replace_find(&ctx);
        (app, fixture, ctx, key)
    }

    fn field_text(app: &Baboon, key: &str, path: &str) -> String {
        format_foundation_scalar_value(app.model.names(), &app.model.kits[0].parsed_tags[key].tag().root().field_path(path).unwrap().value().unwrap())
    }

    #[test]
    fn normal_replace_skips_locked_fields_and_reports_counts() {
        let (mut app, _fixture, ctx, key) = locked_fields_fixture(false);
        assert_eq!(app.search.find.occurrences.len(), 2);
        app.replace_find_matches(true, &ctx);
        assert_eq!(field_text(&app, &key, "node list checksum"), "17");
        assert_eq!(field_text(&app, &key, "don't draw over camera cosine angle"), "18");
        let notice = app.dialogs.get::<LockedReplaceNotice>().unwrap();
        assert!(notice.message.contains("1 out of 2"));
        assert!(notice.message.contains("Expert mode is off"));
        ctx.set_fonts(crate::app::ui_kit::foundation_fonts());
        let mut driver = crate::app::loose_fixture::PromptDriver::on(ctx.clone(), 1.0);
        driver.click(&mut app, "OK");
        assert!(app.dialogs.get::<LockedReplaceNotice>().is_none());
        app.undo_current_tag();
        app.refresh_find(&ctx);
        assert_eq!(field_text(&app, &key, "don't draw over camera cosine angle"), "17");
        assert!(!app.search.find.replace_needs_refresh());
    }

    #[test]
    fn expert_replace_confirms_locked_fields_before_mutating() {
        let (mut app, _fixture, ctx, key) = locked_fields_fixture(true);
        let before = app.model.kits[0].parsed_tags[&key].tag().write_to_bytes().unwrap();
        app.replace_find_matches(true, &ctx);
        let confirm = app.dialogs.get::<LockedReplaceConfirm>().unwrap();
        assert_eq!(confirm.approval.locked_fields, 2);
        assert_eq!(confirm.approval.hit_count, 3);
        assert_eq!(app.model.kits[0].parsed_tags[&key].tag().write_to_bytes().unwrap(), before);
        assert!(!app.model.kits[0].parsed_tags[&key].journal.can_undo());
        app.confirm_locked_replace(&ctx);
        for field in ["node list checksum", "runtime import info checksum", "don't draw over camera cosine angle"] {
            assert_eq!(field_text(&app, &key, field), "18");
        }
    }

    /// A tag reading again from disk is not rewritten by Replace.
    #[test]
    fn replace_waits_while_a_matching_tag_reloads() {
        let (mut app, _fixture, ctx, key) = locked_fields_fixture(false);
        let before = app.model.kits[0].parsed_tags[&key].tag().write_to_bytes().unwrap();
        app.model.kits[0].loading_tags.insert(key.clone());
        app.replace_find_matches(true, &ctx);
        assert_eq!(app.model.kits[0].parsed_tags[&key].tag().write_to_bytes().unwrap(), before);
        assert!(!app.model.kits[0].parsed_tags[&key].dirty.is_set());
    }

    /// An index refresh while the confirmation is up changes no open
    /// document, so Confirm still replaces.
    #[test]
    fn an_index_refresh_does_not_refuse_the_locked_confirmation() {
        let (mut app, _fixture, ctx, key) = locked_fields_fixture(true);
        app.replace_find_matches(true, &ctx);
        assert!(app.dialogs.get::<LockedReplaceConfirm>().is_some());
        app.model.kits[0].generation = app.model.kits[0].generation.wrapping_add(1);
        app.confirm_locked_replace(&ctx);
        assert_eq!(field_text(&app, &key, "node list checksum"), "18", "{}", app.model.status);
    }

    #[test]
    fn expert_replace_cancel_and_stale_confirmation_change_nothing() {
        let (mut app, _fixture, ctx, key) = locked_fields_fixture(true);
        let before = app.model.kits[0].parsed_tags[&key].tag().write_to_bytes().unwrap();
        app.replace_find_matches(true, &ctx);
        ctx.set_fonts(crate::app::ui_kit::foundation_fonts());
        let mut driver = crate::app::loose_fixture::PromptDriver::on(ctx.clone(), 1.0);
        driver.click(&mut app, "Cancel");
        assert!(app.dialogs.get::<LockedReplaceConfirm>().is_none());
        assert_eq!(app.model.kits[0].parsed_tags[&key].tag().write_to_bytes().unwrap(), before);
        app.replace_find_matches(true, &ctx);
        app.search.find.replacement = "19".into();
        app.confirm_locked_replace(&ctx);
        assert!(app.model.status.text().contains("changed"));
        assert_eq!(app.model.kits[0].parsed_tags[&key].tag().write_to_bytes().unwrap(), before);
        assert!(!app.model.kits[0].parsed_tags[&key].journal.can_undo());
    }

    /// A single Replace's confirmation is for the match that was current:
    /// once Find steps to another, even in another locked field and with the
    /// same results, Confirm refuses rather than replace a match not shown.
    #[test]
    fn a_single_replace_confirmation_refuses_once_the_current_match_moves() {
        let (mut app, _fixture, ctx, key) = locked_fields_fixture(true);
        let before = app.model.kits[0].parsed_tags[&key].tag().write_to_bytes().unwrap();
        let locked: Vec<usize> = app
            .search
            .find
            .occurrences
            .iter()
            .enumerate()
            .filter(|(_, hit)| !hit.field_path.starts_with("don't draw over camera cosine angle"))
            .map(|(index, _)| index)
            .collect();
        assert_eq!(locked.len(), 2, "two matches are in locked fields");
        app.search.find.active = Some(locked[0]);
        app.replace_find_matches(false, &ctx);
        assert!(app.dialogs.get::<LockedReplaceConfirm>().is_some());
        app.search.find.active = Some(locked[1]);
        app.confirm_locked_replace(&ctx);
        assert!(app.model.status.text().contains("changed"), "{}", app.model.status);
        assert_eq!(app.model.kits[0].parsed_tags[&key].tag().write_to_bytes().unwrap(), before);
    }

    #[test]
    fn invalid_expert_replacement_is_refused_before_confirmation() {
        let (mut app, _fixture, ctx, key) = locked_fields_fixture(true);
        app.search.find.replacement = "invalid number".into();
        let before = app.model.kits[0].parsed_tags[&key].tag().write_to_bytes().unwrap();
        app.replace_find_matches(true, &ctx);
        assert!(app.dialogs.get::<LockedReplaceConfirm>().is_none());
        assert_eq!(app.model.kits[0].parsed_tags[&key].tag().write_to_bytes().unwrap(), before);
    }

    #[test]
    fn explicit_find_keeps_the_last_filter_until_find_runs_again() {
        for replace in [false, true] {
            let fixture = LooseKit::new("manual-find-filter", "halo3_mcc");
            fixture.write_mcc("tag", "damage_effect", |tag| {
                crate::core::document::apply::apply_field_edit(tag, "stun time", "17").unwrap();
            });
            let mut app = Baboon::for_test();
            fixture.install(&mut app);
            let key = fixture.open(&mut app, "tag.damage_effect");
            let ctx = egui::Context::default();
            ctx.set_fonts(crate::app::ui_kit::foundation_fonts());
            app.open_find();
            app.search.find.query.text = "17".into();
            if replace { app.set_find_mode(true, &ctx); }
            else { app.search.find.query.within = FindWithin::AllTags; }
            app.apply_search_command(SearchCommand::FindRunSelection, &ctx);
            app.search.find.filter_results = true;
            let visible = |app: &mut Baboon| rendered_pane_texts(app, &ctx, &key, "test").iter().any(|text| text == "stun time");
            assert!(visible(&mut app));
            for text in ["nothing", "", "18"] {
                let mut query = app.search.find.query();
                query.text = text.into();
                app.apply_search_command(SearchCommand::FindChanged(query), &ctx);
                assert!(visible(&mut app), "typing must not change the applied filter");
            }
            app.apply_search_command(SearchCommand::FindRunSelection, &ctx);
            assert!(!visible(&mut app), "Find applies the pending query to the filter");
        }
    }

    #[test]
    fn manual_string_filter_waits_for_find_after_typing() {
        let (mut app, _fixture, ctx, key) = strings_fixture("manual-string-filter");
        ctx.set_fonts(crate::app::ui_kit::foundation_fonts());
        app.search.find.query.text = "a a".into();
        app.run_replace_find(&ctx);
        app.search.find.filter_results = true;
        app.refresh_find(&ctx);
        let visible = |app: &mut Baboon| rendered_pane_texts(app, &ctx, &key, "replace-test").iter().any(|text| text == "first");
        assert!(visible(&mut app));
        let mut query = app.search.find.query();
        query.text = "français".into();
        app.apply_search_command(SearchCommand::FindChanged(query), &ctx);
        assert!(visible(&mut app));
        assert_eq!(ctx.data(|data| data.get_temp::<Arc<FindRenderSnapshot>>(find_render_snapshot_id())).unwrap().query, "a a");
        app.run_replace_find(&ctx);
        assert!(!visible(&mut app));
    }

    fn hit(text: &str, range: std::ops::Range<usize>) -> FindOccurrence {
        FindOccurrence {
            tag_key: "test".into(),
            field_path: "field".into(),
            kind: FindTargetKind::Value,
            text: text.into(),
            range,
        }
    }

    fn rendered_pane_output(app: &mut Baboon, ctx: &egui::Context, key: &str, scope: &str) -> egui::FullOutput {
        let entry = app.model.kits[0].source.as_ref().unwrap().all_entries.iter()
            .find(|entry| entry.key == key).unwrap().clone();
        
        crate::app::run_ui_test(ctx, egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0))),
            ..Default::default()
        }, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                crate::app::editor::draw_tag_pane(&cx!(app, ctx), ui, crate::app::editor::PaneTag { kit_index: 0, entry: &entry, scope }, false,
                    crate::app::editor::PaneInputs {
                        find: &app.search.find, field_nav: app.references.field_nav.as_ref(), audio: &app.audio,
                        def_docs: None, ce_sound: None, live_preview: None,
                    }, &mut app.views[app.model.active_kit_id()], &mut app.editor);
            });
        })
    }

    fn rendered_pane_texts(app: &mut Baboon, ctx: &egui::Context, key: &str, scope: &str) -> Vec<String> {
        rendered_pane_output(app, ctx, key, scope).shapes.iter().filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
            _ => None,
        }).collect()
    }

    #[test]
    fn replacements_use_original_unicode_ranges_and_literal_text() {
        let text = "é a a";
        assert_eq!(
            replace_ranges(text, &[hit(text, 3..4), hit(text, 5..6)], "aa").unwrap(),
            "é aa aa"
        );
        assert_eq!(
            replace_ranges(text, &[hit(text, 3..4)], "$1\\n").unwrap(),
            "é $1\\n a"
        );
        assert_eq!(
            replace_ranges(text, &[hit(text, 3..4), hit(text, 5..6)], "").unwrap(),
            "é  "
        );
        assert!(replace_ranges(text, &[hit(text, 1..2)], "x").is_err());
    }

    #[test]
    fn index_refresh_preserves_captured_replace_matches_and_filter() {
        let (mut app, fixture, ctx, key) = strings_fixture("replace-index-refresh");
        app.run_replace_find(&ctx);
        app.search.find.active = Some(1);
        app.search.find.filter_results = true;
        let hits = app.search.find.occurrences.clone();
        assert_eq!(hits.len(), 3);
        let document_id = app.model.kits[0].parsed_tags[&key].id;
        fixture.write_mcc("unrelated", "damage_effect", |_| {});
        let entries = crate::core::source::scan_folder_subtree_entries(&fixture.root, std::path::Path::new(""), &fixture.names()).unwrap();
        app.apply_entry_index_refresh(0, crate::core::source::EntryIndexRefresh {
            entries, changed: true, added: 1, updated: 0, removed: 0,
            touched: Vec::new(), removed_keys: Vec::new(), touched_dependencies: Vec::new(), errors: Vec::new(),
        }, &ctx.clone());
        assert_eq!(app.model.kits[0].parsed_tags[&key].id, document_id, "the searched document is unchanged");
        app.refresh_find(&ctx);
        assert_eq!(*app.search.find.occurrences, hits, "index refresh must not clear captured matches");
        assert_eq!(app.search.find.active, Some(1));
        assert!(app.search.find.filter_results);
        assert!(!app.search.find.replace_needs_refresh());
        app.search.find.replacement = "fixed".into();
        app.replace_find_matches(false, &ctx);
        let list = strings::read_string_list(app.model.kits[0].parsed_tags[&key].tag()).unwrap();
        assert_eq!(list.entries[0].texts[0].as_deref(), Some("a fixed"));
    }

    #[test]
    fn index_refresh_preserves_open_tag_field_replace_results() {
        let fixture = LooseKit::new("replace-fields-index-refresh", "halo3_mcc");
        for path in ["a", "b"] {
            fixture.write_mcc(path, "damage_effect", |tag| {
                crate::core::document::apply::apply_field_edit(tag, "stun time", "17").unwrap();
            });
        }
        let mut app = Baboon::for_test();
        fixture.install(&mut app);
        fixture.open(&mut app, "a.damage_effect");
        fixture.open(&mut app, "b.damage_effect");
        let ctx = egui::Context::default();
        app.open_find();
        app.search.find.query.within = FindWithin::OpenTags;
        app.search.find.query.text = "17".into();
        app.set_find_mode(true, &ctx);
        app.run_replace_find(&ctx);
        app.search.find.active = Some(1);
        app.search.find.filter_results = true;
        let hits = app.search.find.occurrences.clone();
        assert_eq!(hits.len(), 2);
        fixture.write_mcc("unrelated", "damage_effect", |_| {});
        let entries = crate::core::source::scan_folder_subtree_entries(&fixture.root, std::path::Path::new(""), &fixture.names()).unwrap();
        app.apply_entry_index_refresh(0, crate::core::source::EntryIndexRefresh {
            entries, changed: true, added: 1, updated: 0, removed: 0,
            touched: Vec::new(), removed_keys: Vec::new(), touched_dependencies: Vec::new(), errors: Vec::new(),
        }, &ctx.clone());
        app.refresh_find(&ctx);
        assert_eq!(*app.search.find.occurrences, hits);
        assert_eq!(app.search.find.active, Some(1));
        assert!(app.search.find.filter_results && !app.search.find.replace_needs_refresh());
        app.search.find.replacement = "18".into();
        app.replace_find_matches(false, &ctx);
        assert_eq!(app.model.status, "Replaced 1 occurrence.");
        assert!(app.search.find.replace_status.is_none());
    }

    #[test]
    fn reloading_a_captured_document_still_invalidates_replace_results() {
        let (mut app, _fixture, ctx, key) = strings_fixture("replace-reloaded-document");
        app.run_replace_find(&ctx);
        assert!(!app.search.find.occurrences.is_empty());
        let bytes = app.model.kits[0].parsed_tags[&key].tag().write_to_bytes().unwrap();
        let reloaded = app.parse_replace_tag(0, &key, &bytes).unwrap();
        app.model.kits[0].parsed_tags.insert(key, TagDocument::clean(reloaded));
        app.refresh_find(&ctx);
        assert!(app.search.find.occurrences.is_empty());
        assert!(app.search.find.replace_needs_refresh());
    }

    fn strings_fixture(name: &str) -> (Baboon, LooseKit, egui::Context, String) {
        let fixture = LooseKit::new(name, "halo3_mcc");
        fixture.write_mcc("ui/strings", "multilingual_unicode_string_list", |tag| {
            strings::apply_string_list_edits(
                tag,
                Some(GameId::Halo3),
                &[StringListEdit::Insert {
                    at: 0,
                    entries: vec![
                        strings::StringEntry {
                            id: Some("first".into()),
                            texts: vec![Some("a a".into()), Some("a français".into())],
                        },
                        strings::StringEntry {
                            id: Some("a".into()),
                            texts: vec![Some("a".into()), Some("a".into())],
                        },
                    ],
                }],
            )
            .unwrap();
        });
        let mut app = Baboon::for_test();
        fixture.install(&mut app);
        let key = fixture.open(&mut app, "ui/strings.multilingual_unicode_string_list");
        let ctx = egui::Context::default();
        app.search.find.string_context = Some(std::sync::Arc::new(StringFindContext {
            selected: [0].into_iter().collect(),
            kit: app.model.active_kit_id(),
            tag_key: key.clone(),
            scope: "replace-test".into(),
            game: Some(GameId::Halo3),
            definitions_root: None,
            language: 0,
            languages: vec!["English".into(), "French".into()],
            has_ids: true,
            editor_active: true,
        }));
        app.search.find.query.strings = Some(StringFindOptions {
            ids: false,
            ..Default::default()
        });
        app.search.find.query.text = "a".into();
        app.open_find();
        app.set_find_mode(true, &ctx);
        (app, fixture, ctx, key)
    }

    #[test]
    fn string_replace_all_converts_unicode_preserves_languages_and_undoes() {
        let (mut app, _fixture, ctx, key) = strings_fixture("replace-unicode");
        let before = app.model.kits[0].parsed_tags[&key]
            .tag()
            .write_to_bytes()
            .unwrap();
        app.search.find.replacement = "&U+00E9".into();
        app.run_replace_find(&ctx);
        app.replace_find_matches(true, &ctx);
        assert_eq!(
            app.model.status,
            "Replaced 3 occurrences."
        );
        let list = strings::read_string_list(app.model.kits[0].parsed_tags[&key].tag()).unwrap();
        assert_eq!(list.entries[0].texts[0].as_deref(), Some("é é"));
        assert_eq!(list.entries[0].texts[1].as_deref(), Some("a français"));
        app.undo_current_tag();
        assert_eq!(
            app.model.kits[0].parsed_tags[&key]
                .tag()
                .write_to_bytes()
                .unwrap(),
            before
        );
        app.redo_current_tag();
        assert_eq!(
            strings::read_string_list(app.model.kits[0].parsed_tags[&key].tag())
                .unwrap()
                .entries[0]
                .texts[0]
                .as_deref(),
            Some("é é")
        );
    }

    #[test]
    fn invalid_id_aborts_all_replacements_and_creates_no_history() {
        let (mut app, _fixture, ctx, key) = strings_fixture("replace-invalid-id");
        let before = app.model.kits[0].parsed_tags[&key]
            .tag()
            .write_to_bytes()
            .unwrap();
        app.search.find.query.strings.as_mut().unwrap().ids = true;
        app.search.find.replacement.clear();
        app.run_replace_find(&ctx);
        app.replace_find_matches(true, &ctx);
        assert!(
            app.model.status.text().contains("ID cannot be empty"),
            "{}",
            app.model.status
        );
        let notice = app.dialogs.get::<LockedReplaceNotice>().expect("replacement failures require acknowledgment");
        assert_eq!(notice.title, "Replacement Could Not Be Completed");
        assert!(notice.message.contains("ID cannot be empty"));
        ctx.set_fonts(crate::app::ui_kit::foundation_fonts());
        let mut driver = crate::app::loose_fixture::PromptDriver::on(ctx.clone(), 1.0);
        driver.click(&mut app, "OK");
        assert!(app.dialogs.get::<LockedReplaceNotice>().is_none());
        assert_eq!(
            app.model.kits[0].parsed_tags[&key]
                .tag()
                .write_to_bytes()
                .unwrap(),
            before
        );
        assert!(!app.model.kits[0].parsed_tags[&key].journal.can_undo());
    }

    #[test]
    fn opening_replace_defaults_to_multiple_selected_string_rows() {
        for count in [0, 1, 2] {
            let (mut app, _fixture, ctx, key) = strings_fixture("replace-selection-default");
            let mut context = StringFindContext::clone(app.search.find.string_context.as_ref().unwrap());
            context.selected = (0..count).collect();
            publish_string_find_context(&ctx, &key, context);
            app.search.find.close();
            app.search.find.query.strings = None;
            app.search.find.string_context = None;
            app.apply_app_action(crate::app::shell::AppAction::OpenReplace, &ctx);
            assert!(app.search.find.open && app.search.find.replace_mode);
            assert_eq!(app.search.find.query.strings.as_ref().unwrap().selected_rows, count > 1);
            assert!(app.search.find.replace_needs_refresh(), "opening still waits for Find");
        }
    }

    #[test]
    fn reopening_replace_uses_the_latest_multiple_selection_without_losing_results() {
        let (mut app, _fixture, ctx, key) = strings_fixture("replace-reopen-selection");
        app.run_replace_find(&ctx);
        app.search.find.filter_results = true;
        let look_in = app.search.find.find_look_in;
        let mut context = StringFindContext::clone(app.search.find.string_context.as_ref().unwrap());
        context.selected = [0, 1].into_iter().collect();
        publish_string_find_context(&ctx, &key, context);
        app.apply_app_action(crate::app::shell::AppAction::OpenReplace, &ctx);
        assert!(app.search.find.query.strings.as_ref().unwrap().selected_rows);
        assert!(app.search.find.filter_results && !app.search.find.replace_needs_refresh());
        assert_eq!(app.search.find.occurrences.len(), 3);
        assert_eq!(app.search.find.find_look_in, look_in);
    }

    #[test]
    fn switching_to_replace_narrows_carried_results_to_multiple_selected_rows() {
        use crate::core::document::{apply::{DeferredOps, UndoStep}, ops::StringListOp};
        let (mut app, _fixture, ctx, key) = strings_fixture("replace-selection-carry");
        app.apply_doc_ops(0, &key, "Add outside row", DeferredOps {
            string_list_ops: vec![StringListOp { game: Some(GameId::Halo3),
                edit: StringListEdit::Insert { at: 2, entries: vec![strings::StringEntry {
                    id: Some("outside".into()), texts: vec![Some("a".into())],
                }] } }], ..Default::default()
        }, UndoStep::Own);
        app.set_find_mode(false, &ctx);
        let mut context = StringFindContext::clone(app.search.find.string_context.as_ref().unwrap());
        context.selected = [0, 1].into_iter().collect();
        publish_string_find_context(&ctx, &key, context);
        app.refresh_find(&ctx);
        assert_eq!(app.search.find.occurrences.len(), 4);
        app.search.find.active = Some(3);
        app.search.find.filter_results = true;
        app.set_find_mode(true, &ctx);
        assert!(app.search.find.query.strings.as_ref().unwrap().selected_rows);
        assert_eq!(app.search.find.occurrences.len(), 3);
        assert!(app.search.find.occurrences.iter().all(|hit| hit.kind.string_row().unwrap() < 2));
        assert!(app.search.find.filter_results && !app.search.find.replace_needs_refresh());
        app.search.find.replacement = "selected".into();
        app.replace_find_matches(true, &ctx);
        let list = strings::read_string_list(app.model.kits[0].parsed_tags[&key].tag()).unwrap();
        assert_eq!(list.entries[0].texts[0].as_deref(), Some("selected selected"));
        assert_eq!(list.entries[1].texts[0].as_deref(), Some("selected"));
        assert_eq!(list.entries[2].texts[0].as_deref(), Some("a"));
    }

    #[test]
    fn selected_rows_replace_requires_find_and_excludes_other_rows() {
        let (mut app, _fixture, ctx, key) = strings_fixture("replace-selected");
        app.search.find.query.strings.as_mut().unwrap().selected_rows = true;
        app.search.find.replacement = "aa".into();
        app.replace_find_matches(true, &ctx);
        assert!(app.model.status.text().contains("Press Find"));
        app.run_replace_find(&ctx);
        app.replace_find_matches(true, &ctx);
        let list = strings::read_string_list(app.model.kits[0].parsed_tags[&key].tag()).unwrap();
        assert_eq!(list.entries[0].texts[0].as_deref(), Some("aa aa"));
        assert_eq!(list.entries[1].texts[0].as_deref(), Some("a"));
        assert_eq!(
            app.model.status,
            "Replaced 2 occurrences."
        );
    }

    #[test]
    fn replace_current_advances_past_inserted_matches() {
        let (mut app, _fixture, ctx, key) = strings_fixture("replace-advance");
        app.search.find.replacement = "aa".into();
        app.run_replace_find(&ctx);
        app.replace_find_matches(false, &ctx);
        let active = app.search.find.active_occurrence().unwrap();
        assert_eq!(
            active.kind,
            FindTargetKind::StringText {
                index: 0,
                language: 0
            }
        );
        assert_eq!(active.range, 3..4);
        assert_eq!(
            strings::read_string_list(app.model.kits[0].parsed_tags[&key].tag())
                .unwrap()
                .entries[0]
                .texts[0]
                .as_deref(),
            Some("aa a")
        );
        app.replace_find_matches(false, &ctx);
        assert_eq!(app.search.find.active_occurrence().unwrap().kind, FindTargetKind::StringText { index: 1, language: 0 });
        app.replace_find_matches(false, &ctx);
        assert!(app.search.find.occurrences.is_empty(), "inserted matches must not re-enter this replacement pass");
        let list = strings::read_string_list(app.model.kits[0].parsed_tags[&key].tag()).unwrap();
        assert_eq!(list.entries[0].texts[0].as_deref(), Some("aa aa"));
        assert_eq!(list.entries[1].texts[0].as_deref(), Some("aa"));
        app.apply_search_command(SearchCommand::FindRunSelection, &ctx);
        assert_eq!(app.search.find.occurrences.len(), 6, "an explicit new Find includes inserted text");
    }

    /// Find in Replace mode walks a tag too large for a frame over several
    /// frames, as Find's own search does, and captures the results for
    /// replacing only once the walk is done.
    #[test]
    fn replace_find_walks_a_large_tag_over_frames_and_captures_at_the_end() {
        let fixture = LooseKit::new("replace-sliced", "halo3_mcc");
        fixture.write_mcc("level", "scenario", |_| {});
        let mut app = Baboon::for_test();
        fixture.install(&mut app);
        fixture.open(&mut app, "level.scenario");
        let ctx = egui::Context::default();
        // Stopping at every chance: too large for a frame, on any machine.
        app.search.find.tuning.slice = Some(std::time::Duration::ZERO);
        app.open_find();
        app.search.find.query.text = "0".into();
        app.set_find_mode(true, &ctx);

        app.run_replace_find(&ctx);
        assert!(app.search.find.replace_run.is_none(), "nothing captured in the press's frame");
        assert!(app.search.find.busy(), "the search goes on over the next frames");
        let mut frames = 0;
        while app.search.find.replace_pending.is_some() {
            frames += 1;
            assert!(frames < 5_000, "the search moves forward");
            app.refresh_find(&ctx);
        }

        assert!(frames > 0);
        let run = app.search.find.replace_run.as_ref().expect("captured once the walk finished");
        assert!(!run.matching_cells.is_empty());
        assert!(!app.search.find.occurrences.is_empty());
        assert!(!app.search.find.progress.capped, "a Replace pass holds every match");
        assert!(!app.search.find.replace_needs_refresh());
    }

    #[test]
    fn switching_modes_restores_targets_but_keeps_current_scope() {
        let mut app = Baboon::for_test();
        let ctx = egui::Context::default();
        let original = app.search.find.query.look_in;
        app.search.find.query.within = FindWithin::AllTags;
        app.set_find_mode(true, &ctx);
        assert_eq!(app.search.find.query.within, FindWithin::CurrentTag);
        assert!(
            !app.search.find.query.look_in.field_names
                && app.search.find.query.look_in.field_values
                && !app.search.find.query.look_in.blocks
        );
        app.set_find_mode(false, &ctx);
        assert_eq!(app.search.find.query.within, FindWithin::CurrentTag);
        assert_eq!(app.search.find.query.look_in, original);
    }

    #[test]
    fn replaced_field_stays_visible_in_filtered_pane_until_find_runs_again() {
        let fixture = LooseKit::new("replace-filtered-pane", "halo3_mcc");
        fixture.write_mcc("model", "damage_effect", |tag| {
            crate::core::document::apply::apply_field_edit(tag, "stun time", "17").unwrap();
        });
        let mut app = Baboon::for_test();
        fixture.install(&mut app);
        let key = fixture.open(&mut app, "model.damage_effect");
        let ctx = egui::Context::default();
        ctx.set_global_style(crate::app::ui_kit::foundation_style());
        ctx.set_fonts(crate::app::ui_kit::foundation_fonts());
        app.open_find();
        app.search.find.query.text = "17".into();
        app.set_find_mode(true, &ctx);
        app.search.find.replacement = "18".into();
        app.run_replace_find(&ctx);
        app.search.find.filter_results = true;
        let draw = |app: &mut Baboon| {
            rendered_pane_texts(app, &ctx, &key, "test").iter().any(|text| text == "stun time")
        };
        assert!(draw(&mut app), "matching field is visible before replacement");
        app.replace_find_matches(true, &ctx);
        app.refresh_find(&ctx);
        assert!(draw(&mut app), "replaced field must remain visible until Find is pressed again");
        app.undo_current_tag();
        app.refresh_find(&ctx);
        assert!(app.search.find.filter_results, "Undo must keep Filter Results active");
        assert!(!app.search.find.replace_needs_refresh());
        assert_eq!(app.search.find.occurrences.len(), 1);
        assert!(draw(&mut app), "the captured field stays visible through Undo");
        app.redo_current_tag();
        app.refresh_find(&ctx);
        assert!(app.search.find.filter_results, "Redo must keep Filter Results active");
        assert!(draw(&mut app), "the captured field stays visible through Redo");
        app.run_replace_find(&ctx);
        assert!(!draw(&mut app), "Find refreshes the filter to the remaining matches");
    }

    #[test]
    fn replaced_string_stays_visible_in_filtered_pane_until_find_runs_again() {
        let (mut app, _fixture, ctx, key) = strings_fixture("replace-filtered-string-pane");
        ctx.set_global_style(crate::app::ui_kit::foundation_style());
        ctx.set_fonts(crate::app::ui_kit::foundation_fonts());
        app.search.find.query.text = "a a".into();
        app.search.find.replacement = "gone".into();
        app.run_replace_find(&ctx);
        app.search.find.filter_results = true;
        let draw = |app: &mut Baboon| rendered_pane_texts(app, &ctx, &key, "replace-test");
        assert!(draw(&mut app).iter().any(|text| text == "first"));
        app.replace_find_matches(true, &ctx);
        app.refresh_find(&ctx);
        let texts = draw(&mut app);
        assert!(texts.iter().any(|text| text == "first"), "replaced string row stays visible");
        assert!(texts.iter().any(|text| text == "gone"), "the visible row shows its new text");
        app.undo_current_tag();
        app.refresh_find(&ctx);
        assert!(app.search.find.filter_results, "Undo keeps the string filter active");
        assert!(draw(&mut app).iter().any(|text| text == "a a"));
        app.redo_current_tag();
        app.refresh_find(&ctx);
        assert!(app.search.find.filter_results, "Redo keeps the string filter active");
        assert!(draw(&mut app).iter().any(|text| text == "gone"));
        app.run_replace_find(&ctx);
        assert!(!draw(&mut app).iter().any(|text| text == "first"));
    }

    #[test]
    fn undo_restores_replaceable_matches_without_rerunning_find() {
        for all in [false, true] {
            let (mut app, _fixture, ctx, _) = strings_fixture("replace-undo-repeat");
            app.search.find.replacement = "aa".into();
            app.run_replace_find(&ctx);
            app.search.find.filter_results = true;
            let hits = app.search.find.occurrences.clone();
            let active = app.search.find.active;
            for _ in 0..3 {
                app.replace_find_matches(all, &ctx);
                assert_eq!(app.search.replace_links.len(), 1, "discarded Redo releases its match history");
                let replaced_hits = app.search.find.occurrences.clone();
                app.undo_current_tag();
                app.refresh_find(&ctx);
                assert!(!app.search.find.replace_needs_refresh(), "Undo re-enables Replace");
                assert_eq!(*app.search.find.occurrences, hits);
                assert_eq!(app.search.find.active, active);
                assert!(app.search.find.filter_results);
                app.redo_current_tag();
                app.refresh_find(&ctx);
                assert!(!app.search.find.replace_needs_refresh());
                assert_eq!(*app.search.find.occurrences, replaced_hits);
                app.undo_current_tag();
                app.refresh_find(&ctx);
                assert_eq!(*app.search.find.occurrences, hits);
            }
        }
    }

    #[test]
    fn undo_and_redo_move_the_row_highlight_with_the_restored_active_match() {
        let fixture = LooseKit::new("replace-history-row-highlight", "halo3_mcc");
        for path in ["a", "b"] {
            fixture.write_mcc(path, "damage_effect", |tag| {
                crate::core::document::apply::apply_field_edit(tag, "stun time", "17").unwrap();
            });
        }
        let mut app = Baboon::for_test();
        fixture.install(&mut app);
        fixture.open(&mut app, "a.damage_effect");
        fixture.open(&mut app, "b.damage_effect");
        let ctx = egui::Context::default();
        app.open_find();
        app.search.find.query.within = FindWithin::OpenTags;
        app.search.find.query.text = "17".into();
        app.set_find_mode(true, &ctx);
        app.search.find.replacement = "18".into();
        app.run_replace_find(&ctx);
        let first = app.search.find.active_occurrence().unwrap().clone();
        app.replace_find_matches(false, &ctx);
        let next = app.search.find.active_occurrence().unwrap().clone();
        assert_ne!(first.tag_key, next.tag_key);
        // Undo acts on the document that owns the replacement, while Find's
        // row navigation is still pointing at the next result.
        app.model.kits[0].selected_key = Some(first.tag_key.clone());
        app.undo_current_tag();
        app.refresh_find(&ctx);
        assert_eq!(app.search.find.active_occurrence(), Some(&first));
        let nav = app.references.field_nav.as_ref().unwrap();
        assert_eq!(nav.tag_key, first.tag_key, "yellow row highlight follows Undo's active match");
        assert_eq!(nav.field_path, first.field_path);
        app.redo_current_tag();
        app.refresh_find(&ctx);
        assert_eq!(app.search.find.active_occurrence(), Some(&next));
        let nav = app.references.field_nav.as_ref().unwrap();
        assert_eq!(nav.tag_key, next.tag_key, "yellow row highlight follows Redo's active match");
        assert_eq!(nav.field_path, next.field_path);
    }

    #[test]
    fn undoing_an_older_replacement_in_another_tag_does_not_restore_stale_matches() {
        let fixture = LooseKit::new("replace-history-out-of-order", "halo3_mcc");
        for path in ["a", "b"] {
            fixture.write_mcc(path, "damage_effect", |tag| {
                crate::core::document::apply::apply_field_edit(tag, "stun time", "17").unwrap();
            });
        }
        let mut app = Baboon::for_test();
        fixture.install(&mut app);
        fixture.open(&mut app, "a.damage_effect");
        fixture.open(&mut app, "b.damage_effect");
        let ctx = egui::Context::default();
        app.open_find();
        app.search.find.query.within = FindWithin::OpenTags;
        app.search.find.query.text = "17".into();
        app.set_find_mode(true, &ctx);
        app.search.find.replacement = "18".into();
        app.run_replace_find(&ctx);
        let first_key = app.search.find.active_occurrence().unwrap().tag_key.clone();
        app.replace_find_matches(false, &ctx);
        app.replace_find_matches(false, &ctx);
        assert!(app.search.find.occurrences.is_empty());
        app.model.kits[0].selected_key = Some(first_key);
        app.undo_current_tag();
        app.refresh_find(&ctx);
        assert!(app.search.find.replace_needs_refresh());
        assert!(app.search.find.occurrences.is_empty(), "the other tag still contains its replacement");
    }

    #[test]
    fn undo_does_not_restore_replace_matches_from_an_obsolete_search() {
        for new_search in [false, true] {
            let (mut app, _fixture, ctx, key) = strings_fixture("replace-history-obsolete");
            app.search.find.replacement = "gone".into();
            app.run_replace_find(&ctx);
            app.replace_find_matches(true, &ctx);
            if new_search {
                app.run_replace_find(&ctx);
                assert!(app.search.find.occurrences.is_empty());
            } else {
                use crate::core::document::apply::{DeferredOps, UndoStep};
                use crate::core::document::ops::StringListOp;
                app.apply_doc_ops(0, &key, "Edit", DeferredOps {
                    string_list_ops: vec![StringListOp { game: Some(GameId::Halo3),
                        edit: StringListEdit::SetText { index: 0, language: 0, text: "unrelated".into() } }],
                    ..Default::default()
                }, UndoStep::Own);
                app.refresh_find(&ctx);
                app.undo_current_tag();
                app.refresh_find(&ctx);
            }
            app.undo_current_tag();
            app.refresh_find(&ctx);
            if !new_search {
                assert!(app.search.find.replace_needs_refresh(), "unrelated edits require Find");
            }
            assert!(app.search.find.occurrences.iter().all(|hit| hit.range.is_empty()));
        }
    }

    #[test]
    fn undoing_string_id_replacement_preserves_captured_row_identity() {
        let (mut app, _fixture, ctx, key) = strings_fixture("replace-id-filter-history");
        ctx.set_fonts(crate::app::ui_kit::foundation_fonts());
        app.search.find.query.text = "first".into();
        let options = app.search.find.query.strings.as_mut().unwrap();
        options.ids = true;
        options.text = false;
        app.search.find.replacement = "renamed".into();
        app.run_replace_find(&ctx);
        app.search.find.filter_results = true;
        let cells = app.search.find.replace_run.as_ref().unwrap().matching_cells.clone();
        app.replace_find_matches(false, &ctx);
        app.undo_current_tag();
        app.refresh_find(&ctx);
        assert!(app.search.find.filter_results);
        assert_eq!(app.search.find.replace_run.as_ref().unwrap().matching_cells, cells);
        assert!(!app.search.find.replace_needs_refresh());
        assert!(rendered_pane_texts(&mut app, &ctx, &key, "replace-test").iter().any(|text| text == "first"));
        app.redo_current_tag();
        app.refresh_find(&ctx);
        assert!(app.search.find.filter_results);
        assert_eq!(app.search.find.replace_run.as_ref().unwrap().matching_cells, cells);
        assert!(rendered_pane_texts(&mut app, &ctx, &key, "replace-test").iter().any(|text| text == "renamed"));
    }

    #[test]
    fn replace_waits_for_find_and_retains_filtered_rows_until_reload() {
        let (mut app, _fixture, ctx, key) = strings_fixture("replace-capture");
        app.search.find.replacement = "gone".into();
        app.refresh_find(&ctx);
        assert!(app.search.find.occurrences.is_empty(), "Current Tag Replace waits for Find");
        app.replace_find_matches(true, &ctx);
        assert!(app.model.status.text().contains("Press Find"));
        app.run_replace_find(&ctx);
        assert_eq!(app.search.find.occurrences.len(), 3);
        app.search.find.filter_results = true;
        let cells = app.search.find.replace_run.as_ref().unwrap().matching_cells.clone();
        app.replace_find_matches(true, &ctx);
        app.refresh_find(&ctx);
        assert!(app.search.find.occurrences.is_empty());
        let snapshot = ctx.data(|data| data.get_temp::<std::sync::Arc<FindRenderSnapshot>>(find_render_snapshot_id())).unwrap();
        assert!(snapshot.filter_results);
        assert_eq!(snapshot.matching_cells, cells, "replaced rows remain visible");
        assert!(snapshot.matching_cells.contains(&key, "", FindTargetKind::StringText { index: 0, language: 0 }));
        app.run_replace_find(&ctx);
        assert!(app.search.find.replace_run.as_ref().unwrap().matching_cells.is_empty(), "only Find reloads membership");
    }

    #[test]
    fn replace_query_edits_wait_and_replacement_text_preserves_the_capture() {
        let (mut app, _fixture, ctx, _key) = strings_fixture("replace-query-capture");
        app.run_replace_find(&ctx);
        let hits = app.search.find.occurrences.clone();
        app.apply_search_command(SearchCommand::ReplacementChanged("aa".into()), &ctx);
        app.refresh_find(&ctx);
        assert_eq!(*app.search.find.occurrences, hits);
        let mut query = app.search.find.query();
        query.text = "français".into();
        app.apply_search_command(SearchCommand::FindChanged(query), &ctx);
        app.refresh_find(&ctx);
        assert!(app.search.find.occurrences.is_empty());
        assert!(app.search.find.replace_needs_refresh());
    }

    #[test]
    fn switching_from_find_carries_string_results_active_match_and_filter() {
        let (mut app, _fixture, ctx, key) = strings_fixture("replace-carry-current");
        app.set_find_mode(false, &ctx);
        assert_eq!(app.search.find.occurrences.len(), 3);
        app.search.find.active = Some(2);
        app.search.find.filter_results = true;
        let hits = app.search.find.occurrences.clone();
        app.set_find_mode(true, &ctx);
        assert_eq!(*app.search.find.occurrences, hits);
        assert_eq!(app.search.find.active, Some(2));
        assert!(app.search.find.filter_results);
        assert!(!app.search.find.replace_needs_refresh());
        app.search.find.replacement = "carried".into();
        app.replace_find_matches(false, &ctx);
        let list = strings::read_string_list(app.model.kits[0].parsed_tags[&key].tag()).unwrap();
        assert_eq!(list.entries[1].texts[0].as_deref(), Some("carried"));
        assert_eq!(list.entries[0].texts[0].as_deref(), Some("a a"));
    }

    #[test]
    fn switching_from_selected_rows_find_reuses_the_executed_capture() {
        let (mut app, _fixture, ctx, key) = strings_fixture("replace-carry-selected");
        app.set_find_mode(false, &ctx);
        app.search.find.query.strings.as_mut().unwrap().selected_rows = true;
        app.run_selected_string_find(&ctx);
        app.search.find.active = Some(1);
        let hits = app.search.find.occurrences.clone();
        app.set_find_mode(true, &ctx);
        assert_eq!(*app.search.find.occurrences, hits);
        assert_eq!(app.search.find.active, Some(1));
        assert!(!app.search.find.replace_needs_refresh());
        app.search.find.replacement = "carried".into();
        app.replace_find_matches(true, &ctx);
        let list = strings::read_string_list(app.model.kits[0].parsed_tags[&key].tag()).unwrap();
        assert_eq!(list.entries[0].texts[0].as_deref(), Some("carried carried"));
        assert_eq!(list.entries[1].texts[0].as_deref(), Some("a"));
    }

    #[test]
    fn changing_from_all_tags_to_replace_does_not_carry_results() {
        let (mut app, _fixture, ctx, _key) = strings_fixture("replace-carry-all-tags");
        app.set_find_mode(false, &ctx);
        assert!(!app.search.find.occurrences.is_empty());
        app.search.find.query.within = FindWithin::AllTags;
        app.set_find_mode(true, &ctx);
        assert_eq!(app.search.find.query.within, FindWithin::CurrentTag);
        assert!(app.search.find.occurrences.is_empty());
        assert!(app.search.find.replace_needs_refresh());
    }

    #[test]
    fn switching_from_field_find_carries_values_but_not_label_only_results() {
        let fixture = LooseKit::new("replace-carry-fields", "halo3_mcc");
        fixture.write_mcc("a", "damage_effect", |tag| {
            crate::core::document::apply::apply_field_edit(tag, "stun time", "17").unwrap();
        });
        let mut app = Baboon::for_test();
        fixture.install(&mut app);
        let key = fixture.open(&mut app, "a.damage_effect");
        let ctx = egui::Context::default();
        app.open_find();
        app.search.find.query.text = "17".into();
        app.refresh_find(&ctx);
        let hits = app.search.find.occurrences.clone();
        assert_eq!(hits.len(), 1);
        app.search.find.filter_results = true;
        app.set_find_mode(true, &ctx);
        assert_eq!(*app.search.find.occurrences, hits);
        assert!(app.search.find.filter_results && !app.search.find.replace_needs_refresh());
        app.search.find.replacement = "18".into();
        app.replace_find_matches(true, &ctx);
        let doc = &app.model.kits[0].parsed_tags[&key];
        assert_eq!(format_foundation_scalar_value(app.model.names(), &doc.tag().root().field_path("stun time").unwrap().value().unwrap()), "18");
        app.set_find_mode(false, &ctx);
        let mut query = app.search.find.query();
        query.text = "stun".into();
        query.look_in = FindLookIn { field_names: true, field_values: false, blocks: false };
        app.apply_search_command(SearchCommand::FindChanged(query), &ctx);
        assert!(!app.search.find.occurrences.is_empty());
        assert!(app.search.find.occurrences.iter().all(|hit| hit.kind == FindTargetKind::Label));
        app.set_find_mode(true, &ctx);
        assert!(app.search.find.occurrences.is_empty());
        assert!(app.search.find.replace_needs_refresh());
    }

    #[test]
    fn editing_a_captured_string_keeps_it_visible_and_requires_find_before_replacing() {
        use crate::core::document::apply::{DeferredOps, UndoStep};
        use crate::core::document::ops::StringListOp;
        let (mut app, _fixture, ctx, key) = strings_fixture("replace-edited-capture");
        app.run_replace_find(&ctx);
        app.search.find.filter_results = true;
        app.apply_doc_ops(0, &key, "Edit", DeferredOps {
            string_list_ops: vec![StringListOp { game: Some(GameId::Halo3),
                edit: StringListEdit::SetText { index: 0, language: 0, text: "gone".into() } }],
            ..Default::default()
        }, UndoStep::Own);
        app.refresh_find(&ctx);
        let snapshot = ctx.data(|data| data.get_temp::<std::sync::Arc<FindRenderSnapshot>>(find_render_snapshot_id())).unwrap();
        let cell = FindTargetKind::StringText { index: 0, language: 0 };
        assert!(snapshot.filter_results && snapshot.matching_cells.contains(&key, "", cell));
        assert!(app.search.find.replace_needs_refresh());
        app.replace_find_matches(true, &ctx);
        assert!(app.model.status.text().contains("Press Find"));
        app.run_replace_find(&ctx);
        assert!(!app.search.find.replace_run.as_ref().unwrap().matching_cells.contains(&key, "", cell));
        assert_eq!(app.search.find.occurrences.len(), 1);
    }

    #[test]
    fn replace_current_advances_using_converted_unicode_length() {
        let (mut app, _fixture, ctx, _key) = strings_fixture("replace-unicode-advance");
        app.search.find.replacement = "&U+00E9".into();
        app.run_replace_find(&ctx);
        app.replace_find_matches(false, &ctx);
        let active = app.search.find.active_occurrence().unwrap();
        assert_eq!(
            active.kind,
            FindTargetKind::StringText {
                index: 0,
                language: 0
            }
        );
        assert_eq!(active.range, 3..4);
    }

    #[test]
    fn all_tags_waits_for_find_and_query_changes_cancel_the_search() {
        let fixture = LooseKit::new("manual-all-tags", "halo3_mcc");
        fixture.write_mcc("a", "damage_effect", |_| {});
        let mut app = Baboon::for_test();
        fixture.install(&mut app);
        let ctx = egui::Context::default();
        app.open_find();
        let mut query = app.search.find.query();
        query.text = "stun".into();
        query.within = FindWithin::AllTags;
        app.apply_search_command(SearchCommand::FindChanged(query.clone()), &ctx);
        assert!(!app.search.find.progress.searching);
        assert!(!app.model.kits[0].scanning_entries);
        assert!(app.search.find.occurrences.is_empty());
        app.apply_search_command(SearchCommand::FindRunSelection, &ctx);
        assert!(app.search.find.all_requested);
        assert!(app.search.find.progress.searching);
        let request = app.search.find.all_request_id;
        query.text = "checksum".into();
        app.apply_search_command(SearchCommand::FindChanged(query), &ctx);
        assert!(!app.search.find.all_requested);
        assert!(!app.search.find.progress.searching);
        assert!(app.search.find.all_request_id > request);
        assert!(app.search.find.occurrences.is_empty());
    }

    #[test]
    fn replace_across_open_tags_is_one_coordinated_undo_and_redo() {
        let fixture = LooseKit::new("replace-open-tags", "halo3_mcc");
        for path in ["a", "b", "closed"] {
            fixture.write_mcc(path, "damage_effect", |tag| {
                crate::core::document::apply::apply_field_edit(tag, "stun time", "17")
                    .unwrap()
            });
        }
        let mut app = Baboon::for_test();
        fixture.install(&mut app);
        let a = fixture.open(&mut app, "a.damage_effect");
        let b = fixture.open(&mut app, "b.damage_effect");
        let ctx = egui::Context::default();
        app.open_find();
        app.search.find.query.within = FindWithin::OpenTags;
        app.search.find.query.text = "17".into();
        app.set_find_mode(true, &ctx);
        app.search.find.replacement = "18".into();
        assert!(app.search.find.occurrences.is_empty(), "Open Tags Replace waits for Find");
        app.run_replace_find(&ctx);
        app.search.find.filter_results = true;
        let captured = app.search.find.replace_run.as_ref().unwrap().matching_cells.clone();
        let bytes = |app: &Baboon, key: &str| {
            app.model.kits[0].parsed_tags[key]
                .tag()
                .write_to_bytes()
                .unwrap()
        };
        let before = [bytes(&app, &a), bytes(&app, &b)];
        app.replace_find_matches(true, &ctx);
        assert_eq!(
            app.model.status,
            "Replaced 2 occurrences."
        );
        let after = [bytes(&app, &a), bytes(&app, &b)];
        assert_ne!(after, before);
        app.refresh_find(&ctx);
        let snapshot = ctx.data(|data| data.get_temp::<std::sync::Arc<FindRenderSnapshot>>(find_render_snapshot_id())).unwrap();
        assert!(snapshot.filter_results);
        assert_eq!(snapshot.matching_cells, captured, "replaced fields remain in Filter Results");
        assert!(app.search.find.occurrences.is_empty());
        assert_eq!(
            std::fs::read(fixture.path("a.damage_effect")).unwrap(),
            before[0]
        );
        app.undo_current_tag();
        assert_eq!([bytes(&app, &a), bytes(&app, &b)], before);
        app.refresh_find(&ctx);
        assert!(app.search.find.filter_results, "linked Undo preserves the filter");
        assert_eq!(app.search.find.replace_run.as_ref().unwrap().matching_cells, captured);
        assert!(!app.search.find.replace_needs_refresh());
        assert_eq!(app.search.find.occurrences.len(), 2);
        app.redo_current_tag();
        assert_eq!([bytes(&app, &a), bytes(&app, &b)], after);
        app.refresh_find(&ctx);
        assert!(app.search.find.filter_results, "linked Redo preserves the filter");
    }
}
