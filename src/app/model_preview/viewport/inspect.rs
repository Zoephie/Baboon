//! Tab-owned inspection. A ray reads the drawn world's mesh only while the
//! pointer is still over the view; the tab retains only the answer.

use blam_render::main::preview_load::LoadedPreview;
use blam_render::render::render_picking::{PickHit, pick_frame};
use blam_render::render::render_world::{WorldId, WorldRef};
use blam_render::render::views::render_view_frame::{ViewFrame, ViewId};
use blam_sim::render::render_view::View;
use eframe::egui::{self, Pos2, Response, Ui};

use crate::app::model_preview::next::host::input::Probe;
use crate::app::model_preview::next::host::view::Eye;
use crate::app::model_preview::state::ModelPreviewState;
use crate::app::ui_kit::style::{foundation_group_bg, foundation_group_edge, text_dark};
use crate::app::ui_kit::button_icons::{ButtonIcon, paint_button_icon_at};
use crate::app::ui_kit::tag_icons::{TagIcon, tag_icon, tag_icon_colour, tag_icon_image};
use crate::core::game::GameId;

const SETTLE_SECONDS: f64 = 0.25;

#[derive(Default)]
pub(in crate::app) struct InspectState {
    views: Vec<InspectedPane>,
}

struct InspectedPane {
    pane: ViewId,
    view: View,
    seen: u64,
    moving_until: f64,
    moving: bool,
    pointer: Option<Pos2>,
    inspecting: bool,
    query: Option<InspectQuery>,
    hit: Option<PickHit>,
}

#[derive(PartialEq)]
struct InspectQuery {
    world: WorldId,
    revision: u64,
    frame: u64,
    pointer: Pos2,
}

impl InspectState {
    fn pane(&self, pane: ViewId) -> Option<&InspectedPane> {
        self.views.iter().find(|known| known.pane == pane)
    }

    pub(super) fn pointer(&self, pane: ViewId) -> Option<Pos2> {
        self.pane(pane)?.pointer
    }

    pub(super) fn moving(&self, pane: ViewId) -> bool {
        self.pane(pane).is_some_and(|known| known.moving)
    }

    pub(super) fn hover_ray(&self, world: WorldId, pane: ViewId) -> Option<(Pos2, f32)> {
        let known = self.pane(pane)?;
        let query = known.query.as_ref().filter(|query| query.world == world)?;
        let distance = known.hit.as_ref().map_or(f32::INFINITY, |hit| hit.distance);
        known.pointer.filter(|pointer| known.inspecting && *pointer == query.pointer).map(|pointer| (pointer, distance))
    }

    pub(super) fn corners(&self, world: WorldId, pane: ViewId) -> Option<[[f32; 3]; 3]> {
        let known = self.pane(pane)?;
        (known.query.as_ref()?.world == world).then_some(known.hit?.corners)
    }

    /// Record the pane's pointer and debounce labels while its camera moves.
    pub(in crate::app::model_preview) fn observe(&mut self, ui: &Ui, response: &Response, eye: &Eye<'_>, posing: bool) {
        let number = ui.ctx().cumulative_frame_nr();
        let (now, pressed) = ui.input(|input| (input.time, input.pointer.any_down()));
        let id = eye.pane.id;
        self.views.retain(|pane| pane.pane == id || number.saturating_sub(pane.seen) <= 1);
        let index = self.views.iter().position(|pane| pane.pane == id).unwrap_or_else(|| {
            let index = self.views.len();
            self.views.push(InspectedPane {
                pane: id, view: *eye.view, seen: number, moving_until: now, moving: false,
                pointer: None, inspecting: false, query: None, hit: None,
            });
            index
        });
        let pane = &mut self.views[index];
        if pane.view != *eye.view {
            pane.view = *eye.view;
            pane.moving_until = now + SETTLE_SECONDS;
        }
        pane.seen = number;
        pane.moving = now < pane.moving_until;
        pane.pointer = response.hover_pos();
        pane.inspecting = !posing && !pressed && !pane.moving && pane.pointer.is_some();
        if !pane.inspecting {
            pane.clear();
        }
        if pane.moving && pane.pointer.is_some() {
            ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(pane.moving_until - now));
        }
    }

    /// Refresh the face under the pointer using the last drawable view from
    /// the same world. No skinned vertex buffer is retained on the UI side.
    pub(in crate::app::model_preview) fn update(&mut self, loaded: &LoadedPreview, eye: &Eye<'_>, frame: Option<&ViewFrame>) {
        let Some(pane) = self.views.iter_mut().find(|pane| pane.pane == eye.pane.id) else { return };
        let world = &loaded.world;
        let Some(frame) = frame.filter(|frame| frame.world == world.id && frame.revision == world.revision() && frame.view == *eye.view) else {
            pane.clear();
            return;
        };
        let Some(pointer) = pane.pointer.filter(|_| pane.inspecting) else { return };
        let frame_eye = Eye { view: &frame.view, pane: eye.pane };
        let query = InspectQuery { world: frame.world, revision: frame.revision, frame: frame.app_frame, pointer };
        if pane.query.as_ref() != Some(&query) {
            let (origin, direction) = frame_eye.ray(pointer);
            pane.hit = hit(loaded, frame, origin, direction);
            pane.query = Some(query);
        }
    }
}

impl InspectedPane {
    fn clear(&mut self) {
        self.query = None;
        self.hit = None;
    }
}

fn hit(loaded: &LoadedPreview, frame: &ViewFrame, origin: [f32; 3], direction: [f32; 3]) -> Option<PickHit> {
    let world = &loaded.world;
    if frame.world != world.id || frame.revision != world.revision() {
        return None;
    }
    let world = WorldRef { assets: &world.assets, instances: &world.instances, objects: &world.objects };
    pick_frame(world, frame, origin, direction)
}

/// Where the camera's pointer probe landed, using the same visibility and
/// face rules as Inspect.
pub(in crate::app::model_preview) fn probe(
    loaded: &LoadedPreview, frame: Option<&ViewFrame>, origin: [f32; 3], direction: [f32; 3],
) -> Option<Probe> {
    let hit = hit(loaded, frame?, origin, direction)?;
    Some(Probe { point: hit.point, object: None })
}

/// A line's icon in the details box.
enum LineIcon {
    /// The region icon, in its model's colour.
    Region(egui::Color32),
    Tag(TagIcon),
}

/// Names of the surface and its shader, painted in the viewport footer
/// corner: the region icon in its model's colour, then the shader's icon.
pub(in crate::app::model_preview) fn draw_details(ui: &mut Ui, loaded: &LoadedPreview, state: &ModelPreviewState, eye: &Eye<'_>) {
    let Some(pane) = state.inspect.pane(eye.pane.id) else { return };
    let Some(hit) = pane.hit.filter(|_| pane.query.as_ref().is_some_and(|query| query.world == loaded.world.id)) else { return };
    let assets = &loaded.world.assets;
    let game = assets.game;
    let group = if game == Some(GameId::HaloCe) { *b"mod2" } else { *b"mode" };
    let region = tag_icon_colour(u32::from_be_bytes(group), game).unwrap_or_else(text_dark);
    let mut rows = vec![(LineIcon::Region(region), format!("Mesh {} · Part {}", hit.mesh.mesh, hit.part))];
    if let Some(shader) = assets.materials.get(hit.material.0 as usize).and_then(|entry| entry.origin.as_ref()).map(|origin| &origin.shader) {
        let path = shader.name.as_str();
        let name = path.rsplit('\\').next().unwrap_or(path);
        rows.push((LineIcon::Tag(tag_icon(Some(shader.group), game)), name.to_owned()));
    }
    let font = egui::FontId::proportional(12.0);
    let galleys: Vec<_> = rows.into_iter().map(|(icon, text)| {
        (icon, ui.painter().layout_no_wrap(text, font.clone(), text_dark()))
    }).collect();
    let (pad, icon, gap, row) = (6.0, 14.0, 6.0, 18.0);
    let width = galleys.iter().map(|(_, galley)| galley.size().x).fold(0.0, f32::max);
    let size = egui::vec2(2.0 * pad + icon + gap + width, 2.0 * pad + row * galleys.len() as f32);
    let viewport = eye.pane.rect;
    let rect = egui::Rect::from_min_size(egui::pos2(viewport.left() + 8.0, viewport.bottom() - 8.0 - size.y), size);
    let mut clipped = ui.new_child(egui::UiBuilder::new().max_rect(viewport));
    clipped.set_clip_rect(viewport.intersect(clipped.clip_rect()));
    let painter = clipped.painter();
    painter.rect(rect, 5.0, foundation_group_bg(), egui::Stroke::new(1.0, foundation_group_edge()), egui::StrokeKind::Inside);
    for (line, (line_icon, galley)) in galleys.into_iter().enumerate() {
        let center_y = rect.top() + pad + row * (line as f32 + 0.5);
        let icon_rect = egui::Rect::from_center_size(egui::pos2(rect.left() + pad + icon * 0.5, center_y), egui::Vec2::splat(icon));
        match line_icon {
            LineIcon::Region(colour) => paint_button_icon_at(&clipped, ButtonIcon::Region, icon_rect, colour),
            LineIcon::Tag(line_icon) => {
                tag_icon_image(clipped.ctx(), line_icon, icon).fit_to_exact_size(icon_rect.size()).paint_at(&clipped, icon_rect);
            }
        }
        painter.galley(egui::pos2(icon_rect.right() + gap, center_y - galley.size().y * 0.5), galley, text_dark());
    }
}
