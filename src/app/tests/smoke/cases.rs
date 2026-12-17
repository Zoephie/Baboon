use super::*;
use crate::app::tests::layouts::click_layout_badge;
use crate::app::tests::tabs::home_group;
use crate::app::shell::first_run::FirstRunPage;

// ---------------------------------------------------------------------------
// Cases
// ---------------------------------------------------------------------------

pub(in crate::app::tests) fn cases() -> Vec<Case> {
    let mut cases = vec![
        case(
            "bitmap_reimport_confirm",
            &["dialog:BitmapReimportConfirm"],
            &[],
            halo2_bitmap_kit,
            |h| {
                let key = h.app.model.source().unwrap().entries[0].key.clone();
                h.app.begin_reimport_bitmap(key, &h.ctx.clone());
            },
            &["Reimport Bitmap Folder?", "Reimport Folder", "Cancel"],
        ),
        case(
            "home_welcome_with_loaded_kit",
            &["shell.home_open"],
            &[],
            memory_kit,
            |h| { h.idle(4); let group = home_group(h); h.app.apply_app_action(AppAction::ShowHome { group }, &h.ctx.clone()); },
            &["Start", "Open a tags folder"],
        ),
        // --- the shell ---
        case(
            "kit_browser",
            &[],
            &[],
            welcome,
            memory_kit,
            &["folder_00", "folder_03", "search tags"],
        ),
        case(
            "terminal",
            &[],
            &[],
            memory_kit,
            |h| fixture::open_terminal(&mut h.app, (0..50).map(fixture::terminal_line)),
            &["Open full log", ": tool.exe: importing"],
        ),
        // --- tag panes, one per editor kind ---
        case(
            "pane_generic_fields",
            &[],
            &[],
            scenario_kit,
            |h| {
                open_scenario(h);
            },
            &["smoke.scenario", "Skies"],
        ),
        case(
            "pane_shader",
            &[],
            &[],
            shader_kit,
            |h| {
                fixture::open_document(
                    &mut h.app,
                    "shaders\\smoke.shader",
                    fixture::synthetic_shader(3),
                );
            },
            &["smoke.shader", "PERF_CATEGORY_0"],
        ),
        case(
            "pane_material",
            &[],
            &[],
            |h| pane_kit(h, "halo4_mcc", "shaders\\smoke.material", &material_tag()),
            |h| {
                fixture::open_document(&mut h.app, "shaders\\smoke.material", material_tag());
            },
            &["smoke.material"],
        ),
        case(
            "pane_sound",
            &["audio"],
            &[],
            |h| pane_kit(h, "haloce_mcc", "sound\\smoke.sound", &sound_tag()),
            |h| {
                fixture::open_document(&mut h.app, "sound\\smoke.sound", sound_tag());
            },
            &["smoke.sound", "Sound Player", "(2)"],
        ),
        case(
            "pane_bitmap",
            &[],
            &[],
            |h| {
                let bitmap = fixture::new_tag("bitmap");
                pane_kit(h, fixture::GAME, "bitmaps\\smoke.bitmap", &bitmap);
            },
            |h| {
                let bitmap = fixture::new_tag("bitmap");
                fixture::open_document(&mut h.app, "bitmaps\\smoke.bitmap", bitmap);
            },
            &["smoke.bitmap"],
        ),
        case(
            "pane_model_preview",
            &[],
            &[],
            |h| {
                let model = render_model_tag();
                pane_kit(h, fixture::GAME, "objects\\smoke.render_model", &model);
            },
            |h| {
                let model = render_model_tag();
                let key = fixture::open_document(&mut h.app, "objects\\smoke.render_model", model);
                let kit = &mut h.app.model.kits[h.app.model.active];
                let view = &mut h.app.views[kit.id];
                view.caches.model_previews.entry(key).or_default().active_tab =
                    ModelTagPanelTab::ModelPreview;
            },
            &["smoke.render_model", "Model Preview"],
        ),
        case(
            "pane_function_rows",
            &[],
            &[],
            |h| pane_kit(h, fixture::GAME, "objects\\smoke.light", &light_tag()),
            |h| {
                let key = fixture::open_document(&mut h.app, "objects\\smoke.light", light_tag());
                fixture::expand_all(&mut h.app, &key);
                // The grouped input controls make the editor taller;
                // include it beneath the light's preceding fields.
                h.ctx.set_zoom_factor(0.75);
            },
            &["smoke.light", "Function Type"],
        ),
        // --- synthetic panes ---
        case(
            "pane_bitmap_library",
            &[],
            &[],
            memory_kit,
            |h| h.app.open_bitmap_library(),
            &["Bitmap Library", "No bitmap tags in this workspace."],
        ),
        case(
            "pane_model_library",
            &[],
            &[],
            memory_kit,
            |h| h.app.open_model_library(),
            &["Model Library", "No render model tags in this workspace."],
        ),
        case(
            "pane_git_review",
            &[],
            &[],
            loose_kit,
            |h| h.app.kit_and_view(h.app.model.active).open_tag_pane(GIT_REVIEW_KEY),
            &["Git Review", "No Git repository found"],
        ),
        case(
            "pane_blam",
            &[],
            &[],
            loose_kit,
            |h| h.app.kit_and_view(h.app.model.active).open_tag_pane(BLAM_KEY),
            &["Blam!", "No import has run yet."],
        ),
        case(
            "pane_folder",
            &[],
            &[],
            loose_kit,
            |h| {
                let ctx = h.ctx.clone();
                h.app.handle_browser_action(
                    BrowserAction::OpenFolderBrowser {
                        rel_path: PathBuf::from("objects/weapons/rifle"),
                        label: "rifle".to_owned(),
                        open_in_new_tab: false,
                    },
                    ctx,
                );
                // Flat view paints rows only after its catalogue is ready.
                // A fixed frame count can finish before that worker under suite load.
                h.frame(Vec::new());
                crate::app::loose_fixture::pump_until(
                    &mut h.app,
                    "folder browser catalogue",
                    |app| app.model.kits[app.model.active].source.as_ref()
                        .is_some_and(|source| source.complete_scan),
                );
            },
            &["rifle.biped", "rifle.scenery"],
        ),
        // --- the three tile trees, split ---
        case(
            "tiles_tag_tree_split",
            &[],
            &[],
            |h| {
                let mut entries = fixture::synthetic_entries(2, 2, 10);
                entries.push(fixture::document_entry(
                    "shaders\\left.shader",
                    &fixture::synthetic_shader(1),
                ));
                entries.push(fixture::document_entry("levels\\right.scenario", &scenario_tag()));
                fixture::install_kit(&mut h.app, entries);
            },
            |h| {
                fixture::open_document(
                    &mut h.app,
                    "shaders\\left.shader",
                    fixture::synthetic_shader(1),
                );
                let mut kit = h.app.kit_and_view(h.app.model.active);
                let key = fixture::entry_key("levels\\right.scenario");
                kit.kit.parsed_tags.insert(key.clone(), TagDocument::clean(scenario_tag()));
                kit.open_tag_pane_beside(&key);
            },
            &["left.shader", "right.scenario"],
        ),
        case(
            "tiles_kit_tree_split",
            &[],
            &[],
            |h| {
                fixture::install_kit_for_game(
                    &mut h.app,
                    fixture::synthetic_entries(2, 2, 10),
                    fixture::GAME,
                );
            },
            |h| {
                h.app.add_kit();
                let entries = fixture::synthetic_entries(1, 1, 5)
                    .into_iter()
                    .map(|mut entry| {
                        entry.display_path = entry.display_path.replace("folder_", "second_");
                        entry.key = fixture::entry_key(&entry.display_path);
                        entry
                    })
                    .collect();
                fixture::install_kit_for_game(&mut h.app, entries, "haloreach_mcc");
                let ids: Vec<KitId> = h.app.model.kits.iter().map(|kit| kit.id).collect();
                let mut tree = egui_tiles::Tree::empty(egui::Id::unique("smoke_kit_tree"));
                let panes = ids.iter().map(|id| tree.tiles.insert_pane(*id)).collect();
                tree.root = Some(tree.tiles.insert_horizontal_tile(panes));
                h.app.windows.active_mut().kit_tree = tree;
            },
            &["folder_00", "second_00"],
        ),
        case(
            "tiles_chimp_surface",
            &[],
            &[],
            |h| {
                h.app.model.prefs.enable_chimp = true;
                container_kit(h);
            },
            |h| h.app.views[h.app.model.kits[h.app.model.active].id].surface = KitSurface::Chimp,
            &["The Unreal package index has not been started."],
        ),
        // --- windows over the shell ---
        case(
            "first_run_storage",
            &["dialog:FirstRunWizardState"],
            &["shell/first_run.rs"],
            welcome,
            |h| {
                h.app
                    .dialogs
                    .open(FirstRunWizardState::new(None, &h.app.model.prefs))
            },
            &["Welcome to Baboon", "Installed mode (recommended)"],
        ),
        case(
            "first_run_interface",
            &["dialog:FirstRunWizardState"],
            &["shell/first_run.rs"],
            welcome,
            |h| {
                let mut wizard = FirstRunWizardState::new(None, &h.app.model.prefs);
                wizard.page = FirstRunPage::Interface;
                h.app.dialogs.open(wizard);
            },
            &["Welcome to Baboon", "Updates and interface"],
        ),
        case(
            "first_run_editing_kits",
            &["dialog:FirstRunWizardState"],
            &["shell/first_run.rs"],
            welcome,
            |h| {
                let mut wizard = FirstRunWizardState::new(None, &h.app.model.prefs);
                wizard.page = FirstRunPage::EditingKits;
                // Detection searches the machine for installed kits; the
                // case is about the page, not about what is installed here.
                wizard.editing_kit_detection_ran = true;
                h.app.dialogs.open(wizard);
            },
            &["Welcome to Baboon", "Detected paths fill only empty entries."],
        ),
        case(
            "help_about",
            &["dialog:HelpWindow"],
            &["help/window/mod.rs"],
            welcome,
            |h| {
                h.app
                    .dialogs
                    .open(HelpWindow::new(&h.app.help, HelpPanelTab::About));
            },
            &["Baboon Help", "blam-tags created by"],
        ),
        case(
            "help_doc",
            &["dialog:HelpWindow"],
            &["help/window/mod.rs"],
            welcome,
            |h| {
                h.app
                    .dialogs
                    .open(HelpWindow::new(&h.app.help, HelpPanelTab::Doc));
            },
            &["Baboon Help", "Supported games"],
        ),
        case(
            "help_tutorials",
            &["dialog:HelpWindow"],
            &["help/window/mod.rs"],
            welcome,
            |h| {
                h.app
                    .dialogs
                    .open(HelpWindow::new(&h.app.help, HelpPanelTab::Tutorials));
            },
            &["Baboon Help", "Watch on YouTube"],
        ),
        case(
            "help_script_doc",
            &["dialog:HelpWindow"],
            &["help/window/mod.rs"],
            welcome,
            |h| {
                h.app
                    .dialogs
                    .open(HelpWindow::new(&h.app.help, HelpPanelTab::ScriptDoc));
            },
            &["Baboon Help", "Network safe"],
        ),
        case(
            "help_tag_compat",
            &["dialog:HelpWindow"],
            &["help/window/mod.rs"],
            welcome,
            |h| {
                h.app
                    .dialogs
                    .open(HelpWindow::new(&h.app.help, HelpPanelTab::TagCompat));
            },
            &["Baboon Help", "Only what is lost"],
        ),
        case(
            "help_map_names",
            &["dialog:HelpWindow"],
            &["help/window/mod.rs"],
            welcome,
            |h| {
                h.app
                    .dialogs
                    .open(HelpWindow::new(&h.app.help, HelpPanelTab::MapNames));
            },
            &["Baboon Help", "The Pillar of Autumn"],
        ),
        case(
            "settings_general",
            &["dialog:SettingsWindow"],
            &["shell/settings.rs"],
            welcome,
            |h| {
                h.app.open_settings(Some(SettingsTab::General));
            },
            &["Settings", "Session Restore"],
        ),
        case(
            "settings_editing_kits",
            &["dialog:SettingsWindow"],
            &["shell/settings.rs"],
            welcome,
            |h| {
                h.app.open_settings(Some(SettingsTab::EditingKits));
            },
            &["Settings", "Auto Detect"],
        ),
        case(
            "settings_interface",
            &["dialog:SettingsWindow"],
            &["shell/settings.rs"],
            welcome,
            |h| {
                h.app.open_settings(Some(SettingsTab::Interface));
            },
            // The tab's first page; its theme rows push the rest below.
            &["Settings", "Theme files"],
        ),
        case(
            "theme_editor",
            &["dialog:ThemeEditorWindow"],
            &["shell/theme_editor.rs"],
            welcome,
            |h| {
                h.app
                    .dialogs
                    .open(crate::app::shell::ThemeEditorWindow::for_active_theme());
            },
            &["Theme Editor - Light", "background", "inherited"],
        ),
        case(
            "theme_editor_gallery",
            &["dialog:ThemeEditorWindow"],
            &["shell/theme_editor.rs"],
            welcome,
            |h| {
                h.app.dialogs.open(
                    crate::app::shell::ThemeEditorWindow::for_active_theme().with_gallery(),
                );
            },
            &["Theme Editor - Light", "Widgets", "Collapsing header", "inherited"],
        ),
        case(
            "settings_custom_kit_draft",
            &["dialog:CustomEditingKitDraft"],
            &["shell/settings.rs"],
            welcome,
            |h| {
                h.app.open_settings(Some(SettingsTab::EditingKits));
                h.app.dialogs.open(CustomEditingKitDraft::new());
            },
            &["Editing Kit Root Folder"],
        ),
        case(
            "settings_custom_kit_removal",
            &["dialog:CustomEditingKitRemoval"],
            &["shell/settings.rs"],
            welcome,
            |h| {
                h.app.open_settings(Some(SettingsTab::EditingKits));
                h.app.dialogs.open(CustomEditingKitRemoval {
                    id: "smoke".to_owned(),
                    name: "Smoke Kit".to_owned(),
                });
            },
            &["Remove Editing Kit?"],
        ),
        case(
            "find",
            &["search.find", "dialog:FindWindow"],
            &["search/find_window.rs"],
            |h| {
                scenario_kit(h);
                open_scenario(h);
            },
            |h| {
                h.app.open_find();
                h.app.search.find.query.text = "sky".to_owned();
            },
            &["Find", "Filter Results"],
        ),
        case(
            "tool_commands",
            &["dialog:ToolCommandsUiState"],
            &["kits/tool_commands_window.rs"],
            loose_kit,
            |h| h.app.dialogs.open(ToolCommandsUiState::default()),
            &["Tool Commands"],
        ),
        case(
            "locked_replace_confirm",
            &["dialog:LockedReplaceConfirm"],
            &[],
            memory_kit,
            |h| h.app.open_locked_replace_smoke_confirm(false),
            &["Replace Normally Locked Fields?", "1 normally locked field(s)", "Replace", "Cancel"],
        ),
        case(
            "locked_replace_all_confirm",
            &["dialog:LockedReplaceConfirm"],
            &[],
            memory_kit,
            |h| h.app.open_locked_replace_smoke_confirm(true),
            &["Replace Normally Locked Fields?", "Replace All", "Cancel"],
        ),
        case(
            "locked_replace_notice",
            &["dialog:LockedReplaceNotice"],
            &[],
            memory_kit,
            |h| h.app.replace_find_matches(false, &h.ctx),
            &["Replacement Could Not Be Completed", "OK"],
        ),
        case(
            "tag_compare",
            &["dialog:TagDiffState"],
            &["compare/tag_compare.rs"],
            |h| {
                scenario_kit(h);
                open_scenario(h);
            },
            |h| {
                h.app.dialogs.open(TagDiffState::new(active_id(h), fixture::entry_key(SCENARIO), TagCompareSource::OpenTag));
            },
            &["Compare"],
        ),
        case(
            "content_explorer",
            &["dialog:ContentExplorer"],
            &["references/explorer.rs"],
            memory_kit,
            |h| {
                let entries = &h.app.model.kits[h.app.model.active].source.as_ref().unwrap().entries;
                let (focus, parents) = (entries[0].clone(), entries[1..3].to_vec());
                h.app.dialogs.open(ContentExplorer {
                    kit: active_id(h),
                    focus,
                    parents,
                    children: Vec::new(),
                    filter: String::new(),
                    index_unavailable: true,
                    back: Vec::new(),
                    forward: Vec::new(),
                    revision: 0,
                    missing_children: Vec::new(),
                });
            },
            &["Content Explorer", "Referenced By (2)", "References (0)", "This tag references no other tags."],
        ),
        case(
            "query_results",
            &["dialog:QueryResultsWindow"],
            &["search/result_windows.rs"],
            memory_kit,
            |h| {
                let entries = h.app.model.kits[h.app.model.active].source.as_ref().unwrap().entries[..3]
                    .to_vec();
                h.app.dialogs.open(QueryResultsWindow::new(TagQueryResults {
                    kit: active_id(h),
                    title: "Smoke Query Results".to_owned(),
                    entries,
                    annotations: Vec::new(),
                    note: None,
                    ref_target: None,
                }));
            },
            &["Smoke Query Results", "tag_000"],
        ),
        case(
            "field_value_search",
            &["dialog:FieldValueSearchWindow"],
            &["search/result_windows.rs"],
            loose_kit,
            |h| h.app.dialogs.open(FieldValueSearchWindow::default()),
            &["Search Field Values"],
        ),
        case(
            "tag_reference_picker",
            &["dialog:TagReferencePickerWindow"],
            &["editor/dialogs.rs"],
            container_kit,
            |h| {
                let kit = active_id(h);
                h.app.dialogs.open(TagReferencePickerWindow {
                    state: TagReferencePickerState {
                        tag_key: ce_key(),
                        field_path: "model".to_owned(),
                        allowed_groups: vec![u32::from_be_bytes(*b"hlmt")],
                        search: String::new(),
                        matches: Default::default(),
                    },
                    shader_switch: None,
                    opened_at: None,
                    kit,
                });
            },
            &["Select Tag Reference"],
        ),
        case(
            "colour_popup",
            &["dialog:ColorPopupWindow"],
            &["editor/material/color_picker.rs"],
            memory_kit,
            |h| {
                let kit = active_id(h);
                h.app.dialogs.open(ColorPopupWindow {
                    popup: Some(MaterialColorPopup::new("Smoke Tint", 1.0, 0.5, 0.25, 1.0)),
                    kit,
                    opened_at: None,
                    live: None,
                });
            },
            &["Color Picker"],
        ),
        case(
            "function_popup",
            &["dialog:FunctionPopupWindow"],
            &["editor/function_editor/mod.rs"],
            memory_kit,
            |h| {
                let bytes = decode_hex(&constant_function_hex(0.5)).unwrap();
                let view = FunctionView::from_function(TagFunction::parse(&bytes).unwrap());
                let kit = active_id(h);
                h.app.dialogs.open(FunctionPopupWindow {
                    popup: Some(FunctionPopup::new(
                        biped_key(),
                        "Smoke Function".to_owned(),
                        view,
                        true,
                    )),
                    kit,
                    opened_at: None,
                    live: None,
                });
            },
            &["Smoke Function"],
        ),
        case(
            "save_changes_prompt",
            &["dialog:SaveChangesPrompt"],
            &["documents/close.rs"],
            memory_kit,
            |h| {
                h.app.dialogs.open(SaveChangesPrompt {
                    kit: h.app.model.kits[0].id,
                    can_stash: false,
                    dirty_tags: vec![DirtyTagEntry {
                        path: "objects\\smoke.biped".to_owned(),
                        tag_id: biped_key(),
                        checked: true,
                    }],
                    pending_action: PendingCloseAction::App,
                    error: None,
                    stash_file: None,
                    stashed: 0,
                    confirm_discard: false,
                });
            },
            &["Save Changes?", "objects\\smoke.biped"],
        ),
        case(
            "last_opened_windows",
            &["dialog:LastOpenedWindowsPrompt"],
            &["shell/session.rs"],
            welcome,
            |h| {
                h.app.dialogs.open(LastOpenedWindowsPrompt {
                    recents_token: None,
                    kits: vec![crate::app::shell::session::LastOpenedWindowsKit {
                        checked: true,
                        saved: crate::app::shell::session::LastSessionKit {
                            game: Some(fixture::GAME.to_owned()),
                            was_active: true,
                            ..crate::app::shell::session::LastSessionKit::new(
                                crate::app::shell::session::LastSessionSourceKind::LooseFolder,
                                PathBuf::from("/no/such/smoke/tags"),
                            )
                        },
                        profile_name: None,
                        profile_root: None,
                        source_available: false,
                        entries: vec![crate::app::shell::session::LastOpenedWindowEntry {
                            tag: crate::app::shell::session::LastSessionTag {
                                key: "file:/no/such/smoke.biped".to_owned(),
                                label: "smoke.biped".to_owned(),
                                group_tag: u32::from_be_bytes(*b"bipd"),
                                path: None,
                            },
                            checked: false,
                            available: false,
                        }],
                        folder_entries: Vec::new(),
                        chimp_entries: Vec::new(),
                    }],
                    dont_ask_again: false,
                });
            },
            &["Restore Last Opened Windows", "smoke.biped"],
        ),
        case(
            "block_confirm",
            &["dialog:BlockConfirm"],
            &["editor/actions.rs"],
            |h| {
                scenario_kit(h);
                open_scenario(h);
            },
            |h| {
                h.app.dialogs.open(BlockConfirm {
                    opened_at: None,
                    kit: Some(active_id(h)),
                    tag_key: fixture::entry_key(SCENARIO),
                    path: "skies".to_owned(),
                    kind: BlockEdit::DeleteAll,
                    message: "Delete every smoke element?".to_owned(),
                    confirm_label: "Delete".to_owned(),
                });
            },
            &["Confirm", "Delete every smoke element?"],
        ),
        case(
            "entry_index_wait_notice",
            &["dialog:IndexingNotice"],
            &["shell/workspace.rs"],
            memory_kit,
            |h| {
                h.app.dialogs.open(IndexingNotice);
                h.app.model.kits[h.app.model.active].scanning_entries = true;
            },
            &["Indexing"],
        ),
        case(
            "save_before_folder_operation",
            &["dialog:SaveBeforeFolderOperation"],
            &["tag_ops/folder_merge_review.rs"],
            loose_kit,
            |h| {
                h.app.dialogs.open(crate::app::tag_ops::folder_merge_review::SaveBeforeFolderOperation {
                    kit: h.app.model.kit_stamp(), rel_path: "objects/props".into(), label: "props".into(), moving: true, error: None,
                });
            },
            &["Save Before Moving or Copying", "Save All and Continue"],
        ),
        case(
            "bulk_browser_prompt", &["dialog:BulkPrompt"], &[], loose_kit,
            |h| {h.app.dialogs.open(crate::app::browser::bulk::BulkPrompt {request:crate::app::browser::bulk::BulkRequest { destination:None, stamp:h.app.model.kit_stamp(),pane:String::new(),keys:Vec::new(),action:crate::app::browser::selection::BulkAction::Open },message:"Open 10 tag tabs?".into(),saves_first:false});},
            &["Confirm Selection Action","Continue"],
        ),
        case(
            "bulk_rename_items", &["dialog:BulkRenameDialog"], &[], loose_kit,
            |h| {h.app.dialogs.open(crate::app::browser::bulk_rename::BulkRenameDialog::for_smoke(h.app.model.kit_stamp()));},
            &["Bulk Rename","Original","Rename","Replace With"],
        ),
        case(
            "folder_merge_review",
            &["tag_ops.folder_merge"],
            &[],
            loose_kit,
            |h| {
                use crate::app::tag_ops::folder_merge_review::{MergeControl, MergeUi, MergeReview, ReviewKind};
                let (answer, _rx) = mpsc::channel();
                h.app.tag_ops.folder_merge = Some(MergeUi {
                    control: std::sync::Arc::new(MergeControl::default()),
                    covered: None,
                    items_preview: None,
                    review: Some(MergeReview { notice: None, kind: ReviewKind::Summary {
                        source: "objects/props".into(), destination: "levels/props".into(), files: 3, conflicts: 1,
                    }, answer, apply_remaining: false }),
                });
            },
            &["Merge Folders", "3 incoming file(s), 1 conflict(s)"],
        ),
        case(
            "bulk_delete_review",
            &["tag_ops.folder_merge"],
            &[],
            loose_kit,
            |h| {
                use crate::app::ui_kit::review_rows::RowIcon;
                use crate::app::tag_ops::folder_merge_review::{MergeControl, MergeUi, MergeReview, ReviewKind};
                let (answer, _rx) = mpsc::channel();
                h.app.tag_ops.folder_merge = Some(MergeUi {
                    control: std::sync::Arc::new(MergeControl::default()),
                    covered: None,
                    items_preview: None,
                    review: Some(MergeReview { notice: None, kind: ReviewKind::Delete {
                        selected: vec![("objects/props".into(), RowIcon::Folder), ("smoke.scenario".into(), RowIcon::Tag(None))],
                        referrers: vec![("levels/test.scenario".into(), 0)],
                        scripts: crate::app::ui_kit::review_rows::ScriptRows {
                            rows: vec![crate::app::ui_kit::review_rows::ScriptRow {
                                path: "levels/scripts/test_mission.hsc".into(),
                                count: "2 paths".into(),
                                problem: Some("· 1 may break".into()),
                                tooltip: "Line 4: objects/props/crate — missing".into(),
                            }],
                            notes: vec!["These scripts won't compile until the paths are fixed.".into()],
                            checking: false,
                        },
                        game: None, tags: 4, files: 1, folders: 2,
                    }, answer, apply_remaining: false }),
                });
            },
            &["Delete Selected Items?", "2 Items to Delete", "2 Tags Will Have Missing References", "test_mission.hsc", "2 paths", "Delete"],
        ),
        case(
            "bulk_delete_review_checking",
            &["tag_ops.folder_merge"],
            &[],
            loose_kit,
            |h| {
                use crate::app::ui_kit::review_rows::RowIcon;
                use crate::app::tag_ops::folder_merge_review::{ItemsPreview, MergeControl, MergeUi};
                h.app.tag_ops.folder_merge = Some(MergeUi {
                    control: std::sync::Arc::new(MergeControl::default()),
                    covered: None,
                    review: None,
                    items_preview: Some(ItemsPreview {
                        action: crate::app::tag_ops::folder_merge_review::ItemsAction::Delete,
                        selected: vec![("objects/props".into(), RowIcon::Folder), ("smoke.scenario".into(), RowIcon::Tag(None))],
                        game: None,
                        covered: Some("\u{201c}crate.scenery\u{201d} moves with its folder \u{201c}props\u{201d}, which is also selected.".into()),
                    }),
                });
            },
            &["Delete Selected Items?", "2 Items to Delete", "Checking for Missing References…", "Checking references", "Delete", "which is also selected"],
        ),
        case(
            "bulk_move_review",
            &["tag_ops.folder_merge"],
            &[],
            loose_kit,
            |h| {
                use crate::app::ui_kit::review_rows::RowIcon;
                use crate::app::tag_ops::folder_merge_review::{MergeControl, MergeUi, MergeReview, ReviewKind};
                let (answer, _rx) = mpsc::channel();
                h.app.tag_ops.folder_merge = Some(MergeUi {
                    control: std::sync::Arc::new(MergeControl::default()),
                    covered: None,
                    items_preview: None,
                    review: Some(MergeReview { notice: Some("Files changed while this was open, so it was checked again: the selected items changed.".into()), kind: ReviewKind::Move {
                        selected: vec![("objects/props".into(), RowIcon::Folder), ("smoke.scenario".into(), RowIcon::Tag(None))],
                        referrers: vec![("levels/test.scenario".into(), 0)],
                        scripts: Default::default(),
                        game: None, destination: "levels\\props".into(), conflicts: 1,
                    }, answer, apply_remaining: false }),
                });
            },
            &["Move Selected Items?", "props", "2 Items to Move", "1 Reference to Fix", "1 item has the same name", "Move"],
        ),
        case(
            "single_item_move_review",
            &["tag_ops.folder_merge"],
            &[],
            loose_kit,
            |h| {
                use crate::app::ui_kit::review_rows::RowIcon;
                use crate::app::tag_ops::folder_merge_review::{MergeControl, MergeUi, MergeReview, ReviewKind};
                let (answer, _rx) = mpsc::channel();
                h.app.tag_ops.folder_merge = Some(MergeUi {
                    control: std::sync::Arc::new(MergeControl::default()),
                    covered: None,
                    items_preview: None,
                    review: Some(MergeReview { notice: None, kind: ReviewKind::Move {
                        selected: vec![("smoke.scenario".into(), RowIcon::Tag(None))],
                        referrers: vec![("levels/test.scenario".into(), 0)],
                        scripts: Default::default(),
                        game: None, destination: "levels/props".into(), conflicts: 1,
                    }, answer, apply_remaining: false }),
                });
            },
            &["Move Selected Items?", "props", "Moves this item into the folder.", "Something here has the same name", "1 Reference to Fix", "Move"],
        ),
        case(
            "folder_refactor_lock",
            &["tag_ops.folder_refactor"],
            &[],
            memory_kit,
            |h| {
                h.app.tag_ops.folder_refactor = Some(FolderRefactorUiState {
                    kind: crate::app::shell::LockKind::Folder,
                    label: "Renaming smoke to fog".to_owned(),
                    phase: "Moving files".to_owned(),
                    progress: Some(0.5),
                });
            },
            &["Renaming smoke to fog", "Baboon is locked until the folder operation finishes."],
        ),
        case(
            "bulk_delete_check",
            &["tag_ops.folder_refactor"],
            &[],
            memory_kit,
            |h| {
                h.app.tag_ops.folder_refactor = Some(FolderRefactorUiState {
                    kind: crate::app::shell::LockKind::DeleteReview,
                    label: crate::app::tag_ops::folder_merge_review::DELETE_REVIEW_TITLE.to_owned(),
                    phase: "Checking references".to_owned(),
                    progress: None,
                });
            },
            &["Delete Selected Items?", "Nothing is deleted until you confirm."],
        ),
        // --- ui/dialogs/ ---
        case(
            "global_shortcut_confirmation",
            &["dialog:AddShortcutDialog"],
            &["shell/shortcuts.rs"],
            loose_kit,
            |h| {
                let app = crate::app::shell::shortcuts::AppShortcut {
                    id: "confirmation-smoke".to_owned(), kit: None,
                    name: "Shared App".to_owned(), path: PathBuf::from("shared.exe"),
                };
                let key = app.key();
                h.app.model.prefs.app_shortcuts.push(app);
                let dialog = crate::app::shell::shortcuts::AddShortcutDialog::for_global_removal(
                    &h.app.model, h.app.model.active, &key,
                ).unwrap();
                h.app.dialogs.open(dialog);
            },
            &["Remove Global Shortcut", "Keep Others as Copies", "Remove From Other Kits", "Cancel"],
        ),
        case(
            "add_shortcut",
            &["dialog:AddShortcutDialog"],
            &["shell/shortcuts.rs"],
            loose_kit,
            |h| {
                let dialog = crate::app::shell::shortcuts::AddShortcutDialog::for_kit(
                    &h.app.model,
                    h.app.model.active,
                );
                h.app.dialogs.open(dialog);
            },
            &["Add Shortcut", "App Name", "App Path"],
        ),
        case(
            "new_tag",
            &["dialog:NewTagDialog"],
            &["tag_ops/new_tag_window.rs"],
            loose_kit,
            |h| h.app.open_new_tag_dialog(),
            &["New Tag"],
        ),
        case(
            "delete_confirm_loose",
            &["dialog:DeleteConfirm"],
            &[],
            loose_kit,
            |h| {
                let path = loose_path(h, r"objects\weapons\rifle\rifle.biped");
                h.app.dialogs.open(DeleteConfirm {
                    scripts: None,
                    kit: active_id(h),
                    key: file_entry_key(&path),
                    display_path: "objects\\weapons\\rifle\\rifle.biped".to_owned(),
                    kind: DeleteKind::Loose,
                    referrers: vec!["levels\\smoke\\smoke.scenario".to_owned()],
                    referrers_unavailable: false,
                    has_unsaved_edits: true,
                });
            },
            &["Delete Tag?", "Delete Tag", "Cancel", "smoke.scenario", "1 Tag Will Have Missing References"],
        ),
        case(
            "disk_save_confirm",
            &["dialog:DiskSaveConfirm"],
            &[],
            loose_kit,
            |h| {
                let path = loose_path(h, r"objects\weapons\rifle\rifle.biped");
                let key = file_entry_key(&path);
                let now = TagFileStamp::of_file(&path).unwrap();
                let kit = active_id(h);
                h.app.model.kits[h.app.model.active]
                    .disk
                    .notices
                    .insert(key.clone(), crate::app::documents::DiskNotice::Changed(now));
                h.app.dialogs.open(crate::app::documents::DiskSaveConfirm {
                    kit,
                    key,
                    display_path: "objects\\weapons\\rifle\\rifle.biped".to_owned(),
                    group_tag: crate::app::loose_fixture::group_tag(fixture::GAME, "biped"),
                });
            },
            &["Tag Changed on Disk", "Save Anyway", "Reload from Disk", "Cancel", "rifle.biped"],
        ),
        case(
            "delete_folder_confirm",
            &["dialog:DeleteFolderConfirm"],
            &[],
            loose_kit,
            |h| h.app.open_delete_folder("objects/weapons/rifle".into(), &h.ctx.clone()),
            &["Delete Folder?", "Delete Folder", "Cancel"],
        ),
        case(
            "delete_confirm_container",
            &["dialog:DeleteConfirm"],
            &[],
            container_kit,
            |h| {
                h.app.dialogs.open(DeleteConfirm {
                    scripts: None,
                    kit: active_id(h),
                    key: ce_key(),
                    display_path: CE_TAG.to_owned(),
                    kind: DeleteKind::Container {
                        target_label: "pakchunk0-smoke".to_owned(),
                    },
                    referrers: Vec::new(),
                    referrers_unavailable: true,
                    has_unsaved_edits: false,
                });
            },
            &["Delete from Campaign Evolved Container?", "Delete Tag", "Cancel"],
        ),
        case(
            "rename_tag",
            &["dialog:RenameTagState"],
            &["tag_ops/rename_tag_window.rs"],
            loose_kit,
            |h| {
                let path = loose_path(h, r"objects\weapons\rifle\rifle.biped");
                h.app.dialogs.open(RenameTagState {
                    scripts: None,
                    kit: active_id(h),
                    key: file_entry_key(&path),
                    old_display: "objects\\weapons\\rifle\\rifle.biped".to_owned(),
                    extension: "biped".to_owned(),
                    operation: TagNameOperation::Rename,
                    new_path_input: "smoke_rifle".to_owned(),
                    fixed_parent: String::new(),
                    focus_input: true,
                    referrers: Vec::new(),
                    referrers_unavailable: true,
                    is_container: false,
                    is_new_container: false,
                    whole_path_editable: false,
                    in_place_pak: None,
                });
            },
            &["Original", "smoke_rifle.biped", "Cancel"],
        ),
        case(
            "duplicate_tag",
            &["dialog:RenameTagState"],
            &["tag_ops/rename_tag_window.rs"],
            container_kit,
            |h| {
                h.app.dialogs.open(RenameTagState {
                    scripts: None,
                    kit: active_id(h),
                    key: ce_key(),
                    old_display: CE_TAG.to_owned(),
                    extension: "weapon".to_owned(),
                    operation: TagNameOperation::Duplicate,
                    new_path_input: "rifle_copy".to_owned(),
                    fixed_parent: "objects\\weapons\\rifle".to_owned(),
                    focus_input: true,
                    referrers: Vec::new(),
                    referrers_unavailable: true,
                    is_container: true,
                    is_new_container: false,
                    whole_path_editable: false,
                    in_place_pak: None,
                });
            },
            &["Duplicate Tag"],
        ),
        case(
            "import_tag",
            &["dialog:ImportTagDialog"],
            &["import/import_tag_dialog.rs"],
            container_kit,
            |h| {
                h.app.dialogs.open(ImportTagDialog {
                    kit: active_id(h),
                    source_path: PathBuf::from("/no/such/smoke.weapon"),
                    folder_rel: "objects\\weapons".to_owned(),
                    name: "smoke".to_owned(),
                    group_tag: u32::from_be_bytes(*b"weap"),
                    group_name: "weapon".to_owned(),
                    tag: Some(fixture::new_tag_for("haloce_evolved", "weapon")),
                    mode: ImportMode::Native {
                        comparison: None,
                        import_anyway: false,
                    },
                    profile_verdicts: Vec::new(),
                    error: None,
                });
            },
            &["Import Tag"],
        ),
        case(
            "import_discard_confirm",
            &["dialog:PendingImport"],
            &["import/import_tag_dialog.rs"],
            container_kit,
            |h| {
                h.app.dialogs.open(PendingImport {
                    kit: active_id(h),
                    tag: fixture::new_tag_for("haloce_evolved", "weapon"),
                    target_key: ce_key(),
                });
            },
            &["Discard unsaved changes?"],
        ),
        case(
            "port_tags_conversion",
            &["dialog:TagImportDialog"],
            &["import/port_window.rs"],
            loose_kit,
            seed_port_conversion,
            &[
                "Port Tags",
                "Engines Far Apart",
                "Halo: Combat Evolved and Halo 3 are far apart",
                "1 tag converts to",
                "in full",
                "1 tag leaves some fields behind - see Field Losses above",
                "1 tag can't be ported, and is left out - see Can't Port above",
                "Can't Port",
                "Field Losses",
            ],
        ),
        case(
            "port_tags_routed",
            &["dialog:TagImportDialog"],
            &["import/port_window.rs"],
            loose_kit,
            |h| {
                seed_port_conversion(h);
                let dialog =
                    h.app.dialogs.get_mut::<crate::app::import::TagImportDialog>().unwrap();
                let staged = dialog.copy.staged.as_mut().unwrap();
                for _ in 0..2 {
                    let via = vec![GameId::Halo2];
                    staged.routed.push(crate::app::import::Routed { output: None, via });
                }
            },
            &["2 tags went through Halo 2 on the way, so they were converted more than once."],
        ),
        case(
            "port_tags_cant_port_tab",
            &["dialog:TagImportDialog"],
            &["import/port_window.rs"],
            loose_kit,
            |h| {
                seed_port_conversion(h);
                let dialog =
                    h.app.dialogs.get_mut::<crate::app::import::TagImportDialog>().unwrap();
                dialog.copy.tab = crate::app::import::PortTab::CantPort;
            },
            &["Can't Port", "left out", "Nothing to choose"],
        ),
        case(
            "port_tags_field_losses_tab",
            &["dialog:TagImportDialog"],
            &["import/port_window.rs"],
            loose_kit,
            |h| {
                seed_port_conversion(h);
                let dialog =
                    h.app.dialogs.get_mut::<crate::app::import::TagImportDialog>().unwrap();
                dialog.copy.tab = crate::app::import::PortTab::FieldLosses;
            },
            &["Field Losses", "2 fields left behind", "Nothing to choose"],
        ),
        case(
            "port_tags_review",
            &["dialog:TagImportDialog"],
            &["import/port_window.rs"],
            loose_kit,
            |h| {
                seed_port_review(h);
                let dialog =
                    h.app.dialogs.get_mut::<crate::app::import::TagImportDialog>().unwrap();
                dialog.copy.tab = crate::app::import::PortTab::Conflicts;
            },
            &[
                "Port Tags",
                "Full Tag Compatibility",
                "Porting 2 Tags",
                "1 tag is already here, but has changes - see Conflicts above",
                "Conflicts",
                "Missing References",
                "unsaved changes",
                "Choose\u{2026}",
                "Action required on Conflicts and Missing References",
            ],
        ),
        case(
            "port_tags_all_tags_tab",
            &["dialog:TagImportDialog"],
            &["import/port_window.rs"],
            loose_kit,
            seed_port_review,
            &["All Tags", "Untick any tags", "2 of 2 ticked", "barrel.model", "already here, with changes"],
        ),
        case(
            "port_tags_missing_tab",
            &["dialog:TagImportDialog"],
            &["import/port_window.rs"],
            loose_kit,
            |h| {
                seed_port_review(h);
                let dialog =
                    h.app.dialogs.get_mut::<crate::app::import::TagImportDialog>().unwrap();
                dialog.copy.tab = crate::app::import::copy_import::PortTab::MissingReferences;
            },
            &["Conflicts", "Missing References", "in the source", "Choose\u{2026}"],
        ),
        case(
            "port_tags_decide_for_each",
            &["dialog:TagImportDialog"],
            &["import/port_window.rs"],
            loose_kit,
            |h| {
                seed_port_review(h);
                let dialog =
                    h.app.dialogs.get_mut::<crate::app::import::TagImportDialog>().unwrap();
                dialog.copy.review.as_mut().unwrap().choices = vec![None, None];
                dialog.copy.deciding = true;
            },
            &["Conflict 1 of 1", "Incoming", "Existing", "Keep Both", "Replace"],
        ),
        case(
            "copy_to_another_kit",
            &["dialog:CopyToKitDialog"],
            &["import/into_kit.rs"],
            loose_kit,
            |h| {
                // A configured kit of the same game that isn't open.
                crate::app::kits::detect::configure_standard_kit(
                    &mut h.app.model.prefs,
                    GameId::from_id(fixture::GAME).unwrap(),
                    &std::env::temp_dir().join("baboon-smoke-other-kit"),
                );
                h.app.dialogs.open(crate::app::import::CopyToKitDialog {
                    kit: active_id(h),
                    source: loose_root(h).join("objects"),
                    label: "objects".to_owned(),
                });
            },
            &["Port objects to Another Kit", "opens it first"],
        ),
        case(
            "cache_import",
            &["dialog:CacheImportDialog"],
            &["import/cache_window.rs"],
            loose_kit,
            |h| {
                let target = CacheImportTarget {
                    kit: active_id(h),
                    label: "Smoke Kit".to_owned(),
                    game: GameId::from_id(fixture::GAME).unwrap(),
                    tags_root: loose_root(h),
                };
                h.app.dialogs.open(CacheImportDialog {
                    kit: active_id(h),
                    prefix: "objects\\weapons".to_owned(),
                    selected: 2,
                    targets: vec![target],
                    target_index: 0,
                    source_game: GameId::from_id(fixture::GAME),
                    source_games: GameId::from_id(fixture::GAME).into_iter().collect(),
                    outside_tree: Default::default(),
                    outside_picked: Default::default(),
                    single: None,
                    destination: None,
                    replace: ReplaceChoice::Always,
                    conflicts: Default::default(),
                    conflict_picked: Default::default(),
                    conflicts_stale: false,
                    conflicts_failed: false,
                    folder_mode: false,
                    scanning: false,
                    running: false,
                    cancel: Default::default(),
                    progress: None,
                    report: None,
                    error: None,
                });
            },
            &["Import Cache Folder"],
        ),
        case(
            "overwrite_confirm",
            &["dialog:OverwriteConfirm"],
            &["ui_kit/window_header.rs"],
            container_kit,
            |h| {
                h.app.dialogs.open(OverwriteConfirm {
                    kit: active_id(h),
                    key: ce_key(),
                    dont_ask: false,
                });
            },
            &["Overwrite game files?"],
        ),
        case(
            "clear_stash_confirm",
            &["dialog:ClearStashConfirm"],
            &["ui_kit/window_header.rs"],
            container_kit,
            |h| {
                h.app.dialogs.open(ClearStashConfirm {
                    kit: active_id(h),
                    stashed: vec![CE_TAG.to_owned()],
                    unsaved: 1,
                });
            },
            &["Clear unsaved modifications?"],
        ),
        case(
            "open_project_confirm",
            &["dialog:OpenProjectConfirm"],
            &["mods/open_project_confirm.rs"],
            container_kit,
            |h| {
                h.app.dialogs.open(crate::app::mods::OpenProjectConfirm {
                    kit: active_id(h),
                    project: "/no/such/smoke.baboon".to_owned(),
                    lacking: vec![(CE_TAG.to_owned(), false), (CE_TAG.to_owned(), true)],
                });
            },
            &["Keep this workspace's stashed modifications?"],
        ),
        case(
            "container_dump_confirm",
            &["dialog:ContainerDumpConfirm"],
            &["export/container_dump_confirm.rs"],
            container_kit,
            |h| {
                h.app.dialogs.open(ContainerDumpConfirm {
                    kit: active_id(h),
                    output: PathBuf::from("/no/such/smoke-out"),
                    total: 2,
                    scope: ContainerDumpScope::AllShipped,
                });
            },
            &["Extract every shipped tag?"],
        ),
        case(
            "container_duplicate_confirm",
            &["dialog:ContainerDuplicateConfirm"],
            &["tag_ops/container_duplicate_confirm.rs"],
            container_kit,
            |h| {
                h.app.dialogs.open(ContainerDuplicateConfirm {
                    kit: active_id(h),
                    key: ce_key(),
                    destination_leaf: "rifle_copy".to_owned(),
                });
            },
            &["Duplicate in Campaign Evolved container?"],
        ),
        case(
            "container_folder",
            &["dialog:ContainerFolderDialog"],
            &["tag_ops/container_folder_window.rs"],
            container_kit,
            |h| {
                h.app.dialogs.open(ContainerFolderDialog {
                    kit: active_id(h),
                    parent_rel: Some("objects".to_owned()),
                    renaming: None,
                    name_input: "smoke".to_owned(),
                    focus_input: true,
                    error: None,
                });
            },
            &["New Folder"],
        ),
        case(
            "loose_folder_rename",
            &["dialog:LooseFolderRenameState"],
            &["tag_ops/loose_folder_rename_window.rs"],
            loose_kit,
            |h| {
                h.app.dialogs.open(LooseFolderRenameState {
                    scripts: None,
                    kit: active_id(h),
                    rel_path: PathBuf::from("objects/weapons/rifle"),
                    parent_display: "objects\\weapons".to_owned(),
                    old_name: "rifle".to_owned(),
                    name_input: "smoke_rifle".to_owned(),
                    focus_input: true,
                    error: None,
                    tag_count: 2,
                    outside_referrers: None,
                });
            },
            &["Original", "will now have new paths"],
        ),
        case(
            "exported_mod",
            &["dialog:ExportedMod"],
            &["ui_kit/window_header.rs"],
            container_kit,
            |h| {
                h.app.dialogs.open(ExportedMod {
                    stem: "Smoke_P".to_owned(),
                    directory: PathBuf::from("/no/such/Paks/~mods"),
                    count: 2,
                    skipped: 0,
                });
            },
            &["Mod exported"],
        ),
        case(
            "mod_export",
            &["dialog:ModExportDialog"],
            &["mods/mod_export_window.rs"],
            container_kit,
            |h| {
                h.app.dialogs.open(ModExportDialog {
                    kit: active_id(h),
                    review_only: false,
                    snapshot: CampaignProjectSnapshot {
                        game: GameId::CampaignEvolved,
                        source_path: PathBuf::new(),
                        selected_identity: None,
                        tabs: Vec::new(),
                        overlays: HashMap::new(),
                        history: Default::default(),
                        folders: Default::default(),
                    },
                    rows: vec![ModExportRow {
                        identity: CE_TAG.to_owned(),
                        display_path: CE_TAG.to_owned(),
                        group_tag: u32::from_be_bytes(*b"weap"),
                        kind: ModExportChange::Modified,
                        include: true,
                        bytes: 1024,
                        reason: None,
                        overridden_by: None,
                    }, ModExportRow {
                        identity: format!("{CE_TAG}_checking"),
                        display_path: format!("{CE_TAG}_checking"),
                        group_tag: u32::from_be_bytes(*b"weap"),
                        kind: ModExportChange::Checking,
                        include: false,
                        bytes: 1024,
                        reason: ModExportChange::Checking.reason().map(str::to_owned),
                        overridden_by: None,
                    }],
                    name: "Smoke".to_owned(),
                    folder: PathBuf::from("/no/such/Paks/~mods"),
                    overwrite_acknowledged: false,
                    expanded: HashSet::new(),
                    diffs: HashMap::new(),
                    diffing: Default::default(),
                    shipped: Default::default(),
                    checking: Default::default(),
                    controls_height: 0.0,
                    existing_cache: None,
                    export_error: None,
                    writing: false,
                });
            },
            &["Export Mod", "Smoke_P.utoc", "1 checking…"],
        ),
        case(
            "keyword_manager",
            &["dialog:KeywordManager"],
            &["browser/keyword_manager.rs"],
            memory_kit,
            |h| h.app.dialogs.open(KeywordManager::new()),
            &["Manage Keywords", "Add New Keyword"],
        ),
        case(
            "keyword_change_confirm",
            &["dialog:KeywordChangeConfirm"],
            &["browser/keyword_manager.rs"],
            memory_kit,
            |h| {
                h.app.dialogs.open(crate::app::browser::keyword_manager::KeywordChangeConfirm {
                    old: "wip".to_owned(),
                    old_name: "WIP".to_owned(),
                    into: None,
                    here: 1,
                    everywhere: 3,
                })
            },
            &["Delete Keyword?", "All your editing kits", "3 tags and folders", "This can't be undone."],
        ),
        case(
            "layout_diff",
            &[],
            &["editor/layout_diff.rs"],
            // A Reach `sound_mix` in a Halo 3 kit: its layout isn't the
            // one the Halo 3 definitions give the group, so its header
            // carries the notice the window opens from.
            |h| {
                let tag = fixture::new_tag_for("haloreach_mcc", "sound_mix");
                pane_kit(h, fixture::GAME, "sound\\smoke.sound_mix", &tag);
                fixture::open_document(&mut h.app, "sound\\smoke.sound_mix", tag);
            },
            |h| {
                // The steps run before anything is drawn; the badge is
                // found where the header paints it.
                h.idle(4);
                click_layout_badge(h);
            },
            &["Layout differences: smoke.sound_mix"],
        ),
        case(
            "tsv_paste",
            &["dialog:TsvPasteState"],
            &["editor/tsv_paste_window.rs"],
            |h| {
                scenario_kit(h);
                open_scenario(h);
            },
            |h| {
                h.app.dialogs.open(TsvPasteState {
                    kit: active_id(h),
                    tag_key: fixture::entry_key(SCENARIO),
                    block_path: "skies".to_owned(),
                    block_label: "skies".to_owned(),
                    element_count: 2,
                    text: String::new(),
                    status: None,
                    opened_at: None,
                });
            },
            &["Update Entries from TSV → skies"],
        ),
        case(
            "block_table",
            &["dialog:BlockTableState"],
            &["editor/block_table_window.rs"],
            |h| {
                scenario_kit(h);
                open_scenario(h);
            },
            |h| {
                let kit = &h.app.model.kits[h.app.model.active];
                let key = fixture::entry_key(SCENARIO);
                let table = crate::app::editor::block_table_for(
                    kit.id,
                    &key,
                    &kit.parsed_tags[&key],
                    kit.source.as_ref(),
                    &kit.names,
                    crate::app::editor::BlockTableRequest {
                        path: "skies".to_owned(),
                        label: "skies".to_owned(),
                        view_scope: "smoke".to_owned(),
                        selected: 0,
                    },
                )
                .expect("the scenario's skies block");
                h.app.dialogs.open(table);
            },
            &["Block Entry Table - skies"],
        ),
        case(
            "operation_notice",
            &["dialog:OperationNotice"],
            &["shell/operation_notice.rs"],
            welcome,
            |h| {
                h.app.dialogs.open(OperationNotice {
                    title: "Smoke notice".to_owned(),
                    message: "The smoke operation finished.".to_owned(),
                    failure_note: None,
                });
            },
            &["Smoke notice", "The smoke operation finished."],
        ),
        case(
            "extract_target",
            &["dialog:ExtractTargetPrompt"],
            &["export/extract_target_window.rs"],
            memory_kit,
            |h| {
                h.app.dialogs.open(ExtractTargetPrompt {
                    kit: h.app.model.kits[0].id,
                    key: biped_key(),
                    display_path: "objects\\smoke.render_model".to_owned(),
                    kind: ExtractKind::Geometry,
                    source: blam_tags::game::Game::Halo3,
                    target: blam_tags::game::Game::Halo3,
                });
            },
            &["Extract Geometry"],
        ),
        case(
            "string_extract",
            &["dialog:StringTransferWindow"],
            &["export/string_list_window/transfer_ui.rs"],
            string_kit,
            |h| h.app.open_string_transfer(&fixture::entry_key(STRING_TAG), false, &h.ctx),
            &["Extract Strings Settings", "Method:", "Destination:"],
        ),
        case(
            "string_import",
            &["dialog:StringTransferWindow"],
            &["export/string_list_window/transfer_ui.rs"],
            string_kit,
            |h| h.app.open_string_transfer(&fixture::entry_key(STRING_TAG), true, &h.ctx),
            &["Import Strings Settings", "Method:", "Destination:"],
        ),
        case(
            "string_move_language_warning",
            &["dialog:LanguageWarning"],
            &["editor/string_row_clipboard/app.rs"],
            string_kit,
            open_string_language_warning,
            &["Move String Rows Between Languages", "These source languages cannot be retained in the destination:", "Move Rows"],
        ),
        case(
            "chimp_discard",
            &["dialog:ChimpDiscardPrompt"],
            &["chimp/save.rs"],
            container_kit,
            |h| {
                h.app.dialogs.open(ChimpDiscardPrompt {
                    kit: active_id(h),
                    packages: vec!["/Game/Smoke/SM_Smoke".to_owned()],
                    pending_action: None,
                    error: None,
                });
            },
            &["Discard Chimp changes?"],
        ),
        case(
            "chimp_save",
            &["dialog:ChimpSaveDialog"],
            &["chimp/save.rs"],
            container_kit,
            |h| {
                let kit = h.app.model.active;
                h.app.open_chimp_save_dialog_for_test(kit);
            },
            &["Save Chimp changes"],
        ),
        case(
            "chimp_mesh_texture_prompt",
            &["dialog:ChimpMeshTexturePrompt"],
            &["chimp/prompts_window.rs"],
            container_kit,
            |h| {
                h.app.dialogs.open(ChimpMeshTexturePrompt::for_test(
                    active_id(h),
                    "/Game/Smoke/SM_Smoke",
                ));
            },
            &["Export textures with this mesh?"],
        ),
        case(
            "chimp_texture_export_prompt",
            &["dialog:ChimpTextureExportPrompt"],
            &["chimp/prompts_window.rs"],
            container_kit,
            |h| {
                h.app.dialogs.open(ChimpTextureExportPrompt::for_test(
                    active_id(h),
                    "/Game/Smoke/T_Smoke",
                ));
            },
            &["Extract texture"],
        ),
        case(
            "chimp_level_export_prompt",
            &["dialog:ChimpLevelExportPrompt"],
            &["chimp/prompts_window.rs"],
            container_kit,
            |h| {
                h.app.dialogs.open(ChimpLevelExportPrompt::for_test(
                    active_id(h),
                    "/Game/Smoke/L_Smoke",
                ));
            },
            &["Export level"],
        ),
        case(
            "poke_scanning",
            &["dialog:PokeDialog"],
            &["runtime_poke/ui.rs"],
            container_kit,
            |h| {
                h.app.dialogs.open(PokeDialog {
                    kit: active_id(h),
                    key: ce_key(),
                    state: PokeDialogState::Scanning,
                    dont_ask: false,
                    preflight: 0,
                });
            },
            &["Poke Current Tag"],
        ),
        case(
            "poke_error",
            &["dialog:PokeDialog"],
            &["runtime_poke/ui.rs"],
            container_kit,
            |h| {
                h.app.dialogs.open(PokeDialog {
                    kit: active_id(h),
                    key: ce_key(),
                    state: PokeDialogState::Error("The smoke process is not running".to_owned()),
                    dont_ask: false,
                    preflight: 0,
                });
            },
            &["Poke Current Tag", "The smoke process is not running"],
        ),
        // --- the scenario preview's level view (wgpu) ---
        gpu_case(
            "level_view_snap_camera",
            &[],
            &["model_preview/next/host/viewport.rs"],
            scenario_panel_kit,
            |h| {
                // Ctrl+G or the context menu's "Snap camera…" opens it so.
                let key = open_level_view(h);
                crate::app::model_preview::next::host::input::with_viewport_state(&h.ctx, &key, |state| state.snap = Some([1.0, 2.0, 3.0]));
            },
            &["Snap Camera", "The camera stands 2.5 wu back from the point, looking the way it looks now.", "Go"],
        ),
        gpu_case(
            "level_view_bindings",
            &[],
            &[],
            scenario_panel_kit,
            |h| {
                // `?` opens the bindings overlay so.
                let key = open_level_view(h);
                crate::app::model_preview::next::host::input::with_viewport_state(&h.ctx, &key, |state| state.help = true);
            },
            &["Viewport bindings"],
        ),
        gpu_case(
            "level_view_ai_objectives",
            &[],
            &["model_preview/next/host/sidebar/ai_objectives.rs"],
            scenario_panel_kit,
            |h| {
                // The AI card's "AI Objectives…" button opens it so.
                let key = open_level_view(h);
                crate::app::model_preview::next::host::sidebar::ai_objectives::open(&h.ctx, &key);
            },
            &["AI Objectives", "The scenario has no AI objectives."],
        ),
        gpu_case(
            "level_view_edit_dialog",
            &[],
            &["model_preview/next/host/toolbar.rs"],
            scenario_panel_kit,
            |h| {
                // Edit > Reset object Z… (Cmd/Ctrl+Alt+Z) opens it so; the
                // Scenario menu's dialogs share its window.
                let key = open_level_view(h);
                crate::app::model_preview::next::editor::edit::open_dialog(&h.ctx, &key, crate::app::model_preview::next::editor::edit::DialogKind::ResetZ);
            },
            &["Reset object z", "Max distance", "OK"],
        ),
    ];
    cases.sort_by_key(|case| case.name);
    cases
}

/// `Baboon` fields shaped like window state (an `Option`, a flag, or a
/// `…Dialog`/`…Prompt`/`…State` type) that are not a window of their own,
/// and why. A field of that shape named neither here nor by a case fails
/// [`every_window_has_a_smoke_case`].
pub(in crate::app::tests) const NOT_WINDOWS: &[(&str, &str)] = &[
    ("window_state", "native window geometry tracker"),
    ("shell.cross_drag", "a tab or kit held off its window this frame, for the window under it to highlight"),
    ("shell.cross_drag_shown", "the last frame's tab or kit held off its window, that highlight's input"),
    ("native_clock", "the clock of the latest input"),
    ("import.pending_copy", "an Import Tags waiting for a kit to load"),
    ("import.undo", "the last import's undo, offered in Import Tags' summary and the Edit menu"),
    ("import.undoing", "Undo Import running on a worker"),
    ("mods.mod_export_in_flight", "an Export Mod being written on a worker, shown in its review window"),
    ("import.undoing_kit", "the kit a running Undo Import reports to, not a window"),
    ("import.undo_lost", "a flag beside Undo Import, not a window"),
    ("import.undo_held", "the last import's undo, set aside while a port runs"),
    ("shell.last_update_check", "data shown in Settings and, when it is an update, the status bar"),
    ("shell.first_run_pending", "a flag: setup is not finished, so automatic prefs writes leave it unfinished"),
    ("shell.prefs_writes_blocked", "a flag: the prefs file could not be read, so automatic writes leave it alone"),
    ("shell.unrestored_session_kept", "a flag: an unreachable saved session is kept on quit"),
    ("export.container_dump_job", "a running job; its progress is in the status bar"),
    ("chimp.chimp_level_job", "a running job; its progress is in the status bar"),
    ("mods.last_mod_export_name", "remembered text"),
    ("chimp.chimp_writes", "running saves"),
    (
        "shell.artwork",
        "texture cache of game and editing-kit artwork",
    ),
    ("poke.last_poke", "undo record"),
    ("tag_ops.refactor_apply", "a running refactor's apply marker, read when the job finishes"),
    ("poke.poke_direct_running", "running flag"),
    ("poke.poke_undo_running", "running flag"),
    ("editor.deferred_file_action", "a queued action"),
    ("shell.restored_active_kit", "session restore bookkeeping"),
    ("search.field_value_searching", "running flag of the field value search"),
    (
        "documents.allow_app_close_once",
        "lets the confirmed second app-close request through",
    ),
    ("documents.window_focused", "focus tracker for the disk check"),
    ("kit_tools.kit_tool_drag", "drag-and-drop tracker"),
    ("ce_usmap", "parsed mappings cache"),
    ("export.pending_sound_extract", "a queued request"),
    ("export.pending_string_tool_reload", "background tool completion bookkeeping; reloads clean documents and has no window"),
    ("editor.pending_ce_sound_ref", "a queued request"),
    ("references.pending_open", "a queued request"),
    ("kit_tools.pending_tool_import", "a queued request"),
    ("editor.block_clipboard", "clipboard contents"),
    ("references.pending_ref_jump", "a queued navigation"),
    ("search.pending_find_jump", "a queued navigation"),
    ("references.field_nav", "navigation highlight"),
];
