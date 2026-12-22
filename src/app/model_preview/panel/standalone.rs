//! Chimp's standalone mesh viewer: an object's view of an Unreal mesh with no
//! tag.

use std::path::Path;
use std::sync::Arc;

use blam_render::main::preview_load::{LoadedPreview, PreviewLoad};
use blam_sim::models::models::LoadedRenderModel;
use blam_tags::{StoreId, TagFileName, TagKey};
use eframe::egui::{RichText, Sense, Ui, Vec2};

use super::snapshot::draw_snapshot_controls_for;
use super::view_menu::draw_camera_zoom;
use super::viewport_size::{ObjectView, counts_of, draw_view_state};
use crate::app::model_preview::prefs::ViewportPrefs;
use crate::app::model_preview::state::{ModelRenderMode, PreviewTab};
use crate::app::ui_kit::checkbox::{CheckboxUi as _, ThemedCheckbox};
use crate::app::ui_kit::style::subtle_dark;

/// The world of a mesh that is no tag, such as a Chimp StaticMesh or
/// SkeletalMesh document, by the name its package has. Off the UI thread: it
/// takes no kit and no device, and is uploaded when it is first drawn.
pub(in crate::app) fn standalone_mesh_preview(source_key: String, model: LoadedRenderModel) -> Result<LoadedPreview, String> {
    // A store of its own, which has no files: no tag of a kit has this key.
    let store = StoreId::of(Path::new("unreal meshes"), None, None);
    let key = TagKey::of(store, &TagFileName::new(u32::from_be_bytes(*b"mesh"), "mesh", source_key.as_str()));
    PreviewLoad::mesh(key, Arc::new(model), &Default::default()).map_err(|why| why.to_string())
}

/// Draw a standalone mesh with the same camera, shading, wireframe and
/// backface controls as Baboon's tag model viewer.
pub(in crate::app) fn draw_standalone_mesh_preview(
    ui: &mut Ui,
    tab: &mut PreviewTab,
    mesh: &mut LoadedPreview,
    prefs: &mut ViewportPrefs,
) {
    // Chimp presents raw Unreal sections, including intentionally two-sided
    // surfaces. Keep backfaces visible unconditionally; a tag's page has its
    // own toggle.
    tab.object.show_backfaces = true;
    let bounds = mesh.world.assets.bounds;
    if tab.object.page.world != Some(mesh.world.id) {
        tab.object.follow_bounds(None, bounds);
    }
    ui.horizontal(|ui| {
        draw_snapshot_controls_for(ui, tab, Some(mesh), prefs);
        let state = &mut tab.object;
        ui.label(RichText::new("Scale").color(subtle_dark()));
        draw_camera_zoom(ui, &mut state.camera);
        if ui.button("Reset view").clicked() {
            state.reset_view();
            state.follow_bounds(None, bounds);
        }
        crate::app::ui_kit::ValueComboBox::from_id_salt(("standalone_model_render_mode", mesh.world.id))
            .selected_text(state.render_mode.label())
            .show_ui(ui, |ui| {
                for mode in ModelRenderMode::ALL {
                    ui.selectable_value(&mut state.render_mode, mode, mode.label());
                }
            });
        ui.baboon_checkbox(&mut prefs.perspective, "Perspective")
            .on_hover_text("Perspective projection instead of the flat orthographic view.");
        ui.baboon_checkbox(&mut state.show_grid, "Grid")
            .on_hover_text("Ground-reference grid on the z = 0 plane.");
        ui.add_enabled(false, ThemedCheckbox::new(&mut state.show_backfaces, "Backfaces"))
            .on_disabled_hover_text("Chimp always displays backfaces");
    });
    let PreviewTab { views, clock, notes, snapshot, object: state, .. } = tab;
    let size = Vec2::new(ui.available_width().max(280.0), ui.available_height().max(300.0));
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let mut view = ObjectView {
        views: &mut *views, clock, notes, snapshot, state: &mut *state, prefs, game: None, rows_ready: true, adopting: false, sound: None,
    };
    let drawn = view.draw(ui, rect, Some(&mut *mesh));
    if draw_view_state(ui, state, &drawn) {
        views.restart(&mesh.world);
    }
    let counts = counts_of(state).map_or_else(String::new, |[vertices, triangles]| format!("{vertices} vertices, {triangles} triangles"));
    ui.small(RichText::new(counts).color(subtle_dark()));
}
