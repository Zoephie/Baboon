//! C10 Cinematics (P2-A, view): cutscene flags and cutscene camera points
//! (merged ones included: a cinematics resource's points are listed with
//! the scenario's), their overlays (flags, camera frusta, names) and lists;
//! "View" puts the camera at a camera point looking its way. The recorded
//! animations are listed by name. Setting a point to the camera (Space),
//! "edit point", "relative to object" and the other cinematic editors are
//! P4-D's.

use blam_sim::scenario::scenario_subjects::{SubjectBlockId, SubjectElement};
use blam_tags::TagFile;
use eframe::egui;

use super::{CardCx, CardDef, GameSet, ToolbarMenu};
use crate::app::model_preview::next::overlay::markers::basis;
use crate::app::model_preview::next::overlay::{self, CARD_CINEMATICS, card_subjects, count_line, element_list, element_text};
use crate::app::ui_kit::button_icons::ButtonIcon;
use crate::app::ui_kit::style::subtle_dark;

pub const CARD: CardDef = CardDef {
    id: CARD_CINEMATICS,
    title: "Cinematics",
    icon: ButtonIcon::Play,
    games: GameSet::ALL,
    default_open: false,
    needs_level: true,
    header: None,
    body: draw_body,
    menu: Some(draw_menu),
};

/// The yaw and pitch a camera point looks along (radians), from its
/// orientation; level when it has none.
pub fn view_angles(element: &SubjectElement) -> (f32, f32) {
    let Some([forward, ..]) = basis(&element.orientation) else { return (0.0, 0.0) };
    (forward[1].atan2(forward[0]), forward[2].clamp(-1.0, 1.0).asin())
}

/// The recorded animations' names (the document's block).
pub fn recorded_animations(tag: &TagFile) -> Vec<String> {
    let Some(block) = tag.root().field_path("recorded animations").and_then(|f| f.as_block()) else { return Vec::new() };
    block.iter().enumerate().map(|(i, e)| e.read_string("name").filter(|n| !n.is_empty()).unwrap_or_else(|| format!("animation {i}"))).collect()
}

fn draw_body(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>) {
    overlay::card_toggles(ui, cx, CARD_CINEMATICS);
    let Some(table) = card_subjects(cx) else {
        ui.label(egui::RichText::new("The level's cinematic markers are not read yet.").color(subtle_dark()).small());
        return;
    };
    let flags = table.count(SubjectBlockId::CutsceneFlag);
    let points: Vec<SubjectElement> = table.block(SubjectBlockId::CutsceneCameraPoint).map(|b| b.elements.clone()).unwrap_or_default();
    count_line(ui, "Cutscene flags", flags);
    count_line(ui, "Camera points", points.len());
    egui::CollapsingHeader::new("Cutscene flags").id_salt(("scenario-cinematics-flags", cx.tab_key)).show(ui, |ui| {
        element_list(ui, cx, SubjectBlockId::CutsceneFlag, &|e| element_text("cutscene flag", e));
    });
    egui::CollapsingHeader::new("Camera points").id_salt(("scenario-cinematics-points", cx.tab_key)).default_open(true).show(ui, |ui| {
        element_list(ui, cx, SubjectBlockId::CutsceneCameraPoint, &|e| element_text("camera point", e));
        if !points.is_empty() {
            ui.label(egui::RichText::new("View from a camera point").color(subtle_dark()).small());
            let mut view: Option<usize> = None;
            crate::app::ScrollArea::vertical().id_salt(("scenario-cinematics-view", cx.tab_key)).max_height(140.0).show(ui, |ui| {
                for (i, point) in points.iter().enumerate() {
                    if ui.small_button(element_text("camera point", point)).on_hover_text("Put the camera at this point, looking its way").clicked() {
                        view = Some(i);
                    }
                }
            });
            if let Some(point) = view.and_then(|i| points.get(i)) {
                view_from(cx, point);
            }
        }
    });
    let animations = recorded_animations(cx.tag);
    if !animations.is_empty() {
        egui::CollapsingHeader::new(format!("Recorded animations ({})", animations.len())).id_salt(("scenario-cinematics-recordings", cx.tab_key)).show(ui, |ui| {
            for name in &animations {
                ui.label(name);
            }
        });
    }
}

/// Put the camera at `point`, looking its way.
fn view_from(cx: &mut CardCx<'_, '_>, point: &SubjectElement) {
    let Some(loaded) = cx.loaded.clone() else { return };
    let mut camera = match cx.view.camera {
        Some((id, camera)) if id == loaded.id => camera,
        _ => loaded.start_camera(),
    };
    let (yaw, pitch) = view_angles(point);
    camera.position = point.position;
    camera.yaw = yaw;
    camera.pitch = pitch;
    cx.view.camera = Some((loaded.id, camera));
    cx.ctx.request_repaint();
}

fn draw_menu(ui: &mut egui::Ui, menu: ToolbarMenu, cx: &mut CardCx<'_, '_>) {
    overlay::card_menu(ui, menu, cx, CARD_CINEMATICS);
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::scenario::scenario::PlacementSource;
    use blam_sim::scenario::scenario_subjects::{ElementIndex, SubjectOrientation, SubjectShape};
    use blam_tags::math::{RealEulerAngles3d, RealPoint3d};

    #[test]
    fn a_camera_point_looks_along_its_orientation() {
        let point = |orientation| SubjectElement {
            source: PlacementSource::Scenario,
            index: ElementIndex::new(&[0]),
            position: RealPoint3d::default(),
            orientation,
            shape: SubjectShape::Frustum,
            name: None,
            palette_index: None,
            definition: None,
            defaulted: Vec::new(),
        };
        let (yaw, pitch) = view_angles(&point(SubjectOrientation::Euler(RealEulerAngles3d { yaw: 1.0, pitch: -0.25, roll: 0.5 })));
        assert!((yaw - 1.0).abs() < 1e-5 && (pitch + 0.25).abs() < 1e-5, "{yaw} {pitch}");
        assert_eq!(view_angles(&point(SubjectOrientation::None)), (0.0, 0.0), "control: no orientation looks level along +x");
    }
}
