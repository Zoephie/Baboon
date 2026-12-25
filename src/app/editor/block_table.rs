//! Staged block editing: entry identity, transactions, and document commit.

use super::*;
use crate::core::document::Committed;

fn entry_name_field(element: TagStruct<'_>, prefix: &str) -> Option<(String, String)> {
    for field in element.fields() {
        if !is_name_like_field(field.name()) || field_display_meta(field.name()).read_only {
            continue;
        }
        let text = match field.value() {
            Some(TagFieldData::String(text) | TagFieldData::LongString(text)) => text,
            Some(TagFieldData::StringId(id) | TagFieldData::OldStringId(id)) => id.string,
            _ => continue,
        };
        return Some((append_field_path_for(prefix, &field), text));
    }
    for field in element.fields() {
        if let Some(nested) = field.as_struct()
            && let Some(found) = entry_name_field(nested, &append_field_path_for(prefix, &field))
        {
            return Some(found);
        }
    }
    None
}

/// The labeler an entry without a name field is labelled by, built once for
/// `tag` rather than once per row: the game's label rules sit behind a lock.
fn entry_labeler<'a>(
    tag: &'a TagFile,
    names: &'a TagNameIndex,
    game: Option<GameId>,
    definitions_root: Option<&std::path::Path>,
) -> crate::app::editor::fields::BlockLabeler<'a> {
    crate::app::editor::fields::BlockLabeler::for_tag(definitions_root, game, tag.group().tag, Some(tag.root()), names)
}

/// One table row for entry `index` of `tag`'s block at `path`. `labeler` is
/// [`entry_labeler`] for the same `tag`.
fn table_row(
    tag: &TagFile,
    path: &str,
    index: usize,
    id: u64,
    original: Option<usize>,
    labeler: &crate::app::editor::fields::BlockLabeler<'_>,
) -> Result<BlockTableRow, String> {
    let field = tag
        .root()
        .field_path(path)
        .ok_or("Block no longer resolves")?;
    let block = field.as_block().ok_or("Field is not a block")?;
    let element = block.element(index).ok_or("Entry no longer resolves")?;
    let (name_field, name) = match entry_name_field(element, "") {
        Some((field, name)) => (Some(field), name),
        // No name to edit: show the label the game's editor gives the entry.
        None => (None, labeler.bare_label(path, block, index)),
    };
    Ok(BlockTableRow {
        id,
        original_index: original,
        name_field,
        stored_name: name.clone(),
        name,
    })
}

impl BlockTableState {
    pub(in crate::app) fn has_changes(&self) -> bool {
        self.changed || self.rows.iter().any(|row| row.name != row.stored_name)
    }

    /// Validate on a fresh copy; a failed rename or index remap never partly
    /// mutates even the staged tag, much less the live document.
    pub(in crate::app) fn candidate(&self) -> Result<TagFile, String> {
        let mut candidate = self.tag.clone();
        for (index, row) in self.rows.iter().enumerate() {
            if row.name == row.stored_name {
                continue;
            }
            let field = row
                .name_field
                .as_ref()
                .ok_or("This entry has no editable name field")?;
            apply_field_edit(
                &mut candidate,
                &format!("{}[{index}]/{field}", self.request.path),
                &row.name,
            )
            .map_err(|error| format!("Entry {index}: {error}"))?;
        }
        Ok(candidate)
    }

    pub(in crate::app) fn stage(
        &mut self,
        kind: BlockEdit,
        names: &TagNameIndex,
    ) -> Result<(), String> {
        self.stage_all(vec![kind], names)
    }

    /// Stage `kinds` in order as one change: all of them, or none when one
    /// fails. Rows they add get fresh ids, from `next_id` up.
    pub(in crate::app) fn stage_all(
        &mut self,
        kinds: Vec<BlockEdit>,
        names: &TagNameIndex,
    ) -> Result<(), String> {
        let mut candidate = self.candidate()?;
        let targets = crate::core::index_targets::load(self.definitions_root.as_deref(), self.game, candidate.is_halo5())?;
        let mut rows = self.rows.clone();
        for row in &mut rows {
            row.stored_name = row.name.clone();
        }
        let mut next_id = self.next_id;
        // One path, lent to each op and taken back, and each kind moved into
        // its op: a 500-row delete cloned both 500 times, and a paste cloned
        // its elements once more only to build an op it borrowed.
        let mut path = self.request.path.clone();
        let mut kinds = kinds.into_iter().peekable();
        while let Some(kind) = kinds.next() {
            // A run of deletes (a multi-row delete) is one change to the tag
            // and one remap of its indices, not one per row.
            if let BlockEdit::Delete(first) = kind
                && let Some(BlockEdit::Delete(_)) = kinds.peek()
            {
                let mut deletes = vec![first];
                while let Some(BlockEdit::Delete(at)) = kinds.peek() {
                    deletes.push(*at);
                    kinds.next();
                }
                let in_range = candidate
                    .root()
                    .field_path(&self.request.path)
                    .and_then(|field| field.as_block().map(|block| block.len()))
                    .and_then(|len| blam_tags::tag_files::tag_group_editing::block_edits::original_positions_of_deletes(len, &deletes))
                    .is_some();
                if in_range {
                    crate::core::document::apply::apply_block_deletes_with_targets(&mut candidate, &self.request.path, &deletes, &targets)?;
                    for at in deletes {
                        rows.remove(at);
                    }
                    continue;
                }
                // One is out of range, or the block is gone: replay them one
                // at a time, for that op's own error.
                for at in deletes {
                    let op = BlockOp { path, kind: BlockEdit::Delete(at) };
                    apply_one_block_op_with_targets(&mut candidate, &op, &targets)?;
                    path = op.path;
                    rows.remove(at);
                }
                continue;
            }
            let (len, cap) = {
                let field = candidate
                    .root()
                    .field_path(&self.request.path)
                    .ok_or("Block no longer resolves")?;
                let block = field.as_block().ok_or("Field is not a block")?;
                (block.len(), block.definition().max_count() as usize)
            };
            let adds = match &kind {
                BlockEdit::Add | BlockEdit::Insert(_) | BlockEdit::Duplicate(_) => 1,
                BlockEdit::Paste { elements, .. } | BlockEdit::Duplicates { elements, .. } => {
                    elements.len()
                }
                _ => 0,
            };
            if cap != 0 && adds > 0 && len + adds > cap {
                return Err(if adds == 1 {
                    format!("Block is at its schema maximum of {cap} entries")
                } else {
                    format!("Adding {adds} entries would exceed this block's maximum of {cap}")
                });
            }
            let op = BlockOp { path, kind };
            apply_one_block_op_with_targets(&mut candidate, &op, &targets)?;
            let BlockOp { path: lent, kind } = op;
            path = lent;
            match kind {
                BlockEdit::Reorder { order } => {
                    rows = order.into_iter().map(|index| rows[index].clone()).collect();
                }
                BlockEdit::Insert(index) => {
                    rows.insert(
                        index,
                        table_row(
                            &candidate,
                            &self.request.path,
                            index,
                            next_id,
                            None,
                            &entry_labeler(&candidate, names, self.game, self.definitions_root.as_deref()),
                        )?,
                    );
                    next_id += 1;
                }
                BlockEdit::Add => {
                    rows.push(table_row(
                        &candidate,
                        &self.request.path,
                        rows.len(),
                        next_id,
                        None,
                        &entry_labeler(&candidate, names, self.game, self.definitions_root.as_deref()),
                    )?);
                    next_id += 1;
                }
                BlockEdit::Duplicate(index) => {
                    let mut row = rows[index].clone();
                    row.id = next_id;
                    row.original_index = None;
                    rows.insert(index + 1, row);
                    next_id += 1;
                }
                BlockEdit::Delete(index) => {
                    rows.remove(index);
                }
                BlockEdit::Paste { at, elements } | BlockEdit::Duplicates { at, elements } => {
                    let labeler = entry_labeler(&candidate, names, self.game, self.definitions_root.as_deref());
                    for index in at..at + elements.len() {
                        rows.insert(
                            index,
                            table_row(
                                &candidate,
                                &self.request.path,
                                index,
                                next_id,
                                None,
                                &labeler,
                            )?,
                        );
                        next_id += 1;
                    }
                }
                _ => return Err("Unsupported block table action".to_owned()),
            }
        }
        self.next_id = next_id;
        self.changed = candidate
            .write_to_bytes()
            .map_err(|error| error.to_string())?
            != self.baseline_bytes;
        self.tag = candidate;
        self.rows = rows;
        self.status = None;
        self.marked = None;
        let rows = &self.rows;
        self.selected.retain(|id| rows.iter().any(|row| row.id == *id));
        if self.anchor.is_some_and(|id| !self.selected.contains(&id)) {
            self.anchor = None;
        }
        Ok(())
    }

    /// The selected rows' indices, in order.
    pub(in crate::app) fn selected_indices(&self) -> Vec<usize> {
        self.rows
            .iter()
            .enumerate()
            .filter(|(_, row)| self.selected.contains(&row.id))
            .map(|(index, _)| index)
            .collect()
    }

    /// Change the selection for a click on the row at `index`: Ctrl toggles
    /// it, Shift selects the range from the last row clicked.
    pub(in crate::app) fn click_row(&mut self, index: usize, modifiers: egui::Modifiers) {
        let Some(id) = self.rows.get(index).map(|row| row.id) else {
            return;
        };
        let toggle = modifiers.ctrl || modifiers.command;
        if modifiers.shift
            && let Some(from) = self.anchor.and_then(|anchor| self.rows.iter().position(|row| row.id == anchor))
        {
            if !toggle {
                self.selected.clear();
            }
            let (from, to) = (from.min(index), from.max(index));
            self.selected.extend(self.rows[from..=to].iter().map(|row| row.id));
            return;
        }
        if toggle {
            if !self.selected.remove(&id) {
                self.selected.insert(id);
            }
        } else {
            self.selected = [id].into();
        }
        self.anchor = Some(id);
    }

    /// Select the rows `stage_all` just added: those with ids from `first`.
    fn select_added(&mut self, first: u64) {
        self.selected = self.rows.iter().map(|row| row.id).filter(|id| *id >= first).collect();
        self.anchor = self.selected.first().copied();
    }

    /// The selected entries as they stand in the table, renames included.
    fn selected_elements(&self) -> Result<(Vec<blam_tags::TagBlockElement>, usize), String> {
        let candidate = self.candidate()?;
        let field = candidate
            .root()
            .field_path(&self.request.path)
            .ok_or("Block no longer resolves")?;
        let block = field.as_block().ok_or("Field is not a block")?;
        let elements = self
            .selected_indices()
            .into_iter()
            .map(|index| block.element_snapshot(index).ok_or("Entry no longer resolves"))
            .collect::<Result<Vec<_>, _>>()?;
        Ok((elements, block.element_size()))
    }

    /// The selected entries, for the block clipboard. Pasting them in the
    /// tag, or in another tag with this block, inserts them all.
    pub(in crate::app) fn copy_selection(&self) -> Result<BlockClipboard, String> {
        let (elements, element_size) = self.selected_elements()?;
        if elements.is_empty() {
            return Err("Select the entries to copy first".to_owned());
        }
        Ok(BlockClipboard {
            game: self.game,
            group_tag: self.tag.group().tag,
            block_path: self.request.path.clone(),
            label: self.request.label.clone(),
            element_size: Some(element_size),
            whole_block: false,
            elements: elements.into(),
            id: BlockClipboard::next_id(),
        })
    }

    /// How many entries `clip` would paste here, or why it can't.
    pub(in crate::app) fn paste_count(&self, clip: Option<&BlockClipboard>) -> Result<usize, &'static str> {
        use crate::app::editor::fields::PasteGate;
        let clip = clip.ok_or("Copy entries from this block first")?;
        let element_size = self
            .tag
            .root()
            .field_path(&self.request.path)
            .and_then(|field| field.as_block())
            .map(|block| block.element_size());
        match clip.paste_gate(self.game, self.tag.group().tag, &self.request.path, element_size) {
            PasteGate::Ready { count, .. } => Ok(count),
            PasteGate::Empty => Err("The copied entries come from a different block"),
            PasteGate::OtherGame => Err("The copied entries come from another game's tag"),
            PasteGate::VersionMismatch => {
                Err("The copied entries use a different struct version and cannot be pasted here")
            }
        }
    }

    /// Insert `clip`'s entries after the selection (at the end when nothing
    /// is selected), and select them.
    pub(in crate::app) fn paste(&mut self, clip: &BlockClipboard, names: &TagNameIndex) -> Result<(), String> {
        self.paste_count(Some(clip))?;
        // The cut mark goes only once the move has happened: taken first, a
        // failed move left the cut a plain copy, and the next Paste inserted
        // duplicates instead of moving.
        if let Some(ids) = self
            .marked
            .as_ref()
            .filter(|mark| mark.cut && mark.clip == clip.id)
            .map(|mark| mark.ids.clone())
        {
            self.move_cut(&ids, names)?;
            self.marked = None;
            return Ok(());
        }
        let at = self.selected_indices().last().map_or(self.rows.len(), |last| last + 1);
        let first = self.next_id;
        self.stage_all(vec![BlockEdit::Paste { at, elements: clip.elements.clone() }], names)?;
        self.select_added(first);
        Ok(())
    }

    /// Copy the selection, and mark it as copied, or as cut: cut entries
    /// stay until a paste in the table moves them.
    pub(in crate::app) fn mark_selection(&mut self, cut: bool) -> Result<BlockClipboard, String> {
        let clip = self.copy_selection()?;
        self.marked = Some(crate::app::editor::state::BlockTableMark { cut, ids: self.selected.clone(), clip: clip.id });
        Ok(clip)
    }

    /// The selected entries' names, one a line, for the system clipboard;
    /// "3 variants entries" when none has a name.
    pub(in crate::app) fn clipboard_text(&self, clip: &BlockClipboard) -> String {
        let names: Vec<&str> = self
            .rows
            .iter()
            .filter(|row| self.selected.contains(&row.id))
            .map(|row| row.name.as_str())
            .collect();
        if names.iter().all(|name| name.trim().is_empty()) {
            clip.summary_text()
        } else {
            names.join("\n")
        }
    }

    /// The block clipboard now holds `clip`: marks from an earlier copy or
    /// cut clear, and those rows stay where they are.
    pub(in crate::app) fn clipboard_changed(&mut self, clip: Option<&BlockClipboard>) {
        if let (Some(mark), Some(clip)) = (&self.marked, clip)
            && clip.id > mark.clip
        {
            self.marked = None;
        }
    }

    /// Move the cut rows, in order, to after the selection's last row that
    /// was not cut, and select them. With only cut rows selected (a paste
    /// straight after the cut) they stay where they are; with nothing
    /// selected they go to the end.
    fn move_cut(&mut self, cut: &std::collections::BTreeSet<u64>, names: &TagNameIndex) -> Result<(), String> {
        if !self.selected.is_empty() && self.selected.is_subset(cut) {
            self.selected.clone_from(cut);
            self.anchor = self.selected.first().copied();
            return Ok(());
        }
        let before = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| self.selected.contains(&row.id) && !cut.contains(&row.id))
            .map(|(index, _)| index + 1)
            .next_back()
            .unwrap_or(self.rows.len());
        let (moving, staying): (Vec<usize>, Vec<usize>) =
            (0..self.rows.len()).partition(|&index| cut.contains(&self.rows[index].id));
        let at = staying.iter().filter(|&&index| index < before).count();
        let order: Vec<usize> = staying[..at].iter().chain(&moving).chain(&staying[at..]).copied().collect();
        if order.iter().copied().ne(0..self.rows.len()) {
            self.stage_all(vec![BlockEdit::Reorder { order }], names)?;
        }
        self.selected.clone_from(cut);
        self.anchor = self.selected.first().copied();
        Ok(())
    }

    /// Copies of the selected entries, together after the last of them, and
    /// select the copies.
    pub(in crate::app) fn duplicate_selection(&mut self, names: &TagNameIndex) -> Result<(), String> {
        let (elements, _) = self.selected_elements()?;
        let Some(&last) = self.selected_indices().last() else {
            return Ok(());
        };
        let first = self.next_id;
        self.stage_all(vec![BlockEdit::Duplicates { at: last + 1, elements: elements.into() }], names)?;
        self.select_added(first);
        Ok(())
    }

    /// Insert as many blank entries as are selected, above (or below) each
    /// run of selected rows, as the Strings editor does, and select them.
    pub(in crate::app) fn insert_selection(&mut self, below: bool, names: &TagNameIndex) -> Result<(), String> {
        let mut runs: Vec<(usize, usize)> = Vec::new();
        for index in self.selected_indices() {
            match runs.last_mut() {
                Some((start, count)) if *start + *count == index => *count += 1,
                _ => runs.push((index, 1)),
            }
        }
        let inserts = runs
            .into_iter()
            .rev()
            .flat_map(|(start, count)| {
                let at = if below { start + count } else { start };
                std::iter::repeat_n(BlockEdit::Insert(at), count)
            })
            .collect::<Vec<_>>();
        if inserts.is_empty() {
            return Ok(());
        }
        let first = self.next_id;
        self.stage_all(inserts, names)?;
        self.select_added(first);
        Ok(())
    }

    /// Delete the selected entries, as one change.
    pub(in crate::app) fn delete_selection(&mut self, names: &TagNameIndex) -> Result<(), String> {
        let deletes = self
            .selected_indices()
            .into_iter()
            .rev()
            .map(BlockEdit::Delete)
            .collect::<Vec<_>>();
        if deletes.is_empty() {
            return Ok(());
        }
        self.stage_all(deletes, names)
    }
}

/// The block table for the block at `request.path` in `doc`: a private copy of
/// the tag that every staged change edits, and the rows it lists.
pub(in crate::app) fn block_table_for(
    kit: KitId,
    key: &str,
    doc: &TagDocument,
    source: Option<&LoadedSourceData>,
    names: &TagNameIndex,
    request: BlockTableRequest,
) -> Result<BlockTableState, String> {
    let baseline_bytes = doc.tag().write_to_bytes().map_err(|error| error.to_string())?;
    let game = source.and_then(|source| source.game);
    let definitions_root = source.and_then(|source| match &source.source {
        TagSource::LooseFolder {
            definitions_root, ..
        } => Some(definitions_root.clone()),
        _ => None,
    });
    // The staged copy is a clone; the baseline stays as bytes because
    // "unchanged" is asked of what Save would write (`TagFile` has no
    // equality of its own).
    let tag = doc.tag().clone();
    let request_selected = request.selected;
    let count = tag
        .root()
        .field_path(&request.path)
        .and_then(|field| field.as_block())
        .ok_or("Field is not a block")?
        .len();
    let labeler = entry_labeler(&tag, names, game, definitions_root.as_deref());
    let rows = (0..count)
        .map(|index| table_row(&tag, &request.path, index, index as u64, Some(index), &labeler))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(BlockTableState {
        kit,
        tag_key: key.to_owned(),
        request,
        stamp: doc.content_stamp(),
        game,
        definitions_root,
        tag,
        baseline_bytes,
        rows,
        next_id: count as u64,
        status: None,
        changed: false,
        // Starts on the entry the editor had selected.
        selected: (request_selected < count).then_some(request_selected as u64).into_iter().collect(),
        anchor: (request_selected < count).then_some(request_selected as u64),
        marked: None,
        keys_active: false,
        menu_rect: None,
    })
}

impl Baboon {
    /// Commit the open block table's staged changes to its document, as one
    /// undo step. A refusal leaves the table open with the reason.
    pub(in crate::app) fn save_block_table(&mut self, ctx: &egui::Context) {
        let Some(mut table) = self.dialogs.close::<BlockTableState>() else {
            return;
        };
        let result = (|| {
            let kit_index = self
                .model
                .kit_index(table.kit)
                .ok_or("The editing kit is closed")?;
            if self.model.editing_kit_is_read_only(kit_index) {
                return Err("This editing kit is read-only".to_owned());
            }
            if super::hud_messages::is_hud_message_block_path(&table.request.path)
                && self.hud_message_usage(kit_index, &table.tag_key).locked(self.model.prefs.expert_mode)
                && table.has_changes() {
                return Err(super::hud_messages::EXPERT_REQUIRED.to_owned());
            }
            let doc = self.model.kits[kit_index]
                .parsed_tags
                .get_mut(&table.tag_key)
                .ok_or("Tag is no longer open")?;
            let Some(committed) = commit_table_document(&table, doc)? else {
                return Ok(());
            };
            // An unfinished edit from before the table opened would write an
            // entry's old name back over the one given here.
            self.views[table.kit].edit_buffers.forget_tag(&table.tag_key);
            self.commit_documents(kit_index, vec![(table.tag_key.clone(), committed)]);
            let selected = table
                .rows
                .iter()
                .position(|row| row.original_index == Some(table.request.selected))
                .unwrap_or(0);
            ctx.data_mut(|data| {
                data.insert_temp(
                    crate::app::editor::state::field_widget_id(
                        &table.request.view_scope,
                        &table.tag_key,
                        ("block_sel", table.request.path.as_str()),
                    ),
                    selected,
                )
            });
            self.model.info(format!("Reorganized {} (unsaved)", table.request.label));
            Ok(())
        })();
        if let Err(error) = result {
            table.status = Some(error);
            self.dialogs.open(table);
        }
    }
}

/// Take the table's staged entries into `doc` as one undo step. `None`: they
/// are what the document holds already.
fn commit_table_document(table: &BlockTableState, doc: &mut TagDocument) -> Result<Option<Committed>, String> {
    const MOVED: &str = "This tag changed while the table was open. Cancel and reopen the table to use its latest contents.";
    // Before the table's own check of its rows, whose reason would mislead.
    if doc.content_stamp() != table.stamp {
        return Err(MOVED.to_owned());
    }
    let candidate = table.candidate()?;
    // Returning to the original order/name makes Save a harmless no-op.
    if candidate
        .write_to_bytes()
        .map_err(|error| error.to_string())?
        == table.baseline_bytes
    {
        return Ok(None);
    }
    doc.replace_with(table.stamp, Arc::new(candidate), "Reorganize Block Entries")
        .map(Some)
        .map_err(|_| MOVED.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn add(tag: &mut TagFile, path: &str, count: usize) {
        for _ in 0..count {
            apply_one_block_op(
                tag,
                &BlockOp {
                    path: path.to_owned(),
                    kind: BlockEdit::Add,
                },
            )
            .unwrap();
        }
    }

    fn fixture() -> TagFile {
        let mut tag =
            TagFile::new(crate::app::test_definition_path("halo2_mcc/model.json")).unwrap();
        add(&mut tag, "variants", 3);
        for index in 0..3 {
            let base = format!("variants[{index}]");
            apply_field_edit(
                &mut tag,
                &format!("{base}/name"),
                &format!("variant_{index}"),
            )
            .unwrap();
            add(&mut tag, &format!("{base}/regions"), 1);
            let region = format!("{base}/regions[0]");
            apply_field_edit(
                &mut tag,
                &format!("{region}/region name"),
                &format!("region_{index}"),
            )
            .unwrap();
            apply_field_edit(
                &mut tag,
                &format!("{region}/parent variant"),
                &((index + 1) % 3).to_string(),
            )
            .unwrap();
            add(&mut tag, &format!("{region}/permutations"), index + 1);
            for permutation in 0..=index {
                apply_field_edit(
                    &mut tag,
                    &format!("{region}/permutations[{permutation}]/permutation name"),
                    &format!("permutation_{index}_{permutation}"),
                )
                .unwrap();
            }
        }
        tag
    }

    /// An entry with no name field to edit shows the label the game's editor
    /// gives it, not Baboon's guess: H3 chud skins are named by Guerilla's
    /// skin table.
    #[test]
    fn nameless_rows_show_the_editors_label() {
        let chud = crate::core::test_kits::h3ek_tags().join("ui/chud/globals.chud_globals_definition");
        if !chud.exists() {
            eprintln!("skipped: set BLAM_TEST_H3EK");
            return;
        }
        let defs = crate::core::bundled::locate_definitions_root();
        let game = Some(GameId::Halo3);
        let tag = crate::core::source::read_tag_at_path(&chud, game, Some(&defs), u32::from_be_bytes(*b"chgd")).unwrap();
        let names = TagNameIndex::default();
        let row = table_row(&tag, "skins", 1, 1, Some(1), &entry_labeler(&tag, &names, game, Some(&defs))).unwrap();
        assert_eq!(row.name_field, None);
        assert_eq!(row.name, "dervish");
    }

    fn staged(tag: &TagFile) -> BlockTableState {
        let baseline_bytes = tag.write_to_bytes().unwrap();
        let game = matches!(tag.container, blam_tags::tag_files::single_tag_file::TagContainer::Classic { .. })
            .then_some(GameId::Halo2);
        let definitions_root = game.as_ref().map(|_| {
            crate::app::test_definition_path("halo2_mcc/model.json")
                .parent()
                .unwrap()
                .parent()
                .unwrap()
                .to_path_buf()
        });
        let tag = crate::core::source::read_tag_from_bytes(
            &baseline_bytes,
            game,
            definitions_root.as_deref(),
            tag.group().tag,
        )
        .unwrap();
        let names = TagNameIndex::default();
        let labeler = entry_labeler(&tag, &names, None, None);
        let rows = (0..3)
            .map(|index| {
                table_row(&tag, "variants", index, index as u64, Some(index), &labeler).unwrap()
            })
            .collect();
        BlockTableState {
            kit: KitId(1),
            tag_key: "test".to_owned(),
            request: BlockTableRequest {
                path: "variants".to_owned(),
                label: "Variants".to_owned(),
                view_scope: "test".to_owned(),
                selected: 0,
            },
            stamp: crate::core::document::ContentStamp { document: 1, revision: 0 },
            game,
            definitions_root,
            tag,
            baseline_bytes,
            rows,
            next_id: 3,
            selected: Default::default(),
            anchor: None,
            marked: None,
            keys_active: false,
            menu_rect: None,
            status: None,
            changed: false,
        }
    }

    #[test]
    fn staged_reorder_and_rename_keep_nested_data_and_references_attached() {
        let live = fixture();
        let mut table = staged(&live);
        table.rows[2].name = "renamed_variant".to_owned();
        table
            .stage(
                BlockEdit::Reorder {
                    order: vec![2, 0, 1],
                },
                &TagNameIndex::default(),
            )
            .unwrap();
        assert_eq!(
            table
                .rows
                .iter()
                .map(|row| row.original_index)
                .collect::<Vec<_>>(),
            vec![Some(2), Some(0), Some(1)]
        );
        assert_eq!(table.rows[0].name, "renamed_variant");
        assert!(table.has_changes());
        let saved = TagFile::read_from_bytes(&table.candidate().unwrap().write_to_bytes().unwrap())
            .unwrap();
        for (new, old) in [2, 0, 1].into_iter().enumerate() {
            let region_path = format!("variants[{new}]/regions[0]");
            let region = saved.root().descend(&region_path).unwrap();
            assert_eq!(
                region
                    .field_path("region name")
                    .unwrap()
                    .value()
                    .as_ref()
                    .and_then(stringish_label),
                Some(format!("region_{old}"))
            );
            let parent_old = (old + 1) % 3;
            let parent_new = [2, 0, 1]
                .iter()
                .position(|index| *index == parent_old)
                .unwrap();
            assert_eq!(
                region.read_int_any("parent variant"),
                Some(parent_new as i128)
            );
            let permutations = region
                .field_path("permutations")
                .unwrap()
                .as_block()
                .unwrap();
            assert_eq!(permutations.len(), old + 1);
            for permutation in 0..=old {
                assert_eq!(
                    first_named_string_label(permutations.element(permutation).unwrap()),
                    Some(format!("permutation_{old}_{permutation}"))
                );
            }
        }
    }

    #[test]
    fn staged_insert_duplicate_delete_preserve_identity_and_reference_targets() {
        let live = fixture();
        let mut table = staged(&live);
        let names = TagNameIndex::default();
        table.rows[0].name = "renamed".to_owned();
        table.stage(BlockEdit::Duplicate(0), &names).unwrap();
        assert_eq!(table.rows[1].original_index, None);
        assert_eq!(table.rows[1].name, "renamed");
        assert_eq!(
            table
                .tag
                .root()
                .descend("variants[1]/regions[0]")
                .unwrap()
                .read_int_any("parent variant"),
            Some(2)
        );
        table.stage(BlockEdit::Insert(0), &names).unwrap();
        assert_eq!(table.rows[0].original_index, None);
        // Remove original variant 1. Both copies of variant 0 referenced it.
        table.stage(BlockEdit::Delete(3), &names).unwrap();
        for index in [1, 2] {
            let region = table
                .tag
                .root()
                .descend(&format!("variants[{index}]/regions[0]"))
                .unwrap();
            assert_eq!(region.read_int_any("parent variant"), Some(-1));
            assert_eq!(
                region
                    .field_path("permutations")
                    .unwrap()
                    .as_block()
                    .unwrap()
                    .len(),
                1
            );
        }
        assert_eq!(table.rows[3].original_index, Some(2));
        assert_eq!(
            table
                .tag
                .root()
                .descend("variants[3]/regions[0]")
                .unwrap()
                .read_int_any("parent variant"),
            Some(1)
        );
    }

    #[test]
    fn returning_to_original_order_is_a_noop_and_invalid_order_is_atomic() {
        let live = fixture();
        let mut table = staged(&live);
        let names = TagNameIndex::default();
        let before = table.tag.write_to_bytes().unwrap();
        assert!(
            table
                .stage(
                    BlockEdit::Reorder {
                        order: vec![1, 1, 2]
                    },
                    &names
                )
                .is_err()
        );
        assert_eq!(table.tag.write_to_bytes().unwrap(), before);
        table
            .stage(
                BlockEdit::Reorder {
                    order: vec![2, 0, 1],
                },
                &names,
            )
            .unwrap();
        table
            .stage(
                BlockEdit::Reorder {
                    order: vec![1, 2, 0],
                },
                &names,
            )
            .unwrap();
        assert!(!table.has_changes());
        assert_eq!(table.tag.write_to_bytes().unwrap(), before);
    }

    #[test]
    fn save_is_one_undo_step_and_conflicts_or_failed_names_leave_document_untouched() {
        let mut doc = TagDocument::clean(fixture());
        let before = doc.tag().write_to_bytes().unwrap();
        let mut table = staged(doc.tag());
        table.stamp = doc.content_stamp();
        assert!(commit_table_document(&table, &mut doc).unwrap().is_none());
        assert!(!doc.dirty.is_set());
        assert!(!doc.journal.can_undo());
        table.rows[1].name = "renamed".to_owned();
        table
            .stage(
                BlockEdit::Reorder {
                    order: vec![2, 0, 1],
                },
                &TagNameIndex::default(),
            )
            .unwrap();
        let from = doc.version();
        let committed = commit_table_document(&table, &mut doc).unwrap().expect("the entries moved");
        assert!(committed.from.same(&from) && committed.to.same(&doc.version()), "one change covers it all");
        assert!(committed.layout_changed);
        let after = doc.tag().write_to_bytes().unwrap();
        assert!(doc.dirty.is_set());
        let step = |doc: &mut TagDocument, redo| {
            let stepped = doc.step(redo, |_| Err("a step of this session is no bytes".to_owned()));
            stepped.expect("a step").expect("the tag it holds").1
        };
        assert_eq!(step(&mut doc, false), "Reorganize Block Entries");
        assert!(
            doc.tag().write_to_bytes().unwrap() == before,
            "undo restores the exact original bytes"
        );
        assert!(
            !doc.journal.can_undo(),
            "the entire staged session is one step"
        );
        step(&mut doc, true);
        assert!(doc.tag().write_to_bytes().unwrap() == after, "redo restores the staged commit");

        let mut doc = TagDocument::clean(fixture());
        let before_failed_name = doc.tag().write_to_bytes().unwrap();
        let mut table = staged(doc.tag());
        table.stamp = doc.content_stamp();
        table.rows[0].name_field = Some("no such field".to_owned());
        table.rows[0].name = "bad".to_owned();
        assert!(commit_table_document(&table, &mut doc).is_err());
        assert!(
            doc.tag().write_to_bytes().unwrap() == before_failed_name,
            "a failed rename leaves the live document untouched"
        );
        assert!(!doc.dirty.is_set());
        assert!(!doc.journal.can_undo());

        let mut table = staged(doc.tag());
        table.stamp = doc.content_stamp();
        table.rows[0].name = "staged_name".to_owned();
        let _ = doc.test_edit(|tag| {
            apply_field_edit(tag, "variants[2]/name", "concurrent_name").unwrap();
        });
        let concurrent = doc.tag().write_to_bytes().unwrap();
        assert!(
            commit_table_document(&table, &mut doc)
                .unwrap_err()
                .contains("changed while")
        );
        assert_eq!(doc.tag().write_to_bytes().unwrap(), concurrent);
        assert_eq!(step(&mut doc, false), "Edit", "the concurrent edit is the only step");
        assert!(!doc.journal.can_undo());
    }

    #[test]
    fn classic_halo2_table_preserves_nested_entries_and_parent_references() {
        let layout_tag =
            TagFile::new(crate::app::test_definition_path("halo2_mcc/model.json")).unwrap();
        let mut header = vec![0; 64];
        header[36..40].copy_from_slice(&layout_tag.group().tag.to_le_bytes());
        header[60..64].copy_from_slice(b"!MLB");
        // Real classic root header: MCC-created tags have no classic root header.
        header.extend_from_slice(b"dfbt");
        header.extend_from_slice(&1u32.to_le_bytes());
        header.extend_from_slice(&1u32.to_le_bytes());
        header.extend_from_slice(&(layout_tag.root().raw().len() as u32).to_le_bytes());
        header.resize(header.len() + layout_tag.root().raw().len(), 0);
        let definitions_root = crate::app::test_definition_path("halo2_mcc/model.json")
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .to_path_buf();
        let mut live = crate::core::source::read_tag_from_bytes(
            &header,
            Some(GameId::Halo2),
            Some(&definitions_root),
            layout_tag.group().tag,
        )
        .unwrap();
        add(&mut live, "variants", 3);
        for index in 0..3 {
            let base = format!("variants[{index}]");
            apply_field_edit(
                &mut live,
                &format!("{base}/name"),
                &format!("variant_{index}"),
            )
            .unwrap();
            add(&mut live, &format!("{base}/regions"), 1);
            let region = format!("{base}/regions[0]");
            apply_field_edit(
                &mut live,
                &format!("{region}/parent variant"),
                &((index + 1) % 3).to_string(),
            )
            .unwrap();
            add(&mut live, &format!("{region}/permutations"), index + 1);
        }
        let mut table = staged(&live);
        table
            .stage(
                BlockEdit::Reorder {
                    order: vec![2, 0, 1],
                },
                &TagNameIndex::default(),
            )
            .unwrap();
        table.rows[0].name = "renamed_classic".to_owned();
        let candidate = table.candidate().unwrap();
        let saved = crate::core::source::read_tag_from_bytes(
            &candidate.write_to_bytes().unwrap(),
            table.game,
            table.definitions_root.as_deref(),
            candidate.group().tag,
        )
        .unwrap();
        assert_eq!(
            first_named_string_label(saved.root().descend("variants[0]").unwrap()),
            Some("renamed_classic".to_owned())
        );
        let region = saved.root().descend("variants[0]/regions[0]").unwrap();
        assert_eq!(region.read_int_any("parent variant"), Some(1));
        assert_eq!(
            region
                .field_path("permutations")
                .unwrap()
                .as_block()
                .unwrap()
                .len(),
            3
        );
    }

    fn names_of(table: &BlockTableState) -> Vec<String> {
        table.rows.iter().map(|row| row.name.clone()).collect()
    }

    fn select(table: &mut BlockTableState, indices: &[usize]) {
        table.selected = indices.iter().map(|&index| table.rows[index].id).collect();
        table.anchor = indices.first().map(|&index| table.rows[index].id);
    }

    #[test]
    fn clicks_select_rows_like_the_strings_editor() {
        let mut table = staged(&fixture());
        let ctrl = egui::Modifiers { ctrl: true, command: true, ..Default::default() };
        let shift = egui::Modifiers { shift: true, ..Default::default() };
        table.click_row(0, egui::Modifiers::NONE);
        assert_eq!(table.selected_indices(), vec![0]);
        table.click_row(2, ctrl);
        assert_eq!(table.selected_indices(), vec![0, 2]);
        table.click_row(2, ctrl);
        assert_eq!(table.selected_indices(), vec![0], "Ctrl-click toggles");
        table.click_row(2, ctrl);
        table.click_row(1, shift);
        assert_eq!(table.selected_indices(), vec![1, 2], "Shift ranges from the last row clicked");
        table.click_row(0, egui::Modifiers::NONE);
        table.click_row(1, ctrl | shift);
        table.click_row(2, egui::Modifiers::NONE);
        assert_eq!(table.selected_indices(), vec![2]);
    }

    #[test]
    fn copied_entries_paste_after_the_selection_in_another_table() {
        let names = TagNameIndex::default();
        let mut from = staged(&fixture());
        from.rows[2].name = "renamed".to_owned();
        select(&mut from, &[0, 2]);
        let clip = from.copy_selection().unwrap();
        assert_eq!(clip.elements.len(), 2);
        assert!(!clip.whole_block);

        let mut to = staged(&fixture());
        select(&mut to, &[0]);
        assert_eq!(to.paste_count(Some(&clip)), Ok(2));
        to.paste(&clip, &names).unwrap();
        assert_eq!(names_of(&to), ["variant_0", "variant_0", "renamed", "variant_1", "variant_2"]);
        assert_eq!(to.selected_indices(), vec![1, 2], "the pasted entries are selected");
        let pasted = to.tag.root().descend("variants[2]/regions[0]").unwrap();
        assert_eq!(
            pasted.field_path("permutations").unwrap().as_block().unwrap().len(),
            3,
            "nested blocks come along"
        );
        // A same-block index inside a pasted entry is left as authored (it
        // came from another tag), while the entries already here that the
        // paste pushed along are renumbered: variant_1 and variant_2 moved
        // from 1 and 2 to 3 and 4.
        let parents: Vec<Option<i128>> = (0..to.rows.len())
            .map(|index| {
                to.tag
                    .root()
                    .descend(&format!("variants[{index}]/regions[0]"))
                    .and_then(|region| region.read_int_any("parent variant"))
            })
            .collect();
        assert_eq!(parents, [Some(3), Some(1), Some(0), Some(4), Some(0)]);
        assert!(to.has_changes());

        // Nothing selected: they go at the end.
        to.selected.clear();
        to.paste(&clip, &names).unwrap();
        assert_eq!(to.rows.len(), 7);
        assert_eq!(to.selected_indices(), vec![5, 6]);

        let other = BlockClipboard { block_path: "variants[0]/regions".to_owned(), ..clip.clone() };
        assert!(to.paste_count(Some(&other)).is_err(), "only the same block pastes");
        assert!(to.paste_count(None).is_err());

        // Another game's tag can share the group, the block and even the element
        // size while its fields differ: the same entries are refused there, by the
        // rule the field tree's block headers use too.
        assert_eq!(clip.game, to.game, "the copy records the game it came from");
        let mut elsewhere = staged(&fixture());
        elsewhere.game = Some(GameId::Halo3Odst);
        assert_eq!(
            elsewhere.paste_count(Some(&clip)),
            Err("The copied entries come from another game's tag")
        );
        assert!(matches!(
            clip.paste_gate(Some(GameId::Halo3Odst), elsewhere.tag.group().tag, &elsewhere.request.path, Some(clip.element_size.unwrap())),
            crate::app::editor::fields::PasteGate::OtherGame
        ));
    }

    #[test]
    fn insert_adds_blank_entries_beside_each_run_of_the_selection() {
        let names = TagNameIndex::default();
        let mut table = staged(&fixture());
        select(&mut table, &[0, 2]);
        table.insert_selection(true, &names).unwrap();
        assert_eq!(names_of(&table)[0], "variant_0");
        assert_eq!(names_of(&table)[2], "variant_1");
        assert_eq!(names_of(&table)[3], "variant_2");
        assert_eq!(table.rows.len(), 5);
        assert_eq!(table.selected_indices(), vec![1, 4], "a blank below each, selected");
        assert_eq!(table.rows[1].original_index, None);
        assert_eq!(table.rows[4].original_index, None);
        select(&mut table, &[2, 3]);
        table.insert_selection(false, &names).unwrap();
        assert_eq!(table.rows.len(), 7);
        assert_eq!(table.selected_indices(), vec![2, 3], "two above the run of two");
        assert_eq!(names_of(&table)[4], "variant_1");
    }

    #[test]
    fn cut_entries_stay_marked_until_a_paste_moves_them() {
        let names = TagNameIndex::default();
        let mut table = staged(&fixture());
        select(&mut table, &[0]);
        let clip = table.mark_selection(true).unwrap();
        assert_eq!(names_of(&table), ["variant_0", "variant_1", "variant_2"], "cutting removes nothing yet");
        assert!(table.marked.as_ref().is_some_and(|mark| mark.cut));
        select(&mut table, &[2]);
        table.paste(&clip, &names).unwrap();
        assert_eq!(names_of(&table), ["variant_1", "variant_2", "variant_0"], "the paste moves them");
        assert_eq!(table.selected_indices(), vec![2]);
        assert!(table.marked.is_none());
        // variant_1's region points at variant_2, which is now index 1.
        assert_eq!(
            table.tag.root().descend("variants[0]/regions[0]").unwrap().read_int_any("parent variant"),
            Some(1)
        );

        // The system clipboard gets text too, so Ctrl+V reaches the table:
        // the entries' names, or a count when they have none.
        assert_eq!(table.clipboard_text(&clip), "variant_0");
        assert_eq!(clip.summary_text(), format!("1 '{}' entry", clip.label));
        let two = BlockClipboard { elements: vec![clip.elements[0].clone(); 2].into(), ..clip.clone() };
        assert_eq!(two.summary_text(), format!("2 '{}' entries", clip.label));

        // Pasting straight after the cut leaves the rows where they are.
        select(&mut table, &[1]);
        let clip = table.mark_selection(true).unwrap();
        table.paste(&clip, &names).unwrap();
        assert_eq!(names_of(&table), ["variant_1", "variant_2", "variant_0"], "cut and paste in place");
        assert_eq!(table.selected_indices(), vec![1]);
        assert!(table.marked.is_none());

        // A later copy replaces the cut: its marks clear, the rows stay, and
        // Paste inserts the new copy.
        select(&mut table, &[0]);
        let cut = table.mark_selection(true).unwrap();
        select(&mut table, &[2]);
        let later = BlockClipboard { id: BlockClipboard::next_id(), ..table.copy_selection().unwrap() };
        table.clipboard_changed(Some(&cut));
        assert!(table.marked.is_some(), "the cut's own copy keeps its marks");
        table.clipboard_changed(Some(&later));
        assert!(table.marked.is_none(), "a later copy clears them");
        table.paste(&later, &names).unwrap();
        assert_eq!(names_of(&table), ["variant_1", "variant_2", "variant_0", "variant_0"], "nothing moved");

        // A copy stays marked until the next change, then pastes copies.
        select(&mut table, &[0]);
        let copy = table.mark_selection(false).unwrap();
        assert!(table.marked.as_ref().is_some_and(|mark| !mark.cut));
        table.paste(&copy, &names).unwrap();
        assert_eq!(table.rows.len(), 5);
        assert!(table.marked.is_none(), "a change ends the marks");
    }

    /// A duplicate's index fields mean what the original's do. Each variant's
    /// region names the next variant (0 -> 1 -> 2 -> 0). Copies inserted after
    /// the selection push the variants behind them along, and a copy -- not only
    /// the original -- must follow the entry it named. Staging the copies as a
    /// paste left them pointing at whatever now sat at the old index: duplicating
    /// variant 1 alone made its copy name itself instead of variant 2.
    #[test]
    fn duplicated_entries_keep_naming_the_entries_their_originals_name() {
        let names = TagNameIndex::default();
        let parents = |table: &BlockTableState| -> Vec<Option<i128>> {
            (0..table.rows.len())
                .map(|index| {
                    table
                        .tag
                        .root()
                        .descend(&format!("variants[{index}]/regions[0]"))
                        .and_then(|region| region.read_int_any("parent variant"))
                })
                .collect()
        };

        let mut one = staged(&fixture());
        select(&mut one, &[1]);
        one.duplicate_selection(&names).unwrap();
        assert_eq!(names_of(&one), ["variant_0", "variant_1", "variant_1", "variant_2"]);
        assert_eq!(parents(&one), [Some(1), Some(3), Some(3), Some(0)], "the copy no longer names variant_2");

        let mut two = staged(&fixture());
        select(&mut two, &[0, 1]);
        two.duplicate_selection(&names).unwrap();
        assert_eq!(names_of(&two), ["variant_0", "variant_1", "variant_0", "variant_1", "variant_2"]);
        assert_eq!(parents(&two), [Some(1), Some(4), Some(1), Some(4), Some(0)]);
    }

    #[test]
    fn the_selection_duplicates_together_and_deletes_in_one_change() {
        let names = TagNameIndex::default();
        let mut table = staged(&fixture());
        select(&mut table, &[0, 1]);
        table.duplicate_selection(&names).unwrap();
        assert_eq!(names_of(&table), ["variant_0", "variant_1", "variant_0", "variant_1", "variant_2"]);
        assert_eq!(table.selected_indices(), vec![2, 3], "the copies are selected");
        table.delete_selection(&names).unwrap();
        assert_eq!(names_of(&table), ["variant_0", "variant_1", "variant_2"]);
        assert!(table.selected.is_empty());
        assert_eq!(
            table.rows.iter().map(|row| row.original_index).collect::<Vec<_>>(),
            vec![Some(0), Some(1), Some(2)]
        );
        select(&mut table, &[0, 2]);
        table.delete_selection(&names).unwrap();
        assert_eq!(names_of(&table), ["variant_1"]);
        // The surviving variant's region pointed at variant 2, now gone.
        assert_eq!(
            table.tag.root().descend("variants[0]/regions[0]").unwrap().read_int_any("parent variant"),
            Some(-1)
        );
    }
    /// A run of deletes staged together leaves the tag as the same deletes
    /// applied one at a time do: references into the block remapped once,
    /// the deleted entries' referrers unset, whichever order the run names
    /// them in. A run with an index out of range stages nothing.
    #[test]
    fn a_run_of_deletes_is_the_same_tag_as_deleting_one_at_a_time() {
        let names = TagNameIndex::default();
        for deletes in [vec![2, 0], vec![0, 1], vec![1, 0, 0]] {
            let mut table = staged(&fixture());
            let mut one_at_a_time = table.tag.clone();
            let targets = crate::core::index_targets::load(table.definitions_root.as_deref(), table.game, false).unwrap();
            for &at in &deletes {
                apply_one_block_op_with_targets(
                    &mut one_at_a_time,
                    &BlockOp { path: "variants".to_owned(), kind: BlockEdit::Delete(at) },
                    &targets,
                )
                .unwrap();
            }
            let mut expected_names = vec!["variant_0", "variant_1", "variant_2"];
            for &at in &deletes {
                expected_names.remove(at);
            }
            table.stage_all(deletes.iter().copied().map(BlockEdit::Delete).collect(), &names).unwrap();
            assert_eq!(names_of(&table), expected_names, "{deletes:?}");
            assert_eq!(table.tag.write_to_bytes().unwrap(), one_at_a_time.write_to_bytes().unwrap(), "{deletes:?}");
        }
        // Deleting 1 then 0 leaves variant_2, whose region named variant 0:
        // unset, where remapping by the first delete alone would have left
        // it naming variant 0's old place, the survivor itself.
        let mut table = staged(&fixture());
        table.stage_all(vec![BlockEdit::Delete(1), BlockEdit::Delete(0)], &names).unwrap();
        assert_eq!(names_of(&table), ["variant_2"]);
        assert_eq!(
            table.tag.root().descend("variants[0]/regions[0]").unwrap().read_int_any("parent variant"),
            Some(-1)
        );

        let mut table = staged(&fixture());
        let before = table.tag.write_to_bytes().unwrap();
        assert!(table.stage_all(vec![BlockEdit::Delete(1), BlockEdit::Delete(5)], &names).is_err());
        assert_eq!(names_of(&table), ["variant_0", "variant_1", "variant_2"]);
        assert_eq!(table.tag.write_to_bytes().unwrap(), before, "a refused run stages nothing");
    }
}
