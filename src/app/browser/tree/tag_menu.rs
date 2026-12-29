//! A tag's context menu and its Extract submenu.

use super::*;

/// Full-width submenu row for the tag's format-specific extraction actions.
/// Kept out of the primary action strip because it is a menu trigger, not a
/// direct command.
fn tag_extract_menu_button(
    ui: &mut Ui,
    entry: &TagEntry,
    open_left: bool,
) -> Option<BrowserAction> {
    // The stock submenu owns the click lifecycle; paint our icon over its row
    // to match the other context-menu actions.
    let contents = |ui: &mut Ui| {
        let mut action = None;
        ui.set_min_width(280.0);
        if supports_tag_geometry_extraction(entry)
            && context_menu_icon_button(ui, ButtonIcon::Export, "Extract model geometry").clicked()
        {
            action = Some(BrowserAction::ExtractGeometry(entry.key.clone()));
            close_menu(ui);
        }
        if supports_bsp_geometry_extraction(entry.group_tag)
            && context_menu_icon_button(ui, ButtonIcon::Export, "Extract BSP geometry").clicked()
        {
            action = Some(BrowserAction::ExtractGeometry(entry.key.clone()));
            close_menu(ui);
        }
        if supports_scenario_geometry_extraction(entry.group_tag)
            && context_menu_icon_button(ui, ButtonIcon::Export, "Extract level geometry (one file per BSP)").clicked()
        {
            action = Some(BrowserAction::ExtractGeometry(entry.key.clone()));
            close_menu(ui);
        }
        if supports_particle_geometry_extraction(entry.group_tag)
            && context_menu_icon_button(ui, ButtonIcon::Export, "Extract particle geometry (JMI + one JMS per object)")
                .clicked()
        {
            action = Some(BrowserAction::ExtractGeometry(entry.key.clone()));
            close_menu(ui);
        }
        if supports_animation_extraction(entry, browser_game(ui))
            && context_menu_icon_button(ui, ButtonIcon::Export, "Extract animations").clicked()
        {
            action = Some(BrowserAction::ExtractAnimation(entry.key.clone()));
            close_menu(ui);
        }
        if supports_tag_import_info_extraction(entry)
            && context_menu_icon_button(ui, ButtonIcon::Export, "Extract import-info").clicked()
        {
            action = Some(BrowserAction::ExtractImportInfo(entry.key.clone()));
            close_menu(ui);
        }
        if is_bitmap_tag(entry)
            && context_menu_icon_button(ui, ButtonIcon::Export, "Extract bitmap images...").clicked()
        {
            action = Some(BrowserAction::ExtractBitmap(entry.key.clone()));
            close_menu(ui);
        }
        if is_bitmap_tag(entry)
            && browser_game_keeps_bitmap_sources(ui)
            && context_menu_icon_button(ui, ButtonIcon::Export, "Extract bitmap source...")
                .on_hover_text(BITMAP_SOURCE_HOVER)
                .clicked()
        {
            action = Some(BrowserAction::ExtractBitmapSource(entry.key.clone()));
            close_menu(ui);
        }
        if crate::app::editor::is_sound_group(entry.group_tag) {
            let language = browser_sound_language(ui);
            let localized = sound_may_have_languages(&entry.display_path);
            let extract_label = if localized {
                format!("Extract sounds ({language})")
            } else {
                "Extract sounds".to_owned()
            };
            if context_menu_icon_button(ui, ButtonIcon::Export, &extract_label).clicked() {
                action = Some(BrowserAction::ExtractSound {
                    keys: vec![entry.key.clone()],
                    all_languages: false,
                });
                close_menu(ui);
            }
            if localized {
                let available = browser_sound_available_languages(ui);
                let suffix = available.map_or_else(String::new, |count| format!(" ×{count}"));
                let response = ui
                    .add_enabled_ui(available != Some(0), |ui| {
                        context_menu_icon_button(
                            ui, ButtonIcon::Export,
                            &format!("Extract sounds (All Available Languages){suffix}"),
                        )
                    })
                    .inner
                    .on_disabled_hover_text(
                        "No localized sound banks are installed; shared SFX can still be extracted",
                    );
                if response.clicked() {
                    action = Some(BrowserAction::ExtractSound {
                        keys: vec![entry.key.clone()],
                        all_languages: true,
                    });
                    close_menu(ui);
                }
            }
        }
        if crate::app::editor::is_material_shader_tag(entry)
            && context_menu_icon_button(ui, ButtonIcon::Export, "Extract source shaders...").clicked()
        {
            action = Some(BrowserAction::ExtractMaterialShaderSources(
                entry.key.clone(),
            ));
            close_menu(ui);
        }
        if is_hlsl_include_tag(entry)
            && context_menu_icon_button(ui, ButtonIcon::Export, "Extract HLSL include...").clicked()
        {
            action = Some(BrowserAction::ExtractHlslIncludeSource(entry.key.clone()));
            close_menu(ui);
        }
        action
    };
    if open_left {
        left_opening_context_menu_submenu_button(ui, "Extract", ButtonIcon::Export, contents)
    } else {
        context_menu_submenu_button(ui, "Extract", ButtonIcon::Export, contents)
    }
}

/// What Open in VS Code does, for its tooltips.
pub(in crate::app) const OPEN_IN_VSCODE_HELP: &str = "Open this script's .hsc file from the data folder in \
    VS Code, where an extension such as Atlas can edit it.";

/// What Recompile does, for its tooltips.
pub(in crate::app) const RECOMPILE_HELP: &str = "Compile the scenario that lists this script from its data files: \
    with Tool's rebuild-scenario-scripts in the terminal on Halo 2, or by opening it in Sapien, which \
    compiles its scripts as it loads, on Halo 3, ODST and Reach.";

/// The tag menu: on a browser row when `in_tag_header` is false, else
/// behind the tag pane header's "…" button, which leaves out what the
/// header already shows as buttons.
pub(in crate::app) fn draw_tag_context_menu_contents(
    ui: &mut Ui,
    entry: &TagEntry,
    favorite_keys: Option<&HashSet<String>>,
    open_submenus_left: bool,
    in_tag_header: bool,
) -> Option<BrowserAction> {
    let mut action = None;
    style_tag_context_menu(ui);
    if multi(ui).is_some_and(|state| state.selection.keys.len() > 1) { return draw_multi_menu(ui); }

    // A cache tag's way out is a conversion, and one tag is the case where
    // the user may want it somewhere other than the path the build gave it.
    if matches!(entry.location, TagEntryLocation::Monolithic { .. })
            && context_menu_icon_button(ui, ButtonIcon::Import, "Import into editing kit...")
                .on_hover_text(
                    "Convert this tag to a little-endian tag in an open editing kit, at a \
                     folder you choose",
                )
                .clicked()
        {
            action = Some(BrowserAction::ImportCacheTagIntoKit {
                key: entry.key.clone(),
            });
            close_menu(ui);
        }

    let rename_enabled = supports_rename_menu(entry);
    let duplicate_enabled = supports_duplicate_menu(entry);
    let deletable = browser_deletable_keys(ui);
    let delete_enabled = supports_delete_menu(entry, deletable.as_deref());
    let extract_enabled = supports_tag_extract_menu(entry, browser_game(ui));
    let loose = matches!(entry.location, TagEntryLocation::LooseFile(_));
    // In the browser, gated on the kit being writable as the selection's
    // Copy To is. The tag header publishes no read-only flag (it reads as
    // read-only when unset), so there only the entry kind decides.
    let copy_enabled = loose && (in_tag_header || !operation_read_only(ui));
    const PRIMARY_BUTTON_GAP: f32 = 4.0;
    let primary_button_width = (ui.available_width() - PRIMARY_BUTTON_GAP * 3.0) / 4.0;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = PRIMARY_BUTTON_GAP;
        if context_menu_primary_button(ui, ButtonIcon::Rename, "Rename", rename_enabled, primary_button_width).clicked()
        {
            action = Some(BrowserAction::RenameTag(entry.key.clone()));
            close_menu(ui);
        }
        if context_menu_primary_button(ui, ButtonIcon::Move, "Move", rename_enabled, primary_button_width).clicked() {
            action = Some(BrowserAction::MoveTag(entry.key.clone()));
            close_menu(ui);
        }
        // The same Copy To as a selection's: one key, the folder picked next.
        if context_menu_primary_button(ui, ButtonIcon::Copy, "Copy To", copy_enabled, primary_button_width)
            .on_disabled_hover_text(if loose {
                "This editing kit is read-only"
            } else {
                "Only loose tags can be copied to another folder"
            })
            .clicked()
        {
            action = Some(BrowserAction::Bulk {
                pane: multi(ui).map(|state| state.pane).unwrap_or_default(),
                keys: vec![entry.key.clone()],
                action: BulkAction::Copy,
            });
            close_menu(ui);
        }
        if context_menu_primary_button(ui, ButtonIcon::DeleteTag, "Delete", delete_enabled, primary_button_width)
            .on_disabled_hover_text(
                "Only loose tags and Campaign Evolved tags duplicated by Baboon can be deleted",
            )
            .clicked()
        {
            action = Some(BrowserAction::DeleteTag(entry.key.clone()));
            close_menu(ui);
        }
    });

    // Whole-tag operations, inline: the raw payload, and the scenario's
    // script source. Per-asset extraction lives in the Extract submenu lower
    // in the full-width command list.
    // Campaign Evolved only for the script pair: the scenario keeps its
    // original `.hsc` source, and replacing it is only meaningful where that
    // round-trip is known to hold.
    let scenario_scripts =
        is_scenario_group(entry.group_tag) && browser_game_is_campaign_evolved(ui);
    if is_embedded_tag_entry(entry) || scenario_scripts {
        context_menu_separator(ui);
        if is_embedded_tag_entry(entry) && context_menu_icon_button(ui, ButtonIcon::Export, "Extract raw tag...").clicked() {
            action = Some(BrowserAction::ExtractRaw(entry.key.clone()));
            close_menu(ui);
        }
        if scenario_scripts {
            if context_menu_icon_button(ui, ButtonIcon::Export, "Extract scripts...").clicked() {
                action = Some(BrowserAction::ExtractScenarioScripts(entry.key.clone()));
                close_menu(ui);
            }
            if context_menu_icon_button(ui, ButtonIcon::Import, "Import scripts...").clicked() {
                action = Some(BrowserAction::ImportScenarioScripts(entry.key.clone()));
                close_menu(ui);
            }
        }
    }

    context_menu_separator(ui);
    if let Some(favorite_keys) = favorite_keys {
        let label = if favorite_keys.contains(&entry.key) {
            "Remove from Favorites"
        } else {
            "Add to Favorites"
        };
        if context_menu_icon_button(ui, ButtonIcon::Favourite, label).clicked() {
            action = Some(BrowserAction::ToggleFavorite(entry.key.clone()));
            close_menu(ui);
        }
    }
    // Duplicate in a section of its own, below Favorites.
    if duplicate_enabled {
        if favorite_keys.is_some() {
            context_menu_separator(ui);
        }
        if context_menu_icon_button(ui, ButtonIcon::Duplicate, "Duplicate").clicked() {
            action = Some(BrowserAction::DuplicateTag(entry.key.clone()));
            close_menu(ui);
        }
    }
    // Whether a section sits above, to be divided from what follows.
    let section_above = favorite_keys.is_some() || duplicate_enabled;

    // The same two launches the tag pane's header offers, so a scenario can
    // be opened in the kit's tools without opening the tag first. Keep them
    // together directly below Favorites. Sapien is hidden where the kit can
    // never accept a scenario; missing executables remain visible but disabled.
    let launch = browser_scenario_launch(ui);
    if launch.supported && is_scenario_group(entry.group_tag) {
        if section_above {
            context_menu_separator(ui);
        }
        if launch.offers_sapien {
            let response = ui
                .add_enabled_ui(launch.sapien_present, |ui| {
                    context_menu_icon_button(ui, AppIcon::Sapien, "Open in Sapien")
                })
                .inner;
            if response.clicked() {
                action = Some(BrowserAction::LaunchScenarioInSapien(entry.key.clone()));
                close_menu(ui);
            }
            if !launch.sapien_present {
                response.on_disabled_hover_text("sapien.exe was not found in this editing kit");
            }
        }
        let response = ui
            .add_enabled_ui(launch.tag_test_present, |ui| {
                context_menu_icon_button(ui, AppIcon::TagTest, "Open in Tag Test")
            })
            .inner;
        if response.clicked() {
            action = Some(BrowserAction::LaunchScenarioInTagTest(entry.key.clone()));
            close_menu(ui);
        }
        if !launch.tag_test_present {
            response.on_disabled_hover_text("This kit's tag_test was not found in it");
        }
    }

    // A script tag's two tools, as its header offers them; the header's own
    // menu leaves them to its buttons.
    // Only where the script tools work (Halo 2, 3, ODST, Reach): elsewhere
    // both items were offered enabled and only refused with a status line.
    let script_tag = is_script_group(entry.group_tag)
        && !in_tag_header
        && crate::core::script_tags::supports_script_tags(browser_game(ui));
    if launch.supported && script_tag {
        if section_above {
            context_menu_separator(ui);
        }
        let blocked = crate::app::kits::script_tools::vscode_unavailable(
            ui.ctx(),
            browser_data_root(ui).as_deref(),
            &entry.display_path,
        );
        let response = ui
            .add_enabled_ui(blocked.is_none(), |ui| context_menu_icon_button(ui, AppIcon::VsCode, "Open in VS Code"))
            .inner
            .on_hover_text(OPEN_IN_VSCODE_HELP);
        if response.clicked() {
            action = Some(BrowserAction::OpenScriptInVsCode(entry.key.clone()));
            close_menu(ui);
        }
        if let Some(blocked) = blocked {
            response.on_disabled_hover_text(blocked);
        }
        if context_menu_icon_button(ui, ButtonIcon::Import, "Recompile")
            .on_hover_text(RECOMPILE_HELP)
            .clicked()
        {
            action = Some(BrowserAction::RecompileScript(entry.key.clone()));
            close_menu(ui);
        }
    }

    if favorite_keys.is_some() || launch.supported && (is_scenario_group(entry.group_tag) || script_tag) {
        context_menu_separator(ui);
    }
    if crate::app::editor::string_list::supports_group(entry.group_tag) {
        if context_menu_icon_button(ui, ButtonIcon::Export, "Export Strings...").clicked() {
            action = Some(BrowserAction::StringTransfer { key: entry.key.clone(), import: false });
            close_menu(ui);
        }
        if context_menu_icon_button(ui, ButtonIcon::Import, "Import Strings...").clicked() {
            action = Some(BrowserAction::StringTransfer { key: entry.key.clone(), import: true });
            close_menu(ui);
        }
    }
    if supports_tag_reimport(entry) {
        let enabled = matches!(entry.location, TagEntryLocation::LooseFile(_));
        let response = ui
            .add_enabled_ui(enabled, |ui| context_menu_icon_button(ui, ButtonIcon::Import, "Reimport"))
            .inner;
        if response.clicked() {
            action = Some(BrowserAction::ReimportGeometry(entry.key.clone()));
            close_menu(ui);
        }
        if !enabled {
            response.on_disabled_hover_text("Reimport requires a loose editing-kit tag");
        }
    }
    let extract_action = ui
        .add_enabled_ui(extract_enabled, |ui| {
            tag_extract_menu_button(ui, entry, open_submenus_left)
        })
        .inner;
    if extract_action.is_some() {
        action = extract_action;
    }

    if let TagEntryLocation::LooseFile(path) = &entry.location
        && let Some(copy) = copy_to_another_kit_menu_item(ui, path)
    {
        action = Some(copy);
    }

    context_menu_separator(ui);
    if context_menu_icon_button(ui, ButtonIcon::FileExplorer, crate::app::browser::actions::folder_opener_label()).clicked() {
        action = Some(BrowserAction::OpenInExplorer(entry.key.clone()));
        close_menu(ui);
    }
    if context_menu_icon_button(ui, ButtonIcon::CopyPath, "Copy Tag Path").clicked() {
        action = Some(BrowserAction::CopyTagName(entry.key.clone()));
        close_menu(ui);
    }
    if context_menu_icon_button(ui, ButtonIcon::Find, "Find Tag References...").clicked() {
        action = Some(BrowserAction::FindReferences(entry.key.clone()));
        close_menu(ui);
    }
    if context_menu_button(ui, "Explore references...").clicked() {
        action = Some(BrowserAction::ExploreReferences(entry.key.clone()));
        close_menu(ui);
    }

    context_menu_separator(ui);
    if context_menu_icon_button(ui, ButtonIcon::Json, "Dump Tag to JSON...").clicked() {
        action = Some(BrowserAction::DumpJson(entry.key.clone()));
        close_menu(ui);
    }
    if context_menu_icon_button(ui, ButtonIcon::Doc, "Dump Tag References...").clicked() {
        action = Some(BrowserAction::DumpReferences(entry.key.clone()));
        close_menu(ui);
    }
    action
}
