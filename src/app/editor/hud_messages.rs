//! HUD message index safety belongs to the editor, not the tag serializer.
//! What uses a list is worked out on a worker, from the tags that may refer to
//! it, and held in `EditorCaches::menus` until one of those changes.
use super::*;
use crate::app::kits::Kit;
use blam_sim::tag_files::Tags;
use blam_tags::string_list::{self as strings, StringEntry, StringListEdit};
use std::collections::BTreeSet;

const HUD_GLOBALS: u32 = u32::from_be_bytes(*b"hudg");
const SCENARIO: u32 = u32::from_be_bytes(*b"scnr");
const GLOBALS: u32 = u32::from_be_bytes(*b"matg");

/// Whether `path` (without field ordinals) names one of a HUD message
/// list's blocks, the ones a locked list refuses to reorder or resize.
pub(in crate::app) fn is_hud_message_block_path(path: &str) -> bool {
    matches!(path, "messages" | "message elements")
}

pub(in crate::app) const EXPERT_REQUIRED: &str = "Global HUD prompts use fixed indexes. Operations that change message slots require Expert Mode.";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::app) enum HudMessageUsage {
    Global,
    Mission,
    #[default]
    Unknown,
}

impl HudMessageUsage {
    pub(in crate::app) fn locked(self, expert: bool) -> bool {
        self == Self::Global && !expert
    }
    pub(in crate::app) fn warning(self) -> &'static str {
        match self {
            Self::Global => {
                "Global HUD prompts use fixed indexes. Changing entry order can make the game display the wrong prompts. Operations that change message slots require Expert Mode."
            }
            Self::Mission => {
                "Mission scripts reference these messages by compiled index. After reordering, inserting, deleting or renaming entries, recompile the referencing scenario's scripts before testing or rebuilding the map. Text-only edits do not require script recompilation."
            }
            Self::Unknown => {
                "HUD message usage could not be determined. Global prompts may use fixed indexes; mission scripts use compiled indexes. Preserve global prompt order, and recompile referencing scenario scripts after reordering, inserting, deleting or renaming mission messages."
            }
        }
    }
}

fn normalized(path: &str) -> String {
    path.trim_end_matches('\0')
        .replace('/', "\\")
        .to_ascii_lowercase()
}
fn reference(tag: &TagFile, field: &str, group: u32) -> Option<String> {
    match tag.root().field_path(field)?.value()? {
        TagFieldData::TagReference(value) => value
            .group_tag_and_name
            .filter(|(g, _)| *g == group)
            .map(|(_, p)| p),
        _ => None,
    }
}

/// The kit's open tags that may refer to a HUD message list.
fn referrers(kit: &Kit) -> impl Iterator<Item = (&String, &TagDocument)> {
    kit.parsed_tags.iter().filter(|(_, doc)| matches!(doc.tag().group().tag, HUD_GLOBALS | SCENARIO))
}

/// The numbers of those documents: which are open decides where a usage is
/// looked for, their contents are among what it read.
pub(in crate::app::editor) fn open_referrers(kit: &Kit) -> Vec<u64> {
    let mut open: Vec<u64> = referrers(kit).map(|(_, doc)| doc.id).collect();
    open.sort_unstable();
    open
}

/// Where to look for what refers to a HUD message list, taken from the kit's
/// lists when it is asked for. The list's own name says nothing.
pub(in crate::app::editor) struct UsageOrder {
    /// The list's tag path, as [`normalized`] writes it.
    target: String,
    /// The open HUD globals and scenarios, by group and path: looked into
    /// before the kit's scan has listed them, and wherever they are.
    open: Vec<(u32, String)>,
    /// The scenarios that reference the list by the kit's reference index.
    referring: Vec<String>,
    entries: Arc<Vec<TagEntry>>,
}

impl UsageOrder {
    pub(in crate::app::editor) fn new(kit: &Kit, source: &LoadedSourceData, entry: &TagEntry) -> Self {
        let path = |entry: &TagEntry| tag_path::without_extension(&entry.display_path).to_owned();
        let target = normalized(&path(entry));
        let mut open: Vec<(u32, String)> = referrers(kit)
            .filter_map(|(key, _)| kit.entry_for_key(key))
            .map(|entry| (entry.group_tag, path(entry)))
            .collect();
        open.sort_unstable();
        let referring = source.reverse_dependencies.as_ref().map_or_else(Vec::new, |index| {
            index
                .dependents_for(strings::HUD_GROUP, &target)
                .iter()
                .filter_map(|key| source.entry_for_key(key))
                .filter(|referrer| referrer.group_tag == SCENARIO)
                .map(path)
                .collect()
        });
        Self { target, open, referring, entries: source.shared_full_entry_set() }
    }

    /// What uses the list. `tags` sees open documents with their unsaved
    /// edits, and notes what was asked. Worker threads only.
    pub(in crate::app::editor) fn work_out(&self, tags: &Tags) -> HudMessageUsage {
        let refers = |group: u32, path: &str| {
            tags.raw((group, path)).is_ok_and(|read| {
                reference(&read, "hud messages", strings::HUD_GROUP).is_some_and(|path| normalized(&path) == self.target)
            })
        };
        let open = |group: u32| self.open.iter().filter(move |(of, _)| *of == group).map(|(_, path)| path.as_str());
        let listed = |group: u32| {
            self.entries
                .iter()
                .filter(move |entry| entry.group_tag == group)
                .map(|entry| tag_path::without_extension(&entry.display_path))
        };
        // The active globals lead to theirs before any folder is listed.
        let active = || {
            let globals = tags.raw((GLOBALS, "globals\\globals")).ok()?;
            reference(&globals, "interface bitmaps[0]/hud globals", HUD_GLOBALS)
        };
        if open(HUD_GLOBALS).any(|path| refers(HUD_GLOBALS, path))
            || active().is_some_and(|path| refers(HUD_GLOBALS, path.trim_end_matches('\0')))
            || listed(HUD_GLOBALS).any(|path| refers(HUD_GLOBALS, path))
        {
            return HudMessageUsage::Global;
        }
        // A scenario beside the list is looked into rather than inferred from
        // its folder or file name. No other scenario is: they are large.
        let folder = |path: &str| path.rsplit_once('\\').map(|(folder, _)| folder.to_owned());
        let own_folder = folder(&self.target);
        if open(SCENARIO).any(|path| refers(SCENARIO, path))
            || self.referring.iter().any(|path| tags.exists((SCENARIO, path.as_str())))
            || listed(SCENARIO).filter(|path| folder(&normalized(path)) == own_folder).any(|path| refers(SCENARIO, path))
        {
            HudMessageUsage::Mission
        } else {
            HudMessageUsage::Unknown
        }
    }
}

/// Whether `after` keeps every message in the slot it had in `before`. The
/// game finds a HUD message by its index, so what matters is position: a
/// message renamed where it stands keeps its slot (an edit in place may
/// rename, as `check_hud_ops` allows), while one that moved to another slot,
/// or a count that changed, does not.
pub(in crate::app) fn same_slots(before: &[StringEntry], after: &[StringEntry]) -> bool {
    let moved = |id: &Option<String>, list: &[StringEntry], at: usize| {
        id.is_some() && list.iter().enumerate().any(|(index, entry)| index != at && entry.id == *id)
    };
    before.len() == after.len()
        && before.iter().zip(after).enumerate().all(|(at, (a, b))| {
            a.id == b.id || (!moved(&b.id, before, at) && !moved(&a.id, after, at))
        })
}

impl Baboon {
    /// As last worked out on a worker; `Unknown` until then, which locks
    /// nothing.
    pub(in crate::app) fn hud_message_usage(&self, index: usize, key: &str) -> HudMessageUsage {
        self.views[self.model.kits[index].id].caches.menus.hud_usage(key)
    }

    fn check_hud_slot_change(&self, index: usize, key: &str) -> Result<(), String> {
        if self.model.prefs.expert_mode {
            return Ok(());
        }
        let menus = &self.views[self.model.kits[index].id].caches.menus;
        if menus.hud_usage_is_stale(key) {
            menus.shown_hud_usage(&self.egui_ctx, key);
            self.make_wanted_menus(index);
            return Err("HUD message usage is being refreshed. Try the slot change again when it is ready.".to_owned());
        }
        if menus.hud_usage(key).locked(false) {
            return Err(EXPERT_REQUIRED.to_owned());
        }
        Ok(())
    }

    pub(in crate::app) fn check_hud_rows(
        &self,
        index: usize,
        key: &str,
        before: &[StringEntry],
        after: &[StringEntry],
    ) -> Result<(), String> {
        if same_slots(before, after) {
            Ok(())
        } else {
            self.check_hud_slot_change(index, key)
        }
    }
    pub(in crate::app) fn check_hud_ops(
        &self,
        index: usize,
        key: &str,
        ops: &DeferredOps,
    ) -> Result<(), String> {
        let menus = &self.views[self.model.kits[index].id].caches.menus;
        if self.model.prefs.expert_mode || (!menus.hud_usage(key).locked(false) && !menus.hud_usage_is_stale(key)) {
            return Ok(());
        }
        // The generic block editor names a block by its resolvable path,
        // `messages#N`, so the ordinal is dropped before comparing: matching
        // the bare name alone let Tag Fields reorder the prompts unchecked.
        if ops.block_ops.iter().any(|op| {
            is_hud_message_block_path(&blam_tags::tag_files::tag_group_editing::block_references::path_without_field_ordinals(&op.path))
        }) {
            return self.check_hud_slot_change(index, key);
        }
        let Some(mut list) = self.model.kits[index]
            .parsed_tags
            .get(key)
            .and_then(|doc| strings::read_string_list(doc.tag()))
        else {
            return Ok(());
        };
        let before = list.entries.clone();
        // Simulate only slot identity; text edits and name edits in place are
        // permitted. Replace imports may remove/reinsert the same ordered names.
        for op in &ops.string_list_ops {
            match &op.edit {
                StringListEdit::Insert { at, entries } if *at <= list.entries.len() => {
                    list.entries.splice(*at..*at, entries.clone());
                }
                StringListEdit::Remove { indices } => {
                    let selected: BTreeSet<_> = indices.iter().copied().collect();
                    list.entries = list
                        .entries
                        .into_iter()
                        .enumerate()
                        .filter(|(i, _)| !selected.contains(i))
                        .map(|(_, e)| e)
                        .collect();
                }
                _ => {}
            }
        }
        self.check_hud_rows(index, key, &before, &list.entries)
    }
}

#[cfg(test)]
pub(in crate::app::editor) mod tests {
    use super::*;
    use crate::app::loose_fixture::{LooseKit, set_reference};
    use crate::core::document::ops::{BlockOp, BlockEdit, StringListOp};
    use blam_tags::tag_files::tag_files_dx9::ClassicEngine;
    const GLOBAL: &str = "custom/prompts.hud_message_text";
    const MISSION: &str = "levels/a10/prompts.hud_message_text";

    fn tag(group: &str) -> TagFile {
        TagFile::new_classic(
            locate_definitions_root().join(format!("haloce_mcc/{group}.json")),
            ClassicEngine::HaloCe,
        )
        .unwrap()
    }
    fn entries() -> Vec<StringEntry> {
        ["pickup", "swap_weapon", "enter_vehicle"]
            .into_iter()
            .map(|id| StringEntry {
                id: Some(id.into()),
                texts: vec![Some(format!("{id} %{{18}} %{{32}}"))],
            })
            .collect()
    }
    /// A message renamed where it stands keeps its slot; one moved to
    /// another slot, or a changed count, does not.
    #[test]
    fn a_rename_in_place_keeps_its_slot_but_a_move_does_not() {
        let before = entries();
        let mut renamed = before.clone();
        renamed[1].id = Some("drop_weapon".into());
        assert!(same_slots(&before, &renamed));
        let mut swapped = before.clone();
        swapped.swap(0, 1);
        assert!(!same_slots(&before, &swapped));
        let mut shifted = before[1..].to_vec();
        shifted.push(StringEntry { id: Some("new".into()), texts: Vec::new() });
        assert!(!same_slots(&before, &shifted));
        assert!(!same_slots(&before, &before[..2]));
    }
    /// A Halo CE kit with two HUD message lists of the same three messages:
    /// a global one (hud globals refer to it, so its slots are locked outside
    /// Expert Mode) and a mission one (a scenario refers to it). Returns the
    /// kit, the app with both open and drawn, and their keys.
    pub(in crate::app::editor) fn fixture() -> (LooseKit, Baboon, String, String) {
        let kit = LooseKit::new("hud-index-safety", "haloce_mcc");
        for path in [GLOBAL, MISSION] {
            let mut hud = tag("hud_message_text");
            strings::apply_string_list_edits(
                &mut hud,
                Some(GameId::HaloCe),
                &[StringListEdit::Insert {
                    at: 0,
                    entries: entries(),
                }],
            )
            .unwrap();
            let file = kit.path(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            hud.write(file).unwrap();
        }
        let mut globals = tag("hud_globals");
        set_reference(
            &mut globals,
            "hud messages",
            strings::HUD_GROUP,
            "CUSTOM\\PROMPTS",
        );
        let file = kit.path("ui/custom.hud_globals");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        globals.write(file).unwrap();
        let mut scenario = tag("scenario");
        set_reference(
            &mut scenario,
            "hud messages",
            strings::HUD_GROUP,
            "levels\\a10\\prompts",
        );
        scenario.write(kit.path("levels/a10/a10.scenario")).unwrap();
        let mut app = Baboon::for_test();
        kit.install(&mut app);
        let global = kit.open(&mut app, GLOBAL);
        let mission = kit.open(&mut app, MISSION);
        draw(&mut app, &[&global, &mission]);
        (kit, app, global, mission)
    }
    /// What panes that show the lists at `keys` ask for, worked out at once.
    /// Returns how many usages that took.
    fn draw(app: &mut Baboon, keys: &[&str]) -> usize {
        let ctx = egui::Context::default();
        let menus = &app.views[app.model.kits[0].id].caches.menus;
        for key in keys {
            menus.shown_hud_usage(&ctx, key);
        }
        app.make_wanted_menus_now(0)
    }
    fn rows(app: &Baboon, key: &str) -> Vec<StringEntry> {
        strings::read_string_list(app.model.kits[0].parsed_tags[key].tag())
            .unwrap()
            .entries
    }
    fn reorder() -> DeferredOps {
        DeferredOps {
            block_ops: vec![BlockOp {
                path: "messages".into(),
                kind: BlockEdit::Reorder {
                    order: vec![1, 0, 2],
                },
            }],
            ..Default::default()
        }
    }

    /// A usage is worked out once and kept while no tag it was read from
    /// changes: not for a message typed into the list itself.
    #[test]
    fn a_usage_is_worked_out_again_only_when_a_referring_tag_changes() {
        let (kit, mut app, global, mission) = fixture();
        assert_eq!(draw(&mut app, &[&global, &mission]), 0);
        for text in ["E", "Ed", "Edited"] {
            let ops = DeferredOps {
                string_list_ops: vec![StringListOp {
                    game: Some(GameId::HaloCe),
                    edit: StringListEdit::SetText { index: 1, language: 0, text: text.into() },
                }],
                ..Default::default()
            };
            assert!(app.apply_doc_ops(0, &mission, "Text", ops, UndoStep::Own).is_some());
            app.publish_changes(&egui::Context::default());
            assert_eq!(draw(&mut app, &[&global, &mission]), 0, "{text}");
        }
        let scenario = kit.open(&mut app, "levels/a10/a10.scenario");
        app.publish_changes(&egui::Context::default());
        // The menu pass after drawing notices the new open referrer. Both
        // lists can ask for their new usages on the following draw.
        let opened = draw(&mut app, &[&global, &mission]) + draw(&mut app, &[&global, &mission]);
        assert_eq!(opened, 2, "opening a referrer refreshes both lists");
        refer(&mut app, &scenario, "nowhere\\at_all");
        assert_eq!(app.hud_message_usage(0, &mission), HudMessageUsage::Mission, "the old one stays up");
        assert_eq!(draw(&mut app, &[&global, &mission]), 1);
        assert_eq!(app.hud_message_usage(0, &mission), HudMessageUsage::Unknown);
    }

    /// Point the open tag at `key` at the list `path`, unsaved, and publish it.
    fn refer(app: &mut Baboon, key: &str, path: &str) {
        let doc = app.model.kits[0].parsed_tags.get_mut(key).unwrap();
        let committed = doc.test_edit(|tag| set_reference(tag, "hud messages", strings::HUD_GROUP, path));
        app.commit_documents(0, vec![(key.to_owned(), committed)]);
        app.publish_changes(&egui::Context::default());
    }

    /// The Tag Fields block editor sends the block's resolvable path, with
    /// its field ordinal. The lock has to hold for that spelling too.
    #[test]
    fn hud_index_safety_blocks_a_reorder_named_by_the_resolvable_path() {
        let (_kit, mut app, global, _mission) = fixture();
        let before = rows(&app, &global);
        let mut ops = reorder();
        ops.block_ops[0].path = "messages#2".into();
        assert!(app.check_hud_ops(0, &global, &ops).is_err());
        assert!(
            app.apply_doc_ops(0, &global, "Reorder", ops, UndoStep::Own)
                .is_none()
        );
        assert_eq!(rows(&app, &global), before);
    }

    #[test]
    fn hud_index_safety_resolves_references_not_filename_and_unsaved_changes() {
        let (kit, mut app, global, mission) = fixture();
        assert_eq!(app.hud_message_usage(0, &global), HudMessageUsage::Global);
        assert_eq!(app.hud_message_usage(0, &mission), HudMessageUsage::Mission);
        let hudg = kit.open(&mut app, "ui/custom.hud_globals");
        refer(&mut app, &hudg, "levels\\a10\\prompts");
        draw(&mut app, &[&global, &mission]);
        assert_eq!(
            app.hud_message_usage(0, &mission),
            HudMessageUsage::Global,
            "unsaved HUD globals override disk and take precedence over mission use"
        );
        assert_eq!(app.hud_message_usage(0, &global), HudMessageUsage::Unknown);
    }

    #[test]
    fn moving_rows_waits_for_the_changed_hud_referrer() {
        let (kit, mut app, global, mission) = fixture();
        let hudg = kit.open(&mut app, "ui/custom.hud_globals");
        draw(&mut app, &[&global, &mission]);
        refer(&mut app, &hudg, r"levels\a10\prompts");

        let before = rows(&app, &mission);
        let mut reordered = before.clone();
        reordered.swap(0, 1);
        let result = app.check_hud_rows(0, &mission, &before, &reordered);
        assert!(result.unwrap_err().contains("being refreshed"));
        crate::app::loose_fixture::pump_until(&mut app, "HUD usage refreshed", |app| {
            app.hud_message_usage(0, &mission) == HudMessageUsage::Global
        });
        assert_eq!(app.check_hud_rows(0, &mission, &before, &reordered), Err(EXPERT_REQUIRED.to_owned()));
    }
    #[test]
    fn hud_index_safety_blocks_reorder_without_history_and_allows_text_and_expert() {
        let (_kit, mut app, global, mission) = fixture();
        let before = rows(&app, &global);
        let stamp = app.model.kits[0].parsed_tags[&global].content_stamp();
        assert!(
            app.apply_doc_ops(0, &global, "Reorder", reorder(), UndoStep::Own)
                .is_none()
        );
        assert_eq!(rows(&app, &global), before);
        assert_eq!(
            app.model.kits[0].parsed_tags[&global].content_stamp(),
            stamp
        );
        assert!(app.model.status.text().contains("Expert Mode"));
        let ops = DeferredOps {
            string_list_ops: vec![StringListOp {
                game: Some(GameId::HaloCe),
                edit: StringListEdit::SetText {
                    index: 1,
                    language: 0,
                    text: "Edited %{22}".into(),
                },
            }],
            ..Default::default()
        };
        assert!(
            app.apply_doc_ops(0, &global, "Text", ops, UndoStep::Own)
                .is_some()
        );
        assert_eq!(
            rows(&app, &global)[1].texts[0].as_deref(),
            Some("Edited %{22}")
        );
        assert!(
            app.apply_doc_ops(0, &mission, "Reorder", reorder(), UndoStep::Own)
                .is_some()
        );
        assert_eq!(rows(&app, &mission)[0].id.as_deref(), Some("swap_weapon"));
        app.model.prefs.expert_mode = true;
        assert!(
            app.apply_doc_ops(0, &global, "Reorder", reorder(), UndoStep::Own)
                .is_some()
        );
        assert_eq!(rows(&app, &global)[0].id.as_deref(), Some("swap_weapon"));
        assert!(HudMessageUsage::Global.warning().contains("fixed indexes"));
    }
    #[test]
    fn hud_index_safety_guards_replace_import_but_allows_same_slots() {
        use crate::app::export::string_transfer::{
            ImportMode, StringDestination, StringFormat, StringTransferOptions,
        };
        let (kit, mut app, global, _) = fixture();
        let file = kit.base.join("import.csv");
        let options = StringTransferOptions {
            format: StringFormat::Csv,
            mode: Some(ImportMode::Replace),
            destination: StringDestination::Custom,
        };
        let before = rows(&app, &global);
        std::fs::write(
            &file,
            "Name,Text\nswap_weapon,Swap %action\npickup,Pickup\nenter_vehicle,Enter\n",
        )
        .unwrap();
        app.finish_string_transfer_options(
            app.model.kit_stamp(),
            &global,
            true,
            Some(0),
            &file,
            options,
        );
        assert_eq!(rows(&app, &global), before);
        assert!(
            app.model.status.text().contains("Expert Mode"),
            "{}",
            app.model.status
        );
        std::fs::write(
            &file,
            "Name,Text\npickup,Pickup\nswap_weapon,Swap %action\nenter_vehicle,Enter\n",
        )
        .unwrap();
        app.finish_string_transfer_options(
            app.model.kit_stamp(),
            &global,
            true,
            Some(0),
            &file,
            options,
        );
        assert_eq!(
            rows(&app, &global)[1].texts[0].as_deref(),
            Some("Swap %{18}"),
            "{}",
            app.model.status
        );
    }
    #[test]
    fn hud_index_safety_rejects_clipboard_source_removal_atomically_after_expert_off() {
        use super::super::string_row_clipboard::{
            self as clipboard, PasteMode, RowAction, RowCommand, RowDocument, RowRequest,
        };
        let (_kit, mut app, global, mission) = fixture();
        let ctx = egui::Context::default();
        let command = |app: &Baboon, key: &str, action| RowCommand {
            document: RowDocument {
                kit: app.model.kits[0].id,
                key: key.into(),
                id: app.model.kits[0].parsed_tags[key].id,
            },
            revision: None,
            request: RowRequest {
                action,
                selected: [0].into_iter().collect(),
                language: 0,
                scope: "test".into(),
            },
            confirmed: false,
            cut_token: None,
        };
        app.apply_string_row_command(command(&app, &global, RowAction::Copy { cut: true }), &ctx);
        assert!(clipboard::cut(&ctx).is_none());
        assert!(app.model.status.text().contains("Expert Mode"));
        app.model.prefs.expert_mode = true;
        app.apply_string_row_command(command(&app, &global, RowAction::Copy { cut: true }), &ctx);
        let data = clipboard::active(&ctx).unwrap().data.clone();
        app.model.prefs.expert_mode = false;
        let a = rows(&app, &global);
        let b = rows(&app, &mission);
        app.apply_string_row_command(
            command(
                &app,
                &mission,
                RowAction::Paste {
                    mode: PasteMode::Below,
                    data,
                },
            ),
            &ctx,
        );
        assert_eq!(rows(&app, &global), a);
        assert_eq!(rows(&app, &mission), b);
        assert!(app.model.status.text().contains("Expert Mode"));
    }
}
