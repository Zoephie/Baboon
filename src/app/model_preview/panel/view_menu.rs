//! The preview header's controls: its model and armature toggles, the mode,
//! and the View, Shading and Other menus.
//!
//! Each takes the page's settings and what it offers, no more: the header
//! draws them twice, once out of sight to measure them.

use blam_sim::camera::orbiting_camera::{MAX_ORBIT_SCALE, WIDEST_ORBIT_VIEW};
use blam_sim::models::models::{LoadedObject, LoadedRenderModel, RenderModelLayer};
use blam_sim::models::models_campaign_evolved::is_campaign_evolved_model;
use blam_sim::models::render_model_definitions_dx9::DetailLevels;
use blam_sim::objects::object_definitions::{FarModelKind, ObjectDefinition};
use blam_sim::objects::object_placement::ObjectIndex;
use blam_tags::TagFile;
use eframe::egui;
use eframe::egui::{Frame, RichText, Sense, Stroke, Ui, Vec2};

use super::games::{StudioRules, detail_level_names, draws_textures, has_lod_models, has_physics_models};
use crate::app::GameId;
use crate::app::editor::is_object_family_group;
use crate::app::model_preview::next::camera::ViewCamera;
use crate::app::model_preview::next::host::sidebar::SidebarState;
use crate::app::model_preview::pose::GizmoMode;
use crate::app::model_preview::prefs::ViewportPrefs;
use crate::app::model_preview::state::{ModelPreviewBackground, ModelPreviewState, ModelShading};
use crate::app::model_preview::viewport::BoundingSphere;
use crate::app::ui_kit::button_icons::{
    ButtonIcon, fixed_width_icon_text_menu_button, icon_dropdown_button, icon_menu_button, icon_text_dropdown_button,
    paint_button_icon_at, paint_checkbox_row_hover, selectable_icon_text_button, selectable_text_button,
};
use crate::app::ui_kit::checkbox::{CheckboxUi as _, ThemedCheckbox};
use crate::app::ui_kit::style::{BUTTON_HEIGHT, foundation_input_edge, menu_control_margin, placeholder_text, subtle_dark, text_dark};
use crate::app::ui_kit::tag_icons::{ARMATURE_ICON, TagIcon, tag_icon, tag_icon_accent, tag_icon_image, tag_icon_image_in};

/// The opened object among what it carries.
pub(super) const OPENED: ObjectIndex = ObjectIndex(0);

const MENU_WIDTH: f32 = 280.0;

/// The Shading button's width, which fits its longest choice, Game Shaders,
/// so picking another never shifts the buttons beside it.
pub(super) const SHADING_BUTTON_WIDTH: f32 = 140.0;

/// What the header has a control for: of the tag, its game, and what was
/// loaded.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct HeaderParts {
    /// The tag has models beside its render model: a `.model`, or an object.
    pub(super) models: bool,
    /// Whether the collision and the physics model have anything to draw.
    pub(super) collision: bool,
    pub(super) physics: bool,
    /// The model names a stand-in for far away: Reach's and Halo 2
    /// Anniversary's imposter.
    pub(super) imposter: bool,
    pub(super) armature: bool,
    /// Drawn from Unreal meshes, over which its tags' other models do not
    /// lie: Campaign Evolved's High Detail stands in their place.
    pub(super) unreal: bool,
}

impl HeaderParts {
    pub(super) fn of(tag: &TagFile, game: Option<GameId>, loaded: Option<&LoadedObject>) -> Self {
        let group = tag.header.group_tag;
        let unreal = is_campaign_evolved_model(tag);
        let definition = loaded.and_then(opened_definition);
        let helpers = loaded.and_then(|loaded| loaded.helpers.get());
        // What the tags name, until its geometry is read, which waits for the
        // first look at it.
        let has = |layer: RenderModelLayer, named: fn(&ObjectDefinition) -> bool| match helpers {
            Some(model) => model.batches.iter().any(|batch| batch.layer == layer),
            None => definition.is_none_or(named),
        };
        Self {
            models: !unreal && (group.to_be_bytes() == *b"hlmt" || is_object_family_group(group, game)),
            collision: has(RenderModelLayer::Collision, |definition| definition.collision.is_some()),
            physics: has(RenderModelLayer::Physics, |definition| definition.physics.is_some()),
            imposter: definition.and_then(|definition| definition.far_model.as_ref()).is_some_and(|far| match far.kind {
                FarModelKind::Imposter(_) => true,
                FarModelKind::LodRenderModel => false,
            }),
            armature: loaded.is_some_and(has_nodes),
            unreal,
        }
    }
}

pub(super) fn opened_definition(loaded: &LoadedObject) -> Option<&ObjectDefinition> {
    loaded.objects.definition_of(OPENED).map(|definition| &**definition)
}

/// The bounding sphere of the object `tag` describes, in the open document:
/// an edit of it shows at once. `None` for a tag that is no object.
pub(super) fn object_bounding_sphere(tag: &TagFile, game: Option<GameId>) -> Option<BoundingSphere> {
    if !is_object_family_group(tag.header.group_tag, game) {
        return None;
    }
    let holder = blam_sim::tag_files::tag_fields::object_block(tag, "bounding radius")?;
    let radius = holder.read_real("bounding radius")?;
    let offset = holder.read_point3d("bounding offset");
    (radius > 0.0).then_some(BoundingSphere { center: [offset.x, offset.y, offset.z], radius })
}

/// Whether the opened object has a skeleton to show and to pose.
pub(super) fn has_nodes(loaded: &LoadedObject) -> bool {
    loaded.objects.model_of(OPENED).is_some_and(|model| !model.nodes.is_empty())
        || loaded.mesh.as_ref().is_some_and(|mesh| !mesh.nodes.is_empty())
}

/// The preview header's menus, right to left: View, then Shading.
pub(super) fn draw_model_view_settings_menu(
    ui: &mut Ui,
    state: &mut ModelPreviewState,
    prefs: &mut ViewportPrefs,
    game: Option<GameId>,
    unreal: bool,
    compact: bool,
) {
    draw_model_view_menu(ui, state, prefs, game, unreal, compact);
    draw_model_shading_menu(ui, state, prefs, game, compact);
}

/// One of a menu's mutually exclusive choices: a full-width row, highlighted
/// while it is the one in effect.
fn menu_choice(ui: &mut Ui, label: &str, selected: bool) -> egui::Response {
    ui.with_layout(egui::Layout::top_down_justified(egui::Align::Min), |ui| {
        selectable_text_button(ui, label, selected)
    })
    .inner
}

const NEEDS_GAME_SHADERS: &str = "Needs Game Shaders shading.";

/// The Shading menu: how the surfaces are drawn, then what is drawn with
/// them and how the game's shaders light them. A choice becomes the one new
/// previews open with.
pub(super) fn draw_model_shading_menu(
    ui: &mut Ui,
    state: &mut ModelPreviewState,
    prefs: &mut ViewportPrefs,
    game: Option<GameId>,
    compact: bool,
) {
    let current = state.shading();
    let rules = StudioRules::of(game);
    let mut add = |ui: &mut Ui| {
        // Fix both bounds: a menu's sizing pass can otherwise let its rows
        // grow wider than the menu.
        ui.set_width(MENU_WIDTH);
        // Shading is picked right here. A combo box's list is a popup of its
        // own, and egui keeps one popup open at a time: opening it closes
        // this menu before anything can be picked.
        for shading in ModelShading::ALL {
            if shading.uses_textures() && !draws_textures(game) {
                continue;
            }
            let response = menu_choice(ui, shading.label(), current == shading);
            let response = if shading == ModelShading::GameShaders {
                response.on_hover_text(
                    "Draw the materials through the game's own shaders, lit by its default \
                     lighting, with the object's effects and functions. The other choices \
                     read none of those.",
                )
            } else {
                response
            };
            if response.clicked() {
                prefs.shading = shading;
                state.set_shading(shading);
            }
        }
        ui.separator();

        let mut overlay = state.wireframe_overlay();
        if ui
            .add_enabled(current != ModelShading::Wireframe, ThemedCheckbox::new(&mut overlay, "Wireframe"))
            .on_hover_text("Draw the wireframe over the shaded model.")
            .changed()
        {
            state.set_wireframe_overlay(overlay);
        }
        ui.baboon_checkbox(&mut state.show_backfaces, "Render Backfaces");

        let game_shaders = state.game_shaders;
        let switch = |ui: &mut Ui, on: &mut bool, label: &str, tip: &str| {
            ui.add_enabled(game_shaders, ThemedCheckbox::new(on, label))
                .on_hover_text(tip)
                .on_disabled_hover_text(NEEDS_GAME_SHADERS);
        };
        if rules.default_lights {
            switch(
                ui,
                &mut state.default_lights,
                "Default Lights",
                "Light the model as the game does in a level with no lightmaps: fixed lighting \
                 plus two sphere lights. Off, it is lit as an object in a level with lightmaps.",
            );
        }
        if rules.prt {
            switch(
                ui,
                &mut state.prt,
                "PRT",
                "Use the occlusion that is baked into the model's vertices. Off, it is lit as \
                 though nothing shaded it.",
            );
        }
        ui.add_enabled(
            game_shaders && !(rules.default_lights && state.default_lights),
            ThemedCheckbox::new(&mut state.light_follows_camera, "Light Follows Camera"),
        )
        .on_hover_text(
            "Keep the model's main light beside the viewer as you orbit. This is the \
             preview's own. Off, it stays fixed to the model.",
        )
        .on_disabled_hover_text(if game_shaders { "Default Lights places the lights itself." } else { NEEDS_GAME_SHADERS });
        if rules.camo {
            switch(
                ui,
                &mut state.active_camo,
                "Active Camo",
                "Draw the model through its active camouflage, if it has one.",
            );
        }
        if rules.bloom {
            switch(
                ui,
                &mut state.bloom,
                "Bloom",
                "Add the glow of bright materials with a bloom pass. Its strength is this \
                 preview's own: the game's follows the exposure of the whole scene.",
            );
        }
        if rules.self_shadow {
            switch(ui, &mut state.self_shadow, "Self Shadow", "Let the model shadow itself from its main light.");
        }
    };
    if compact {
        // The tooltip names the choice, which the icon alone does not.
        icon_dropdown_button(ui, ButtonIcon::Shading, shading_tooltip(current), &mut add);
    } else {
        fixed_width_icon_text_menu_button(ui, ButtonIcon::Shading, current.label(), SHADING_BUTTON_WIDTH, &mut add);
    }
}

fn shading_tooltip(shading: ModelShading) -> &'static str {
    match shading {
        ModelShading::Wireframe => "Shading: Wireframe",
        ModelShading::Solid => "Shading: Solid",
        ModelShading::Textured => "Shading: Textured",
        ModelShading::GameShaders => "Shading: Game Shaders",
    }
}

/// The View menu: High Detail for a model of Unreal meshes (`unreal`,
/// [`HeaderParts::unreal`]), the grid, the background and the camera.
pub(super) fn draw_model_view_menu(
    ui: &mut Ui,
    state: &mut ModelPreviewState,
    prefs: &mut ViewportPrefs,
    game: Option<GameId>,
    unreal: bool,
    compact: bool,
) {
    let mut add = |ui: &mut Ui| {
        ui.set_width(MENU_WIDTH);
        if unreal {
            ui.baboon_checkbox(&mut state.campaign_evolved.high_detail, "High Detail").on_hover_text(
                "Decode full-resolution Nanite geometry instead of Unreal's coarse fallback.",
            );
            ui.separator();
        }
        ui.baboon_checkbox(&mut state.show_grid, "Show Grid")
            .on_hover_text("Ground-reference grid on the z = 0 plane, spaced to the model's size.");
        ui.baboon_checkbox(&mut prefs.unsaved_edits, "Show Unsaved Edits").on_hover_text(
            "Draw the unsaved edits of other open tags this model uses, such as a shader \
             you are tuning, instead of their saved files. The preview updates as you edit.",
        );

        ui.separator();
        ui.label(RichText::new("Background Color").color(subtle_dark()).small());
        for background in ModelPreviewBackground::ALL {
            let response = menu_choice(ui, background.label(), prefs.background == background);
            let response = if background == ModelPreviewBackground::Theme {
                response.on_hover_text("The page's own background, dark or light with the theme.")
            } else {
                response
            };
            if response.clicked() {
                prefs.background = background;
            }
        }

        ui.separator();
        draw_camera_settings(ui, state, prefs, game);

        ui.separator();
        if ui.button("Collapse sidebar").clicked() {
            state.sidebar.rail = Some(true);
            ui.close();
        }
        for card in super::cards::OBJECT_REGISTRY {
            if card.games.admits(game)
                && state.sidebar.is_hidden(card.id)
                && ui.button(format!("Show {}", card.title)).clicked()
            {
                state.sidebar.reveal = Some(card.id);
                ui.close();
            }
        }
        if ui
            .button("Reset layout")
            .on_hover_text("Every card beside the model shown, open as it starts, in its first order.")
            .clicked()
        {
            state.sidebar = SidebarState::default();
            ui.close();
        }
    };
    if compact {
        icon_dropdown_button(ui, ButtonIcon::View, "View", &mut add);
    } else {
        icon_text_dropdown_button(ui, ButtonIcon::View, "View", &mut add);
    }
}

/// Draws the model toggles folded into a menu; returns whether one changed.
pub(super) type FoldedToggles<'a> = &'a mut dyn FnMut(&mut Ui, &mut ModelPreviewState) -> bool;

/// The Other menu, beside the header's model toggles: the markers, with
/// their filter, the error reports, an object's bounding sphere and the
/// level of detail. In a header too narrow for the model toggles, `folded`
/// draws them in a row at the menu's top.
pub(super) fn draw_model_other_menu(
    ui: &mut Ui,
    state: &mut ModelPreviewState,
    game: Option<GameId>,
    parts: HeaderParts,
    loaded: Option<&LoadedObject>,
    folded: Option<FoldedToggles<'_>>,
) {
    icon_menu_button(ui, ButtonIcon::Other, "Other: markers, errors and level of detail", |ui| {
        // Fix both bounds: a menu's sizing pass can otherwise let the
        // full-width marker filter grow wider than the rest.
        ui.set_width(MENU_WIDTH);
        if let Some(folded) = folded
            && ui.horizontal(|ui| folded(ui, state)).inner
        {
            ui.separator();
        }
        model_view_icon_checkbox(ui, &mut state.show_markers, ModelViewCheckboxIcon::Markers, "Show Markers");
        draw_marker_filter_field(ui, &mut state.marker_filter);
        draw_error_choices(ui, state, loaded.and_then(|loaded| loaded.helpers.get()).map(|helpers| &**helpers));

        let definition = loaded.and_then(opened_definition);
        if state.bounding_sphere.is_some() {
            ui.separator();
            ui.baboon_checkbox(&mut state.show_bounding_sphere, "Show Bounding Sphere")
                .on_hover_text("Outline the object's bounding radius about its bounding offset.");
        }

        if let Some(levels) = loaded.and_then(|loaded| detail_levels(loaded, game, state.detail_level)) {
            ui.separator();
            draw_detail_levels(ui, state, &levels);
        }
        if parts.models && has_lod_models(game) && loaded.is_some() {
            ui.separator();
            let far = definition.and_then(|definition| definition.far_model.as_ref());
            draw_lod_model_choice(ui, state, far.map(|far| far.model.render_model.path.as_str()));
        }
    });
}

/// The import tool's error reports. Their geometry is read when they are
/// first shown, so until then nobody knows whether there are any.
fn draw_error_choices(ui: &mut Ui, state: &mut ModelPreviewState, helpers: Option<&LoadedRenderModel>) {
    let count = helpers.map(|helpers| helpers.errors.len());
    ui.add_enabled_ui(count != Some(0), |ui| {
        let row = model_view_icon_checkbox(ui, &mut state.show_errors, ModelViewCheckboxIcon::Errors, "Show Errors");
        match count {
            Some(count) => row.on_hover_text(format!(
                "Highlight {count} error/warning report primitive(s); hover one to see its report."
            )),
            None => row.on_hover_text("Highlight the import tool's error and warning reports; hover one to see it."),
        };
        if state.show_errors {
            ui.indent("model_error_filters", |ui| {
                ui.baboon_checkbox(&mut state.show_non_critical_errors, "Show Non-Critical")
                    .on_hover_text("Include error and warning reports marked non-critical.");
            });
        }
    });
}

/// Halo 3's and ODST's LOD Model: the `.model`'s simpler render model, drawn
/// in the render model's place. Grayed out while the model names none that
/// could be read (`path`), or while the render model is hidden.
fn draw_lod_model_choice(ui: &mut Ui, state: &mut ModelPreviewState, path: Option<&str>) {
    ui.label(RichText::new("Level of Detail").color(subtle_dark()).small());
    let why_not = match path {
        None => Some("This model has no LOD render model, or it could not be read."),
        Some(_) if !state.show_render => {
            Some("The LOD model takes the Render Model's place: show the Render Model first.")
        }
        Some(_) => None,
    };
    ui.add_enabled(why_not.is_none(), ThemedCheckbox::new(&mut state.show_lod_model, "LOD Model"))
        .on_hover_text(format!(
            "Draw the simpler model the game swaps in at a distance, in place of the \
             render model.\n\n{}",
            path.unwrap_or_default()
        ))
        .on_disabled_hover_text(why_not.unwrap_or_default());
}

/// The opened model's levels of detail and the one drawn: `picked`, else the
/// finest a permutation has. `None` for a game whose models have none.
pub(super) fn detail_levels(loaded: &LoadedObject, game: Option<GameId>, picked: Option<usize>) -> Option<DetailLevels> {
    if let Some(levels) = loaded.mesh.as_ref().and_then(|mesh| mesh.detail_levels.as_ref()) {
        return Some(DetailLevels { shown: picked.unwrap_or(levels.shown), ..levels.clone() });
    }
    let labels = detail_level_names(game);
    let model = loaded.objects.model_of(OPENED)?;
    let sections = model.regions.iter().flat_map(|region| &region.permutations).map(|permutation| permutation.sections.as_slice());
    let available = own_levels(sections, labels.len());
    let finest = available.iter().rposition(|&has| has)?;
    Some(DetailLevels { labels, available, shown: picked.filter(|&level| level < labels.len()).unwrap_or(finest) })
}

/// Per level of `count`, whether any permutation has geometry of its own
/// there. Tool fills a level a model lacks with the next finer one, so the
/// finest of a run of one section is the level it belongs to.
fn own_levels<'a>(permutations: impl Iterator<Item = &'a [i16]>, count: usize) -> Vec<bool> {
    let mut own = vec![false; count];
    for sections in permutations {
        let mut finer = None;
        for (level, &section) in sections.iter().enumerate().take(count).rev() {
            if section < 0 {
                continue;
            }
            own[level] |= finer != Some(section);
            finer = Some(section);
        }
    }
    own
}

/// Halo CE's and Halo 2's levels of detail as choices, the highest first and
/// the one drawn picked. A level with no geometry of its own is grayed out.
fn draw_detail_levels(ui: &mut Ui, state: &mut ModelPreviewState, levels: &DetailLevels) {
    ui.label(RichText::new("Level of Detail").color(subtle_dark()).small());
    for (level, label) in levels.labels.iter().enumerate().rev() {
        let available = levels.available.get(level).copied().unwrap_or(false);
        let response = ui
            .add_enabled_ui(available, |ui| menu_choice(ui, label, levels.shown == level))
            .inner
            .on_disabled_hover_text("This model has no geometry of its own at this level: it draws the level below.");
        if response.clicked() && levels.shown != level {
            state.detail_level = Some(level);
        }
    }
}

/// The least zoom of an orbit that fits `radius` at 1×.
pub(super) fn least_zoom(radius: f32) -> f32 {
    (radius * 1.1 / WIDEST_ORBIT_VIEW).min(1.0)
}

/// The zoom slider and its typed value, side by side in the caller's row,
/// from `least` ([`least_zoom`]) up to [`MAX_ORBIT_SCALE`].
pub(super) fn draw_zoom_controls(ui: &mut Ui, least: f32, scale: &mut f32) {
    let background = ui.visuals().window_fill;
    crate::app::ui_kit::plain_railed_slider(
        ui,
        egui::Slider::new(scale, least..=MAX_ORBIT_SCALE)
            .logarithmic(true)
            .show_value(false)
            .clamping(egui::SliderClamping::Always),
        true,
        background,
    );
    let drag_speed = (*scale * 0.05) as f64;
    ui.add(
        egui::DragValue::new(scale)
            .range(least..=MAX_ORBIT_SCALE)
            .speed(drag_speed)
            .max_decimals(5)
            .suffix("×"),
    );
}

/// The zoom of `camera`, for as long as it is an orbit.
pub(super) fn draw_camera_zoom(ui: &mut Ui, camera: &mut ViewCamera) {
    match camera {
        ViewCamera::Orbit(orbit) => draw_zoom_controls(ui, least_zoom(orbit.radius), &mut orbit.scale),
        ViewCamera::Fly(_) => {}
    }
}

/// The View menu's camera settings: zoom, projection and a reset.
fn draw_camera_settings(ui: &mut Ui, state: &mut ModelPreviewState, prefs: &mut ViewportPrefs, game: Option<GameId>) {
    ui.label(RichText::new("Camera").color(subtle_dark()).small());
    ui.horizontal(|ui| {
        ui.label("Zoom");
        draw_camera_zoom(ui, &mut state.camera);
    });
    ui.baboon_checkbox(&mut prefs.perspective, "Perspective Projection")
        .on_hover_text(
            "Perspective projection with a 60° lens; zooming moves the camera closer. Clear \
             it for the flat orthographic view. The framing at the orbit point stays \
             identical, so toggling never jumps.",
        );
    if StudioRules::of(game).visr {
        ui.add_enabled(state.game_shaders, ThemedCheckbox::new(&mut state.visr, "VISR"))
            .on_hover_text("ODST's vision mode overlay (the game starts without it).")
            .on_disabled_hover_text(NEEDS_GAME_SHADERS);
    }
    if ui.button("Reset View").clicked() {
        state.reset_view();
    }
}

/// The preview header's icon toggles, left to right: the render, collision
/// and physics models, the imposter and the armature, each where the tag has
/// one. Returns whether any was drawn, so the header shows its title instead
/// when none is.
pub(super) fn draw_model_layer_toggles(
    ui: &mut Ui,
    state: &mut ModelPreviewState,
    game: Option<GameId>,
    parts: HeaderParts,
) -> bool {
    if !parts.models && !parts.armature {
        return false;
    }
    ui.spacing_mut().item_spacing.x = 4.0;
    // Each toggle drawn, whether it can be used, and what a click asked.
    let mut drawn = Vec::with_capacity(5);
    let mut toggle = |ui: &mut Ui, layer: ModelLayer, enabled: bool, disabled_tip: &str| {
        let on = *layer.flag(state);
        let (response, action) = layer_toggle(ui, on, layer, game, enabled);
        if !enabled {
            response.on_disabled_hover_text(format!("{}\n\n{disabled_tip}", layer.label()));
        }
        drawn.push((layer, enabled, action));
    };
    toggle(ui, ModelLayer::Render, true, "");
    if parts.models {
        toggle(
            ui,
            ModelLayer::Collision,
            parts.collision,
            "This model has no collision model, or it has no drawable geometry.",
        );
        // An object's physics model comes through the `.model` it names, as
        // its collision model does.
        if has_physics_models(game) {
            toggle(
                ui,
                ModelLayer::Physics,
                parts.physics,
                "This model has no physics model, or it has no drawable geometry.",
            );
        }
    }
    if parts.imposter {
        toggle(ui, ModelLayer::Imposter, true, "");
    }
    if parts.armature {
        toggle(ui, ModelLayer::Armature, true, "");
    }
    apply_layer_actions(state, &drawn, ModelLayer::flag);
    if waits_for_helpers(state) {
        ui.spinner();
    }
    true
}

/// Whether the collision or the physics model is on but still being read:
/// that begins when one of them is first shown.
pub(super) fn waits_for_helpers(state: &ModelPreviewState) -> bool {
    state.helpers.is_some() && (state.show_collision || state.show_physics)
}

/// The Mode button's width, which fits its longest choice, Inspect, so
/// switching never shifts the toggles beside it.
pub(in crate::app::model_preview) const MODE_BUTTON_WIDTH: f32 = 104.0;

/// The header's first control: what the pointer does over the model.
/// Inspect, the default, names the face under it; Pose drags joints rather
/// than orbiting when a drag starts on one, its tools riding in the
/// viewport's corner ([`draw_pose_tools`]). Pose needs an armature.
/// `compact` draws the icon alone.
pub(in crate::app::model_preview) fn draw_mode_menu(
    ui: &mut Ui,
    state: &mut ModelPreviewState,
    has_armature: bool,
    compact: bool,
) {
    let posing = state.pose.on && has_armature;
    // Constant per mode: this is drawn every frame.
    let (icon, label, tooltip) = if posing {
        (ButtonIcon::ToolPose, "Pose", "Mode: Pose")
    } else {
        (ButtonIcon::ToolInspect, "Inspect", "Mode: Inspect")
    };
    let mut add = |ui: &mut Ui| {
        ui.set_width(MENU_WIDTH);
        let choice = |ui: &mut Ui, icon: ButtonIcon, label: &str, selected: bool| {
            ui.with_layout(egui::Layout::top_down_justified(egui::Align::Min), |ui| {
                selectable_icon_text_button(ui, icon, label, selected)
            })
            .inner
        };
        if choice(ui, ButtonIcon::ToolInspect, "Inspect", !posing)
            .on_hover_text("Hover over the model to see the face under the pointer: its permutation, region and shader.")
            .clicked()
        {
            state.pose.on = false;
            ui.close();
        }
        let pose = ui
            .add_enabled_ui(has_armature, |ui| choice(ui, ButtonIcon::ToolPose, "Pose", posing))
            .inner;
        if pose
            .on_hover_text(POSE_TIP)
            .on_disabled_hover_text("Pose

This model has no armature to pose.")
            .clicked()
        {
            state.pose.on = true;
            // Posing starts on the joints, shown; the Armature toggle can
            // hide them again while the selected joint's gizmo stays.
            state.show_armature = true;
            ui.close();
        }
    };
    if compact {
        icon_dropdown_button(ui, icon, tooltip, &mut add);
    } else {
        fixed_width_icon_text_menu_button(ui, icon, label, MODE_BUTTON_WIDTH, &mut add)
            .response
            .on_hover_text(tooltip);
    }
}

const POSE_TIP: &str = "Drag a joint to pose the skeleton, over the bind pose or the animation playing; \
the joints above it bend to follow (how many is Follow, in the viewport's corner; [ and ] or scroll while dragging).
Click a joint for its gizmo: drag an arrow to move it along that axis alone, a square to move it within that plane.
Shift-click to select more joints, which the gizmo then moves, turns or scales together; Shift-double-click to select a joint and everything below it.
Alt-drag a joint to twist it about its bone. Drag the root to move the whole skeleton.
Double-click a joint to pin it where it stands.
Dragging anywhere else still orbits.";

/// Pose mode's tools, in the viewport's corner while posing: Limits for a
/// model whose physics model limits its joints, the gizmo's Move, Rotate
/// and Scale, how many joints follow a dragged one (up to `most_chain`),
/// its Global or Local axes, and once anything is posed, the button that undoes it.
pub(in crate::app::model_preview) fn draw_pose_tools(
    ui: &mut Ui,
    state: &mut ModelPreviewState,
    limited: bool,
    most_chain: usize,
) {
    if limited {
        if ui
            .selectable_label(state.pose.limits, "Limits")
            .on_hover_text(
                "Keep the joints the physics model limits (shoulders, hips, elbows, knees, head) \
                 within their ragdoll limits",
            )
            .clicked()
        {
            state.pose.limits = !state.pose.limits;
        }
        ui.separator();
    }
    for (mode, icon, label, tip) in [
        (GizmoMode::Move, ButtonIcon::ToolMove, "Move", "The selected joint's gizmo moves it: an arrow along one axis, a square within one plane"),
        (GizmoMode::Rotate, ButtonIcon::ToolRotate, "Rotate", "The selected joint's gizmo turns it: drag round a ring to turn it about that axis"),
        (
            GizmoMode::Scale,
            ButtonIcon::ToolScale,
            "Scale",
            "The selected joint's gizmo scales it and what hangs below it, alike along every axis \
             as the game's nodes scale: drag the circle outward to grow it, inward to shrink it",
        ),
    ] {
        if selectable_icon_text_button(ui, icon, label, state.pose.gizmo == mode).on_hover_text(tip).clicked() {
            state.pose.gizmo = mode;
        }
    }
    // How many joints above a dragged one bend to follow it, for a moving
    // drag; `[` and `]` or the wheel change it during one.
    ui.separator();
    const FOLLOW: &str = "How many joints above a dragged joint bend to follow it.\nWhile dragging: [ for fewer, ] for more, or scroll.";
    ui.label("Follow").on_hover_text(FOLLOW);
    if ui.add_enabled(state.pose.chain > 1, egui::Button::new("−")).on_hover_text("Fewer joints follow ([ while dragging)").clicked() {
        state.pose.step_chain(false, most_chain);
    }
    ui.label(state.pose.chain.to_string()).on_hover_text(FOLLOW);
    if ui.add_enabled(state.pose.chain < most_chain, egui::Button::new("+")).on_hover_text("More joints follow (] while dragging)").clicked() {
        state.pose.step_chain(true, most_chain);
    }
    // Scaling is the same along every axis: no axes to pick.
    if state.pose.gizmo != GizmoMode::Scale {
        ui.separator();
        for (local, label, tip) in [
            (false, "Global", "The gizmo runs along the model's axes: x forward, y left, z up"),
            (true, "Local", "The gizmo runs along the selected joint's own axes, as it is posed; each selected joint turns about its own"),
        ] {
            if ui.selectable_label(state.pose.local == local, label).on_hover_text(tip).clicked() {
                state.pose.local = local;
            }
        }
    }
    // A line before Reset pose only when it shows, so none ends the strip.
    let posed = state.pose.is_posed() || !state.pose.pins.is_empty();
    if posed {
        ui.separator();
    }
    if posed && ui.button("Reset pose").on_hover_text("Undo every joint posed, scaled or pinned by hand").clicked() {
        state.pose.reset();
    }
}

/// One of the header's model toggles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app::model_preview) enum ModelLayer {
    Render,
    Collision,
    Physics,
    /// Reach's and Halo 2 Anniversary's imposter, where the model is.
    Imposter,
    Armature,
}

impl ModelLayer {
    pub(in crate::app::model_preview) fn label(self) -> &'static str {
        match self {
            Self::Render => "Render Model",
            Self::Collision => "Collision Model",
            Self::Physics => "Physics Model",
            Self::Imposter => "Imposter",
            Self::Armature => "Armature",
        }
    }

    /// Its button's icon: its tag group's in `game`, or the armature's.
    fn icon(self, game: Option<GameId>) -> TagIcon {
        let group = match self {
            Self::Render => *b"mode",
            Self::Collision => *b"coll",
            Self::Physics => *b"phmo",
            Self::Imposter => *b"impo",
            Self::Armature => return ARMATURE_ICON,
        };
        tag_icon(Some(u32::from_be_bytes(group)), game)
    }

    fn flag(self, state: &mut ModelPreviewState) -> &mut bool {
        match self {
            Self::Render => &mut state.show_render,
            Self::Collision => &mut state.show_collision,
            Self::Physics => &mut state.show_physics,
            Self::Imposter => &mut state.show_imposter,
            Self::Armature => &mut state.show_armature,
        }
    }
}

/// What a click on one of a row of toggles asked for, by its modifier, as the
/// bitmap preview's channel buttons do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app::model_preview) enum LayerAction {
    None,
    /// A plain click: flip it.
    Toggle,
    /// Alt-click: show only this one.
    Solo,
    /// Shift-click: hide only this one.
    Exclude,
}

impl LayerAction {
    pub(in crate::app::model_preview) fn of_click(modifiers: egui::Modifiers) -> Self {
        if modifiers.alt {
            Self::Solo
        } else if modifiers.shift {
            Self::Exclude
        } else {
            Self::Toggle
        }
    }
}

/// Apply this pass's clicks to the toggles `drawn` (each with whether it
/// could be used), whose switch in `shown` is `flag`: Alt and Shift set every
/// usable toggle drawn, the clicked one one way and the rest the other. An
/// object's models and a level's layers both go through here.
pub(in crate::app::model_preview) fn apply_layer_actions<S, L: Copy + PartialEq>(
    shown: &mut S,
    drawn: &[(L, bool, LayerAction)],
    flag: impl Fn(L, &mut S) -> &mut bool,
) {
    for &(clicked, _, action) in drawn {
        let others = match action {
            LayerAction::None => continue,
            LayerAction::Toggle => {
                let flag = flag(clicked, shown);
                *flag = !*flag;
                continue;
            }
            LayerAction::Solo => false,
            LayerAction::Exclude => true,
        };
        for &(layer, enabled, _) in drawn {
            if enabled {
                *flag(layer, shown) = if layer == clicked { !others } else { others };
            }
        }
    }
}

/// An icon-only toggle showing `layer`'s tag icon: an ordinary button while
/// off, filled with the icon's own color and the icon drawn white while on.
fn layer_toggle(
    ui: &mut Ui,
    on: bool,
    layer: ModelLayer,
    game: Option<GameId>,
    enabled: bool,
) -> (egui::Response, LayerAction) {
    let icon = layer.icon(game);
    let accent = tag_icon_accent(icon).filter(|_| on && enabled);
    let response = ui
        .add_enabled_ui(enabled, |ui| {
            if let Some(accent) = accent {
                let widgets = &mut ui.visuals_mut().widgets;
                widgets.inactive.weak_bg_fill = accent;
                widgets.inactive.bg_stroke = Stroke::NONE;
                widgets.hovered.weak_bg_fill = accent.gamma_multiply(0.85);
                widgets.hovered.bg_stroke = Stroke::NONE;
                widgets.active.weak_bg_fill = accent.gamma_multiply(0.7);
                widgets.active.bg_stroke = Stroke::NONE;
            }
            let response = ui.add(egui::Button::new("").min_size(Vec2::splat(BUTTON_HEIGHT)));
            let icon_rect =
                egui::Rect::from_center_size(response.rect.center(), Vec2::splat(16.0));
            match accent {
                Some(_) => tag_icon_image_in(ui.ctx(), icon, 16.0, egui::Color32::WHITE)
                    .fit_to_exact_size(icon_rect.size())
                    .paint_at(ui, icon_rect),
                None => tag_icon_image(ui.ctx(), icon, 16.0)
                    .fit_to_exact_size(icon_rect.size())
                    .paint_at(ui, icon_rect),
            }
            response
        })
        .inner;
    let action = if response.clicked() {
        LayerAction::of_click(ui.input(|input| input.modifiers))
    } else {
        LayerAction::None
    };
    let shown = if on { "shown" } else { "hidden" };
    let extra = match layer {
        ModelLayer::Armature => "\nHover a joint to see its name.",
        ModelLayer::Imposter => {
            "\nThe untextured stand-in the game draws far away, colored as baked."
        }
        _ => "",
    };
    let tip = format!(
        "{} ({shown})\nAlt-click: show only this one\nShift-click: hide only this one{extra}",
        layer.label()
    );
    (response.on_hover_text(tip), action)
}

#[derive(Clone, Copy)]
pub(in crate::app::model_preview) enum ModelViewCheckboxIcon {
    Markers,
    Errors,
}

pub(in crate::app::model_preview) fn model_view_icon_checkbox(
    ui: &mut Ui,
    checked: &mut bool,
    icon: ModelViewCheckboxIcon,
    label: &str,
) -> egui::Response {
    let row = Frame::NONE
        .inner_margin(menu_control_margin(ui))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let checkbox_response = ui.baboon_checkbox(checked, "");
                // Native checkbox text starts before the end of an empty checkbox's
                // 24-point hitbox. Put the icon at that same text start, without
                // overlapping the two clickable hitboxes.
                let icon_left = checkbox_response.rect.left()
                    + ui.spacing().icon_width
                    + ui.spacing().icon_spacing;
                let interaction_left = icon_left.max(checkbox_response.rect.right());
                ui.spacing_mut().item_spacing.x = interaction_left - checkbox_response.rect.right();
                let interaction_width = (icon_left + 16.0 - interaction_left).max(1.0);
                let (icon_hit_rect, icon_response) = ui.allocate_exact_size(
                    Vec2::new(interaction_width, BUTTON_HEIGHT),
                    Sense::click(),
                );
                let icon_rect = egui::Rect::from_min_size(
                    egui::pos2(icon_left, icon_hit_rect.center().y - 8.0),
                    Vec2::splat(16.0),
                );
                match icon {
                    ModelViewCheckboxIcon::Markers => {
                        paint_button_icon_at(ui, ButtonIcon::Markers, icon_rect, text_dark());
                    }
                    ModelViewCheckboxIcon::Errors => {
                        paint_button_icon_at(ui, ButtonIcon::Errors, icon_rect, text_dark());
                    }
                }
                ui.spacing_mut().item_spacing.x = 4.0;
                let label_response = ui.add(
                    egui::Label::new(label)
                        .selectable(false)
                        .sense(Sense::click()),
                );
                if icon_response.clicked() || label_response.clicked() {
                    *checked = !*checked;
                }
                checkbox_response
            })
        })
        .inner;
    if ui.rect_contains_pointer(row.response.rect) && !row.inner.hovered() {
        paint_checkbox_row_hover(ui, row.inner.rect, *checked);
    }
    row.response
}

pub(in crate::app::model_preview) fn draw_marker_filter_field(
    ui: &mut Ui,
    filter: &mut String,
) -> egui::Response {
    const HEIGHT: f32 = 24.0;
    const ICON_SIZE: f32 = 16.0;
    let width = ui.available_width().max(HEIGHT);
    let (rect, background_response) =
        ui.allocate_exact_size(Vec2::new(width, HEIGHT), Sense::hover());
    let rounding = ui.visuals().widgets.inactive.corner_radius;
    ui.painter()
        .rect_filled(rect, rounding, ui.visuals().extreme_bg_color);

    let icon_rect = egui::Rect::from_min_size(
        egui::pos2(rect.left() + 4.0, rect.center().y - ICON_SIZE * 0.5),
        Vec2::splat(ICON_SIZE),
    );
    paint_button_icon_at(ui, ButtonIcon::Filter, icon_rect, text_dark());
    let icon_response = ui.interact(
        icon_rect,
        background_response.id.with("marker_filter_icon"),
        Sense::click(),
    );
    let edit_rect = egui::Rect::from_min_max(
        egui::pos2(icon_rect.right() + 8.0, rect.top()),
        egui::pos2(rect.right() - 8.0, rect.bottom()),
    );
    let edit_response = ui.put(
        edit_rect,
        crate::app::ui_kit::singleline_text_edit(filter)
            .hint_text(placeholder_text("Filter Markers…"))
            .text_color(text_dark())
            .frame(egui::Frame::NONE)
            .margin(egui::Margin::same(0))
            .vertical_align(egui::Align::Center)
            .min_size(edit_rect.size()),
    );
    if icon_response.clicked() {
        edit_response.request_focus();
    }
    let response = background_response
        .union(icon_response)
        .union(edit_response.clone());
    let stroke = if edit_response.has_focus() {
        ui.visuals().selection.stroke
    } else if response.hovered() {
        ui.visuals().widgets.hovered.bg_stroke
    } else {
        Stroke::new(1.0_f32, foundation_input_edge())
    };
    ui.painter()
        .rect_stroke(rect, rounding, stroke, egui::StrokeKind::Middle);
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A click flips its layer alone; Alt leaves only it, Shift all but it,
    /// and neither touches a layer that cannot be shown.
    #[test]
    fn modified_clicks_set_the_whole_row() {
        let after = |action: LayerAction| {
            let mut shown = [true, false, true];
            let drawn = [(0, true, LayerAction::None), (1, true, action), (2, false, LayerAction::None)];
            apply_layer_actions(&mut shown, &drawn, |layer: usize, shown: &mut [bool; 3]| &mut shown[layer]);
            shown
        };
        assert_eq!(after(LayerAction::None), [true, false, true]);
        assert_eq!(after(LayerAction::Toggle), [true, true, true]);
        assert_eq!(after(LayerAction::Solo), [false, true, true]);
        assert_eq!(after(LayerAction::Exclude), [true, false, true]);
    }

    /// A level that repeats the section of the next finer one has no geometry
    /// of its own.
    #[test]
    fn a_level_filled_from_a_finer_one_is_not_the_models_own() {
        let full: &[i16] = &[4, 3, 3, 1, 0];
        assert_eq!(own_levels([full].into_iter(), 5), [true, false, true, true, true]);
        let sparse: &[i16] = &[2, -1, 2, -1, -1];
        assert_eq!(own_levels([sparse].into_iter(), 5), [false, false, true, false, false]);
        assert_eq!(own_levels([sparse, full].into_iter(), 5), [true, false, true, true, true]);
        assert!(own_levels(std::iter::empty(), 0).is_empty());
    }
}
