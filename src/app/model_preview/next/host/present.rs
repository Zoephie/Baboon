//! What a preview shows in place of its picture, or over it: the loading
//! card, the ring over a picture that is being replaced, and why there is
//! none.

use blam_render::main::preview_load::LoadProgress;
use blam_render::render::views::render_view_frame::ViewProblem;
use blam_render::render::views::render_view_present::{Count, GateReport};
use eframe::egui;

use crate::app::shell::loading::{CaptionedRings, paint_loading_rings_captioned, paint_loading_rings_sized};
use crate::app::ui_kit::pace::{self, Pace};
use crate::app::ui_kit::style::{editor_bg, panel_error_text};

/// The side of the ring over a held picture, and its distance from the edges.
const RING: f32 = 28.0;
const RING_MARGIN: f32 = 10.0;
/// The failure card: its widest text, and the space around it.
const FAILURE_WIDTH: f32 = 520.0;
const FAILURE_MARGIN: f32 = 14.0;

/// The loading card over `rect`: the theme's background, the loading rings,
/// `title`, and under it what the load has done and how long it has run.
/// `since`: egui's time when it began.
pub(in crate::app) fn draw_loading_card(ui: &mut egui::Ui, rect: egui::Rect, title: &str, progress: &LoadProgress, since: f64) -> CaptionedRings {
    let elapsed = ui.input(|input| input.time - since);
    let lines = card_lines(progress.layers(), progress.now(), progress.shaders(), elapsed);
    paint_card(ui, rect, title, &lines)
}

pub(super) fn draw_building_card(ui: &mut egui::Ui, rect: egui::Rect, title: &str, gate: GateReport, since: f64) {
    let mut lines = building_lines(gate);
    let elapsed = ui.input(|input| input.time - since);
    lines.push(format!("Elapsed: {:.0}s", elapsed.max(0.0).floor()));
    paint_card(ui, rect, title, &lines);
}

fn building_lines(gate: GateReport) -> Vec<String> {
    let mut lines = Vec::new();
    if gate.pipelines_pending > 0 {
        lines.push(format!("GPU pipelines: {} pending", gate.pipelines_pending));
    }
    if gate.textures_pending > 0 {
        lines.push(format!("Textures: {} pending", gate.textures_pending));
    }
    if lines.is_empty() {
        let phase = if !gate.warmed { "Preparing scene resources…" } else if !gate.settled { "Adjusting exposure…" } else { "Drawing the first frame…" };
        lines.push(phase.to_owned());
    }
    lines
}

fn paint_card(ui: &mut egui::Ui, rect: egui::Rect, title: &str, lines: &[String]) -> CaptionedRings {
    ui.painter_at(rect).rect_filled(rect, 0.0, editor_bg());
    // The rings turn at their own pace, and in a short view there are none:
    // the counts ask for themselves.
    pace::pace(ui.ctx(), Pace::Waiting);
    paint_loading_rings_captioned(ui, rect, title, lines)
}

fn card_lines(steps: Count, now: &str, shaders: Count, elapsed: f64) -> Vec<String> {
    let mut lines = Vec::new();
    if steps.total > 0 {
        let step = format!("Step {} / {}", steps.done, steps.total);
        lines.push(if now.is_empty() { step } else { format!("{step}: {now}") });
    }
    if shaders.total > 0 {
        lines.push(format!("Shaders {} / {}", shaders.done, shaders.total));
    }
    lines.push(format!("Elapsed: {:.0}s", elapsed.max(0.0).floor()));
    lines
}

/// The small ring in a corner of a held picture.
pub(in crate::app) fn draw_reload_ring(ui: &mut egui::Ui, rect: egui::Rect) {
    let corner = rect.shrink(RING_MARGIN);
    if corner.width() < RING || corner.height() < RING {
        return;
    }
    let ring = egui::Rect::from_min_size(egui::pos2(corner.max.x - RING, corner.min.y), egui::Vec2::splat(RING));
    paint_loading_rings_sized(ui, ring, RING);
}

/// Why a view has no picture, or not all of it, in words.
pub(in crate::app) fn problem_text(problem: &ViewProblem) -> String {
    let (ViewProblem::Partial(why) | ViewProblem::Fatal(why) | ViewProblem::OutOfMemory(why)) = problem;
    format!("Could not draw this: {why}")
}

/// "Could not load this: `why`" with a Retry button, on a card in the middle
/// of `rect`; true when clicked.
pub(in crate::app) fn draw_failure(ui: &mut egui::Ui, rect: egui::Rect, why: &str) -> bool {
    let painter = ui.painter_at(rect);
    let width = FAILURE_WIDTH.min(rect.width() - 4.0 * FAILURE_MARGIN).max(1.0);
    let text = painter.layout(format!("Could not load this: {why}"), egui::FontId::proportional(14.0), panel_error_text(), width);
    let button = egui::vec2(80.0, ui.spacing().interact_size.y);
    let inside = egui::vec2(text.size().x.max(button.x), text.size().y + FAILURE_MARGIN + button.y);
    let card = egui::Rect::from_center_size(rect.center(), inside + egui::Vec2::splat(2.0 * FAILURE_MARGIN));
    painter.rect_filled(card, 6.0, editor_bg());
    let text_at = egui::pos2(card.center().x - text.size().x * 0.5, card.min.y + FAILURE_MARGIN);
    painter.galley(text_at, text, panel_error_text());
    let button_at = egui::pos2(card.center().x, card.max.y - FAILURE_MARGIN - button.y * 0.5);
    let mut card_ui = ui.new_child(egui::UiBuilder::new().id_salt("preview failure").max_rect(card));
    card_ui.set_clip_rect(ui.clip_rect().intersect(rect));
    card_ui.put(egui::Rect::from_center_size(button_at, button), egui::Button::new("Retry")).clicked()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::ui_kit::style::{loading_primary, with_built_in};
    use crate::app::ui_kit::themes::BuiltIn;
    use crate::app::ui_kit::themes::color_math::srgb_contrast;

    const TITLE: &str = "Loading the level…";

    fn contrast(a: egui::Color32, b: egui::Color32) -> f64 {
        f64::from(srgb_contrast([a.r(), a.g(), a.b()], [b.r(), b.g(), b.b()]))
    }

    /// One pass of `draw` on an 800 by 600 screen: what it gave, and what it
    /// painted.
    fn pass<R>(ctx: &egui::Context, time: f64, events: Vec<egui::Event>, mut draw: impl FnMut(&mut egui::Ui) -> R) -> (R, Vec<egui::epaint::ClippedShape>) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
            time: Some(time),
            events,
            ..Default::default()
        };
        let mut result = None;
        let mut output = ctx.run_ui(input, |ui| result = Some(draw(ui)));
        // No renderer takes the frame's textures: drop them, as egui asks (a
        // debug build panics on deltas left over).
        output.textures_delta.clear();
        (result.expect("the pass drew"), output.shapes)
    }

    /// The texts painted, their colors and places.
    fn texts(shapes: &[egui::epaint::ClippedShape]) -> Vec<(String, egui::Color32, egui::Rect)> {
        let text = |clipped: &egui::epaint::ClippedShape| match &clipped.shape {
            egui::Shape::Text(text) => Some((text.galley.text().to_owned(), text.fallback_color, clipped.shape.visual_bounding_rect())),
            _ => None,
        };
        shapes.iter().filter_map(text).collect()
    }

    #[test]
    fn building_reports_live_work_after_translation() {
        let mut gate = GateReport { pipelines_pending: 15, textures_pending: 3, ..GateReport::default() };
        assert_eq!(building_lines(gate), ["GPU pipelines: 15 pending", "Textures: 3 pending"]);
        gate.pipelines_pending = 0;
        gate.textures_pending = 0;
        assert_eq!(building_lines(gate), ["Preparing scene resources…"]);
        gate.warmed = true;
        assert_eq!(building_lines(gate), ["Adjusting exposure…"]);
    }

    #[test]
    fn the_card_says_what_was_counted_and_no_empty_counts() {
        let none = Count::default();
        assert_eq!(card_lines(none, "", none, -0.1), ["Elapsed: 0s"]);
        let steps = Count { done: 3, total: 12 };
        assert_eq!(card_lines(steps, "", none, 0.9), ["Step 3 / 12", "Elapsed: 0s"]);
        let shaders = Count { done: 142, total: 354 };
        assert_eq!(card_lines(steps, "lightmaps", shaders, 4.8), ["Step 3 / 12: lightmaps", "Shaders 142 / 354", "Elapsed: 4s"]);
    }

    /// The card in each built-in theme: the rings draw (two textured meshes
    /// inside the rings' square), the title and the lines under them, and
    /// each reads against the card's background. Control: a card too short
    /// for rings draws none, so the count can fail.
    #[test]
    fn the_card_draws_the_rings_and_the_text_legibly_in_each_theme() {
        let progress = LoadProgress::default();
        for theme in BuiltIn::ALL {
            with_built_in(theme, || {
                let ctx = egui::Context::default();
                egui_extras::install_image_loaders(&ctx);
                let card = |rect: egui::Rect, time: f64| pass(&ctx, time, Vec::new(), |ui| draw_loading_card(ui, rect, TITLE, &progress, 0.0));
                let artwork = |shapes: &[egui::epaint::ClippedShape]| -> Vec<egui::Rect> {
                    let bounds = |clipped: &egui::epaint::ClippedShape| match &clipped.shape {
                        egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() => Some(mesh.calc_bounds()),
                        _ => None,
                    };
                    shapes.iter().filter_map(bounds).collect()
                };
                let rect = egui::Rect::from_min_size(egui::pos2(100.0, 50.0), egui::vec2(600.0, 450.0));
                // Images load on their first ask: a few frames.
                for frame in 0..3 {
                    card(rect, f64::from(frame) / 60.0);
                }
                let (placed, shapes) = card(rect, 0.05);
                let around = placed.rings.expand(placed.rings.width() * 0.25);
                let rings = artwork(&shapes).into_iter().filter(|bounds| around.contains_rect(*bounds)).count();
                assert!(rings >= 2, "{theme:?}: the rings' two parts draw ({rings} meshes)");
                let texts = texts(&shapes);
                let said: Vec<&str> = texts.iter().map(|(text, _, _)| text.as_str()).collect();
                assert_eq!(said, [TITLE, "Elapsed: 0s"], "{theme:?}");
                for (text, color, bounds) in &texts {
                    assert!(bounds.min.y >= placed.rings.max.y, "{theme:?}: '{text}' is under the rings");
                    let ratio = contrast(*color, editor_bg());
                    assert!(ratio >= 3.0, "{theme:?}: '{text}' at {ratio:.2}:1 against the card");
                }
                let ratio = contrast(loading_primary(), editor_bg());
                assert!(ratio >= 3.0, "{theme:?}: the rings at {ratio:.2}:1");
                let short = egui::Rect::from_min_size(egui::pos2(100.0, 50.0), egui::vec2(600.0, 30.0));
                let (placed, shapes) = card(short, 0.1);
                assert_eq!(placed.rings.height(), 0.0);
                assert!(artwork(&shapes).is_empty(), "{theme:?}: no rings");
            });
        }
    }

    /// A long reason wraps inside the pane, reads in each theme, and the
    /// button answers a click. Control: a click beside it does not.
    #[test]
    fn a_failure_says_why_and_offers_to_retry() {
        let rect = egui::Rect::from_min_size(egui::pos2(100.0, 50.0), egui::vec2(300.0, 400.0));
        let why = "the scenario names a lightmap that is not in the kit, and none was built for the zone set";
        for theme in BuiltIn::ALL {
            with_built_in(theme, || {
                let ctx = egui::Context::default();
                let draw = |time: f64, events: Vec<egui::Event>| pass(&ctx, time, events, |ui| draw_failure(ui, rect, why));
                let (clicked, shapes) = draw(0.0, Vec::new());
                assert!(!clicked);
                let texts = texts(&shapes);
                let (said, color, bounds) = &texts[0];
                assert_eq!(*said, format!("Could not load this: {why}"));
                assert!(rect.contains_rect(*bounds), "{theme:?}: {bounds:?}");
                let ratio = contrast(*color, editor_bg());
                assert!(ratio >= 3.0, "{theme:?}: the reason at {ratio:.2}:1");
                let button = texts.iter().find(|(text, _, _)| text == "Retry").expect("a button").2.center();
                let click = |at: egui::Pos2, time: f64| {
                    let press = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
                    let down = draw(time, vec![egui::Event::PointerMoved(at), press(true)]).0;
                    down | draw(time + 0.05, vec![press(false)]).0
                };
                assert!(!click(rect.min + egui::vec2(5.0, 5.0), 1.0));
                assert!(click(button, 2.0), "{theme:?}");
            });
        }
    }
}
