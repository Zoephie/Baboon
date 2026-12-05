//! Document-aware clipboard commands and linked history for cross-tag moves.
use super::*;
use std::fmt::Write as _;

#[derive(Clone)]
pub(in crate::app) struct RowCommand {
    pub document: RowDocument,
    pub revision: Option<u64>,
    pub request: RowRequest,
    pub confirmed: bool,
    pub cut_token: Option<String>,
}

struct LanguageWarning {
    command: RowCommand,
    unsupported: Vec<String>,
    missing: Vec<String>,
}

impl LanguageWarning {
    /// Whether the move this dialog would confirm can still happen: its
    /// destination, and the source of the cut it moves, must still be open.
    fn targets_open(&self, model: &Model, ctx: &egui::Context) -> bool {
        if self.command.document.resolve(model).is_none() { return false; }
        let Some(token) = &self.command.cut_token else { return true; };
        cut(ctx).is_none_or(|active| active.data.token != *token || active.source.resolve(model).is_some())
    }
}

impl Dialog for LanguageWarning {
    fn show(&mut self, cx: &Ctx, _: &AppReads) -> bool {
        // Like other deferred UI, the warning goes when a document it names
        // has closed (or its kit has), rather than waiting for Move Rows.
        if !self.targets_open(cx.model, cx.egui) {
            cx.set_status(Status::warning("The string-list document is no longer open."));
            return false;
        }
        let mut open = true;
        let mut proceed = false;
        let mut cancel = false;
        egui::Window::new("Move String Rows Between Languages").id(egui::Id::unique("string row language warning"))
            .collapsible(false).resizable(false).default_width(440.0).title_bar(false).show(cx.egui, |ui| {
                crate::app::search::draw_icon_window_header(ui, "Move String Rows Between Languages", ButtonIcon::Localization, &mut open);
                ui.add_space(8.0);
                if !self.unsupported.is_empty() {
                    ui.label("These source languages cannot be retained in the destination:");
                    ui.colored_label(ui.visuals().warn_fg_color, self.unsupported.join(", "));
                }
                if !self.missing.is_empty() {
                    ui.label("These destination languages are absent from the source:");
                    ui.label(self.missing.join(", "));
                }
                ui.label("Existing translations in languages absent from the source are preserved. New rows have no text in those languages.");
                ui.horizontal(|ui| {
                    proceed = icon_text_button(ui, ButtonIcon::Paste, "Move Rows", true).clicked();
                    cancel = icon_text_button(ui, ButtonIcon::Clear, "Cancel", true).clicked();
                });
            });
        if proceed {
            self.command.confirmed = true;
            cx.send(EditorCommand::StringRows(Box::new(self.command.clone())));
        }
        open && !proceed && !cancel
    }
}

impl RowDocument {
    fn resolve(&self, model: &Model) -> Option<usize> {
        let index = model.kit_index(self.kit)?;
        model.kits[index].parsed_tags.get(&self.key).filter(|doc| doc.id == self.id)?;
        Some(index)
    }
}

/// Whether a linked move could still step: both documents are open and at
/// least one still holds its step. A link that neither side can step again is
/// dead weight; one side still holding its step keeps the link, since that is
/// what stops it undoing or redoing only half of the move.
fn link_is_live(link: &LinkedMove, model: &Model) -> bool {
    let mut holds = false;
    for (document, step) in link.documents.iter().zip(link.steps) {
        let Some(index) = document.resolve(model) else { return false; };
        let Some(doc) = model.kits[index].parsed_tags.get(&document.key) else { return false; };
        let (undo, redo) = doc.journal.stacks();
        holds |= if link.redo { redo } else { undo }.iter().any(|snapshot| snapshot.id == step);
    }
    holds
}

impl Baboon {
    /// Drop the linked moves that can never step again, as when one of their
    /// tags has just closed: nothing else would remove them.
    pub(in crate::app) fn forget_dead_string_row_links(&mut self) {
        let model = &self.model;
        self.editor.string_row_links.retain(|link| link_is_live(link, model));
    }

    /// The string-row clipboard's once-a-frame check ([`refresh_cut`]), run by the
    /// frame before any pane draws rather than by each pane: with split views it ran
    /// once per tag pane on screen.
    pub(in crate::app) fn refresh_string_row_cut(&mut self, ctx: &egui::Context) {
        if refresh_cut(&self.model, ctx) {
            self.model.warning("Cut cancelled because the source changed. The clipboard can still be pasted as a copy.");
        }
    }

    pub(in crate::app) fn apply_string_row_command(&mut self, command: RowCommand, ctx: &egui::Context) {
        if let Err(error) = self.try_string_row_command(command, ctx) { self.model.error(error); }
        ctx.request_repaint();
    }

    fn try_string_row_command(&mut self, mut command: RowCommand, ctx: &egui::Context) -> Result<(), String> {
        // The cut as it stood before this command's checks, so a paste that
        // finds it cancelled can say the rows were copied, not moved.
        let cut_before = cut(ctx).map(|active| active.data.token.clone());
        refresh_cut(&self.model, ctx);
        let index = command.document.resolve(&self.model).ok_or("The string-list document is no longer open.")?;
        let document = &self.model.kits[index].parsed_tags[&command.document.key];
        if command.revision.is_some_and(|revision| revision != document.dirty.revision()) {
            return Err("The destination changed while the move warning was open. Paste again to review the current rows.".to_owned());
        }
        // Any unfinished edit in the tag, on the Fields tab too: moving rows
        // rebuilds the tag's drafts, which would drop it.
        if self.views[command.document.kit].edit_buffers.has_changed_prefix(&format!("{}|", command.document.key)) {
            return Err("Finish or cancel the current edit in this tag before copying or pasting rows.".to_owned());
        }
        let list = strings::read_string_list(&document.tag).ok_or("This tag has no readable string list.")?;
        let game = self.model.kits[index].source.as_ref().and_then(|source| source.game);
        let syntax = list.storage.text_syntax(self.row_syntax(index));
        match command.request.action.clone() {
            RowAction::Copy { cut: cutting } => {
                let locked_hud = list.storage == Storage::HudMessages
                    && self.hud_message_usage(index, &command.document.key).locked(self.model.prefs.expert_mode);
                if cutting && locked_hud {
                    return Err(super::super::hud_messages::EXPERT_REQUIRED.to_owned());
                }
                if cutting && self.model.editing_kit_is_read_only(index) { return Err("This tag is read-only.".to_owned()); }
                let indices: BTreeSet<_> = command.request.selected.iter().copied().filter(|&index| index < list.entries.len()).collect();
                if indices.is_empty() { return Ok(()); }
                let data = RowData {
                    hud: list.storage == Storage::HudMessages,
                    token: uuid::Uuid::new_v4().to_string(), classic: list.storage == Storage::Classic,
                    languages: list.languages.iter().map(|language| language.name.clone()).collect(),
                    language: command.request.language.min(list.languages.len() - 1),
                    rows: indices.iter().map(|&index| Row { id: list.entries[index].id.clone(), texts: list.entries[index].texts.clone() }).collect(),
                };
                write(ctx, &data, &syntax)?;
                let active = ActiveRows { cutting, source: command.document, revision: document.dirty.revision(), indices, data };
                set_active(ctx, active);
                self.model.info(if cutting { "Cut rows ready to move. Escape cancels the move." } else { "Copied string rows, including all languages. Escape clears copy mode." }.to_owned());
            }
            RowAction::Paste { mode, data } => {
                if self.model.editing_kit_is_read_only(index) { return Err("This tag is read-only.".to_owned()); }
                if cut(ctx).is_some_and(|active| self.views[active.source.kit].edit_buffers.has_changed_prefix(&format!("{}|", active.source.key))) {
                    cancel_cut(ctx);
                }
                let active = cut(ctx).filter(|active| active.data == data);
                if command.confirmed && command.cut_token.is_some() && active.is_none() {
                    return Err("The cut source changed. The move was cancelled; the clipboard can still be pasted as a copy.".to_owned());
                }
                let mut source = None;
                let mut local_cut = BTreeSet::new();
                if let Some(active) = &active {
                    let source_index = active.source.resolve(&self.model).ok_or("The cut source is no longer open.")?;
                    if self.model.editing_kit_is_read_only(source_index) { return Err("The cut source is read-only.".to_owned()); }
                    // Rewriting a document whose read is in flight would drop
                    // the fresh read, and Save would then write the old one.
                    if self.model.kits[source_index].loading_tags.contains(&active.source.key) {
                        return Err("The other tag is reloading; try again in a moment.".to_owned());
                    }
                    let source_doc = &self.model.kits[source_index].parsed_tags[&active.source.key];
                    let source_list = strings::read_string_list(&source_doc.tag).ok_or("The cut source is not a readable string list.")?;
                    if source_list.storage != list.storage { return Err("Cut cannot move between CE and multilingual lists. Copy the rows instead.".to_owned()); }
                    if active.source == command.document { local_cut.clone_from(&active.indices); }
                    else { source = Some((active.source.clone(), source_index, source_list)); }
                }
                let (unsupported, missing) = language_difference(&data, &list);
                if active.is_some() && !command.confirmed && (!unsupported.is_empty() || !missing.is_empty()) {
                    command.revision = Some(document.dirty.revision());
                    command.cut_token = active.as_ref().map(|active| active.data.token.clone());
                    self.dialogs.open(LanguageWarning { command, unsupported, missing });
                    return Ok(());
                }
                let plan = plan(&list, &data, command.request.language.min(list.languages.len() - 1), &command.request.selected, mode, &local_cut)?;
                let mut candidates = Vec::new();
                if plan.rows != list.entries || source.is_some() {
                    candidates.push((command.document.clone(), index, self.row_candidate(index, &command.document.key, &list, plan.rows, game)?));
                }
                if let Some((source_doc, source_index, source_list)) = source {
                    let indices = &active.as_ref().unwrap().indices;
                    let rows = source_list.entries.iter().enumerate().filter(|(index, _)| !indices.contains(index)).map(|(_, row)| row.clone()).collect();
                    let source_game = self.model.kits[source_index].source.as_ref().and_then(|source| source.game);
                    let candidate = self.row_candidate(source_index, &source_doc.key, &source_list, rows, source_game)?;
                    candidates.push((source_doc, source_index, candidate));
                }
                // Both candidates have been parsed and fully rebuilt before either
                // journal or document changes. This is one all-or-nothing move.
                let mut linked = Vec::new();
                for (address, kit_index, candidate) in candidates {
                    let doc = self.model.kits[kit_index].parsed_tags.get_mut(&address.key).unwrap();
                    doc.journal.end_edit_window();
                    doc.journal.begin_edit(&doc.tag, if active.is_some() { "Move String Rows" } else { "Paste String Rows" });
                    doc.journal.end_edit_window();
                    doc.tag = candidate;
                    doc.dirty.touch();
                    doc.note_layout_change();
                    // The cut rows left the source, so its selection now names
                    // the rows that moved up into their places. The
                    // destination keeps the selection of the pasted rows.
                    if address != command.document {
                        super::string_list::bump_history_epoch(&self.egui_ctx, doc.id);
                    }
                    linked.push((address.clone(), doc.journal.top_id().unwrap()));
                    self.views[address.kit].edit_buffers.forget_tag(&address.key);
                    self.invalidate_tag_caches_in(kit_index, &address.key);
                }
                if linked.len() == 2 {
                    // Links otherwise leave only when a step finds a peer closed,
                    // so drop the dead ones here before adding another.
                    let model = &self.model;
                    self.editor.string_row_links.retain(|link| link_is_live(link, model));
                    self.editor.string_row_links.push(LinkedMove {
                        documents: [linked[0].0.clone(), linked[1].0.clone()],
                        steps: [linked[0].1, linked[1].1],
                        redo: false,
                    });
                }
                let clipboard_error = if active.is_some() { consume_cut(ctx, &data).err() } else { None };
                super::super::string_list::select_pasted_rows(ctx, &command.request.scope, &command.document.key, plan.selected);
                let finding_here = self.search.find.string_context.as_ref()
                    .is_some_and(|context| context.kit == command.document.kit && context.tag_key == command.document.key);
                if !self.search.find.query.strings.as_ref().is_some_and(|options| options.selected_rows) && finding_here {
                    self.search.find.filter_results = false;
                }
                let kind = if unsupported.is_empty() && missing.is_empty() { StatusKind::Info } else { StatusKind::Warning };
                self.model.set_status(Status::new(kind, pasted_rows_status(&unsupported, &missing)));
                if active.is_none() && cut_before.as_deref() == Some(data.token.as_str()) {
                    self.model.status.push_str(" The cut source changed, so the rows were copied instead of moved.");
                    self.model.status.escalate(StatusKind::Warning);
                }
                if let Some(error) = clipboard_error {
                    let _ = write!(self.model.status, " {error}");
                    self.model.status.escalate(StatusKind::Error);
                }
            }
        }
        Ok(())
    }

    fn row_syntax(&self, index: usize) -> TextSyntax {
        let source = self.model.kits[index].source.as_ref();
        let definitions = source.and_then(|source| source.source.definitions_root());
        crate::app::strings_syntax::text_syntax(definitions, source.and_then(|source| source.game))
    }

    fn row_parse(&self, index: usize, key: &str, bytes: &[u8]) -> Result<TagFile, String> {
        let kit = &self.model.kits[index];
        let source = kit.source.as_ref();
        let definitions = source.and_then(|source| source.source.definitions_root());
        crate::core::source::read_tag_from_bytes(bytes, source.and_then(|source| source.game), definitions, kit.parsed_tags[key].tag.group().tag).map_err(|error| error.to_string())
    }

    fn row_candidate(&self, index: usize, key: &str, list: &StringList, rows: Vec<StringEntry>, game: Option<GameId>) -> Result<TagFile, String> {
        if list.storage == Storage::HudMessages { self.check_hud_rows(index, key, &list.entries, &rows)?; }
        let bytes = self.model.kits[index].parsed_tags[key].tag.write_to_bytes().map_err(|error| error.to_string())?;
        let mut candidate = self.row_parse(index, key, &bytes)?;
        let edits = replace_ops(list, rows, game).string_list_ops.into_iter().map(|op| op.edit).collect::<Vec<_>>();
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| strings::apply_string_list_edits(&mut candidate, game, &edits)))
            .map_err(|_| "The engine could not rebuild the pasted string rows.".to_owned())??;
        // Also verify the edited representation can be serialized before commit.
        candidate.write_to_bytes().map_err(|error| error.to_string())?;
        Ok(candidate)
    }

    /// Return true when a linked step handled (or deliberately blocked) undo.
    /// A closed/reloaded peer dissolves the link; the surviving local history
    /// remains a normal undo/redo history, as requested.
    /// `key` is the document Undo or Redo resolved (a claiming window's tag
    /// before the selected tab), so a linked move only steps when it is the
    /// tag the user is stepping.
    pub(in crate::app) fn step_linked_string_rows(&mut self, key: &str, redo: bool) -> bool {
        let index = self.model.active;
        let Some(doc) = self.model.kits[index].parsed_tags.get(key) else { return false; };
        let stack = if redo { doc.journal.stacks().1 } else { doc.journal.stacks().0 };
        let Some(step) = stack.last().map(|step| step.id) else { return false; };
        let address = RowDocument { kit: self.model.kits[index].id, key: key.to_owned(), id: doc.id };
        let Some(link_index) = self.editor.string_row_links.iter().position(|link| link.redo == redo && (0..2).any(|i| link.documents[i] == address && link.steps[i] == step)) else { return false; };
        let link = self.editor.string_row_links[link_index].clone();
        let Some(indices) = link.documents.iter().map(|doc| doc.resolve(&self.model)).collect::<Option<Vec<_>>>() else {
            self.editor.string_row_links.remove(link_index);
            return false;
        };
        let mut tags = Vec::new();
        for i in 0..2 {
            let doc = &self.model.kits[indices[i]].parsed_tags[&link.documents[i].key];
            let stack = if redo { doc.journal.stacks().1 } else { doc.journal.stacks().0 };
            if !stack.iter().any(|snapshot| snapshot.id == link.steps[i]) {
                self.model.error("The other tag's history changed. This linked move cannot be stepped while both tags are open.");
                return true;
            }
            if stack.last().is_none_or(|snapshot| snapshot.id != link.steps[i]) {
                self.model.warning(if redo {
                    "Redo the earlier steps in the other tag before redoing this linked move."
                } else {
                    "Undo the newer edits in the other tag before undoing this linked move."
                }.to_owned());
                return true;
            }
            if self.model.editing_kit_is_read_only(indices[i]) { self.model.warning("Both tags must be writable to undo this linked move."); return true; }
            // The step replaces both documents and forgets their drafts:
            // refuse while either holds an unfinished edit, which would be
            // lost, or is being read again, whose fresh read would be dropped.
            let key = &link.documents[i].key;
            if self.views[link.documents[i].kit].edit_buffers.has_changed_prefix(&format!("{key}|")) {
                self.model.warning("Finish or cancel the current edit in both tags before stepping this linked move.");
                return true;
            }
            if self.model.kits[indices[i]].loading_tags.contains(key) {
                self.model.warning("One of the tags is reloading; try again in a moment.");
                return true;
            }
            if doc.tag.write_to_bytes().is_err() {
                self.model.warning("Finish correcting the tag before undoing this linked move.");
                return true;
            }
            match self.row_parse(indices[i], &link.documents[i].key, &stack.last().unwrap().bytes) {
                Ok(tag) => tags.push(tag),
                Err(error) => { self.model.error(format!("Could not restore the linked move: {error}")); return true; }
            }
        }
        let mut steps = [0; 2];
        for (i, tag) in tags.into_iter().enumerate() {
            let address = &link.documents[i];
            let doc = self.model.kits[indices[i]].parsed_tags.get_mut(&address.key).unwrap();
            if redo { doc.journal.redo(&doc.tag); } else { doc.journal.undo(&doc.tag); }
            doc.tag = tag;
            doc.dirty.touch();
            doc.note_layout_change();
            doc.settle_after_step();
            super::string_list::bump_history_epoch(&self.egui_ctx,doc.id);
            let opposite = if redo { doc.journal.stacks().0 } else { doc.journal.stacks().1 };
            steps[i] = opposite.last().unwrap().id;
            self.views[address.kit].edit_buffers.forget_tag(&address.key);
            self.invalidate_tag_caches_in(indices[i], &address.key);
        }
        self.editor.string_row_links[link_index].steps = steps;
        self.editor.string_row_links[link_index].redo = !redo;
        self.model.info(if redo { "Redid linked string-row move." } else { "Undid linked string-row move." }.to_owned());
        true
    }
}

/// The status after pasting string rows: what languages did not carry over,
/// naming only the lists that have any.
fn pasted_rows_status<S: AsRef<str>>(unsupported: &[S], missing: &[S]) -> String {
    let mut status = "Pasted string rows.".to_owned();
    for (what, languages) in [
        ("Unsupported source languages", unsupported),
        ("Destination languages absent from source", missing),
    ] {
        if !languages.is_empty() {
            let names: Vec<&str> = languages.iter().map(AsRef::as_ref).collect();
            let _ = write!(status, " {what}: {}.", names.join(", "));
        }
    }
    status
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_paste_status_names_only_the_language_lists_that_have_any() {
        let none: [&str; 0] = [];
        assert_eq!(pasted_rows_status(&["German"], &none), "Pasted string rows. Unsupported source languages: German.");
        assert_eq!(pasted_rows_status(&none, &none), "Pasted string rows.");
    }
    use crate::app::loose_fixture::LooseKit;

    fn fixture() -> (Baboon, LooseKit, egui::Context, String, String) {
        let kit = LooseKit::new("row-clipboard", "halo3_mcc");
        for (path, names) in [("ui\\a", ["A", "B", "C"]), ("ui\\b", ["D", "E", "F"])] {
            kit.write_mcc(path, "multilingual_unicode_string_list", |tag| {
                let list = strings::read_string_list(tag).unwrap();
                let entries = names.iter().map(|name| {
                    let mut entry = list.new_entry();
                    entry.id = Some((*name).to_owned());
                    entry.texts[0] = Some((*name).to_owned());
                    entry.texts[1] = Some(format!("{name} 日本語"));
                    entry
                }).collect();
                strings::apply_string_list_edits(tag, Some(GameId::Halo3), &[StringListEdit::Insert { at: 0, entries }]).unwrap();
            });
        }
        let mut app = Baboon::for_test();
        kit.install(&mut app);
        let a = kit.open(&mut app, "ui\\a.multilingual_unicode_string_list");
        let b = kit.open(&mut app, "ui\\b.multilingual_unicode_string_list");
        (app, kit, egui::Context::default(), a, b)
    }

    fn list(app: &Baboon, key: &str) -> StringList { strings::read_string_list(&app.model.kits[0].parsed_tags[key].tag).unwrap() }

    fn command(app: &Baboon, key: &str, selected: &[usize], action: RowAction) -> RowCommand {
        RowCommand { document: RowDocument { kit: app.model.kits[0].id, key: key.to_owned(), id: app.model.kits[0].parsed_tags[key].id },
            revision: None, request: RowRequest { selected: selected.iter().copied().collect(), action, language: 0, scope: "row-test".to_owned() }, confirmed: false, cut_token: None }
    }

    fn copy(app: &mut Baboon, ctx: &egui::Context, key: &str, selected: &[usize], cut: bool) {
        let command = command(app, key, selected, RowAction::Copy { cut });
        app.apply_string_row_command(command, ctx);
    }

    fn paste(app: &mut Baboon, ctx: &egui::Context, key: &str, selected: &[usize], mode: PasteMode) {
        let data = std::sync::Arc::unwrap_or_clone(clipboard(ctx, &list(app, key), 0, &app.row_syntax(0)).unwrap());
        let command = command(app, key, selected, RowAction::Paste { mode, data });
        app.apply_string_row_command(command, ctx);
    }

    #[test]
    fn hud_cross_tag_cut_preserves_tokens_names_and_linked_undo() {
        let kit=crate::app::loose_fixture::LooseKit::new("hud-cut", "haloce_mcc");
        for (file,name,text) in [("a","pickup","Hold %{18} %{32}"),("b","exit","%{29}")] {
            let mut tag=TagFile::new_classic(crate::core::bundled::locate_definitions_root().join("haloce_mcc/hud_message_text.json"),blam_tags::classic::ClassicEngine::HaloCe).unwrap();
            strings::apply_string_list_edits(&mut tag,Some(GameId::HaloCe),&[StringListEdit::Insert {at:0,entries:vec![StringEntry {id:Some(name.into()),texts:vec![Some(text.into())]}]}]).unwrap();
            std::fs::write(kit.path(&format!("{file}.hud_message_text")),tag.write_to_bytes().unwrap()).unwrap();
        }
        let mut app=Baboon::for_test(); kit.install(&mut app);
        let a=kit.open(&mut app,"a.hud_message_text"); let b=kit.open(&mut app,"b.hud_message_text"); let ctx=egui::Context::default();
        let before_a=app.model.kits[0].parsed_tags[&a].tag.write_to_bytes().unwrap(); let before_b=app.model.kits[0].parsed_tags[&b].tag.write_to_bytes().unwrap();
        copy(&mut app,&ctx,&a,&[0],true); paste(&mut app,&ctx,&b,&[0],PasteMode::Below);
        assert!(list(&app,&a).entries.is_empty()); assert_eq!(list(&app,&b).entries[1].texts[0].as_deref(),Some("Hold %{18} %{32}"));
        assert_eq!(list(&app,&b).entries[1].id.as_deref(),Some("pickup"));
        app.undo_current_tag();
        assert_eq!(app.model.kits[0].parsed_tags[&a].tag.write_to_bytes().unwrap(),before_a); assert_eq!(app.model.kits[0].parsed_tags[&b].tag.write_to_bytes().unwrap(),before_b);
    }

    #[test]
    fn escape_clears_copy_or_cut_mode_without_reactivating_it_from_the_clipboard() {
        for cutting in [false, true] {
            let (mut app, _kit, ctx, a, _) = fixture();
            copy(&mut app, &ctx, &a, &[0, 2], cutting);
            let active = active(&ctx).unwrap();
            assert_eq!(active.cutting, cutting);
            assert_eq!(active.indices, BTreeSet::from([0, 2]));
            let source = list(&app, &a);
            let syntax = app.row_syntax(0);
            assert!(clipboard(&ctx, &source, 0, &syntax).is_some());
            assert!(insert_active(&ctx));
            dismiss(&ctx);
            assert!(super::active(&ctx).is_none());
            for _ in 0..3 {
                assert!(clipboard(&ctx, &source, 0, &syntax).is_some(), "Escape leaves the system clipboard intact");
                assert!(!insert_active(&ctx), "reopening Insert must not reactivate dismissed rows");
            }
            copy(&mut app, &ctx, &a, &[1], false);
            assert!(clipboard(&ctx, &source, 0, &syntax).is_some());
            assert!(insert_active(&ctx), "a new Copy reactivates row insertion");
            assert!(!super::active(&ctx).unwrap().cutting);
        }
    }

    #[test]
    fn successful_cut_pastes_consume_the_clipboard_without_turning_into_copies() {
        for mode in [PasteMode::Overwrite, PasteMode::Above, PasteMode::Below] {
            let (mut app, _kit, ctx, a, b) = fixture();
            copy(&mut app, &ctx, &a, &[0], true);
            let snapshot = ctx.data(|memory| memory.get_temp::<(String, String)>(egui::Id::unique(CLIPBOARD_ID))).unwrap();
            paste(&mut app, &ctx, &b, &[1], mode);
            assert!(active(&ctx).is_none(), "a completed move must not become Copy mode");
            assert!(clipboard(&ctx, &list(&app, &b), 0, &app.row_syntax(0)).is_none());
            // A busy OS clipboard must not make the consumed cut reusable.
            ctx.data_mut(|memory| memory.insert_temp(egui::Id::unique(CLIPBOARD_ID), snapshot));
            assert!(clipboard(&ctx, &list(&app, &b), 0, &app.row_syntax(0)).is_none());
            copy(&mut app, &ctx, &b, &[0], false);
            assert!(clipboard(&ctx, &list(&app, &b), 0, &app.row_syntax(0)).is_some(), "an explicit new Copy works normally");
        }
    }

    #[test]
    fn row_copy_overwrites_ids_and_all_languages_and_undo_restores_exact_bytes() {
        let (mut app, _kit, ctx, a, _) = fixture();
        let bytes = app.model.kits[0].parsed_tags[&a].tag.write_to_bytes().unwrap();
        copy(&mut app, &ctx, &a, &[0, 2], false);
        paste(&mut app, &ctx, &a, &[1], PasteMode::Overwrite);
        let result = list(&app, &a);
        assert_eq!(result.entries.iter().map(|row| row.id.as_deref().unwrap()).collect::<Vec<_>>(), ["A", "A (1)", "C"]);
        assert_eq!(result.entries[1].texts[1].as_deref(), Some("A 日本語"));
        assert_eq!(result.damaged_offsets, 0);
        app.model.kits[0].selected_key = Some(a.clone());
        app.undo_current_tag();
        assert_eq!(app.model.kits[0].parsed_tags[&a].tag.write_to_bytes().unwrap(), bytes);
    }

    #[test]
    fn cross_tag_cut_undo_redo_can_be_started_from_either_tag() {
        let (mut app, _kit, ctx, a, b) = fixture();
        let before_a = list(&app, &a);
        let before_b = list(&app, &b);
        copy(&mut app, &ctx, &a, &[0, 2], true);
        assert!(cut(&ctx).is_some());
        paste(&mut app, &ctx, &b, &[1], PasteMode::Overwrite);
        assert!(cut(&ctx).is_none());
        assert_eq!(list(&app, &a).entries.len(), 1);
        assert_eq!(list(&app, &b).entries[1].id.as_deref(), Some("A"));
        assert_eq!(app.editor.string_row_links.len(), 1);
        app.model.kits[0].selected_key = Some(a.clone());
        app.undo_current_tag();
        assert_eq!(list(&app, &a), before_a);
        assert_eq!(list(&app, &b), before_b);
        app.model.kits[0].selected_key = Some(b.clone());
        app.redo_current_tag();
        assert_eq!(list(&app, &a).entries.len(), 1);
        assert_eq!(list(&app, &b).entries[1].id.as_deref(), Some("A"));
        app.undo_current_tag();
        assert_eq!(list(&app, &a), before_a);
        assert_eq!(list(&app, &b), before_b);
    }

    /// Undo steps the document a window claims. A linked move on the selected
    /// tab is not that document's history and must stay put.
    #[test]
    fn undo_with_a_claimed_document_leaves_the_selected_tabs_linked_move_alone() {
        let (mut app, _kit, ctx, a, b) = fixture();
        copy(&mut app, &ctx, &a, &[0], true);
        paste(&mut app, &ctx, &b, &[0], PasteMode::Above);
        app.apply_doc_ops(0, &b, "Later edit", DeferredOps { string_list_ops: vec![crate::core::document::ops::StringListOp {
            game: Some(GameId::Halo3), edit: StringListEdit::SetText { index: 0, language: 0, text: "Later".to_owned() }
        }], ..Default::default() }, UndoStep::Own);
        app.model.kits[0].selected_key = Some(a.clone());
        let kit_id = app.model.kits[0].id;
        crate::app::documents::claim_history_target(&app.egui_ctx, kit_id, &b);
        app.undo_current_tag();
        assert_eq!(list(&app, &a).entries.len(), 2, "the selected tab's linked move stays");
        assert_ne!(list(&app, &b).entries[0].texts[0].as_deref(), Some("Later"), "the claimed tag stepped back");
    }

    #[test]
    fn linked_undo_preserves_newer_edits_and_survives_peer_closure_locally() {
        let (mut app, _kit, ctx, a, b) = fixture();
        copy(&mut app, &ctx, &a, &[0], true);
        paste(&mut app, &ctx, &b, &[0], PasteMode::Above);
        app.apply_doc_ops(0, &b, "Later edit", DeferredOps { string_list_ops: vec![crate::core::document::ops::StringListOp {
            game: Some(GameId::Halo3), edit: StringListEdit::SetText { index: 0, language: 0, text: "Later".to_owned() }
        }], ..Default::default() }, UndoStep::Own);
        app.model.kits[0].selected_key = Some(a.clone());
        app.undo_current_tag();
        assert!(app.model.status.text().contains("newer edits"));
        assert_eq!(list(&app, &a).entries.len(), 2);
        assert_eq!(list(&app, &b).entries[0].texts[0].as_deref(), Some("Later"));
        app.model.kits[0].selected_key = Some(b.clone());
        app.undo_current_tag();
        app.model.kits[0].selected_key = Some(a.clone());
        app.undo_current_tag();
        assert_eq!(list(&app, &a).entries.len(), 3);
        app.redo_current_tag();
        app.model.kits[0].parsed_tags.remove(&b);
        app.undo_current_tag();
        assert_eq!(list(&app, &a).entries.len(), 3, "closing a peer leaves this tag's undo usable");
    }

    #[test]
    fn a_linked_move_stays_live_while_both_tags_are_open_and_dies_when_one_closes() {
        let (mut app, _kit, ctx, a, b) = fixture();
        copy(&mut app, &ctx, &a, &[0], true);
        paste(&mut app, &ctx, &b, &[0], PasteMode::Above);
        assert!(link_is_live(&app.editor.string_row_links[0], &app.model));
        app.model.kits[0].parsed_tags.remove(&b);
        assert!(!link_is_live(&app.editor.string_row_links[0], &app.model), "a link to a closed tag can never step again");
    }

    #[test]
    fn closing_a_tag_drops_the_linked_moves_it_was_part_of() {
        let (mut app, _kit, ctx, a, b) = fixture();
        copy(&mut app, &ctx, &a, &[0], true);
        paste(&mut app, &ctx, &b, &[0], PasteMode::Above);
        assert_eq!(app.editor.string_row_links.len(), 1);
        app.close_tab_without_history(&b);
        assert!(app.editor.string_row_links.is_empty(), "a closed tag's link stayed behind");
    }

    #[test]
    fn the_language_warning_closes_once_its_cut_source_or_destination_has_closed() {
        let (mut app, _kit, ctx, a, b) = fixture();
        copy(&mut app, &ctx, &a, &[0], true);
        let token = cut(&ctx).unwrap().data.token.clone();
        let document = |key: &str| {
            let doc = &app.model.kits[0].parsed_tags[key];
            RowDocument { kit: app.model.kits[0].id, key: key.to_owned(), id: doc.id }
        };
        let warning = LanguageWarning {
            command: RowCommand {
                document: document(&b),
                revision: None,
                request: RowRequest { action: RowAction::Paste { mode: PasteMode::Above, data: cut(&ctx).unwrap().data.clone() }, selected: BTreeSet::new(), language: 0, scope: String::new() },
                confirmed: false,
                cut_token: Some(token),
            },
            unsupported: Vec::new(),
            missing: Vec::new(),
        };
        assert!(warning.targets_open(&app.model, &ctx));
        app.model.kits[0].parsed_tags.remove(&a);
        assert!(!warning.targets_open(&app.model, &ctx), "the cut source has closed");
    }

    #[test]
    fn branching_a_peer_history_never_redoes_only_half_of_a_move() {
        let (mut app, _kit, ctx, a, b) = fixture();
        copy(&mut app, &ctx, &a, &[0], true);
        paste(&mut app, &ctx, &b, &[0], PasteMode::Above);
        app.model.kits[0].selected_key = Some(b.clone());
        app.undo_current_tag();
        let target_before = list(&app, &b);
        app.apply_doc_ops(0, &a, "New branch", DeferredOps { string_list_ops: vec![crate::core::document::ops::StringListOp {
            game: Some(GameId::Halo3), edit: StringListEdit::SetText { index: 0, language: 0, text: "Changed branch".to_owned() }
        }], ..Default::default() }, UndoStep::Own);
        app.redo_current_tag();
        assert!(app.model.status.text().contains("history changed"));
        assert_eq!(list(&app, &b), target_before);
        assert_eq!(list(&app, &a).entries[0].texts[0].as_deref(), Some("Changed branch"));
    }

    #[test]
    fn source_edits_demote_cut_to_copy_and_repeated_paste_does_not_move_twice() {
        let (mut app, _kit, ctx, a, b) = fixture();
        copy(&mut app, &ctx, &a, &[0], true);
        app.apply_doc_ops(0, &a, "Edit source", DeferredOps { string_list_ops: vec![crate::core::document::ops::StringListOp {
            game: Some(GameId::Halo3), edit: StringListEdit::SetText { index: 1, language: 0, text: "Changed".to_owned() }
        }], ..Default::default() }, UndoStep::Own);
        paste(&mut app, &ctx, &b, &[0], PasteMode::Above);
        assert!(cut(&ctx).is_none());
        assert!(app.model.status.text().contains("copied instead of moved"), "{}", app.model.status);
        assert_eq!(list(&app, &a).entries.len(), 3);
        assert_eq!(list(&app, &b).entries[0].id.as_deref(), Some("A"));
        paste(&mut app, &ctx, &b, &[1], PasteMode::Above);
        assert!(!app.model.status.text().contains("copied instead of moved"), "a plain copy paste has nothing to explain");
        assert_eq!(list(&app, &b).entries[1].id.as_deref(), Some("A (1)"));
    }

    /// Installs a second kit (`kits[1]`) of `game`, which `write` fills, and
    /// opens its tag `file`. Returns the kit (kept for the test's length),
    /// its id and the tag's key.
    fn add_kit_with(app: &mut Baboon, name: &str, game: &'static str, write: impl FnOnce(&LooseKit), file: &str) -> (LooseKit, KitId, String) {
        let other = LooseKit::new(name, game);
        write(&other);
        let kit = app.add_kit();
        other.install(app);
        let key = other.open(app, file);
        (other, kit, key)
    }

    /// A paste of the row clipboard into the second kit's string list `key`.
    fn paste_into_second_kit(app: &Baboon, ctx: &egui::Context, kit: KitId, key: &str, scope: &str, mode: PasteMode) -> RowCommand {
        let target = strings::read_string_list(&app.model.kits[1].parsed_tags[key].tag).unwrap();
        let data = std::sync::Arc::unwrap_or_clone(clipboard(ctx, &target, 0, &app.row_syntax(1)).unwrap());
        RowCommand { document: RowDocument { kit, key: key.to_owned(), id: app.model.kits[1].parsed_tags[key].id }, revision: None,
            request: RowRequest { selected: BTreeSet::new(), language: 0, scope: scope.to_owned(), action: RowAction::Paste { mode, data } },
            confirmed: false, cut_token: None }
    }

    #[test]
    fn cross_engine_cut_warns_then_moves_atomically_and_undoes_across_kits() {
        let (mut app, _kit, ctx, a, _) = fixture();
        copy(&mut app, &ctx, &a, &[0], true);
        let source_before = list(&app, &a);
        let (_other, target_kit, b) = add_kit_with(&mut app, "row-clipboard-h2", "halo2_mcc",
            |kit| { kit.write_mcc("ui\\target", "multilingual_unicode_string_list", |_| {}); }, "ui\\target.multilingual_unicode_string_list");
        let command = paste_into_second_kit(&app, &ctx, target_kit, &b, "row-h2", PasteMode::Above);
        app.apply_string_row_command(command, &ctx);
        assert_eq!(list(&app, &a), source_before, "no source mutation before warning confirmation");
        let warning = app.dialogs.get::<LanguageWarning>().unwrap();
        assert!(!warning.unsupported.is_empty());
        let mut command = warning.command.clone();
        command.confirmed = true;
        app.apply_string_row_command(command, &ctx);
        assert_eq!(list(&app, &a).entries.len(), 2);
        assert_eq!(strings::read_string_list(&app.model.kits[1].parsed_tags[&b].tag).unwrap().entries.len(), 1, "{}", app.model.status);
        app.model.kits[1].selected_key = Some(b.clone());
        app.undo_current_tag();
        assert_eq!(list(&app, &a), source_before);
        assert!(strings::read_string_list(&app.model.kits[1].parsed_tags[&b].tag).unwrap().entries.is_empty());
        app.model.active = 0;
        app.model.kits[0].selected_key = Some(a.clone());
        app.redo_current_tag();
        assert_eq!(list(&app, &a).entries.len(), 2);
    }

    #[test]
    fn copying_to_a_classic_ce_tag_preflights_and_undoes_its_native_format() {
        let (mut app, _kit, ctx, a, _) = fixture();
        copy(&mut app, &ctx, &a, &[0], false);
        let (_other, target_kit, b) = add_kit_with(&mut app, "row-clipboard-ce", "haloce_mcc",
            |kit| { kit.write_classic_ce("ui\\target", "unicode_string_list"); }, "ui\\target.unicode_string_list");
        let command = paste_into_second_kit(&app, &ctx, target_kit, &b, "row-ce", PasteMode::Overwrite);
        app.apply_string_row_command(command, &ctx);
        assert_eq!(strings::read_string_list(&app.model.kits[1].parsed_tags[&b].tag).unwrap().entries[0].texts[0].as_deref(), Some("A"), "{}", app.model.status);
        app.model.kits[1].selected_key = Some(b.clone());
        app.undo_current_tag();
        assert!(strings::read_string_list(&app.model.kits[1].parsed_tags[&b].tag).unwrap().entries.is_empty());
    }

    /// A real cut-move whose destination refuses the rows: the clipboard's
    /// rows are the cut's own (so the paste is a move, not a copy), cut from a
    /// mission HUD list and pasted as new slots into a global one, which
    /// refuses a slot change outside Expert Mode. Neither tag, neither
    /// history, nor the cut itself may change.
    #[test]
    fn invalid_destination_preflight_leaves_cut_source_and_both_histories_untouched() {
        let (_kit, mut app, global, mission) = crate::app::editor::hud_messages::tests::fixture();
        let ctx = egui::Context::default();
        assert!(!app.model.prefs.expert_mode);
        copy(&mut app, &ctx, &mission, &[0], true);
        let token = cut(&ctx).expect("a mission list's rows can be cut").data.token.clone();
        let source = list(&app, &mission);
        let target = list(&app, &global);
        let data = std::sync::Arc::unwrap_or_clone(clipboard(&ctx, &target, 0, &app.row_syntax(0)).unwrap());
        assert!(cut(&ctx).is_some_and(|active| active.data == data), "the paste must take the move path");
        let request = command(&app, &global, &[0], RowAction::Paste { mode: PasteMode::Below, data });
        app.apply_string_row_command(request, &ctx);
        assert!(app.model.status.text().contains(crate::app::editor::hud_messages::EXPERT_REQUIRED), "{}", app.model.status);
        assert_eq!(list(&app, &mission), source);
        assert_eq!(list(&app, &global), target);
        assert!(!app.model.kits[0].parsed_tags[&mission].journal.can_undo());
        assert!(!app.model.kits[0].parsed_tags[&global].journal.can_undo());
        assert_eq!(cut(&ctx).map(|active| active.data.token.clone()), Some(token), "a refused move keeps the cut");
        assert!(app.editor.string_row_links.is_empty());
    }

    /// The disagreeing case for the test above: in Expert Mode the same
    /// move goes through, so it is the destination's refusal, not the
    /// fixture, that held both tags still.
    #[test]
    fn the_same_cut_move_goes_through_in_expert_mode() {
        let (_kit, mut app, global, mission) = crate::app::editor::hud_messages::tests::fixture();
        let ctx = egui::Context::default();
        app.model.prefs.expert_mode = true;
        copy(&mut app, &ctx, &mission, &[0], true);
        let target = list(&app, &global);
        let data = std::sync::Arc::unwrap_or_clone(clipboard(&ctx, &target, 0, &app.row_syntax(0)).unwrap());
        let request = command(&app, &global, &[0], RowAction::Paste { mode: PasteMode::Below, data });
        app.apply_string_row_command(request, &ctx);
        assert_eq!(list(&app, &mission).entries.len(), 2, "{}", app.model.status);
        assert_eq!(list(&app, &global).entries.len(), 4);
        assert!(cut(&ctx).is_none());
        assert_eq!(app.editor.string_row_links.len(), 1);
    }
}
