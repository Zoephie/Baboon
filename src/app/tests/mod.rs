//! Whole-application tests: widget checks, the frame-time harness and
//! baselines, the smoke registry of every window, and feature tests that drive
//! [`Baboon::run_frame`] headless.

use super::*;
#[cfg(any(target_os = "macos", windows))]
use crate::app::tests::port_tags::converting;
#[cfg(any(target_os = "macos", windows))]
use crate::app::tests::git_review::set_git_review_loading;
#[cfg(any(target_os = "macos", windows))]
use crate::app::tests::git_review::staged_git_review;
use crate::app::tests::typed_edits::painted_at;
use crate::app::tests::tabs::three_tabs;
use crate::app::tests::links::click;
use crate::app::shell::*;
use crate::app::browser::{
    BrowserAction, BrowserCommand, BrowserMode, KeywordManager,
};
use crate::app::references::ContentExplorer;
use crate::app::search::TagQueryResults;
use crate::app::chimp::KitSurface;
use crate::app::compare::{GIT_REVIEW_KEY, TagCompareSource, TagDiffState};
use crate::app::documents::PendingCloseAction;
use crate::app::import::BLAM_KEY;
use crate::app::kits::{TerminalLineEntry, TerminalLineSeverity, ToolCommandsUiState};
use crate::app::mods::ClearStashConfirm;
use crate::app::search::FieldValueSearchWindow;
use std::fmt::Write as _;
use crate::app::export::{ExtractKind, ExtractTargetPrompt};
use crate::app::tag_ops::{ContainerFolderDialog, LooseFolderRenameState, RenameTagState, TagNameOperation};
use crate::app::chimp::{ChimpLevelExportPrompt, ChimpMeshTexturePrompt, ChimpTextureExportPrompt};
use crate::app::documents::{ChimpDiscardPrompt, DirtyTagEntry, SaveChangesPrompt};
use crate::app::ui_kit::wheel::{combo_box_with_wheel_step, combo_scroll_next_index};
use crate::app::editor::{
    BlockConfirm, ColorPopupWindow, FunctionPopup, FunctionPopupWindow, FunctionView,
    MaterialColorPopup, TagReferencePickerState, TagReferencePickerWindow, TsvPasteState,
    constant_function_hex,
};
use crate::app::export::{ContainerDumpConfirm, ContainerDumpScope};
use crate::app::help::HelpWindow;
use crate::app::import::{
    CacheImportDialog, CacheImportTarget, ImportMode, ImportTagDialog, PendingImport, ReplaceChoice,
};
use crate::app::loose_fixture::*;
use crate::app::mods::{
    CampaignProjectSnapshot, ExportedMod, ModExportChange, ModExportDialog, ModExportRow,
    OverwriteConfirm,
};
use crate::app::runtime_poke::{PokeDialog, PokeDialogState};
use crate::app::search::QueryResultsWindow;
use crate::app::tag_ops::{ContainerDuplicateConfirm, DeleteConfirm, DeleteKind};
use crate::core::document::value::decode_hex;
use crate::core::source::{LoadedSourceData, TagEntry, TagEntryLocation, TagSource};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

pub(in crate::app) mod counting_alloc;
mod harness;
use harness::*;
mod perf;
mod smoke;
#[cfg(any(target_os = "macos", windows))]
use smoke::bases::many_field_losses;
use smoke::bases::{
    SCENARIO, STRING_TAG, active_id, loose_kit, loose_path, memory_kit,
    pane_kit, seed_port_conversion, seed_port_review, string_kit, temp_dir,
};
mod widgets;
mod links;
mod material_editor;
mod model_preview;
mod hud_preview;
mod menus;
mod editor;
mod new_tag;
mod kit_scope;
mod browser;
mod settings;
mod tabs;
mod navigation;
mod layouts;
mod keywords;
mod typed_edits;
mod git_review;
mod port_tags;
mod speartest;
mod speartest_files;
mod find;
mod themes;
pub(in crate::app) mod shots;

const SCREEN: egui::Vec2 = egui::vec2(1600.0, 1000.0);
/// Inside the kit's browser side panel (330 points wide by default).
const BROWSER_POINT: egui::Pos2 = egui::pos2(160.0, 600.0);
/// Inside the tag pane, right of the browser.
const PANE_POINT: egui::Pos2 = egui::pos2(1000.0, 600.0);
/// One wheel notch, in points.
const WHEEL_STEP: f32 = 120.0;

// ---------------------------------------------------------------------------
// Fixture: the only code that knows how app state is laid out
// ---------------------------------------------------------------------------

pub(super) mod fixture;

/// A Model Preview pane, loaded, in a loose Halo 3 kit.
fn model_preview_pane(h: &mut Harness) -> crate::app::loose_fixture::LooseKit {
    let kit = crate::app::loose_fixture::LooseKit::new("preview_pane", "halo3_mcc");
    kit.write_mcc("objects\\smoke", "render_model", |_| {});
    kit.install(&mut h.app);
    let key = kit.open(&mut h.app, "objects\\smoke.render_model");
    show_object_page(h, &key, crate::app::model_preview::state::ModelPreviewState::loaded_empty_for_test(&key));
    h.idle(4);
    kit
}

/// Put `object` on the page of the active kit's tag `key`, its Model
/// Preview tab in front.
fn show_object_page(h: &mut Harness, key: &str, object: crate::app::model_preview::state::ModelPreviewState) {
    let id = h.app.model.kits[h.app.model.active].id;
    let tab = h.app.views[id].caches.model_previews.entry(key.to_owned()).or_default();
    tab.active_tab = crate::app::model_preview::state::ModelTagPanelTab::ModelPreview;
    tab.object = object;
}

/// The preview page of the active kit's tag `key`, once it was drawn.
fn preview_page<'a>(h: &'a Harness, key: &str) -> Option<&'a crate::app::model_preview::state::PreviewTab> {
    let id = h.app.model.kits[h.app.model.active].id;
    h.app.views[id].caches.model_previews.get(key)
}

/// Frames until `done`, letting background work land, or panic naming
/// `what` once [`WORKER_WAIT`] has passed.
fn frames_until(h: &mut Harness, what: &str, done: impl Fn(&Harness) -> bool) {
    let deadline = std::time::Instant::now() + WORKER_WAIT;
    while !done(h) {
        assert!(std::time::Instant::now() < deadline, "timed out waiting for {what}");
        h.frame(Vec::new());
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}
