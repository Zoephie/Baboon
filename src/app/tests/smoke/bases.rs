use super::*;
use crate::app::loose_fixture::LooseKit;
use crate::app::model_preview::next::host::level_tab::LevelTab;

// ---------------------------------------------------------------------------
// Bases
// ---------------------------------------------------------------------------

pub(in crate::app::tests) fn welcome(_: &mut Harness) {}

thread_local! {
    /// Folders the current case's bases made, removed after its frames.
    static TEMP_DIRS: std::cell::RefCell<Vec<PathBuf>> =
        const { std::cell::RefCell::new(Vec::new()) };
    /// Loose kits the current case's bases installed, kept until its
    /// frames are done; each removes its folder when dropped.
    static LOOSE_KITS: std::cell::RefCell<Vec<LooseKit>> =
        const { std::cell::RefCell::new(Vec::new()) };
    /// The device the current case's previews draw on. The preview host
    /// holds egui's renderer weakly, as the app's window owns it.
    static RENDER_STATE: std::cell::RefCell<Option<eframe::egui_wgpu::RenderState>> =
        const { std::cell::RefCell::new(None) };
}

/// Install `kit` as the active kit under `label`, and keep it (and so its
/// folder) until the harness goes.
fn install_loose_kit(h: &mut Harness, kit: LooseKit, label: &str) {
    h.app.install_loaded_source(LoadedSourceData {
        label: label.to_owned(),
        ..kit.source()
    });
    LOOSE_KITS.with(|kits| kits.borrow_mut().push(kit));
}

pub(in crate::app::tests) fn temp_dir(name: &str) -> PathBuf {
    let dir = crate::core::test_kits::unique_temp_dir(name);
    TEMP_DIRS.with(|dirs| dirs.borrow_mut().push(dir.clone()));
    dir
}

/// Held by every [`Harness`]: removes the folders [`temp_dir`] made on
/// this thread when the harness goes, whether its test passed, failed or
/// panicked. Tests that build a base themselves, not only the smoke
/// runner, used to leave them in the system's temp folder.
pub(in crate::app::tests) struct TempDirs;

impl Drop for TempDirs {
    fn drop(&mut self) {
        drop(RENDER_STATE.with(|state| state.borrow_mut().take()));
        drop(LOOSE_KITS.with(|kits| std::mem::take(&mut *kits.borrow_mut())));
        for dir in TEMP_DIRS.with(|dirs| std::mem::take(&mut *dirs.borrow_mut())) {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

/// The perf fixture's 1,000-tag in-memory Halo 3 kit.
pub(in crate::app::tests) fn memory_kit(h: &mut Harness) {
    fixture::install_kit(&mut h.app, fixture::synthetic_entries(4, 5, 50));
}

/// A loose Halo 3 editing kit in a fresh temporary folder, holding a few
/// synthetic tags written from the definitions.
pub(in crate::app::tests) fn loose_kit(h: &mut Harness) {
    let kit = LooseKit::new("frame-smoke-kit", fixture::GAME);
    for (rel, group) in [
        ("objects\\weapons\\rifle\\rifle", "biped"),
        ("objects\\weapons\\rifle\\rifle", "scenery"),
        ("levels\\smoke\\smoke", "scenario"),
    ] {
        kit.write_mcc(rel, group, |_| {});
    }
    install_loose_kit(h, kit, "Smoke Kit");
}

/// Port Tags open in the loose kit on a two-tag download, as if checked:
/// one tag new, one replacing a tag the kit has.
pub(in crate::app::tests) fn seed_port_review(h: &mut Harness) {
    use crate::app::import::{CopyReview, ImportSourceFacts, MissingRow, TagImportDialog};
    use crate::core::kit_import::{
        Clash, Incoming, MissingReference, ReferenceCheck,
        SourceLayout,
    };
    h.app.open_port_tags_dialog(None);
    let root = loose_root(h);
    let existing = walkdir::WalkDir::new(&root)
        .into_iter()
        .filter_map(Result::ok)
        .find(|entry| entry.file_type().is_file())
        .expect("the smoke kit has a tag")
        .into_path();
    let info = crate::core::folder_merge::fingerprint(&existing).unwrap();
    let source = root.with_file_name("download");
    let dialog = h.app.dialogs.get_mut::<TagImportDialog>().unwrap();
    dialog.source_input = source.display().to_string();
    dialog.resolved_input = dialog.source_input.clone();
    dialog.source_game = dialog.target_game;
    dialog.destination_rel = "objects".to_owned();
    dialog.facts = Some(ImportSourceFacts {
        path: source.clone(),
        is_folder: true,
        tag_files: 2,
        skipped_files: 0,
        detected_game: None,
        game_is_settled: false,
        game_from_kit: false,
        stamp: 0,
        included_stamp: None,
        layout: SourceLayout {
            tags_root: source.clone(),
            picked: source.clone(),
            data: None,
        },
    });
    let incoming = |rel: &str, clash| Incoming {
        source: source.join(rel),
        rel: rel.to_owned(),
        target_rel: format!("objects\\{rel}"),
        group_tag: 0,
        clash,
    };
    dialog.copy.checked_for =
        Some((dialog.resolved_input.clone(), "objects".to_owned(), false, Default::default(), Vec::new(), Vec::new(), dialog.kit));
    dialog.copy.review = Some(CopyReview {
        lookups: Default::default(),
        items: vec![
            incoming(
                "crate.model",
                Clash::Differs {
                    existing,
                    incoming_info: info.clone(),
                    existing_info: info,
                },
            ),
            incoming("barrel.model", Clash::None),
        ],
        choices: vec![Some(crate::core::folder_merge::Choice::Replace), None],
        unsaved: vec![true, false],
        apply_to_rest: false,
        references: ReferenceCheck {
            missing: vec![MissingReference {
                expected: "objects\\gone\\gone.bitmap".to_owned(),
                needed_by: vec!["objects\\crate.model".to_owned()],
                in_source: true,
            }],
            expected_prefix: Some("objects\\props".to_owned()),
        },
        included: Vec::new(),
        chain: vec![
            MissingRow {
                path: "objects\\gone\\gone.bitmap".to_owned(),
                in_source: true,
                direct: true,
                needed_by: vec!["objects\\crate.model".to_owned()],
            },
            MissingRow {
                path: "objects\\gone\\detail.bitmap".to_owned(),
                in_source: true,
                direct: false,
                needed_by: vec!["objects\\gone\\gone.bitmap".to_owned()],
            },
            MissingRow {
                path: "objects\\gone\\noise.bitmap".to_owned(),
                in_source: false,
                direct: false,
                needed_by: vec!["objects\\gone\\detail.bitmap".to_owned()],
            },
        ],
        all: ["barrel.model", "crate.model"]
            .into_iter()
            .map(|rel| crate::app::import::copy_import::PickedTag { rel: rel.to_owned(), group_tag: 0 })
            .collect(),
    });
}

/// [`seed_port_review`] as a conversion from another game: one tag
/// that can't be ported and one that loses two fields.
pub(in crate::app::tests) fn seed_port_conversion(h: &mut Harness) {
    use crate::app::import::{CantPort, FieldLoss, LostField, Staged, TagImportDialog, import_sources_for};
    seed_port_review(h);
    let dialog = h.app.dialogs.get_mut::<TagImportDialog>().unwrap();
    dialog.source_game = *import_sources_for(dialog.target_game)
        .first()
        .expect("something converts into the smoke kit's game");
    let picked = dialog.facts.as_ref().unwrap().path.clone();
    dialog.copy.staged = Some(Staged::for_test(
        dialog.stage_key(),
        Some(picked),
        vec![CantPort {
            path: "objects\\odd\\odd.sound_looping".to_owned(),
            why: "Target profile has no sound_looping group".to_owned(),
        }],
        vec![FieldLoss {
            path: "objects\\crate.model".to_owned(),
            fields: vec![
                LostField {
                    path: "variants/voice".to_owned(),
                    why: "No compatible target field for block".to_owned(),
                },
                LostField {
                    path: "lod distances".to_owned(),
                    why: "No compatible target field for real".to_owned(),
                },
            ],
            output: None,
            render_only_bsp: false,
        }],
    ));
    dialog.copy.staged.as_mut().unwrap().complete = 1;
}

/// A Halo CE character's worth of field losses into Halo 3, for the
/// Field Losses app shot: many tags, each with a different count.
#[cfg(all(test, any(target_os = "macos", windows)))]
pub(in crate::app::tests) fn many_field_losses() -> Vec<crate::app::import::FieldLoss> {
    use crate::app::import::{FieldLoss, LostField};
    let tag = |path: &str, fields: &[(&str, &str)]| FieldLoss {
        path: path.to_owned(),
        fields: fields
            .iter()
            .map(|(path, why)| LostField { path: (*path).to_owned(), why: (*why).to_owned() })
            .collect(),
        output: None,
        render_only_bsp: false,
    };
    vec![
        tag(
            "characters\\elite\\elite.biped",
            &[
                ("flags/turns without animating", "Target flags have no \"turns_without_animating\" bit"),
                ("flags/uses player physics", "Target flags have no \"uses_player_physics\" bit"),
                ("flashlight velocity scale", "No compatible target field for real"),
                ("moving turning speed", "No compatible target field for angle"),
                ("contact points", "No compatible target field for block"),
                ("crouching camera height", "Checked field by field for these games, and there is no place for it"),
            ],
        ),
        tag(
            "characters\\elite\\elite.model_animations",
            &[("units/weapons/ik points", "No compatible target field for block")],
        ),
        tag(
            "characters\\elite\\elite.actor_variant",
            &[
                ("grenade velocity", "No compatible target field for real"),
                ("major upgrade", "Target enum has no \"major\" option"),
            ],
        ),
        tag(
            "weapons\\plasma rifle\\plasma rifle.weapon",
            &[
                ("heat recovery threshold", "No compatible target field for real"),
                ("overheated threshold", "No compatible target field for real"),
                ("triggers/firing effects/firing damage", "No compatible target field for tag reference"),
                ("illumination recovery time", "Checked field by field for these games, and there is no place for it"),
            ],
        ),
        tag(
            "weapons\\plasma rifle\\bolt.projectile",
            &[
                ("flags/oriented along velocity", "Target flags have no \"oriented_along_velocity\" bit"),
                ("material responses/potential response", "No compatible target field for block"),
                ("detonation started", "No compatible target field for tag reference"),
            ],
        ),
        tag(
            "effects\\impact\\plasma.effect",
            &[("locations/marker name", "No compatible target field for string id")],
        ),
        tag(
            "sound\\elite\\die.sound",
            &[
                ("promotion sound", "No compatible target field for tag reference"),
                ("promotion count", "No compatible target field for short"),
            ],
        ),
        tag(
            "characters\\elite\\shaders\\elite armor.shader_model",
            &[
                ("self illumination animation", "No compatible target field for block"),
                ("reflection bump scale", "No compatible target field for real"),
                ("detail function", "Target enum has no \"biased_add\" option"),
            ],
        ),
    ]
}

/// The tags root of the [`loose_kit`] base.
pub(in crate::app::tests) fn loose_root(h: &Harness) -> PathBuf {
    h.app.model.loaded_tags_root().expect("a loose kit is loaded")
}

/// The loose kit's file for the tag path `rel`, joined segment by segment
/// as the kit's scan joins it. A `/`-separated join keeps the `/` on
/// Windows, giving a key the scan never produces.
pub(in crate::app::tests) fn loose_path(h: &Harness, rel: &str) -> PathBuf {
    loose_root(h).join(tag_path::to_relative(rel))
}

pub(in crate::app::tests) fn halo2_bitmap_kit(h: &mut Harness) {
    let kit = LooseKit::new("frame-smoke-h2-bitmap", "halo2_mcc");
    kit.write_mcc("bitmaps\\smoke", "bitmap", |_| {});
    install_loose_kit(h, kit, "Halo 2 Smoke Kit");
}

pub(in crate::app::tests) const CE_TAG: &str = "objects\\weapons\\rifle\\rifle.weapon";

/// A Campaign Evolved container workspace with no containers on disk: its
/// entries are in memory, which is all the dialogs over it read.
pub(in crate::app::tests) fn container_kit(h: &mut Harness) {
    let entries: Vec<TagEntry> = [CE_TAG, "objects\\weapons\\rifle\\rifle.model"]
        .into_iter()
        .map(|path| TagEntry {
            key: format!("ce:{path}"),
            display_path: path.to_owned(),
            group_tag: if path.ends_with(".weapon") {
                u32::from_be_bytes(*b"weap")
            } else {
                u32::from_be_bytes(*b"hlmt")
            },
            group_name: tag_path::split_extension(path).map(|(_, ext)| crate::core::source::intern_group_name(ext)),
            location: TagEntryLocation::LooseFile(path.into()),
        })
        .collect();
    let root = temp_dir("frame-smoke-paks");
    h.app.install_loaded_source(LoadedSourceData::for_entries(
        "Campaign Evolved",
        TagSource::IoStoreContainerSet {
            root,
            containers: Vec::new(),
            index: Default::default(),
            packages: Default::default(),
            shipped: Default::default(),
        },
        Some(GameId::CampaignEvolved),
        TagNameIndex::clone(&h.app.model.default_names),
        entries,
    ));
}

pub(in crate::app::tests) fn ce_key() -> String {
    format!("ce:{CE_TAG}")
}

pub(in crate::app::tests) fn active_id(h: &Harness) -> KitId {
    h.app.model.active_kit_id()
}

pub(in crate::app::tests) fn biped_key() -> String {
    fixture::entry_key("folder_00\\sub_00\\tag_000.biped")
}

// --- tags for the pane cases: each base lists the tag, each open opens it ---

pub(in crate::app::tests) const SCENARIO: &str = "levels\\smoke\\smoke.scenario";

pub(in crate::app::tests) fn scenario_tag() -> TagFile {
    fixture::large_scenario(&[2]).0
}

/// An in-memory kit of `game` whose browser lists `path`.
pub(in crate::app::tests) fn pane_kit(h: &mut Harness, game: &str, path: &str, tag: &TagFile) {
    let mut entries = fixture::synthetic_entries(2, 2, 10);
    entries.push(fixture::document_entry(path, tag));
    fixture::install_kit_for_game(&mut h.app, entries, game);
}

pub(in crate::app::tests) fn scenario_kit(h: &mut Harness) {
    pane_kit(h, fixture::GAME, SCENARIO, &scenario_tag());
}

pub(in crate::app::tests) fn open_scenario(h: &mut Harness) -> String {
    fixture::open_document(&mut h.app, SCENARIO, scenario_tag())
}

pub(in crate::app::tests) fn shader_kit(h: &mut Harness) {
    let shader = fixture::synthetic_shader(3);
    let path = "shaders\\smoke.shader";
    pane_kit(h, fixture::GAME, path, &shader);
    fixture::install_render_method(&mut h.app, path, &shader, 3, 2, 4);
}

pub(in crate::app::tests) fn material_tag() -> TagFile {
    fixture::new_tag_for("halo4_mcc", "material")
}

pub(in crate::app::tests) fn sound_tag() -> TagFile {
    fixture::synthetic_ce_sound(2, 1.0)
}

pub(in crate::app::tests) const STRING_TAG: &str = "ui\\smoke.multilingual_unicode_string_list";

pub(in crate::app::tests) fn string_kit(h: &mut Harness) {
    use blam_tags::string_list::{StringListEdit, apply_string_list_edits, read_string_list};
    let mut tag = fixture::new_tag("multilingual_unicode_string_list");
    let mut entry = read_string_list(&tag).unwrap().new_entry();
    entry.id = Some("smoke_message".to_owned());
    entry.texts[0] = Some("Smoke string".to_owned());
    apply_string_list_edits(&mut tag, Some(GameId::Halo3), &[StringListEdit::Insert { at: 0, entries: vec![entry] }]).unwrap();
    pane_kit(h, fixture::GAME, STRING_TAG, &tag);
    fixture::open_document(&mut h.app, STRING_TAG, tag);
}

/// Exercise the actual Cut/Paste command path that requests confirmation
/// before moving between engines with different language sets.
pub(in crate::app::tests) fn open_string_language_warning(h: &mut Harness) {
    use crate::app::editor::string_row_clipboard::{self as clipboard, RowAction, RowCommand, RowDocument, RowRequest, PasteMode};
    let key = fixture::entry_key(STRING_TAG);
    let doc = &h.app.model.kits[h.app.model.active].parsed_tags[&key];
    h.app.apply_string_row_command(RowCommand {
        document: RowDocument { kit: active_id(h), key, id: doc.id },
        revision: None, confirmed: false, cut_token: None,
        request: RowRequest { action: RowAction::Copy { cut: true }, selected: [0].into_iter().collect(), language: 0, scope: "smoke".to_owned() },
    }, &h.ctx);
    let data = clipboard::active(&h.ctx).expect("the source row is cut").data.clone();
    h.app.add_kit();
    let target = fixture::new_tag_for("halo2_mcc", "multilingual_unicode_string_list");
    pane_kit(h, "halo2_mcc", STRING_TAG, &target);
    let key = fixture::open_document(&mut h.app, STRING_TAG, target);
    let doc = &h.app.model.kits[h.app.model.active].parsed_tags[&key];
    h.app.apply_string_row_command(RowCommand {
        document: RowDocument { kit: active_id(h), key, id: doc.id },
        revision: None, confirmed: false, cut_token: None,
        request: RowRequest { action: RowAction::Paste { mode: PasteMode::Above, data }, selected: Default::default(), language: 0, scope: "smoke".to_owned() },
    }, &h.ctx);
}

pub(in crate::app::tests) fn render_model_tag() -> TagFile {
    fixture::new_tag("render_model")
}

/// A Halo 3 light, whose function fields sit near the top of the tag.
pub(in crate::app::tests) fn light_tag() -> TagFile {
    fixture::new_tag("light")
}

/// The scenario-preview level panel's tab key in the [`scenario_panel_kit`].
pub(in crate::app::tests) fn smoke_scenario_key(h: &Harness) -> String {
    file_entry_key(&loose_path(h, "levels\\smoke\\smoke.scenario"))
}

/// The [`loose_kit`] (its empty `levels\smoke\smoke.scenario`) with the
/// renderer installed on a test device as the app installs it on egui's: a
/// scenario's preview tab is then the level panel.
pub(in crate::app::tests) fn scenario_panel_kit(h: &mut Harness) {
    use crate::app::model_preview::next::host::state;
    loose_kit(h);
    let render_state = crate::app::tests::shots::wgpu_render_state().expect("a GPU case runs on an adapter");
    state::install(&h.ctx, &render_state);
    let failure = state::host(&h.ctx)
        .expect("installed just now")
        .with_viewport(|viewport| viewport.failure().map(str::to_owned));
    assert_eq!(failure, Some(None), "the renderer's pipelines");
    RENDER_STATE.with(|state| *state.borrow_mut() = Some(render_state));
}

/// The smoke scenario's preview tab open on the level panel, its level
/// loaded and its view drawn once (the view's input has run). Returns the
/// tab key.
pub(in crate::app::tests) fn open_level_view(h: &mut Harness) -> String {
    let key = smoke_scenario_key(h);
    let active = h.app.model.active;
    h.app.kit_and_view(active).open_tag_pane(&key);
    // The pane draws a parsed document: read the scenario as selecting it does.
    assert!(h.app.load_tag_in(active, key.clone(), &h.ctx.clone(), false), "the smoke scenario is in the kit");
    let kit = &mut h.app.model.kits[active];
    h.app.views[kit.id].caches.model_previews.entry(key.clone()).or_default().active_tab = ModelTagPanelTab::ModelPreview;
    // The level loads on a worker: the view draws (and its input runs) once
    // it has landed.
    let started = std::time::Instant::now();
    while level_tab(h, &key).is_none_or(|level| level.input.last_frame.is_none()) {
        assert!(
            started.elapsed() < std::time::Duration::from_secs(60),
            "the smoke level's view never drew; painted {:?}",
            h.painted.iter().take(60).collect::<Vec<_>>()
        );
        h.frame(Vec::new());
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    key
}

/// The level part of `key`'s page in the active kit, once its page drew.
pub(in crate::app::tests) fn level_tab<'a>(h: &'a mut Harness, key: &str) -> Option<&'a mut LevelTab> {
    let id = active_id(h);
    h.app.views[id].caches.model_previews.get_mut(key)?.level.as_deref_mut()
}
