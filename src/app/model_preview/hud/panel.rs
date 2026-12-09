//! The HUD Preview tab of a `chud_definition` page: the HUD drawn by the
//! kit's own HUD shaders, with the game states that show and hide its
//! widgets on the right.

use std::collections::HashMap;
use std::sync::Arc;

use eframe::egui::{self, Align2, FontId, Pos2, Rect, Sense, Stroke, Ui, Vec2};

use blam_tags::TagFile;

use super::layout::{GameStates, default_states, missing, shows};
use super::read::{HudDefinition, HudGlobals, ScreenMode, WidgetKind, read_hud_definition, read_hud_globals};
use super::scene::{HudSources, WidgetImage, build_scene, widget_image};
use crate::app::editor::DrawRevision;
use crate::app::model_preview::gen3::shaders::{Gen3Pass, Gen3Sources};
use crate::app::model_preview::load::TagReader;
use crate::app::model_preview::state::ModelPreviewBackground;
use crate::app::TagSource;
use crate::app::ui_kit::checkbox::CheckboxUi as _;
use crate::core::game::GameId;

/// Whether a page of `group_tag` in `game` has a HUD Preview tab.
pub(in crate::app) fn has_hud_preview(group_tag: u32, game: Option<GameId>) -> bool {
    group_tag == u32::from_be_bytes(*b"chdt") && game == Some(GameId::HaloReach)
}

const MODES: [(ScreenMode, &str); 5] = [
    (ScreenMode::FullscreenWide, "Fullscreen (16:9)"),
    (ScreenMode::FullscreenStandard, "Fullscreen (4:3)"),
    (ScreenMode::Halfscreen, "Split Screen, Half"),
    (ScreenMode::QuarterscreenWide, "Split Screen, Quarter (16:9)"),
    (ScreenMode::QuarterscreenStandard, "Split Screen, Quarter (4:3)"),
];

const BACKGROUNDS: [(ModelPreviewBackground, &str); 4] = [
    (ModelPreviewBackground::Black, "Black"),
    (ModelPreviewBackground::Theme, "Theme"),
    (ModelPreviewBackground::White, "White"),
    (ModelPreviewBackground::GreenScreen, "Green Screen"),
];

/// The screen's shape in `mode`, width over height.
fn aspect(mode: ScreenMode) -> f32 {
    match mode {
        ScreenMode::FullscreenWide | ScreenMode::QuarterscreenWide => 16.0 / 9.0,
        ScreenMode::FullscreenStandard | ScreenMode::QuarterscreenStandard => 4.0 / 3.0,
        // The top half of a widescreen television.
        ScreenMode::Halfscreen => 32.0 / 9.0,
    }
}

/// What the tab read from the kit for one revision of the tag.
struct Built {
    revision: DrawRevision,
    hud: HudDefinition,
    globals: HudGlobals,
    images: HashMap<(usize, usize), WidgetImage>,
    passes: HashMap<String, Result<Arc<Gen3Pass>, String>>,
}

/// One page's HUD Preview: the tab, its choices and what it read.
pub(in crate::app) struct HudPreviewState {
    /// The HUD Preview tab is the one showing, not Tag Fields.
    pub(in crate::app) open: bool,
    mode: ScreenMode,
    states: GameStates,
    background: ModelPreviewBackground,
    /// Pose widgets by their active animations, which Foundation does not.
    animate: bool,
    /// The widget picked, by collection and widget.
    selected: Option<(usize, usize)>,
    built: Option<Built>,
}

impl Default for HudPreviewState {
    fn default() -> Self {
        Self {
            open: false,
            mode: ScreenMode::FullscreenWide,
            states: default_states(),
            background: ModelPreviewBackground::Black,
            animate: false,
            selected: None,
            built: None,
        }
    }
}

/// Reads the HUD, the globals, every bitmap widget's image and every
/// shader file the HUD uses, through `source`.
fn build(tag: &TagFile, source: &TagSource, revision: DrawRevision) -> Built {
    let reader = TagReader::new(source);
    let hud = read_hud_definition(&reader, tag);
    let globals = read_hud_globals(&reader);
    let mut images = HashMap::new();
    let mut passes = HashMap::new();
    let mut sources = Gen3Sources::new(source);
    for (collection_index, collection) in hud.collections.iter().enumerate() {
        for (widget_index, widget) in collection.widgets.iter().enumerate() {
            if let WidgetKind::Bitmap { bitmap: Some(path), sequence, .. } = &widget.kind
                && let Some(image) = widget_image(&reader, path, *sequence)
            {
                images.insert((collection_index, widget_index), image);
            }
            let shader_type = widget.base.render.as_ref().map_or(0, |render| render.shader_type);
            if let Some(Some(file)) = globals.shader_files.get(shader_type)
                && !passes.contains_key(file)
            {
                passes.insert(file.clone(), sources.chud_pass(file));
            }
        }
    }
    Built {
        revision,
        hud,
        globals,
        images,
        passes,
    }
}

/// The tab's page: the screen on the left, the game states and widgets
/// on the right.
pub(in crate::app) fn draw_hud_preview(
    ui: &mut Ui,
    tag: &TagFile,
    source: Option<&TagSource>,
    revision: DrawRevision,
    state: &mut HudPreviewState,
) {
    let Some(source) = source else {
        ui.label("The HUD Preview needs the tag's kit.");
        return;
    };
    if state.built.as_ref().is_none_or(|built| built.revision != revision) {
        state.built = Some(build(tag, source, revision));
    }
    let size = Vec2::new(ui.available_width().max(1.0), ui.available_height().max(240.0));
    let (page, _) = ui.allocate_exact_size(size, Sense::hover());
    let side_width = 260.0_f32.min(page.width() * 0.4);
    let screen_area = Rect::from_min_max(page.min, Pos2::new(page.max.x - side_width - 8.0, page.max.y));
    let side = Rect::from_min_max(Pos2::new(page.max.x - side_width, page.min.y), page.max);

    let mut screen_ui = ui.new_child(egui::UiBuilder::new().max_rect(screen_area));
    draw_toolbar(&mut screen_ui, state);
    let rest = Rect::from_min_max(
        Pos2::new(screen_area.min.x, screen_ui.min_rect().max.y + 6.0),
        screen_area.max,
    );
    draw_screen(&mut screen_ui, rest, state);

    let mut side_ui = ui.new_child(egui::UiBuilder::new().max_rect(side));
    egui::ScrollArea::vertical()
        .id_salt("hud_preview_side")
        .auto_shrink([false, false])
        .show(&mut side_ui, |ui| draw_side(ui, state));
}

fn draw_toolbar(ui: &mut Ui, state: &mut HudPreviewState) {
    ui.horizontal(|ui| {
        let mode_label = MODES.iter().find(|(mode, _)| *mode == state.mode).map_or("", |(_, label)| label);
        egui::ComboBox::from_id_salt("hud_preview_mode")
            .selected_text(mode_label)
            .show_ui(ui, |ui| {
                for (mode, label) in MODES {
                    ui.selectable_value(&mut state.mode, mode, label);
                }
            });
        let background_label = BACKGROUNDS
            .iter()
            .find(|(background, _)| *background == state.background)
            .map_or("", |(_, label)| label);
        egui::ComboBox::from_id_salt("hud_preview_background")
            .selected_text(background_label)
            .show_ui(ui, |ui| {
                for (background, label) in BACKGROUNDS {
                    ui.selectable_value(&mut state.background, background, label);
                }
            });
        ui.baboon_checkbox(&mut state.animate, "Animations (experimental)").on_hover_text(
            "Pose widgets by their active animations at rest, such as a crosshair's bloom.              Foundation shows them unanimated.",
        );
        if ui.button("Default State").on_hover_text("Holding a weapon, unzoomed, in solo campaign.").clicked() {
            state.states = default_states();
        }
    });
}

/// The largest rect of the screen's shape that fits in `area`, centred.
fn fitted(area: Rect, aspect: f32) -> Rect {
    let width = area.width().min(area.height() * aspect);
    Rect::from_center_size(area.center(), Vec2::new(width, width / aspect))
}

fn draw_screen(ui: &mut Ui, area: Rect, state: &mut HudPreviewState) {
    let Some(built) = &state.built else {
        return;
    };
    let rect = fitted(area, aspect(state.mode));
    let response = ui.allocate_rect(rect, Sense::click());
    let theme = crate::app::model_preview::renderer::preview_background(ui.visuals());
    let sources = HudSources {
        hud: &built.hud,
        globals: &built.globals,
        images: &built.images,
        passes: &built.passes,
    };
    let scene = Arc::new(build_scene(&sources, state.mode, &state.states, state.animate, state.background.color(theme)));
    let painter = ui.painter_at(rect);
    let drawn = Arc::clone(&scene);
    painter.add(egui::PaintCallback {
        rect,
        callback: Arc::new(eframe::egui_glow::CallbackFn::new(move |info, painter| {
            super::gl::paint_hud(&info, painter, &drawn);
        })),
    });

    // Each quad's outline on the page, front first, for picking.
    let screen = [rect.width(), rect.height()];
    let outline = |index: usize| -> [Pos2; 4] {
        let quad = &scene.quads[index];
        quad.transform.corners().map(|corner| {
            let [x, y] = scene.project(corner, screen, quad.flat);
            rect.min + Vec2::new(x, y)
        })
    };
    let hovered = response.hover_pos().and_then(|pointer| {
        (0..scene.quads.len()).rev().find(|index| {
            let corners = outline(*index);
            Rect::from_points(&corners).contains(pointer)
        })
    });
    if response.clicked() {
        state.selected = hovered.map(|index| (scene.quads[index].collection, scene.quads[index].widget));
    }
    let stroke_color = ui.visuals().selection.stroke.color;
    let mark = |index: usize, width: f32| {
        let corners = outline(index);
        let mut closed = corners.to_vec();
        closed.push(corners[0]);
        painter.add(egui::Shape::line(closed, Stroke::new(width, stroke_color)));
        let quad = &scene.quads[index];
        let name = &built.hud.collections[quad.collection].widgets[quad.widget].base.name;
        let top_left = Rect::from_points(&corners).left_top();
        painter.text(top_left - Vec2::new(0.0, 2.0), Align2::LEFT_BOTTOM, name, FontId::proportional(11.0), stroke_color);
    };
    if let Some(selected) = state.selected {
        for index in (0..scene.quads.len()).filter(|index| (scene.quads[*index].collection, scene.quads[*index].widget) == selected) {
            mark(index, 2.0);
        }
    }
    if let Some(index) = hovered
        && Some((scene.quads[index].collection, scene.quads[index].widget)) != state.selected
    {
        mark(index, 1.0);
    }
}

/// Why `base` is not drawn in `states`, or `None` when it is.
fn why_hidden(base: &super::read::Base, states: &GameStates) -> Option<String> {
    if shows(base, states) {
        return None;
    }
    let needs = missing(&base.states.active, states);
    if needs.is_empty() {
        Some("Hidden in this game state.".to_owned())
    } else {
        Some(format!("Needs: {}", needs.join(", ")))
    }
}

fn draw_side(ui: &mut Ui, state: &mut HudPreviewState) {
    let Some(built) = &state.built else {
        return;
    };
    let mode_conditions: Vec<&str> = MODES.iter().map(|(mode, _)| mode.condition()).collect();
    ui.strong("Game State");
    ui.weak("The states this HUD's widgets show and hide by.");
    for condition in built.hud.conditions() {
        if mode_conditions.contains(&condition.as_str()) {
            continue;
        }
        let mut on = state.states.contains(&condition);
        if ui.baboon_checkbox(&mut on, condition.as_str()).changed() {
            if on {
                state.states.insert(condition);
            } else {
                state.states.remove(&condition);
            }
        }
    }
    ui.add_space(10.0);
    ui.strong("Widgets");
    let mut states = state.states.clone();
    states.insert(state.mode.condition().to_owned());
    for (collection_index, collection) in built.hud.collections.iter().enumerate() {
        let collection_hidden = why_hidden(&collection.base, &states);
        let label = ui.label(egui::RichText::new(&collection.base.name).strong());
        if let Some(reason) = &collection_hidden {
            label.on_hover_text(reason);
        }
        for (widget_index, widget) in collection.widgets.iter().enumerate() {
            let hidden = collection_hidden.clone().or_else(|| why_hidden(&widget.base, &states));
            let kind = match widget.kind {
                WidgetKind::Bitmap { .. } => "",
                WidgetKind::Text => " (text, not drawn yet)",
            };
            let text = format!("    {}{kind}", widget.base.name);
            let text = if hidden.is_some() { egui::RichText::new(text).weak() } else { egui::RichText::new(text) };
            let selected = state.selected == Some((collection_index, widget_index));
            let mut response = ui.selectable_label(selected, text);
            if let Some(reason) = &hidden {
                response = response.on_hover_text(reason);
            }
            if response.clicked() {
                state.selected = (!selected).then_some((collection_index, widget_index));
            }
        }
    }
}
