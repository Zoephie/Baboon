//! Object viewport regressions that run without loading a kit or a device.

use std::sync::Arc;

use blam_render::render::views::render_view_frame::ViewId;
use blam_sim::models::render_model_markers::RenderModelPreviewNode;
use blam_sim::render::render_view::View;
use eframe::egui;

use crate::app::model_preview::next::host::view::{Eye, Pane};
use crate::app::model_preview::state::ModelPreviewState;

use super::helpers::ObjectHelpers;
use super::{BoundingSphere, deepest_chain};

#[test]
fn hiding_a_helper_changes_the_overlay_once_and_keeps_the_grid() {
    let loaded = ModelPreviewState::loaded_empty_for_test("test.model");
    let loaded = loaded.shown().expect("test preview");
    let mut settings = ModelPreviewState {
        show_grid: true,
        show_bounding_sphere: true,
        bounding_sphere: Some(BoundingSphere { center: [0.0; 3], radius: 2.0 }),
        ..Default::default()
    };
    let mut helpers = ObjectHelpers::default();
    let view = View::default();
    let pane = Pane {
        id: ViewId(0),
        rect: egui::Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::splat(100.0)),
        size: [100, 100],
        pixels_per_point: 1.0,
    };
    let eye = Eye { view: &view, pane };
    let (visible, _) = helpers.build(&settings, loaded, &eye);
    assert!(visible.under.is_some() && visible.on_top.is_some());
    assert!(Arc::ptr_eq(&visible, &helpers.build(&settings, loaded, &eye).0));

    settings.show_bounding_sphere = false;
    let (hidden, _) = helpers.build(&settings, loaded, &eye);
    assert!(hidden.on_top.is_none());
    assert_eq!(hidden.revision, visible.revision + 1);
    assert!(Arc::ptr_eq(visible.under.as_ref().expect("grid"), hidden.under.as_ref().expect("retained grid")));
    assert!(Arc::ptr_eq(&hidden, &helpers.build(&settings, loaded, &eye).0));
}

#[test]
fn chain_depth_ends_at_a_missing_or_forward_parent() {
    let nodes = [-1, 0, 1, 4, 3, 99].map(|parent| RenderModelPreviewNode { parent, ..Default::default() });
    assert_eq!(deepest_chain(&nodes), 2);
    let forward = [1, -1, 99].map(|parent| RenderModelPreviewNode { parent, ..Default::default() });
    assert_eq!(deepest_chain(&forward), 0);
}
