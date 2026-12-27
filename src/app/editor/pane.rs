//! The single tag-editor pane: header, per-tag bars, the schema-driven editor, and edit application.
//! It owns one document's presentation and deferred-op application; layout of panes and source I/O belong elsewhere.

use blam_tags::render_method::Halo2ShaderParameterType;

use super::*;
use crate::app::editor::shader::grid_forms::has_shader_grid;
use crate::app::model_preview::load::live::LiveDraft;
use crate::app::model_preview::state::PreviewHelp;
use crate::core::document::LayoutStamp;
use crate::core::source::ce_audio::CeSounds;
use crate::app::shell::frame::pane_header::PANE_HEADER_ACTION_GAP;
use crate::app::shell::frame::pane_header::PANE_HEADER_BOTTOM_SPACE;
use crate::app::shell::frame::pane_header::pane_header_breadcrumbs;
use crate::app::shell::frame::pane_header::PANE_HEADER_ICON_TEXT_GAP;
use crate::app::shell::frame::pane_header::pane_header_path_parts;
use crate::app::shell::frame::pane_header::PANE_HEADER_ICON_SIZE;
use crate::app::shell::frame::pane_header::pane_header_inline_left_width;
use crate::app::shell::frame::pane_header::PANE_HEADER_COMMON_ACTIONS_WIDTH;
use crate::app::shell::frame::pane_header::PANE_HEADER_SECTION_GAP;

pub(in crate::app) const TAG_HEADER_KEYWORDS_INLINE_BREAKPOINT: f32 = 1160.0;
const TAG_HEADER_ACTIONS_SINGLE_ROW_BREAKPOINT: f32 = 1180.0;
const TAG_HEADER_DYNAMIC_ACTIONS_WIDTH: f32 = 285.0;
const BITMAP_HEADER_ACTIONS_WIDTH: f32 = 225.0;

/// What a tag pane reads beyond the model and its kit's view: Find's state,
/// for the filter it may apply; the field a reference jump is heading for;
/// the sound player; and the docs and Wwise binding the caller resolved for
/// this tag, which fill caches and so are resolved before the draw.
#[derive(Clone)]
pub(in crate::app) struct PaneInputs<'a> {
    pub(in crate::app) find: &'a FindDialogState,
    pub(in crate::app) field_nav: Option<&'a FieldNav>,
    pub(in crate::app) audio: &'a audio::AudioState,
    pub(in crate::app) def_docs: Option<std::sync::Arc<DefDocs>>,
    pub(in crate::app) ce_sound: Option<Arc<crate::core::source::ce_audio::CeSoundBinding>>,
    /// Drawn by a Model Preview's Material Editor, for the preview of this
    /// tag: the page takes the height it needs and has no tabs of its own.
    pub(in crate::app) live_preview: Option<String>,
    /// Drawn by a HUD Preview's Details card: only the picked widget's
    /// fields of this HUD definition.
    pub(in crate::app) hud_details: Option<crate::app::model_preview::hud::HudDetailsTarget>,
}

/// What a tag pane hands on once it has drawn: its edits, and a jump Find's
/// filter asked for.
pub(in crate::app) struct PaneDrawn {
    kit: KitId,
    key: String,
    /// Whether the ops will change the document: the kit is writable and
    /// there are some.
    mutated: bool,
    ops: DeferredOps,
    find_filter_block_jump: Option<String>,
    row_command: Option<string_row_clipboard::RowCommand>,
}

impl Baboon {
    /// Apply what a tag pane collected while it drew, returning whether that
    /// changed anything the next frame draws. A pane sends this every frame,
    /// so a frame of looking at the tag must come back false or it draws
    /// the next one for nothing.
    pub(in crate::app) fn apply_pane_drawn(&mut self, drawn: PaneDrawn, ctx: &egui::Context) -> bool {
        let PaneDrawn {
            kit,
            key,
            mutated,
            ops,
            find_filter_block_jump,
            mut row_command,
        } = drawn;
        let Some(kit_index) = self.model.kit_index(kit) else {
            return false;
        };
        // An edit the kit refuses changes the status line, so any op counts.
        let mut changed = !ops.is_empty();
        // Applying them opens the undo window, or closes it on a frame with
        // none, which is why a pane sends this every frame.
        if row_command.as_ref().is_some_and(|command| command.revision.is_some_and(|revision| self.model.kits[kit_index].parsed_tags.get(&key).is_none_or(|doc| doc.id != command.document.id || doc.dirty.revision() != revision))) {
            row_command = None;
            self.model.info("The string list changed. Select the destination and paste again.");
        }
        // One tag can be drawn by several panes in a pass (split tiles, a
        // popped-out window, the Material Editor card), and each sends its
        // own batch. The idle pane's empty batch must not split the busy
        // pane's drag into one undo step per frame, whichever order the two
        // arrive in.
        let window_id = pane_undo_window_id(kit, &key);
        let pass = crate::app::ui_kit::frame_pass(ctx);
        let mut window: PaneUndoWindow = ctx.data(|data| data.get_temp(window_id)).unwrap_or_default();
        let skip = if let Some(doc) = self.model.kits[kit_index].parsed_tags.get_mut(&key) {
            window.before_batch(&mut doc.journal, pass, ops.is_empty())
        } else {
            false
        };
        ctx.data_mut(|data| data.insert_temp(window_id, window));
        if !skip {
            self.apply_doc_ops(kit_index, &key, "Edit", ops, UndoStep::Coalesce);
        }
        if let Some(command) = &mut row_command {
            command.revision = self.model.kits[kit_index].parsed_tags.get(&key).map(|doc| doc.dirty.revision());
        }
        if let Some(command) = row_command {
            self.apply_string_row_command(command, ctx);
            changed = true;
        }
        if find_filter_block_jump.is_some() {
            // Preserve find_filter_applied until the next render so disabling
            // the filter produces the normal one-shot restore-defaults pass.
            self.search.find.filter_results = false;
        }
        // These ops are applied *after* the pane has been drawn, so the frame
        // on screen still shows the tag as it was before the edit. egui only
        // redraws when new input arrives, so nothing here is guaranteed to be
        // visible until something else happens to wake the UI -- an added
        // block element missing from that block's own instance selector, for
        // one.
        changed |= mutated;
        if let Some(block_path) = find_filter_block_jump {
            // The pane's own workspace: side by side, it need not be active.
            self.navigate_to_field_in(ctx, kit, &key, &block_path);
            ctx.data_mut(|data| data.insert_temp(jump_target_id(&key), block_path));
            changed = true;
        }
        // An edit just applied may name a template or option the grid does
        // not have yet.
        self.ensure_grid_forms(kit_index, &key, ctx);
        // What the rows and windows hold beyond the document as it is now.
        self.tell_drafts(kit_index, ctx);
        // The menus and lists its rows asked for and nobody has made yet.
        self.make_wanted_menus(kit_index);
        // A preview's work starts only after the pane has drawn its shell, so
        // switching tabs can reach the screen before a load begins. Starting
        // it puts the preview into a waiting state that has to be drawn.
        changed |= self.request_preview_work(kit_index, &key, ctx);
        changed
    }

    /// Bring what the previews draw of `kit_index`'s unfinished edits in line
    /// with its changed rows and its open color and function windows. Asked
    /// once per drawn pane and by those windows; says nothing while nothing
    /// changed.
    pub(super) fn tell_drafts(&mut self, kit_index: usize, ctx: &egui::Context) {
        // A picker another one replaced never says that the color it showed
        // in a function window is gone.
        let shown_by = self
            .dialogs
            .get::<FunctionPopupWindow>()
            .and_then(|window| window.popup.as_ref()?.tentative_from);
        if let Some(from) = shown_by
            && !self.dialogs.any::<ColorPopupWindow>(|window| window.live == Some(from))
            && let Some(popup) = self.dialogs.get_mut::<FunctionPopupWindow>().and_then(|window| window.popup.as_mut())
        {
            popup.set_tentative_color(None);
        }
        let open: Vec<u64> = self
            .dialogs
            .get::<ColorPopupWindow>()
            .and_then(|window| window.live)
            .into_iter()
            .chain(self.dialogs.get::<FunctionPopupWindow>().and_then(|window| window.live))
            .collect();

        // Popups are shared across workspaces. Replacing one from another
        // workspace must withdraw its draft even if its own pane is hidden.
        for index in 0..self.model.kits.len() {
            let kit = &self.model.kits[index];
            let content = |key: &str| kit.parsed_tags.get(key).map(TagDocument::content_stamp);
            let drafts = self.views[kit.id].edit_buffers.unsent_windows(&open, content);
            for UnsentDraft { tag_key, session, opened_at, ops } in drafts {
                self.send_draft(index, &tag_key, session, opened_at, ops, ctx);
            }
        }
        let kit = &self.model.kits[kit_index];
        let content = |key: &str| kit.parsed_tags.get(key).map(TagDocument::content_stamp);
        let drafts = &mut self.views[kit.id].edit_buffers;
        let mut unsent = Vec::new();
        for tag_key in drafts.drafted_tags() {
            let Some((session, ops)) = drafts.unsent(&tag_key, content(&tag_key)) else {
                continue;
            };
            let ops = ops.and_then(|ops| without_references(kit.parsed_tags.get(&tag_key)?.tag(), ops));
            unsent.push(UnsentDraft { tag_key, session, opened_at: None, ops });
        }
        for UnsentDraft { tag_key, session, opened_at, ops } in unsent {
            self.send_draft(kit_index, &tag_key, session, opened_at, ops, ctx);
        }
    }

    /// Give the previews what an unfinished edit of the tag at `tag_key` would
    /// write now, laid over the open document; `None` takes back what
    /// `session` gave them. Edits addressed by a layout the tag no longer has
    /// (`opened_at`) are taken back too, as OK would refuse them.
    pub(in crate::app) fn send_draft(
        &mut self,
        kit_index: usize,
        tag_key: &str,
        session: u64,
        opened_at: Option<LayoutStamp>,
        ops: Option<Arc<DeferredOps>>,
        ctx: &egui::Context,
    ) {
        let kit = &self.model.kits[kit_index];
        let fits = opened_at
            .is_none_or(|opened_at| kit.parsed_tags.get(tag_key).is_some_and(|doc| doc.layout_stamp() == opened_at));
        let draft = ops.filter(|_| fits).and_then(|ops| {
            let tags = &kit.source.as_ref()?.tags;
            Some((crate::core::source::store::tag_key(tags, kit.entry_for_key(tag_key)?), ops))
        });
        let told = draft.as_ref().map(|(tag, _)| tag.clone());
        // The tag it was given for: a renamed or deleted one has no entry to
        // find it by any more.
        let before = self.views[kit.id].edit_buffers.note_told(session, told.clone());
        if let Some(tag) = before.filter(|before| told.as_ref() != Some(before)) {
            self.previews_draft(&LiveDraft { tag, session, ops: None }, ctx);
        }
        if let Some((tag, ops)) = draft {
            self.previews_draft(&LiveDraft { tag, session, ops: Some(ops) }, ctx);
        }
    }
}

/// `ops` but for the references among them, for the previews while a text is
/// typed: half a path names no tag, and each key pressed would look for
/// another missing one. `None` if nothing else is left.
fn without_references(tag: &TagFile, ops: Arc<DeferredOps>) -> Option<Arc<DeferredOps>> {
    let is_reference = |edit: &PendingFieldEdit| {
        tag.root().field_path(&edit.path).is_some_and(|field| field.field_type() == TagFieldType::TagReference)
    };
    // A parameter the shader does not have yet is made with its bitmap.
    let makes_bitmap = |op: &ShaderParamOp| op.initial_fields.iter().any(|field| field.field == "bitmap");
    let names_bitmap = |op: &H2ShaderParamOp| {
        matches!(op, H2ShaderParamOp::EditTemplateBackedValue { parameter_type: Halo2ShaderParameterType::Bitmap, .. })
    };
    if !(ops.pending.iter().any(is_reference)
        || ops.shader_param_ops.iter().any(makes_bitmap)
        || ops.h2_shader_param_ops.iter().any(names_bitmap))
    {
        return Some(ops);
    }
    let mut ops = Arc::unwrap_or_clone(ops);
    ops.pending.retain(|edit| !is_reference(edit));
    ops.shader_param_ops.retain(|op| !makes_bitmap(op));
    ops.h2_shader_param_ops.retain(|op| !names_bitmap(op));
    (!ops.is_empty()).then(|| Arc::new(ops))
}

/// Where a tag's undo window stands across the panes drawing it this pass.
#[derive(Clone, Copy, Default, Debug)]
struct PaneUndoWindow {
    /// The last pass in which some pane sent this tag edits.
    ops_pass: Option<u64>,
    /// The pass in which an idle pane closed an open window, and the
    /// journal's revision when it did.
    closed: Option<(u64, u64)>,
}

impl PaneUndoWindow {
    /// Settle the window before one pane's batch is applied, returning
    /// whether to skip applying it. An empty batch after another pane's
    /// edits this pass is skipped, so it does not close their window. An
    /// edit batch after an idle pane closed the window this pass reopens
    /// it, when nothing has touched the journal since.
    fn before_batch(&mut self, journal: &mut crate::core::document::journal::EditJournal, pass: u64, empty: bool) -> bool {
        if empty {
            if self.ops_pass == Some(pass) {
                return true;
            }
            if journal.is_coalescing() {
                self.closed = Some((pass, journal.revision()));
            }
            return false;
        }
        if self.closed == Some((pass, journal.revision())) && self.ops_pass.is_some_and(|last| last + 1 >= pass) {
            journal.resume_edit_window();
        }
        self.closed = None;
        self.ops_pass = Some(pass);
        false
    }
}

fn pane_undo_window_id(kit: KitId, key: &str) -> egui::Id {
    egui::Id::unique(("pane_undo_window", kit, key))
}

/// The layout stamp a colour picker opened this frame holds. The stamp was
/// read before this frame's edits are applied. A string list colour picker
/// opened on a cell with typed text sends that text to the tag in the same
/// frame, so its OK lands on it; applying that text moves the stamp by one,
/// and the picker holds the stamp it will find. Only when the frame's edits
/// are nothing but string text: anything else may really move a row.
/// `text_write` says the picker writes a string list colour into a kit that
/// accepts edits.
pub(super) fn colour_popup_layout_stamp(stamp: LayoutStamp, ops: &DeferredOps, text_write: bool) -> LayoutStamp {
    let only_string_text = !ops.string_list_ops.is_empty()
        && ops.string_list_ops.iter().all(|op| matches!(op.edit, blam_tags::string_list::StringListEdit::SetText { .. }))
        && ops.block_ops.is_empty()
        && ops.shader_ops.is_empty()
        && ops.shader_param_ops.is_empty()
        && ops.h2_shader_param_ops.is_empty()
        && ops.model_variant_ops.is_empty();
    if text_write && only_string_text {
        LayoutStamp { document: stamp.document, revision: stamp.revision.wrapping_add(1) }
    } else {
        stamp
    }
}

/// Renders one open tag as a self-contained pane.
///
/// This is the only place a tag document is rendered. Every layout that
/// shows a tag — the docked editor, a popped-out window, and (later) each
/// tile in a split — calls this with a distinct `scope`, which salts every
/// widget id underneath (see [`FieldEditContext::widget_id`]) so the same
/// tag shown twice keeps independent scroll/focus/collapse state while
/// sharing one underlying [`TagDocument`].
///
/// The document is read where it lies in the model: the editor collects
/// what the user does as deferred ops rather than editing it in place, and
/// those, with everything else the pane collected, go out as one
/// [`EditorCommand::PaneDrawn`] every frame the tag is loaded — an empty
/// one too, since applying no ops is what closes the undo coalescing
/// window. A caller that renders a chrome row of its own (a dock button, a
/// tile tab bar) draws it before calling.
pub(in crate::app) fn draw_tag_pane(
    cx: &Ctx,
    ui: &mut Ui,
    tag: PaneTag<'_>,
    show_keyword_bar: bool,
    inputs: PaneInputs,
    view: &mut KitView,
    editor: &mut EditorFeature,
) {
    let PaneTag { kit_index, entry, scope } = tag;
    let ctx = cx.egui;
    if ctx.input(|input| input.key_pressed(egui::Key::Escape)) && string_row_clipboard::escape_dismisses(ctx) { string_row_clipboard::dismiss(ctx); }
    let kit_read_only = cx.model.editing_kit_is_read_only(kit_index);
    // The header's tag menu reads its own kit's facts, not the last
    // browser's drawn.
    let menu_context = crate::app::browser::TagMenuContext::for_kit(
        ctx,
        cx.model,
        kit_index,
        std::sync::Arc::clone(&view.browser.deletable_keys),
        inputs.audio.language.as_deref(),
    );
    let diff = tag_layout_diff(cx, kit_index, entry, &mut view.caches.layout_checks);
    draw_responsive_tag_header(cx, ui, kit_index, entry, show_keyword_bar, &menu_context, diff.as_ref());
    disk_banner::draw_disk_banner(cx, ui, kit_index, entry);
    if kit_read_only {
        ui.label(
            RichText::new("Read-Only Editing Kit")
                .small()
                .color(subtle_dark()),
        );
    }
    draw_tag_body(cx, ui, PaneTag { kit_index, entry, scope }, inputs, view, editor);
}

/// The tag a pane draws: its kit's index, its browser entry, and the pane's
/// scope, which stamps the pane's widget ids and popups.
#[derive(Clone, Copy)]
pub(in crate::app) struct PaneTag<'a> {
    pub(in crate::app) kit_index: usize,
    pub(in crate::app) entry: &'a TagEntry,
    pub(in crate::app) scope: &'a str,
}

/// The body of a tag pane: everything under its header, as
/// [`draw_tag_pane`] describes. A window that shows a tag of its own (the
/// Model Preview's Material Editor, for a shader) draws this under a header
/// of its own, with a `scope` of its own, so the document is drawn, edited
/// and undone exactly as in its tab, and its popups are stamped the same way.
pub(in crate::app) fn draw_tag_body(
    cx: &Ctx,
    ui: &mut Ui,
    pane: PaneTag<'_>,
    inputs: PaneInputs,
    view: &mut KitView,
    editor: &mut EditorFeature,
) {
    let PaneTag { kit_index, entry, scope } = pane;
    let ctx = cx.egui;
    let key = entry.key.clone();
    let window_inputs = inputs.clone();
    let hud_message_usage = if entry.group_tag == blam_tags::string_list::HUD_GROUP {
        view.caches.menus.shown_hud_usage(ctx, &key)
    } else {
        hud_messages::HudMessageUsage::Unknown
    };
    let kit_read_only = cx.model.editing_kit_is_read_only(kit_index);

    let supports_field_search = supports_field_search(
        entry,
        &bundled_group_hierarchy(
            cx.model.kits[kit_index]
                .source
                .as_ref()
                .and_then(|source| source.game),
        ),
    );

    // Filled by the field renderers, which open these by assigning them.
    let mut outputs = EditOutputs::default();
    let PaneInputs {
        find,
        field_nav,
        audio,
        def_docs,
        ce_sound,
        live_preview,
        hud_details,
    } = inputs;
    let bitmap_preview_view = cx.model.prefs.bitmap_preview_view;
    // One set of viewport settings for every pane, as the bitmap view's are:
    // a copy goes in, and a change made in this pane is written back.
    let mut viewport = cx.model.prefs.viewport;

    let Some(doc) = cx.model.kits[kit_index].parsed_tags.get(&key) else {
        if cx.model.kits[kit_index].loading_tags.contains(&key) {
            ui.label("Loading tag data...");
        } else {
            ui.label("Select the tag again to load it.");
        }
        return;
    };
    let game = cx.model.kits[kit_index].source.as_ref().and_then(|source| source.game);
    // A grid is loaded with its tag. One of a document that came another way
    // (restored, pasted, new) is still on its way: no field tree in its place.
    let grid = view.caches.grids.get(&key);
    if grid.is_none() && cx.model.kits[kit_index].source.is_some() && has_shader_grid(entry.group_tag, game) {
        ui.label("Loading tag data...");
        cx.send(EditorCommand::PaneDrawn(Box::new(PaneDrawn {
            kit: cx.model.kits[kit_index].id,
            key,
            mutated: false,
            ops: DeferredOps::default(),
            find_filter_block_jump: None,
            row_command: None,
        })));
        return;
    }
    // Recorded on any popup this draw opens; see `ColorPopupWindow::opened_at`.
    let layout_stamp = doc.layout_stamp();
    if let Some((report, game)) = tag_layout_diff(cx, kit_index, entry, &mut view.caches.layout_checks) {
        let (_, title) = pane_header_path_parts(&entry.display_path);
        let kit = &cx.model.kits[kit_index];
        if let Some(definitions_root) = layout_definitions_root(kit) {
            let preview = FieldPreview {
                tag: doc.tag(),
                names: &kit.names,
                group_tag: entry.group_tag,
                definitions_root,
                docs: def_docs.as_deref(),
                expert_mode: cx.model.prefs.expert_mode,
                game,
            };
            draw_layout_diff_window(ctx, kit.id, &key, &title, &report, game, &preview);
        }
    }

    let filter_run = find.filter_run.as_ref().filter(|run| find.explicit_find() && run.kit == cx.model.kits[kit_index].id);
    let current_query = find.query();
    let filter_query = filter_run.map_or(&current_query, |run| &run.query);
    let filter_in_scope = match filter_query.within {
        FindWithin::CurrentTag => {
            filter_run.and_then(|run| run.selected_tag.as_deref())
                .or(cx.model.kits[kit_index].selected_key.as_deref()) == Some(key.as_str())
        }
        FindWithin::OpenTags | FindWithin::AllTags => {
            cx.model.kits[kit_index].open_tabs.contains(&key)
        }
    };
    let apply_find_filter = supports_field_search
        && filter_query.strings.is_none()
        && find.open
        && find.filter_results
        && (!find.explicit_find() || filter_run.is_some())
        && !filter_query.text.is_empty()
        && !filter_query.look_in.is_empty()
        && filter_in_scope;
    let field_filter = if apply_find_filter {
        let captured_cells = filter_run.map(|run| run.cells.clone());
        // The matches are part of it: the grids they found are kept showing.
        let grid_matches = find.occurrences.are_for(cx.model.kits[kit_index].id).then_some(&find.occurrences);
        let signature = format!(
            "{}|{:?}|{}|{}|{:?}|{:?}",
            filter_query.text,
            filter_query.look_in,
            filter_query.match_case,
            filter_query.whole_word,
            doc.content_stamp(),
            grid_matches.map(|hits| hits.generation()),
        );
        let cached = view.find_filter_applied.get_mut(&key).and_then(|applied| {
            // This pane now holds collapse states the filter forced, to
            // restore once it stops applying.
            if !applied.panes.contains(scope) {
                applied.panes.insert(scope.to_owned());
            }
            let same = applied.signature == signature && match (&applied.captured_cells, &captured_cells) {
                (Some(old), Some(new)) => std::sync::Arc::ptr_eq(old, new),
                (None, None) => true,
                _ => false,
            };
            same.then(|| applied.filter.clone())
        });
        let filter = cached.unwrap_or_else(|| {
            let mut filter = if let Some(cells) = &captured_cells {
                captured_find_field_filter(cells, &key)
            } else { compute_find_field_filter(
                doc.tag(),
                // This pane's kit's names, not the active kit's: a reference
                // reads with its own game's group extensions.
                &cx.model.kits[kit_index].names,
                def_docs.as_deref(),
                &filter_query.text,
                filter_query.look_in,
                filter_query.match_case,
                filter_query.whole_word,
            ) };
            if let Some(hits) = grid_matches {
                show_find_grid_matches(&mut filter, hits, &key);
            }
            let filter = std::sync::Arc::new(filter);
            // The panes that drew the old filter still hold what it forced.
            let mut panes = view.find_filter_applied.remove(&key).map(|old| old.panes).unwrap_or_default();
            panes.insert(scope.to_owned());
            view.find_filter_applied.insert(
                key.clone(),
                AppliedFindFilter {
                    signature,
                    filter: filter.clone(),
                    captured_cells,
                    panes,
                },
            );
            filter
        });
        Some(FieldFilterAction::Apply(filter))
    } else {
        take_find_filter_restore(&mut view.find_filter_applied, &key, scope)
            .then_some(FieldFilterAction::RestoreDefaults)
    };

    // Where the sound player's keyboard shortcuts act: the focused tab.
    let sound_has_focus = cx.model.active == kit_index
        && cx.model.kits[kit_index].selected_key.as_deref() == Some(key.as_str());
    let kit = &cx.model.kits[kit_index];
    let kit_id = kit.id;
    // The page's reader, with the edits it shows; its previews' jobs take a
    // copy along.
    let drafts = view.caches.model_previews.get(&key).map(|tab| tab.changes.drafts()).unwrap_or_default();
    let tags = cx.model.page_tags(kit_index, &key, drafts);
    let source = kit.source.as_ref();
    let names = &kit.names;

    let mut ops = DeferredOps::default();
    // What the shader and material grids open. They write a popup
    // directly rather than through `edit_context`, so they get their own
    // sinks here instead of the shared popups: written straight into
    // those, nothing recorded which kit they came from, and confirming
    // one applied to whichever kit had last opened a popup.
    let mut grid_color_popup = None;
    let mut grid_function_popup = None;
    let no_forms = GridForms::default();
    // What the fields ask of other features, collected here and sent once
    // the pane has drawn.
    let mut status = cx.model.status.clone();
    let mut sound_queue = std::collections::VecDeque::new();
    crate::app::ui_kit::pane_layouts::load_once(ui.ctx(), &cx.model.prefs.preview_layouts);

    // Taken rather than read: it is a one-shot, and egui remembers the
    // state each container lands in, so forcing it for a single frame is
    // what makes it stick.
    let expand_all = take_pending_expand(&mut view.pending_expand, &key, scope);
    let sound_volume = audio.volume();
    let sound_speed = audio.speed();
    let sound_owner = crate::app::audio::SoundOwner {
        kit: kit_id,
        key: key.clone(),
    };
    let sound_playback = audio.playback(Some(&sound_owner));
    crate::app::editor::sound_player_drawing(ui.ctx());
    // A status line from another tab's sound is that tab's business.
    let sound_status_shown = audio.status_is_for(&sound_owner);
    let sound_looping = audio.looping();
    let sound_preview = audio.preview_for(&sound_owner).cloned();
    let expert_mode = cx.model.prefs.expert_mode;
    let ce_sounds = source.and_then(|source| CeSounds::of(&source.source));
    let kit_layout = source.and_then(LoadedSourceData::kit_layout);
    // Drafts the rows below touch are stamped as drawn this pass; the sweep
    // after the UI commits the changed ones that weren't.
    view.edit_buffers.begin_pass(crate::app::ui_kit::frame_pass(ui.ctx()));
    // Rows out of view are skipped. While a text box or popup of the pane has
    // focus, the rows drawn the frame before are drawn again (a row scrolled
    // away mid-edit would end the edit). None are skipped while a jump is heading
    // for a field (it has to be drawn to be scrolled to), or on the frame that
    // expands or collapses everything. While Find filters, rows are skipped
    // too, by heights measured under that filter: drawing every match of
    // "name" in a scenario took 30,000 allocations a frame.
    let filtering = matches!(field_filter, Some(FieldFilterAction::Apply(_)));
    // A jump needs every row only until it has scrolled to its field, which
    // takes the target; the glow that follows (2.5 s, renewed by each Find
    // keystroke) is drawn where the field already is.
    // Asked by key, so the waiting target is not copied out every frame
    // only to see that it is there.
    let has_jump_target = |id: egui::Id| {
        ui.ctx().data(|data| data.get_temp_raw(egui::util::id_type_map::RawKey::new::<String>(id)).is_some())
    };
    let navigating = (field_nav.is_some_and(|nav| nav.kit == kit_id && nav.tag_key == key)
        && has_jump_target(field_jump_target_id(&key)))
        || has_jump_target(parent_block_jump_id(scope, &key));
    let editing = pane_has_focus(ui);
    let row_heights = view.row_heights.entry(format!("{scope}\u{1f}{key}")).or_default();
    row_heights.begin(
        RowHeightsBasis {
            layout: layout_stamp,
            width: ui.available_width(),
            pixels_per_point: ui.ctx().pixels_per_point(),
            expert_mode,
            filtering,
            filter: match &field_filter {
                Some(FieldFilterAction::Apply(filter)) => std::sync::Arc::as_ptr(filter) as usize,
                _ => 0,
            },
        },
        !(navigating || expand_all.is_some()),
    );
    if editing {
        row_heights.keep_drawn_rows();
    }
    let open_documents = source.and_then(|source| match &source.source {
        TagSource::LooseFolder { root, .. } => Some(OpenDocuments {
            documents: &cx.model.kits[kit_index].parsed_tags,
            root: root.as_path(),
        }),
        _ => None,
    });
    // Block-index targets are loaded once for the whole draw. When they fail
    // to load, every block-index field falls back to a number and the tag's
    // structure is locked from the first field on, with the reason shown once.
    let (index_targets, structure_locked) = match crate::core::index_targets::load(
        source.and_then(|source| source.source.definitions_root()),
        source.and_then(|source| source.game),
        doc.tag().is_halo5(),
    ) {
        Ok(targets) => (Some(targets), doc.tag().is_halo5()),
        Err(error) => {
            status = Status::error(error);
            (None, true)
        }
    };
    let mut edit_context = FieldEditContext {
        view_scope: scope,
        kit: Some(kit_id),
        tag_key: &key,
        document_revision: (doc.id, doc.dirty.revision()),
        group_tag: entry.group_tag,
        root: Some(doc.tag().root()),
        game: source.and_then(|source| source.game),
        definitions_root: source.and_then(|source| match &source.source {
            TagSource::LooseFolder {
                definitions_root, ..
            } => Some(definitions_root.as_path()),
            _ => None,
        }),
        names: Some(names),
        tags_root: source.and_then(|source| source.source.loose_root()),
        kit_layout: kit_layout.as_ref(),
        bitmap_hover_entries: source.map(LoadedSourceData::full_entry_set),
        tag_reference_catalog: source
            .and_then(|source| tag_reference_catalog_for_source(source, expert_mode)),
        status: Some(&mut status),
        editable: !kit_read_only && !cx.model.kits[kit_index].loading_tags.contains(&key) && is_editable_tag(entry),
        open_tags: open_documents.as_ref().map(|open| open as &dyn OpenTagLookup),
        thumbnails: cx.thumbnails,
        tags: tags.as_ref(),
        structure_locked,
        index_targets,
        expert_mode,
        show_block_sizes: cx.model.prefs.show_block_sizes,
        shader_grid_classic: cx.model.prefs.shader_grid_classic,
        task_density: cx.model.prefs.task_density,
        task_rows_spaced: cx.model.prefs.task_rows_spaced,
        task_show_priority: cx.model.prefs.task_show_priority,
        string_list: StringListContext {
            checkboxes: cx.model.prefs.string_list_checkboxes,
            wrap_text: cx.model.prefs.string_list_wrap_text,
            has_focus: sound_has_focus,
            document: Some(string_row_clipboard::RowDocument { kit: kit_id, key: key.clone(), id: doc.id }),
        },
        buffers: &mut view.edit_buffers,
        ops: &mut ops,
        out: &mut outputs,
        sound: SoundContext {
            volume: sound_volume,
            speed: sound_speed,
            playback: sound_playback,
            looping: sound_looping,
            preview: sound_preview,
            has_focus: sound_has_focus,
            requests: crate::app::audio::SoundRequests::new(&mut sound_queue, Some(sound_owner.clone())),
            status: audio.status.as_ref().filter(|_| sound_status_shown),
            language: audio.language.as_deref(),
            ce: ce_sound.as_deref(),
            ce_sounds: ce_sounds.as_ref(),
            help_requested: false,
        },
        docs: def_docs.as_deref(),
        block_clipboard: editor.block_clipboard.as_ref(),
        rows: RowsView {
            filter: field_filter.as_ref(),
            // Only the pane being navigated to sees the request. The scroll
            // gate downstream matches on the field path alone, so an
            // unfiltered nav scrolled every pane whose tag happened to have a
            // field at the same path — which, between two tags of the same
            // group, is most of them. Splitting a tag view is what exposed
            // this.
            nav: field_nav.filter(|nav| nav.kit == kit_id && nav.tag_key == key),
            expand_all,
            nested_default: cx.model.prefs.nested_default,
            heights: Some(row_heights),
            // Matches name tags by key alone: a pane of another kit showing
            // the same key is not marked with this kit's matches.
            find_marks: (find.open && !find.query.text.is_empty() && !find.filter_results && find.occurrences.are_for(kit_id))
                .then_some(FindScrollMarks {
                    occurrences: &find.occurrences,
                    generation: find.occurrences.generation(),
                    active: find.active,
                }),
            reveal_task_areas: false,
        },
        hud_message_usage,
        string_editor_tag: source.map(|_| crate::app::editor::fields::string_editors::EditedTag {
            entry,
            menus: &view.caches.menus,
        }),
        lookups: crate::app::editor::state::DefinitionLookups::default(),
        shaders: None,
    };

    if is_bitmap_tag(entry) {
        let preview = view.caches.bitmap_previews.entry(key.clone()).or_default();
        preview.apply_view_settings(bitmap_preview_view);
        preview.refresh = Some(!doc.dirty.is_set() && !kit.loading_tags.contains(&key));
        draw_bitmap_tag(
            ui,
            ctx,
            BitmapPage { tag: doc.tag(), entry, names, stamp: (doc.id, doc.dirty.revision()) },
            preview,
            cx.model.prefs.expert_mode,
            &mut edit_context,
        );
        if std::mem::take(&mut preview.refresh_clicked) {
            cx.send(crate::app::editor::EditorCommand::RefreshBitmap { kit: kit_id, key: key.clone() });
        }
        if preview.view_settings() != bitmap_preview_view {
            let settings = preview.view_settings();
            cx.edit_prefs(move |prefs| prefs.bitmap_preview_view = settings);
        }
    } else {
        let mut no_previews;
        // Model pages keep their previews between frames, and HUD pages their
        // HUD Preview.
        let tab = if is_previewable_geometry_group_for_game(entry.group_tag, names, game)
            || crate::app::model_preview::hud::has_hud_preview(entry.group_tag, game)
        {
            view.caches.model_previews.entry(key.clone()).or_default()
        } else {
            no_previews = PreviewTab::default();
            &mut no_previews
        };
        // A HUD page's weapon, from the kit's reference index: looked up
        // once a page, never by walking the kit.
        if crate::app::model_preview::hud::has_hud_preview(entry.group_tag, game)
            && tab.hud.open
            && tab.hud.wants_page_weapon(&entry.display_path)
        {
            let weapons = source.and_then(|source| source.reverse_dependencies.as_ref()).map(|index| {
                index
                    .dependents_for(entry.group_tag, &crate::app::model_preview::hud::tag_path_key(&entry.display_path))
                    .iter()
                    .filter_map(|referrer| kit.entry_for_key(referrer))
                    .filter(|referrer| referrer.group_tag == u32::from_be_bytes(*b"weap"))
                    .map(|referrer| referrer.display_path.clone())
                    .collect()
            });
            tab.hud.offer_page_weapons(&entry.display_path, weapons);
        }
        let document_revision = DrawRevision {
            document: doc.id,
            edit: doc.dirty.revision(),
            inputs: grid.map_or(0, |grid| grid.number),
        };
        let (shared, stamp) = doc.share();
        // The Material Editor draws a shader in the Model Preview's sidebar,
        // always Simplified, and leaves the shader pages' choice alone.
        let own_pane = live_preview.is_none();
        let objectives_page = crate::app::editor::objectives::supports(entry.group_tag, source.and_then(|source| source.game))
            .then(|| view.caches.objectives.entry(key.clone()).or_default());
        let shader_grid_classic = edit_context.shader_grid_classic;
        if !own_pane {
            edit_context.shader_grid_classic = false;
        }
        edit_context.shaders = Some(EmbeddedShaders {
            state: ShaderPageState {
                shader_models: &mut view.caches.shader_models,
                forms: grid.map_or(&no_forms, |grid| &*grid.forms),
                color_popup: &mut grid_color_popup,
                function_popup: &mut grid_function_popup,
            },
            revision: document_revision,
            tag: doc.tag(),
        });
        if let Some(target) = &hud_details {
            hud_details::draw_hud_details_fields(ui, doc.tag(), target, &mut edit_context);
        } else {
            draw_tag(
                ui,
                DrawnTag {
                    tag: doc.tag(),
                    revision: document_revision,
                    entry,
                    names,
                    source_game: source.and_then(|source| source.game),
                },
                GroupPages {
                    document: PageDocument { kit: kit_id, key: &key, tag: &shared, stamp },
                    tab: &mut *tab,
                    prefs: &mut viewport,
                    objectives: objectives_page,
                },
                TagPageMode { expert_mode: cx.model.prefs.expert_mode, own_pane },
                &mut edit_context,
            );
        }
        if !own_pane {
            edit_context.shader_grid_classic = shader_grid_classic;
        }
        if edit_context.out.objectives_help_requested {
            cx.send(crate::app::help::HelpCommand::ShowDocSection(crate::app::help::AI_OBJECTIVES_HELP_SECTION));
        }
        if crate::app::editor::string_list::supports_group(entry.group_tag) {
            if edit_context.out.string_list_help_requested {
                cx.send(crate::app::help::HelpCommand::ShowDocSection(crate::app::help::STRING_EDITOR_HELP_SECTION));
            }
            string_list::publish_find_context(ui, kit_id, &edit_context);
            if edit_context.string_list.checkboxes != cx.model.prefs.string_list_checkboxes {
                let checked = edit_context.string_list.checkboxes;
                cx.edit_prefs(move |prefs| prefs.string_list_checkboxes = checked);
            }
            if edit_context.string_list.wrap_text != cx.model.prefs.string_list_wrap_text {
                let wrap = edit_context.string_list.wrap_text;
                cx.edit_prefs(move |prefs| prefs.string_list_wrap_text = wrap);
            }
        }
        if edit_context.expert_mode != cx.model.prefs.expert_mode {
            let expert = edit_context.expert_mode;
            cx.edit_prefs(move |prefs| prefs.expert_mode = expert);
        }
        if edit_context.task_density != cx.model.prefs.task_density {
            let density = edit_context.task_density;
            cx.edit_prefs(move |prefs| prefs.task_density = density);
        }
        if edit_context.task_rows_spaced != cx.model.prefs.task_rows_spaced {
            let spaced = edit_context.task_rows_spaced;
            cx.edit_prefs(move |prefs| prefs.task_rows_spaced = spaced);
        }
        if edit_context.task_show_priority != cx.model.prefs.task_show_priority {
            let shown = edit_context.task_show_priority;
            cx.edit_prefs(move |prefs| prefs.task_show_priority = shown);
        }
        if edit_context.shader_grid_classic != cx.model.prefs.shader_grid_classic {
            let classic = edit_context.shader_grid_classic;
            cx.edit_prefs(move |prefs| prefs.shader_grid_classic = classic);
        }
        if edit_context.sound.help_requested {
            cx.send(crate::app::help::HelpCommand::ShowDocSection(
                crate::app::help::SOUND_PLAYER_HELP_SECTION,
            ));
        }
        if let Some(help) = tab.asks.help.take() {
            cx.send(crate::app::help::HelpCommand::ShowDocSection(match help {
                PreviewHelp::ModelPreview => crate::app::help::MODEL_PREVIEW_HELP_SECTION,
                PreviewHelp::HudPreview => crate::app::help::HUD_PREVIEW_HELP_SECTION,
            }));
        }
        if let Some(message) = tab.asks.status.take() {
            cx.set_status(message);
        }
        if viewport != cx.model.prefs.viewport {
            let switched = viewport.unsaved_edits != cx.model.prefs.viewport.unsaved_edits;
            cx.edit_prefs(move |prefs| prefs.viewport = viewport);
            // After the preference it goes by.
            if switched {
                cx.send(EditorCommand::UnsavedEditsSwitched);
            }
        }
    }

    let row_command = edit_context.out.string_row_request.take().map(|request| string_row_clipboard::RowCommand {
        document: string_row_clipboard::RowDocument { kit: kit_id, key: key.clone(), id: doc.id },
        revision: Some(doc.dirty.revision()), request, confirmed: false, cut_token: None,
    });
    let find_filter_block_jump = ctx.data_mut(|data| {
        let id = find_filter_block_jump_id(scope, &key);
        let request = data.get_temp::<String>(id);
        data.remove::<String>(id);
        request
    });

    let EditOutputs {
        block_confirm,
        tag_reference_picker,
        sound_extract_request,
        tool_import,
        color_request,
        function_request,
        tsv_paste_request,
        block_table_request,
        block_clip_request,
        open_request,
        // Read off the context above, while the document was at hand.
        string_list_help_requested: _,
        objectives_help_requested: _,
        string_row_request: _,
        labelled_steps,
        hold_documents,
    } = outputs;
    if let Some(layouts) = crate::app::ui_kit::pane_layouts::take_changed(ui.ctx()) {
        cx.edit_prefs(move |prefs| prefs.preview_layouts = layouts);
    }
    if status != cx.model.status {
        cx.set_status(status);
    }
    if let Some(request) = open_request {
        cx.send(ReferencesCommand::Open { kit: kit_id, request });
    }
    if !sound_queue.is_empty() {
        cx.send(AudioCommand::Queue(sound_queue));
    }
    crate::app::editor::sound_player_drawn(ui.ctx(), &sound_owner);
    if let Some(request) = sound_extract_request {
        cx.send(ExportCommand::QueueSoundExtract(request));
    }
    if let Some(request) = tool_import {
        cx.send(KitsCommand::QueueToolImport(request));
    }

    // A color swatch was clicked: open the shared picker. Each popup
    // records the kit it was opened from, so confirming it later edits
    // this document rather than whichever kit is active by then.
    if let Some(popup) = grid_color_popup.or(color_request) {
        let opened_at = colour_popup_layout_stamp(layout_stamp, &ops, !kit_read_only && popup.writes_string_list_colour());
        cx.open_dialog(ColorPopupWindow {
            popup: Some(popup),
            kit: kit_id,
            opened_at: Some(opened_at),
            live: Some(next_draft_session()),
        });
    }
    if let Some(popup) = grid_function_popup.or(function_request) {
        let definitions_root = source.and_then(|source| source.source.definitions_root());
        let inputs = fields::string_editors::string_editors(definitions_root, source.and_then(|source| source.game))
            .and_then(|editors| editors.built_in_function_menu());
        let popup = popup.with_function_inputs(inputs);
        // This editor replaces any open one, whose colour picker would
        // otherwise send its pick to this editor's draft.
        cx.send(EditorCommand::CloseFunctionDraftColorPicker);
        cx.open_dialog(FunctionPopupWindow {
            popup: Some(popup),
            kit: kit_id,
            opened_at: Some(layout_stamp),
            live: Some(next_draft_session()),
        });
    }
    // The reference picker and a block confirmation are opened from inside
    // the field renderers, which are shared by every pane and know no kit:
    // they are stamped with this pane's here.
    if let Some(state) = tag_reference_picker {
        cx.open_dialog(TagReferencePickerWindow { state, kit: kit_id, shader_switch: None, opened_at: Some(layout_stamp) });
    }
    if let Some(mut confirm) = block_confirm {
        confirm.kit = Some(kit_id);
        confirm.opened_at = Some(layout_stamp);
        cx.open_dialog(confirm);
    }
    // Element(s) were copied: stash them on the clipboard, with text on the
    // system clipboard too, so Ctrl+V reaches the Block Entry Table.
    if let Some(clip) = block_clip_request {
        cx.set_status(Status::info(format!("Copied {} '{}' element(s)", clip.elements.len(), clip.label)));
        cx.egui.copy_text(clip.summary_text());
        editor.block_clipboard = Some(clip);
    }
    // "Update Entries from TSV…" was chosen: open the import window.
    if let Some(req) = tsv_paste_request {
        cx.open_dialog(TsvPasteState {
            kit: kit_id,
            tag_key: key.clone(),
            block_path: req.block_path,
            block_label: req.block_label,
            element_count: req.element_count,
            text: String::new(),
            status: None,
            opened_at: Some(layout_stamp),
        });
    }
    // "Reorganize…" was chosen: open the block table on a copy of the tag.
    if let Some(request) = block_table_request {
        match block_table_for(kit_id, &key, doc, source, names, request) {
            Ok(table) => cx.open_dialog(table),
            Err(error) => cx.set_status(Status::error(format!("Could not open block table: {error}"))),
        }
    }
    // New entries may not match Find. Reveal them so the requested scroll/focus
    // can reach the actual rows rather than leaving an invisible selection.
    if find.filter_results && find.query.strings.as_ref().is_some_and(|options| !options.selected_rows)
        && find.string_context.as_ref().is_some_and(|context| context.kit == kit_id && context.tag_key == key && context.scope == scope)
        && ops.string_list_ops.iter().any(|op| matches!(op.edit, blam_tags::string_list::StringListEdit::Insert { .. })) {
        cx.send(SearchCommand::FindFilter(false));
    }
    if !hold_documents.is_empty() {
        cx.send(EditorCommand::HoldDocuments { kit: kit_id, holder: key.clone(), tags: hold_documents });
    }
    cx.send(EditorCommand::PaneDrawn(Box::new(PaneDrawn {
        kit: kit_id,
        key,
        mutated: !kit_read_only && !ops.is_empty(),
        ops,
        find_filter_block_jump,
        row_command,
    })));
    // The scenario tab's whole actions, after the pane's own ops: refused if
    // those changed the blocks.
    for mut step in labelled_steps {
        if !step.own.is_empty() {
            let Some(source) = cx.model.kits[kit_index].source.as_ref() else { continue };
            let tag = crate::core::source::store::tag_key(&source.tags, entry);
            step.documents.insert(0, (tag, layout_stamp, std::mem::take(&mut step.own)));
        }
        cx.send(EditorCommand::ApplyLabelledStep { kit: kit_id, step });
    }
    // Last, with the view free again: a model's Material Editor, in the room
    // its sidebar left, which draws its shader with this same function.
    draw_material_editor_section(cx, ui, pane, &window_inputs, view, editor);
    // And a HUD Preview's Details card, likewise.
    hud_details::draw_hud_details_section(cx, ui, pane, &window_inputs, view, editor);
}

/// The Expand All or Collapse All asked for `key`'s pane `scope`, taken
/// once that pane draws. A request for another pane of the tag (another tile,
/// or the tag drawn inside a Material Editor) stays for that pane.
fn take_pending_expand(
    pending: &mut HashMap<String, PendingExpand>,
    key: &str,
    scope: &str,
) -> Option<bool> {
    if pending.get(key)?.pane != scope {
        return None;
    }
    pending.remove(key).map(|pending| pending.open)
}

/// Whether pane `scope` of `key` drew the tag filtered and has not restored
/// its defaults since, forgetting that it did. Each pane restores once, on
/// its own next unfiltered draw: a pane not drawn the frame the filter turned
/// off restores when it next is. The tag's cached filter goes once no pane
/// holds its states.
fn take_find_filter_restore(
    applied: &mut HashMap<String, AppliedFindFilter>,
    key: &str,
    scope: &str,
) -> bool {
    let Some(entry) = applied.get_mut(key) else {
        return false;
    };
    let restore = entry.panes.remove(scope);
    if entry.panes.is_empty() {
        applied.remove(key);
    }
    restore
}

/// Whether the focused widget is one of this pane's own (a field being
/// edited, or a popup it opened), which keeps the rows already drawn drawn,
/// so the edit survives being scrolled away. A text box anywhere else (Find's query,
/// another window, the browser's search) leaves rows out of view skipped:
/// with Find open on a scenario, drawing all of them cost 30 ms a frame.
fn pane_has_focus(ui: &Ui) -> bool {
    let Some(id) = ui.ctx().memory(|memory| memory.focused()) else {
        return false;
    };
    // Not drawn last frame: whose it is can't be told, so as before.
    let Some(focused) = ui.ctx().read_response(id) else {
        return true;
    };
    match focused.layer_id.order {
        egui::Order::Foreground | egui::Order::Tooltip | egui::Order::Debug => true,
        _ => {
            let pane = ui.max_rect();
            focused.layer_id == ui.layer_id()
                && focused.rect.max.x > pane.min.x
                && focused.rect.min.x < pane.max.x
        }
    }
}

/// The definitions a kit's tags are compared with: a loose kit's own, else
/// the bundled ones.
fn layout_definitions_root(kit: &Kit) -> Option<&Path> {
    Some(kit.source.as_ref()?.source.definitions_root().unwrap_or_else(|| crate::core::bundled::definitions_root()))
}

pub(in crate::app) enum LayoutCheck {
    Reading(crate::app::model_preview::load::job::LoadJob<Option<Arc<LayoutReport>>>),
    Ready(Option<Arc<LayoutReport>>),
}

/// How the open tag's layout differs from its game's definitions, if it does.
fn tag_layout_diff(
    cx: &Ctx,
    kit_index: usize,
    entry: &TagEntry,
    checks: &mut HashMap<u64, LayoutCheck>,
) -> Option<(std::sync::Arc<LayoutReport>, GameId)> {
    use crate::app::model_preview::load::job::{JobKind, LoadJob};

    let kit = &cx.model.kits[kit_index];
    let doc = kit.parsed_tags.get(&entry.key)?;
    if doc.tag().classic_engine().is_some() {
        return None;
    }
    let game = kit.source.as_ref()?.game?;
    let definitions_root = layout_definitions_root(kit)?;
    let group_name = kit.names.name_for(entry.group_tag)?;
    let document = doc.layout_stamp().document;
    let check = checks.entry(document).or_insert_with(|| {
        let (tag, _) = doc.share();
        let definitions_root = definitions_root.to_owned();
        let group_name = group_name.to_owned();
        LayoutCheck::Reading(LoadJob::start(cx.egui, JobKind::Small, true, move |_| {
            Ok(document_layout_diff(&tag, &definitions_root, game, &group_name))
        }))
    });
    match check {
        LayoutCheck::Ready(report) => report.as_ref().map(|report| (Arc::clone(report), game)),
        LayoutCheck::Reading(job) => {
            let report = job.poll()?.ok().flatten();
            *check = LayoutCheck::Ready(report.clone());
            report.map(|report| (report, game))
        }
    }
}

fn draw_responsive_tag_header(
    cx: &Ctx,
    ui: &mut Ui,
    kit_index: usize,
    entry: &TagEntry,
    show_keyword_bar: bool,
    menu_context: &crate::app::browser::TagMenuContext,
    layout_diff: Option<&(Arc<LayoutReport>, GameId)>,
) {
    // Taken before the layout branches on width, so the keyword bar keeps its
    // draft and focus whichever spot it lands in.
    let keyword_pane = ui.scope_id();
    let available = ui.available_width();
    let keywords_inline = available >= TAG_HEADER_KEYWORDS_INLINE_BREAKPOINT;
    let actions_single_row = available >= TAG_HEADER_ACTIONS_SINGLE_ROW_BREAKPOINT;
    let dynamic_actions_width = match &entry.group_tag.to_be_bytes() {
        b"scnr" => TAG_HEADER_DYNAMIC_ACTIONS_WIDTH,
        b"bitm" => BITMAP_HEADER_ACTIONS_WIDTH,
        b"unic" | b"ustr" => 250.0,
        b"hsc*" => 280.0,
        _ => 0.0,
    };
    let has_dynamic_actions = dynamic_actions_width > 0.0;
    let actions_stacked = has_dynamic_actions && !actions_single_row;
    let action_width = if has_dynamic_actions {
        if actions_stacked {
            dynamic_actions_width
        } else {
            dynamic_actions_width + PANE_HEADER_SECTION_GAP + PANE_HEADER_COMMON_ACTIONS_WIDTH
        }
    } else {
        PANE_HEADER_COMMON_ACTIONS_WIDTH
    };
    let inline_left_width = pane_header_inline_left_width(available, action_width);
    let wide = inline_left_width.is_some();
    let left_width = inline_left_width.unwrap_or(available);
    let title_height = if cx.model.prefs.expert_mode {
        48.0
    } else {
        PANE_HEADER_ICON_SIZE
    };
    let left_height = if !keywords_inline && show_keyword_bar {
        title_height + 10.0 + BUTTON_HEIGHT
    } else {
        title_height.max(BUTTON_HEIGHT)
    };
    let key = entry.key.clone();
    let (breadcrumbs, title) = pane_header_path_parts(&entry.display_path);
    let mut breadcrumb_navigation = None;

    ui.add_space(10.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = PANE_HEADER_SECTION_GAP;
        ui.allocate_ui_with_layout(
            Vec2::new(left_width, left_height),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.spacing_mut().item_spacing.y = 10.0;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = PANE_HEADER_SECTION_GAP;
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = PANE_HEADER_ICON_TEXT_GAP;
                        let (icon_rect, _) = ui.allocate_exact_size(
                            Vec2::splat(PANE_HEADER_ICON_SIZE),
                            Sense::hover(),
                        );
                        paint_tag_icon_at(
                            ui,
                            Some(entry.group_tag),
                            cx.model.kits[kit_index]
                                .source
                                .as_ref()
                                .and_then(|source| source.game),
                            icon_rect,
                        );
                        if let Some((report, game)) = layout_diff {
                            draw_layout_badge(ui, icon_rect, cx.model.kits[kit_index].id, &key, &report.diff, *game);
                        }

                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            breadcrumb_navigation = pane_header_breadcrumbs(ui, &breadcrumbs);
                            ui.label(
                                RichText::new(title.as_str()).size(15.0).strong().color(text_dark()),
                            );
                            if cx.model.prefs.expert_mode {
                                ui.label(
                                    RichText::new(group_label(
                                        &cx.model.kits[kit_index].names,
                                        entry.group_tag,
                                    ))
                                    .size(11.0)
                                    .color(subtle_dark()),
                                );
                            }
                        });
                    });

                    if keywords_inline && show_keyword_bar {
                        draw_keyword_bar(cx, ui, kit_index, &key, keyword_pane);
                    }
                });
                if !keywords_inline && show_keyword_bar {
                    draw_keyword_bar(cx, ui, kit_index, &key, keyword_pane);
                }
            },
        );

        if wide {
            let action_height = if actions_stacked {
                BUTTON_HEIGHT * 2.0 + 8.0
            } else {
                BUTTON_HEIGHT
            };
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), action_height),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| {
                    ui.set_height(action_height);
                    if actions_stacked {
                        ui.vertical(|ui| {
                            ui.set_height(action_height);
                            ui.spacing_mut().item_spacing.y = 8.0;
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    draw_tag_header_specific_actions(
                                        cx, ui, kit_index, entry,
                                    )
                                },
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    draw_tag_header_common_actions(
                                        cx, ui, kit_index, entry, menu_context,
                                    );
                                },
                            );
                        });
                    } else {
                        draw_tag_header_common_actions(cx, ui, kit_index, entry, menu_context);
                        if has_dynamic_actions {
                            draw_tag_header_specific_actions(cx, ui, kit_index, entry);
                        }
                    }
                },
            );
        }
    });

    if !wide {
        if has_dynamic_actions {
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), BUTTON_HEIGHT),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| draw_tag_header_specific_actions(cx, ui, kit_index, entry),
            );
            ui.add_space(8.0);
        }
        ui.allocate_ui_with_layout(
            Vec2::new(ui.available_width(), BUTTON_HEIGHT),
            egui::Layout::right_to_left(egui::Align::Center),
            |ui| draw_tag_header_common_actions(cx, ui, kit_index, entry, menu_context),
        );
    }
    ui.add_space(PANE_HEADER_BOTTOM_SPACE);
    ui.separator();
    if let Some((rel_path, label)) = breadcrumb_navigation {
        cx.send(BrowserCommand::Action {
            kit: cx.model.kits[kit_index].id,
            action: BrowserAction::OpenFolderBrowser {
                rel_path,
                label,
                open_in_new_tab: true,
            },
        });
    }
}

fn draw_tag_header_specific_actions(cx: &Ctx, ui: &mut Ui, kit_index: usize, entry: &TagEntry) {
    match &entry.group_tag.to_be_bytes() {
        b"unic" | b"ustr" => {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = PANE_HEADER_ACTION_GAP;
                for (import, icon, label) in [(true, ButtonIcon::Import, "Import"), (false, ButtonIcon::Export, "Extract")] {
                    let enabled = !import || !cx.model.editing_kit_is_read_only(kit_index);
                    if icon_text_button(ui, icon, label, enabled).clicked() {
                        cx.send(BrowserCommand::Action {
                            kit: cx.model.kits[kit_index].id,
                            action: BrowserAction::StringTransfer { key: entry.key.clone(), import },
                        });
                    }
                }
            });
        }
        b"scnr" => draw_scenario_launcher_buttons(cx, ui, kit_index, entry),
        b"hsc*" => draw_script_tag_buttons(cx, ui, kit_index, entry),
        b"bitm" => {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = PANE_HEADER_ACTION_GAP;
                let tags_root = cx.model.loaded_tags_root_for(kit_index);
                let can_reimport = bitmap_reimport_data_path(entry, tags_root.as_deref()).is_some();
                if icon_text_button(ui, ButtonIcon::Import, "Reimport", can_reimport)
                    .on_disabled_hover_text("Reimport requires a loose editing-kit bitmap tag")
                    .on_hover_text(
                        "Import this bitmap's source image from the data folder again with tool, then reload the tag. A Halo CE or Halo 2 source image missing from the data folder is recovered from the tag first.",
                    )
                    .clicked()
                {
                    cx.send(EditorCommand::ReimportBitmap {
                        kit: cx.model.kits[kit_index].id,
                        key: entry.key.clone(),
                    });
                }
                let game = cx.model.kits[kit_index].source.as_ref().and_then(|source| source.game);
                if let Some(action) = draw_bitmap_extract_button(ui, entry, game) {
                    cx.send(BrowserCommand::Action { kit: cx.model.kits[kit_index].id, action });
                }
            });
        }
        _ => {}
    }
}

/// A script tag's header buttons: open it in VS Code, and recompile its
/// scenario. Laid out right to left, as the header's other actions are.
fn draw_script_tag_buttons(cx: &Ctx, ui: &mut Ui, kit_index: usize, entry: &TagEntry) {
    let kit = cx.model.kits[kit_index].id;
    let game = cx.model.kits[kit_index].source.as_ref().and_then(|source| source.game);
    let enabled = matches!(entry.location, TagEntryLocation::LooseFile(_))
        && crate::core::script_tags::supports_script_tags(game);
    let why = "Opening and recompiling scripts works on the loose script tags of a Halo 2, Halo 3, \
               ODST or Reach editing kit";
    // VS Code also needs VS Code, and the script's data file to open.
    let vscode_blocked = enabled
        .then(|| {
            crate::app::kits::script_tools::vscode_unavailable(
                ui.ctx(),
                cx.model.kit_layout_for(kit_index).map(|layout| layout.data).as_deref(),
                &entry.display_path,
            )
        })
        .flatten();
    let mut action = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = PANE_HEADER_ACTION_GAP;
        if icon_text_button(ui, ButtonIcon::Import, "Recompile", enabled)
            .on_hover_text(crate::app::browser::RECOMPILE_HELP)
            .on_disabled_hover_text(why)
            .clicked()
        {
            action = Some(BrowserAction::RecompileScript(entry.key.clone()));
        }
        // The logo keeps its own colours, so it isn't a tinted button icon.
        let logo = egui::Image::from_bytes(
            "bytes://baboon_app_icons/vs-code.svg",
            include_root_bytes!("assets/App Icons/VS Code.svg"),
        )
        .fit_to_exact_size(Vec2::splat(BUTTON_ICON_SIZE));
        if ui
            .add_enabled(
                enabled && vscode_blocked.is_none(),
                egui::Button::image_and_text(logo, "VS Code").min_size(Vec2::new(0.0, BUTTON_HEIGHT)),
            )
            .on_hover_text(crate::app::browser::OPEN_IN_VSCODE_HELP)
            .on_disabled_hover_text(vscode_blocked.as_deref().unwrap_or(why))
            .clicked()
        {
            action = Some(BrowserAction::OpenScriptInVsCode(entry.key.clone()));
        }
        ui.label(RichText::new("Open In:").color(subtle_dark()));
    });
    if let Some(action) = action {
        cx.send(BrowserCommand::Action { kit, action });
    }
}

fn draw_tag_header_common_actions(
    cx: &Ctx,
    ui: &mut Ui,
    kit_index: usize,
    entry: &TagEntry,
    menu_context: &crate::app::browser::TagMenuContext,
) {
    let key = entry.key.clone();
    let kit = cx.model.kits[kit_index].id;
    let is_favorite = cx.model.kits[kit_index].active_favorite_entries
        .iter()
        .any(|favorite| favorite.key == key);
    let favorite_enabled = matches!(entry.location, TagEntryLocation::LooseFile(_));
    let mut action = None;

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = PANE_HEADER_ACTION_GAP;
        right_aligned_icon_menu_button(
            ui,
            ButtonIcon::Other,
            "Other tag actions",
            CONTEXT_MENU_WIDTH,
            |ui| {
                menu_context.publish(ui);
                if let Some(menu_action) = draw_tag_context_menu_contents(ui, entry, None, true, true)
                {
                    action = Some(menu_action);
                }
            },
        );

        let favorite_label = if is_favorite { "Favorited" } else { "Favorite" };
        let favorite_icon = if is_favorite {
            ButtonIcon::FavouriteFilled
        } else {
            ButtonIcon::Favourite
        };
        if icon_text_button(ui, favorite_icon, favorite_label, favorite_enabled)
            .on_disabled_hover_text("Only loose editing-kit tags can be favorited")
            .clicked()
        {
            action = Some(BrowserAction::ToggleFavorite(key.clone()));
        }
        if icon_text_button(ui, ButtonIcon::Find, "Find", true).clicked() {
            cx.send(SearchCommand::FindInTag {
                kit,
                key: key.clone(),
            });
        }
    });

    if let Some(action) = action {
        cx.send(BrowserCommand::Action { kit, action });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An Expand All asked from one tile's tab reaches that tile's pane only:
    /// another tile of the tag, or the tag drawn in a Material Editor, leaves
    /// it waiting, and the asking pane takes it whenever it next draws.
    #[test]
    fn an_expand_all_reaches_only_the_pane_whose_tab_asked() {
        let mut pending = HashMap::from([(
            "tag".to_owned(),
            PendingExpand { open: false, pane: "kit1_tile2".to_owned() },
        )]);
        assert_eq!(take_pending_expand(&mut pending, "tag", "kit1_tile1"), None, "another tile's pane");
        assert_eq!(
            take_pending_expand(&mut pending, "tag", "kit1_tile2\u{1f}material_editor"),
            None,
            "the tag drawn inside the asking tile's Material Editor",
        );
        assert_eq!(take_pending_expand(&mut pending, "other", "kit1_tile2"), None, "another tag");
        assert_eq!(take_pending_expand(&mut pending, "tag", "kit1_tile2"), Some(false), "the asking pane");
        assert_eq!(take_pending_expand(&mut pending, "tag", "kit1_tile2"), None, "once");
    }

    /// Every pane that drew the tag filtered restores its defaults once, on its
    /// own next unfiltered draw, whatever frame that is; a pane that never drew
    /// it filtered restores nothing; the cached filter goes with the last.
    #[test]
    fn each_filtered_pane_restores_its_defaults_once() {
        let mut applied = HashMap::from([(
            "tag".to_owned(),
            AppliedFindFilter {
                signature: String::new(),
                filter: Default::default(),
                captured_cells: None,
                panes: ["kit1_tile1".to_owned(), "kit1_tile2".to_owned()].into(),
            },
        )]);
        assert!(!take_find_filter_restore(&mut applied, "tag", "kit1_tile3"), "never filtered");
        assert!(take_find_filter_restore(&mut applied, "tag", "kit1_tile1"));
        assert!(!take_find_filter_restore(&mut applied, "tag", "kit1_tile1"), "once");
        assert!(applied.contains_key("tag"), "tile 2 has yet to restore");
        // Tile 2 was not drawn the frame the filter turned off; it restores
        // when it is.
        assert!(take_find_filter_restore(&mut applied, "tag", "kit1_tile2"));
        assert!(!applied.contains_key("tag"));
        assert!(!take_find_filter_restore(&mut applied, "other", "kit1_tile1"));
    }

    /// A preview is told of a typed number at once, and of a reference only
    /// when its row settles: half a path names no tag.
    #[test]
    fn a_reference_being_typed_is_kept_from_the_previews() {
        let tag = TagFile::new(locate_definitions_root().join("halo3_mcc/model.json")).unwrap();
        let edit = |path: &str, input: &str| PendingFieldEdit { path: path.to_owned(), input: input.to_owned() };
        let ops = |pending: Vec<PendingFieldEdit>| Arc::new(DeferredOps { pending, ..DeferredOps::default() });
        let reference = edit("render model", "objects\\cra");
        let number = edit("disappear distance", "3");
        assert!(without_references(&tag, ops(vec![reference.clone()])).is_none());
        let left = without_references(&tag, ops(vec![reference, number])).expect("the number is left");
        assert_eq!(left.pending.iter().map(|edit| edit.path.as_str()).collect::<Vec<_>>(), ["disappear distance"]);
    }

    /// Two panes drawing one tag each pass, one dragging (edits every pass)
    /// and one idle (an empty batch), in the order given. Returns how many
    /// undo steps the drag took.
    fn drag_steps_with_two_panes(idle_first: bool) -> usize {
        let tag = std::sync::Arc::new(blam_tags::TagFile::new("definitions/halo2_mcc/model.json").unwrap());
        let mut journal = crate::core::document::journal::EditJournal::default();
        let mut window = PaneUndoWindow::default();
        // What `apply_deferred_ops` does with each batch it is given.
        let apply = |journal: &mut crate::core::document::journal::EditJournal, window: &mut PaneUndoWindow, pass: u64, empty: bool| {
            if window.before_batch(journal, pass, empty) {
                return;
            }
            if empty {
                journal.end_edit_window();
            } else {
                journal.begin_edit(&tag, "Edit");
            }
        };
        for pass in 10..13 {
            if idle_first {
                apply(&mut journal, &mut window, pass, true);
                apply(&mut journal, &mut window, pass, false);
            } else {
                apply(&mut journal, &mut window, pass, false);
                apply(&mut journal, &mut window, pass, true);
            }
        }
        journal.stacks().0.len()
    }

    #[test]
    fn a_drag_in_one_pane_is_one_undo_step_while_another_pane_shows_the_tag() {
        assert_eq!(drag_steps_with_two_panes(false), 1, "idle pane drawn after the dragging one");
        assert_eq!(drag_steps_with_two_panes(true), 1, "idle pane drawn before the dragging one");
    }

    #[test]
    fn a_pass_with_no_edits_from_any_pane_still_ends_the_undo_step() {
        let tag = std::sync::Arc::new(blam_tags::TagFile::new("definitions/halo2_mcc/model.json").unwrap());
        let mut journal = crate::core::document::journal::EditJournal::default();
        let mut window = PaneUndoWindow::default();
        assert!(!window.before_batch(&mut journal, 1, false));
        journal.begin_edit(&tag, "Edit");
        // Pass 2: both panes idle.
        for _ in 0..2 {
            if !window.before_batch(&mut journal, 2, true) {
                journal.end_edit_window();
            }
        }
        assert!(!window.before_batch(&mut journal, 3, false));
        journal.begin_edit(&tag, "Edit");
        assert_eq!(journal.stacks().0.len(), 2);
    }

    /// What `pane_has_focus` says from a pane in the central panel, with a
    /// text box focused in that pane or in a window over it (as Find is).
    fn pane_focus_with(focus_window: bool) -> bool {
        let ctx = egui::Context::default();
        let field = egui::Id::unique("pane field");
        let query = egui::Id::unique("window query");
        let mut seen = false;
        for pass in 0..3 {
            let _ = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let mut text = String::new();
                    ui.add(egui::TextEdit::singleline(&mut text).id(field));
                    seen = pane_has_focus(ui);
                });
                egui::Window::new("Find").show(ui.ctx(), |ui| {
                    let mut text = String::new();
                    ui.add(egui::TextEdit::singleline(&mut text).id(query));
                });
                if pass == 0 {
                    ui.ctx().memory_mut(|memory| memory.request_focus(if focus_window { query } else { field }));
                }
            });
        }
        seen
    }

    /// Find's query box having focus doesn't stop the editor skipping rows
    /// out of view; a field of its own being edited does.
    #[test]
    fn only_the_panes_own_focus_keeps_every_row_drawn() {
        assert!(pane_focus_with(false));
        assert!(!pane_focus_with(true));
    }
}
