//! The level view's layer toggles (plan §5: "toggles for each layer of the
//! level, and for what Sapien's default leaves out").
//!
//! A toggle never rebuilds the level. Each layer goes the cheapest correct
//! way:
//! - **By drawable tags** ([`classify`]): every instance belongs to at most
//!   one layer by its tags (and, for the few tags games share, its pick
//!   kind). An instance of a hidden layer leaves the visible set
//!   ([`LayerFilter::filter_visible`]) and every per-view stage's own
//!   visible set ([`LayerFilter::filter_frame`]), so the stage still runs
//!   (and still clears its targets) but draws nothing of it. A shadow map,
//!   for example, is still cleared and simply has no casters. The copies a
//!   game makes of an instance (shadow caster mirrors, Halo 4's forward-lit
//!   duplicates) carry the original's pick, so they go with the original too:
//!   hiding the objects also removes their shadows.
//! - **By stage name** ([`neutered_stages`]): a layer that is a stage and
//!   not a tagged instance (Reach and Halo 4's screen fog, Halo CE's fog
//!   pass) has its Draw stages emptied (`select.tags` 0). This is done only
//!   for stages that blend onto the picture, so nothing later reads a target
//!   the stage would have written.
//! - **By a per-game setter**: Halo 3 and ODST's atmosphere
//!   (`Halo3LevelState::set_fog_disabled`) and bloom and camera fx (the
//!   view's camera fx without bloom, SSAO, grading or lightshafts); Halo
//!   CE's object fog (`CeLevelView::set_object_fog`); ODST's VISR
//!   (`OdstPart::set_visr`); and Halo 2's own frame toggles
//!   (`Halo2Part::frame_toggled`).
//!
//! With every layer on, [`layered_frame`] is `LevelScene::frame` and
//! [`visible_level_layered`] is `visible_level`, unchanged.

use std::collections::HashSet;
use std::sync::Arc;

use blam_sim::scenario::scenario_zone_state::Level;
use blam_sim::visibility::visibility_collection::CameraClusterState;
use eframe::egui;

use blam_sim::camera::flying_camera::FlyingCamera;
use crate::app::model_preview::next::games::halo4::light_cones::LIGHT_CONE_PICK_KIND;
use crate::app::model_preview::next::level::debug_frame::{DebugColour, VisibleLevel, visible_level};
use crate::app::model_preview::next::level::halo2_compose::H2FrameToggles;
use crate::app::model_preview::next::level::scene_build::LevelScene;
use blam_render::render::render_picking::Picked;
use blam_render::render::render_instance::DrawableTags;
use blam_render::render::render_instance::PickId;
use blam_render::render::render_scene::Scene;
use blam_render::render::render_visibility::VisibleSet;
use blam_render::render::FrameDesc;
use blam_render::render::PassFilter;
use blam_render::render::StageDesc;
use blam_render::render::StageKind;
use crate::app::ui_kit::button_icons::{ButtonIcon, icon_text_button};
use crate::app::ui_kit::checkbox::CheckboxUi as _;
use crate::app::ui_kit::style::subtle_dark;

/// The pick kind of Halo 3's patchy fog sheet and Reach's patchy fog quad
/// (`games::halo3::transparents::pick_kind::PATCHY_FOG`, which
/// `games::reach::patchy` reuses).
const PATCHY_FOG_PICK_KIND: u32 = 6;
/// The pick kind of Reach's SSAO quads (`games::reach::shadows`,
/// `SSAO_PICK_KIND`). They carry `LIGHT_VOLUME` but are no light, and their
/// mask feeds every lit pixel, so no toggle touches them.
const REACH_SSAO_PICK_KIND: u32 = 15;

/// One layer of a level, as the panel toggles it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Layer {
    Sky,
    Structure,
    Instances,
    Imposters,
    Water,
    Transparents,
    Objects,
    Decorators,
    DetailObjects,
    Decals,
    Fog,
    Weather,
    Particles,
    Lights,
    Flares,
    Shadows,
    LightVolumes,
    Mirrors,
    Post,
}

impl Layer {
    pub const ALL: [Layer; 19] = [
        Layer::Sky,
        Layer::Structure,
        Layer::Instances,
        Layer::Imposters,
        Layer::Water,
        Layer::Transparents,
        Layer::Objects,
        Layer::Decorators,
        Layer::DetailObjects,
        Layer::Decals,
        Layer::Fog,
        Layer::Weather,
        Layer::Particles,
        Layer::Lights,
        Layer::Flares,
        Layer::Shadows,
        Layer::LightVolumes,
        Layer::Mirrors,
        Layer::Post,
    ];

    /// The menu's groups, in order.
    pub const GROUPS: [(&'static str, &'static [Layer]); 5] = [
        ("Level", &[Layer::Sky, Layer::Structure, Layer::Instances, Layer::Imposters, Layer::Water, Layer::Transparents]),
        ("Placements", &[Layer::Objects, Layer::Decorators, Layer::DetailObjects, Layer::Decals]),
        ("Atmosphere", &[Layer::Fog, Layer::Weather, Layer::Particles]),
        ("Lighting", &[Layer::Lights, Layer::Flares, Layer::Shadows, Layer::LightVolumes, Layer::Mirrors]),
        ("Camera", &[Layer::Post]),
    ];

    const fn bit(self) -> u32 {
        1 << self as u32
    }

    /// The name `BABOON_LEVEL_LAYERS_OFF` and the tests use.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn key(self) -> &'static str {
        match self {
            Layer::Sky => "sky",
            Layer::Structure => "structure",
            Layer::Instances => "instances",
            Layer::Imposters => "imposters",
            Layer::Water => "water",
            Layer::Transparents => "transparents",
            Layer::Objects => "objects",
            Layer::Decorators => "decorators",
            Layer::DetailObjects => "detail_objects",
            Layer::Decals => "decals",
            Layer::Fog => "fog",
            Layer::Weather => "weather",
            Layer::Particles => "particles",
            Layer::Lights => "lights",
            Layer::Flares => "flares",
            Layer::Shadows => "shadows",
            Layer::LightVolumes => "light_volumes",
            Layer::Mirrors => "mirrors",
            Layer::Post => "post",
        }
    }

    /// The name the menu shows.
    pub fn label(self) -> &'static str {
        match self {
            Layer::Sky => "Sky",
            Layer::Structure => "Structure (BSP)",
            Layer::Instances => "Instanced geometry",
            Layer::Imposters => "Imposters",
            Layer::Water => "Water",
            Layer::Transparents => "Transparent geometry",
            Layer::Objects => "Objects",
            Layer::Decorators => "Decorators",
            Layer::DetailObjects => "Detail objects",
            Layer::Decals => "Decals",
            Layer::Fog => "Fog and atmosphere",
            Layer::Weather => "Weather",
            Layer::Particles => "Particles and effects",
            Layer::Lights => "Dynamic lights",
            Layer::Flares => "Lens flares",
            Layer::Shadows => "Shadows",
            Layer::LightVolumes => "Light volumes",
            Layer::Mirrors => "Mirrors",
            Layer::Post => "Bloom and camera fx",
        }
    }

    /// The menu's hover text.
    pub fn hint(self) -> &'static str {
        match self {
            Layer::Sky => "The sky objects and the BSP's sky clusters.",
            Layer::Structure => "The BSP's own cluster geometry.",
            Layer::Instances => "The BSP's instanced geometry.",
            Layer::Imposters => "The stand-ins Reach and Halo 4 draw for distant instanced geometry.",
            Layer::Water => "Water surfaces.",
            Layer::Transparents => "Every transparent pass of the structure, instances and objects (Sapien's \"Draw transparent geometry\").",
            Layer::Objects => "Placed scenery, vehicles, machines, crates and the rest, with their shadows (Sapien's \"Don't draw objects\", inverted).",
            Layer::Decorators => "Grass, bushes and other decorator sets.",
            Layer::DetailObjects => "Halo CE's detail object cells.",
            Layer::Decals => "Placed decals.",
            Layer::Fog => "Atmospheric fog and scattering, patchy fog, fog planes and volumes.",
            Layer::Weather => "Rain, snow and the weather's plates.",
            Layer::Particles => "Effect scenery and the other particle systems.",
            Layer::Lights => "Dynamic, screen-space and re-rendered lights (lights baked into the lightmap stay).",
            Layer::Flares => "Lens flares and sun glows.",
            Layer::Shadows => "Object and light shadows (lightmap shadows stay).",
            Layer::LightVolumes => "Halo 4's light cones.",
            Layer::Mirrors => "Halo CE's mirror reflections.",
            Layer::Post => "Bloom, and Halo 3's SSAO, colour grading and lightshafts.",
        }
    }

    /// The layer named `key` ([`Self::key`]).
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn from_key(key: &str) -> Option<Layer> {
        Layer::ALL.into_iter().find(|layer| layer.key() == key)
    }
}

/// Which layers the view draws: every one by default, and VISR (an overlay
/// the game starts without) off.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct LevelLayers {
    /// Hidden layers, by [`Layer::bit`].
    off: u32,
    /// ODST's VISR overlay.
    pub visr: bool,
}

impl LevelLayers {
    /// Every layer drawn, VISR off.
    pub const ALL_ON: LevelLayers = LevelLayers { off: 0, visr: false };

    pub fn shown(self, layer: Layer) -> bool {
        self.off & layer.bit() == 0
    }

    pub fn set(&mut self, layer: Layer, shown: bool) {
        if shown {
            self.off &= !layer.bit();
        } else {
            self.off |= layer.bit();
        }
    }

    /// These layers with `layer` hidden.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn without(mut self, layer: Layer) -> Self {
        self.set(layer, false);
        self
    }

    /// No layer hidden (VISR aside: it adds, never hides).
    pub fn all_shown(self) -> bool {
        self.off == 0
    }

    /// Every layer shown but those named in `list` (comma-separated
    /// [`Layer::key`]s); `+visr` shows VISR.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn parse_off(list: &str) -> Result<LevelLayers, String> {
        let mut layers = LevelLayers::ALL_ON;
        for name in list.split(',').map(str::trim).filter(|n| !n.is_empty()) {
            if name == "+visr" {
                layers.visr = true;
                continue;
            }
            let layer = Layer::from_key(name).ok_or_else(|| {
                let known: Vec<&str> = Layer::ALL.iter().map(|l| l.key()).collect();
                format!("unknown layer {name:?}: one of {}, or +visr", known.join(", "))
            })?;
            layers.set(layer, false);
        }
        Ok(layers)
    }
}

/// Which game's frame a level draws (the scene's part).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LevelGame {
    HaloCe,
    Halo2,
    Halo3,
    Odst,
    Reach,
    Halo4,
    /// No game frame (the debug colourings only).
    Plain,
}

impl LevelGame {
    pub fn of(scene: &LevelScene) -> LevelGame {
        if scene.ce.is_some() {
            LevelGame::HaloCe
        } else if scene.halo2.is_some() {
            LevelGame::Halo2
        } else if scene.reach.is_some() {
            LevelGame::Reach
        } else if scene.halo4.is_some() {
            LevelGame::Halo4
        } else if let Some(halo3) = &scene.halo3 {
            if halo3.odst.is_some() { LevelGame::Odst } else { LevelGame::Halo3 }
        } else {
            LevelGame::Plain
        }
    }
}

fn pick_kind(pick: PickId) -> u32 {
    pick.0 >> 28
}

/// The layer an instance with `tags` and `pick` belongs to; `None`: no
/// toggle touches it (full-screen quads, the object view's own tags).
/// `halo4`: the scene is Halo 4's (its light cones are `OBJECT` quads of
/// their own pick kind). The game-specific bits come first: they ride with
/// a shared rig bit (`SHADOW_VOLUME`, `SHADOW_CASTER`) only to keep out of
/// the other stages. Weather particles are told apart by the caller.
pub fn classify(tags: DrawableTags, pick: PickId, halo4: bool) -> Option<Layer> {
    type T = DrawableTags;
    let any = |bits: DrawableTags| tags.intersects(bits);
    if any(T::IMPOSTER) {
        return Some(Layer::Imposters);
    }
    if any(T::H4_FORWARD_LIGHT) {
        return Some(Layer::Lights);
    }
    if any(T::H4_SHADOW_MIRROR.union(T::H4_SHADOW_BOX).union(T::H4_LIGHT_SHADOW_MIRROR)) {
        return Some(Layer::Shadows);
    }
    if any(T::PARTICLES) {
        return Some(Layer::Particles);
    }
    if any(T::CE_DETAIL_OBJECT) {
        return Some(Layer::DetailObjects);
    }
    if any(T::PATCHY_FOG) {
        return Some(Layer::Fog);
    }
    if any(T::SCREEN) {
        return None;
    }
    if any(T::FLARE) {
        return Some(Layer::Flares);
    }
    if any(T::LIGHT_VOLUME) {
        return match pick_kind(pick) {
            PATCHY_FOG_PICK_KIND => Some(Layer::Fog),
            REACH_SSAO_PICK_KIND => None,
            _ => Some(Layer::Lights),
        };
    }
    if any(T::SHADOW_CASTER.union(T::SHADOW_VOLUME)) {
        return Some(Layer::Shadows);
    }
    if any(T::DECAL.union(T::DECAL_LIT).union(T::DECAL_BUMP)) {
        return Some(Layer::Decals);
    }
    if any(T::WATER) {
        return Some(Layer::Water);
    }
    if any(T::DECORATOR) {
        return Some(Layer::Decorators);
    }
    if any(T::SKY) {
        return Some(Layer::Sky);
    }
    if any(T::OBJECT) {
        return Some(if halo4 && pick_kind(pick) == u32::from(LIGHT_CONE_PICK_KIND) { Layer::LightVolumes } else { Layer::Objects });
    }
    if any(T::INSTANCE) {
        return Some(Layer::Instances);
    }
    if any(T::STRUCTURE) {
        return Some(Layer::Structure);
    }
    None
}

/// The tags of a copy of another instance (caster mirrors, Halo 4's
/// forward-lit duplicates): it carries the original's pick.
const COPY_TAGS: DrawableTags = DrawableTags::SHADOW_CASTER
    .union(DrawableTags::H4_SHADOW_MIRROR)
    .union(DrawableTags::H4_LIGHT_SHADOW_MIRROR)
    .union(DrawableTags::H4_FORWARD_LIGHT);

/// The layer of the instance a copy was made from, by its pick: an object's
/// pick names the objects; a bare pick (kind 0) is a scene instance index,
/// structure or instanced geometry.
fn source_layer(scene: &Scene, pick: PickId) -> Option<Layer> {
    match pick.decode() {
        Picked::Object(_) => Some(Layer::Objects),
        Picked::Nothing if pick_kind(pick) == 0 => {
            let original = scene.instances.get(pick.0 as usize)?;
            match classify(original.tags, original.pick, false) {
                Some(layer @ (Layer::Structure | Layer::Instances)) => Some(layer),
                _ => None,
            }
        }
        _ => None,
    }
}

/// The Draw stages of `game`'s frame that are `layer` and no tagged
/// instance: emptied while it is hidden. Each blends onto the picture, so
/// no later stage reads what it would have written.
pub fn neutered_stages(game: LevelGame, layer: Layer) -> &'static [&'static str] {
    match (game, layer) {
        // The structure's fog pass (pass 9) and the fog screen (22).
        (LevelGame::HaloCe, Layer::Fog) => &["fog", "fog screen"],
        // The mirrored view and its reflection and glass passes.
        (LevelGame::HaloCe, Layer::Mirrors) => &["mirror view", "mirror reflections", "mirror glass"],
        // `screen_atm_fog`, blended onto the accumulation.
        (LevelGame::Reach, Layer::Fog) => &["screen fog"],
        // The re-render lights' additive draws.
        (LevelGame::Reach, Layer::Lights) => &["reach rerender light"],
        (LevelGame::Halo4, Layer::Fog) => &["screen fog", "volume fog apply", "patchy fog sheets", "patchy fog"],
        // The screen lights' quad and the shadowed spots, added into the HDR.
        (LevelGame::Halo4, Layer::Lights) => &["dynamic lights", "halo4 shadowed light"],
        _ => &[],
    }
}

/// The weather's instances: Halo 3's weather effects, Reach's rain, Halo
/// 2's weather particles and plates, Halo CE's weather layers.
pub fn weather_instances(scene: &LevelScene) -> HashSet<u32> {
    let mut out = HashSet::new();
    if let Some(effects) = scene.halo3.as_ref().and_then(|h| h.frame.effects.as_ref()) {
        out.extend(effects.weather.iter().flat_map(|(_, list)| list.iter().copied()));
    }
    if let Some(reach) = &scene.reach {
        out.extend(reach.rain.iter().map(|&(i, _)| i));
    }
    if let Some(halo2) = &scene.halo2 {
        out.extend(halo2.weather.iter().map(|&(_, i)| i));
        out.extend(halo2.weather_plates.iter().map(|(_, i)| *i));
    }
    if let Some(ce) = &scene.ce {
        out.extend(ce.weather.iter().flat_map(|layer| layer.instances().into_iter().map(|(i, _)| i)));
    }
    out
}

/// What one frame's layers hide.
#[derive(Debug, Clone)]
pub struct LayerFilter {
    layers: LevelLayers,
    game: LevelGame,
    /// The weather's instances (only read while weather or particles are
    /// hidden: otherwise both are drawn and it does not matter which).
    weather: HashSet<u32>,
}

impl LayerFilter {
    pub fn new(scene: &LevelScene, layers: LevelLayers) -> Self {
        let weather = if layers.shown(Layer::Weather) && layers.shown(Layer::Particles) { HashSet::new() } else { weather_instances(scene) };
        Self { layers, game: LevelGame::of(scene), weather }
    }

    /// A filter for `game` with `weather` as its weather instances.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn with(game: LevelGame, layers: LevelLayers, weather: HashSet<u32>) -> Self {
        Self { layers, game, weather }
    }

    /// Whether scene instance `index` is hidden.
    pub fn hides(&self, scene: &Scene, index: u32) -> bool {
        if self.layers.all_shown() {
            return false;
        }
        let Some(instance) = scene.instances.get(index as usize) else { return false };
        if self.weather.contains(&index) {
            return !self.layers.shown(Layer::Weather);
        }
        if classify(instance.tags, instance.pick, self.game == LevelGame::Halo4).is_some_and(|layer| !self.layers.shown(layer)) {
            return true;
        }
        instance.tags.intersects(COPY_TAGS) && source_layer(scene, instance.pick).is_some_and(|layer| !self.layers.shown(layer))
    }

    /// Drop the hidden instances from `visible`.
    pub fn filter_visible(&self, scene: &Scene, visible: &mut VisibleSet) {
        if self.layers.all_shown() {
            return;
        }
        visible.instances.retain(|&(i, _)| !self.hides(scene, i));
    }

    /// Hide the layers in `frame`: each per-view stage's own visible set
    /// loses the hidden instances, the hidden layers' named stages
    /// ([`neutered_stages`]) and, with transparent geometry hidden, the
    /// transparent-pass stages draw nothing (their clears stay).
    pub fn filter_frame(&self, scene: &Scene, frame: &mut FrameDesc) {
        if self.layers.all_shown() {
            return;
        }
        let named: Vec<&str> = Layer::ALL
            .into_iter()
            .filter(|&layer| !self.layers.shown(layer))
            .flat_map(|layer| neutered_stages(self.game, layer).iter().copied())
            .collect();
        let transparents = !self.layers.shown(Layer::Transparents);
        for stage in &mut frame.stages {
            if matches!(stage.kind, StageKind::Draw) && (named.contains(&stage.name) || (transparents && stage.select.pass == PassFilter::Transparent)) {
                neuter(stage);
                continue;
            }
            self.filter_stage_view(scene, stage);
        }
    }

    fn filter_stage_view(&self, scene: &Scene, stage: &mut StageDesc) {
        let Some(view) = &stage.view else { return };
        let Some(visible) = &view.visible else { return };
        if !visible.instances.iter().any(|&(i, _)| self.hides(scene, i)) {
            return;
        }
        let mut own = (**view).clone();
        if let Some(visible) = own.visible.as_mut() {
            visible.instances.retain(|&(i, _)| !self.hides(scene, i));
        }
        stage.view = Some(Arc::new(own));
    }
}

/// A Draw stage that draws nothing: no instance meets an empty selection.
/// Its clears, targets and place in the frame stay.
fn neuter(stage: &mut StageDesc) {
    stage.select.tags = DrawableTags(0);
}

/// Halo 2's frame toggles for `layers`.
pub fn halo2_toggles(layers: LevelLayers) -> H2FrameToggles {
    let fog = layers.shown(Layer::Fog);
    let weather = layers.shown(Layer::Weather);
    H2FrameToggles {
        fog,
        patchy: fog,
        water: layers.shown(Layer::Water),
        decorators: layers.shown(Layer::Decorators),
        bloom: layers.shown(Layer::Post),
        weather,
        weather_plates: weather,
        lens_flares: layers.shown(Layer::Flares),
        lights: layers.shown(Layer::Lights),
        shadows: layers.shown(Layer::Shadows),
        ..H2FrameToggles::default()
    }
}

/// The level's frame in `colour` with `layers`: `LevelScene::frame` when
/// every layer is shown; else Halo 2's toggled frame or the scene's, then
/// filtered ([`LayerFilter::filter_frame`]).
pub fn layered_frame(scene: &LevelScene, colour: DebugColour, layers: LevelLayers) -> FrameDesc {
    if layers.all_shown() {
        return scene.frame(colour);
    }
    let mut frame = match (&scene.halo2, colour) {
        (Some(halo2), DebugColour::Game) => halo2.frame_toggled(halo2_toggles(layers)),
        _ => scene.frame(colour),
    };
    LayerFilter::new(scene, layers).filter_frame(&scene.scene, &mut frame);
    frame
}

/// The per-game switches a layer sets before the walk: Halo 3 and ODST's
/// atmosphere, ODST's VISR (the walk reads it for the camera fx), Halo
/// CE's object fog. Set every walk, so the defaults are restored too.
fn apply_before_walk(scene: &LevelScene, layers: LevelLayers) {
    let fog = layers.shown(Layer::Fog);
    if let Some(halo3) = &scene.halo3 {
        halo3.state.set_fog_disabled(!fog);
        if let Some(odst) = &halo3.odst {
            odst.set_visr(layers.visr);
        }
    }
    if let Some(ce) = &scene.ce {
        ce.view.set_object_fog(fog);
    }
    // Halo 4's transparents and particles fog themselves with the view's
    // atmosphere: hidden with the screen fog.
    if let Some(halo4) = &scene.halo4 {
        halo4.lighting.exposure.set_fog_hidden(!fog);
    }
    // Reach's blended parts fog themselves too (FALLS-3).
    if let Some(reach) = &scene.reach {
        reach.set_fog_hidden(!fog);
    }
}

/// What a layer sets after the walk (which rebuilds the view's values):
/// Halo 3 and ODST's camera fx without bloom, SSAO, grading and
/// lightshafts while post is hidden. The view's visible cache key holds the
/// layers, so showing post again walks again and the camera fx is the
/// level's.
fn apply_after_walk(scene: &LevelScene, layers: LevelLayers) {
    if layers.shown(Layer::Post) {
        return;
    }
    if let Some(halo3) = &scene.halo3 {
        let mut fx = halo3.state.view().camera_fx;
        fx.bloom_intensity = 0.0;
        halo3.state.set_camera_fx(fx.without_halo3_post());
    }
}

/// [`visible_level`] with `layers`: the per-game switches set, the walk,
/// then the hidden instances dropped.
pub fn visible_level_layered(
    level: &Level,
    scene: &LevelScene,
    camera: &FlyingCamera,
    size: [u32; 2],
    all_clusters: bool,
    state: &mut CameraClusterState,
    layers: LevelLayers,
) -> VisibleLevel {
    apply_before_walk(scene, layers);
    let mut visible = visible_level(level, scene, camera, size, all_clusters, state);
    apply_after_walk(scene, layers);
    if !layers.all_shown() {
        LayerFilter::new(scene, layers).filter_visible(&scene.scene, &mut visible.visible);
    }
    visible
}

/// The layers a level has, for the menu.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AvailableLayers {
    mask: u32,
    /// ODST with a vision mode read.
    pub visr: bool,
}

impl AvailableLayers {
    pub fn has(self, layer: Layer) -> bool {
        self.mask & layer.bit() != 0
    }
}

/// The layers `scene` draws: those its instances belong to, those whose
/// stages its game frame has, and its game's setters (Halo 3 and ODST's
/// atmosphere and camera fx; Halo 2's fog and bloom; Halo CE's fog).
pub fn available_layers(scene: &LevelScene) -> AvailableLayers {
    let game = LevelGame::of(scene);
    let weather = weather_instances(scene);
    let mut mask = 0u32;
    for (i, instance) in scene.scene.instances.iter().enumerate() {
        if weather.contains(&(i as u32)) {
            mask |= Layer::Weather.bit();
        } else if let Some(layer) = classify(instance.tags, instance.pick, game == LevelGame::Halo4) {
            mask |= layer.bit();
        }
    }
    let frame = scene.frame(DebugColour::Game);
    for stage in frame.stages.iter().filter(|s| matches!(s.kind, StageKind::Draw)) {
        if stage.select.pass == PassFilter::Transparent {
            mask |= Layer::Transparents.bit();
        }
        for layer in Layer::ALL {
            if neutered_stages(game, layer).contains(&stage.name) {
                mask |= layer.bit();
            }
        }
    }
    match game {
        LevelGame::Halo3 | LevelGame::Odst => mask |= Layer::Fog.bit() | Layer::Post.bit(),
        LevelGame::Halo2 => {
            mask |= Layer::Fog.bit() | Layer::Post.bit();
            if let Some(halo2) = &scene.halo2 {
                if !halo2.lights.is_empty() {
                    mask |= Layer::Lights.bit();
                }
                if !halo2.lens_flares.is_empty() || !halo2.light_flares.is_empty() || !halo2.object_flares.is_empty() {
                    mask |= Layer::Flares.bit();
                }
            }
        }
        LevelGame::HaloCe => {
            mask |= Layer::Fog.bit();
            if let Some(ce) = &scene.ce
                && ce.view.assembly.bsps.iter().flat_map(|bsp| bsp.clusters.iter()).any(|c| c.mirrors.iter().any(|m| !m.vertices.is_empty()))
            {
                mask |= Layer::Mirrors.bit();
            }
        }
        LevelGame::Reach => {
            if let Some(reach) = &scene.reach
                && (reach.patchy.is_some() || reach.planar_fogs.is_some())
            {
                mask |= Layer::Fog.bit();
            }
        }
        LevelGame::Halo4 => {
            if let Some(halo4) = &scene.halo4 {
                if halo4.fog.is_some() || halo4.volume_fog.is_some() || halo4.patchy_fog.is_some() {
                    mask |= Layer::Fog.bit();
                }
                if halo4.lights_quad.is_some() || halo4.light_shadows.is_some() || halo4.forward.is_some() {
                    mask |= Layer::Lights.bit();
                }
            }
        }
        LevelGame::Plain => {}
    }
    let visr = scene.halo3.as_ref().and_then(|h| h.odst.as_ref()).is_some_and(|odst| odst.visr.is_some());
    AvailableLayers { mask, visr }
}

/// How many layers of the level `layers` hides, of those it has.
pub fn hidden_count(layers: LevelLayers, available: AvailableLayers) -> usize {
    Layer::ALL.iter().filter(|&&l| available.has(l) && !layers.shown(l)).count()
}

/// The Layers & render card's body (the object preview's View menu
/// pattern, laid out in the card): a checkbox per layer the level has,
/// grouped, VISR where the level has it, and Show every layer.
pub fn draw_layers_body(ui: &mut egui::Ui, layers: &mut LevelLayers, available: AvailableLayers) {
    let mut first = true;
    for (group, members) in Layer::GROUPS {
        if !members.iter().any(|&l| available.has(l)) && !(group == "Camera" && available.visr) {
            continue;
        }
        if !first {
            ui.add_space(4.0);
        }
        first = false;
        ui.label(egui::RichText::new(group).color(subtle_dark()).small());
        ui.horizontal_wrapped(|ui| {
            for &layer in members.iter().filter(|&&l| available.has(l)) {
                let mut shown = layers.shown(layer);
                ui.baboon_checkbox(&mut shown, layer.label()).on_hover_text(layer.hint());
                layers.set(layer, shown);
            }
            if group == "Camera" && available.visr {
                ui.baboon_checkbox(&mut layers.visr, "VISR").on_hover_text("ODST's vision mode overlay (the game starts without it).");
            }
        });
    }
    // Counted after the checkboxes, so the frame that hides a layer offers
    // the way back.
    if hidden_count(*layers, available) > 0 {
        ui.add_space(4.0);
        if icon_text_button(ui, ButtonIcon::View, "Show every layer", true).clicked() {
            *layers = LevelLayers { visr: layers.visr, ..LevelLayers::ALL_ON };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::next::level::debug_frame::LevelWalk;
    use blam_sim::math::bounds::IDENTITY_TRANSFORM;
    use blam_sim::visibility::visibility_collection::FadeRange;
    use blam_render::render::render_instance::Instance;
    use blam_render::render::render_instance::InstanceLighting;
    use blam_render::render::render_mesh::MeshId;
    use blam_render::render::ClearValues;
    use blam_render::render::Select;
    use blam_render::render::StageView;

    fn instance(tags: DrawableTags, pick: PickId) -> Instance {
        Instance {
            mesh: MeshId(0),
            transform: IDENTITY_TRANSFORM,
            lighting: InstanceLighting::None,
            cubemap: None,
            fade: FadeRange::default(),
            cluster: None,
            tags,
            pick,
        }
    }

    /// One instance of each kind a level draws, with the layer it must
    /// belong to (the weather particle is told apart by the weather set).
    fn cases() -> Vec<(Instance, Option<Layer>)> {
        type T = DrawableTags;
        vec![
            (instance(T::STRUCTURE, PickId(0)), Some(Layer::Structure)),                         // 0
            (instance(T::INSTANCE, PickId(1)), Some(Layer::Instances)),                          // 1
            (instance(T::STRUCTURE.union(T::SKY), PickId(2)), Some(Layer::Sky)),                 // 2: a sky cluster
            (instance(T::SKY.union(T::OBJECT), PickId::object(9)), Some(Layer::Sky)),            // 3: a Halo 3 sky object
            (instance(T::OBJECT, PickId::object(1)), Some(Layer::Objects)),                      // 4
            (instance(T::DECAL_LIT, PickId::NONE), Some(Layer::Decals)),                         // 5
            (instance(T::DECAL.union(T::DECAL_BUMP), PickId::NONE), Some(Layer::Decals)),        // 6
            (instance(T::WATER, PickId::NONE), Some(Layer::Water)),                              // 7
            (instance(T::DECORATOR, PickId::NONE), Some(Layer::Decorators)),                     // 8
            (instance(T::PATCHY_FOG.union(T::SKY), PickId::new(6, 0)), Some(Layer::Fog)),        // 9: Halo 3's sheet
            (instance(T::LIGHT_VOLUME, PickId::new(6, 0)), Some(Layer::Fog)),                    // 10: Reach's patchy quad
            (instance(T::LIGHT_VOLUME, PickId::new(15, 0)), None),                               // 11: Reach's SSAO
            (instance(T::LIGHT_VOLUME, PickId::new(12, 3)), Some(Layer::Lights)),                // 12
            (instance(T::FLARE, PickId::NONE), Some(Layer::Flares)),                             // 13
            (instance(T::SHADOW_CASTER, PickId::object(1)), Some(Layer::Shadows)),               // 14: object 1's mirror
            (instance(T::SHADOW_CASTER, PickId(1)), Some(Layer::Shadows)),                       // 15: instance 1's mirror
            (instance(T::SHADOW_VOLUME, PickId::new(11, 0)), Some(Layer::Shadows)),              // 16: a shadow box
            (instance(T::IMPOSTER.union(T::SHADOW_VOLUME), PickId::NONE), Some(Layer::Imposters)), // 17
            (instance(T::H4_FORWARD_LIGHT.union(T::SHADOW_VOLUME), PickId(0)), Some(Layer::Lights)), // 18: structure's forward copy
            (instance(T::H4_SHADOW_MIRROR.union(T::SHADOW_CASTER), PickId::object(1)), Some(Layer::Shadows)), // 19
            (instance(T::PARTICLES, PickId::NONE), Some(Layer::Particles)),                      // 20
            (instance(T::PARTICLES, PickId::NONE), Some(Layer::Weather)),                        // 21: weather
            (instance(T::CE_DETAIL_OBJECT, PickId::NONE), Some(Layer::DetailObjects)),           // 22
            (instance(T::SCREEN, PickId::NONE), None),                                           // 23: a fog or bloom quad
            (instance(T::SCREEN.union(T::SKY), PickId::NONE), None),                             // 24: Reach's screen fog
        ]
    }

    const WEATHER: u32 = 21;

    fn scene() -> Scene {
        Scene { instances: cases().into_iter().map(|(i, _)| i).collect(), ..Scene::default() }
    }

    fn filter(layers: LevelLayers) -> LayerFilter {
        LayerFilter::with(LevelGame::Halo3, layers, HashSet::from([WEATHER]))
    }

    fn every_instance(scene: &Scene) -> VisibleSet {
        VisibleSet { instances: (0..scene.instances.len() as u32).map(|i| (i, 1.0)).collect(), objects: Vec::new() }
    }

    #[test]
    fn each_instance_belongs_to_its_layer() {
        let cases = cases();
        for (k, (instance, expected)) in cases.iter().enumerate() {
            let got = if k as u32 == WEATHER { Some(Layer::Weather) } else { classify(instance.tags, instance.pick, false) };
            assert_eq!(got, *expected, "case {k}: {:?}", instance.tags);
        }
        // Halo 4's light cone is an OBJECT quad of pick kind 13; elsewhere
        // the same instance is an object.
        let cone = instance(DrawableTags::OBJECT, PickId::new(LIGHT_CONE_PICK_KIND, 0));
        assert_eq!(classify(cone.tags, cone.pick, true), Some(Layer::LightVolumes));
        assert_eq!(classify(cone.tags, cone.pick, false), Some(Layer::Objects));
    }

    /// Each layer hidden removes exactly its own instances, plus the copies
    /// made of them (object 1's and instance 1's mirrors, the structure's
    /// forward-lit copy); every other instance stays. All shown removes none.
    #[test]
    fn each_toggle_removes_exactly_its_instances() {
        let scene = scene();
        let cases = cases();
        let mut all = every_instance(&scene);
        filter(LevelLayers::ALL_ON).filter_visible(&scene, &mut all);
        assert_eq!(all.instances.len(), scene.instances.len(), "every layer shown hides nothing");
        let copies: &[(Layer, &[u32])] = &[(Layer::Objects, &[14, 19]), (Layer::Instances, &[15]), (Layer::Structure, &[18])];
        for layer in Layer::ALL {
            let mut visible = every_instance(&scene);
            filter(LevelLayers::ALL_ON.without(layer)).filter_visible(&scene, &mut visible);
            let kept: HashSet<u32> = visible.instances.iter().map(|&(i, _)| i).collect();
            let extra = copies.iter().find(|(l, _)| *l == layer).map_or(&[][..], |(_, list)| *list);
            for (k, (_, expected)) in cases.iter().enumerate() {
                let k = k as u32;
                let should_hide = *expected == Some(layer) || extra.contains(&k);
                assert_eq!(!kept.contains(&k), should_hide, "{layer:?} hidden: case {k}");
            }
        }
        // Control: the SSAO quad and the screen quads are never hidden.
        let mut none = LevelLayers::ALL_ON;
        for layer in Layer::ALL {
            none.set(layer, false);
        }
        let mut visible = every_instance(&scene);
        filter(none).filter_visible(&scene, &mut visible);
        let kept: Vec<u32> = visible.instances.iter().map(|&(i, _)| i).collect();
        assert_eq!(kept, vec![11, 23, 24]);
    }

    fn stage(name: &'static str, kind: StageKind, tags: DrawableTags, pass: PassFilter, own: Option<Vec<u32>>) -> StageDesc {
        StageDesc {
            name,
            kind,
            select: Select { tags, pass },
            clear: Some(ClearValues { color: Some([0.0; 4]), depth: None, stencil: None }),
            view: own.map(|list| {
                Arc::new(StageView {
                    view: Default::default(),
                    visible: Some(VisibleSet { instances: list.into_iter().map(|i| (i, 1.0)).collect(), objects: Vec::new() }),
                    viewport: None,
                })
            }),
            ..StageDesc::default()
        }
    }

    fn frame() -> FrameDesc {
        type T = DrawableTags;
        FrameDesc {
            stages: vec![
                stage("clear", StageKind::Clear, DrawableTags(0), PassFilter::All, None),
                stage("albedo", StageKind::Draw, T::STRUCTURE.union(T::OBJECT), PassFilter::Opaque, None),
                stage("shadow generate", StageKind::Draw, T::SHADOW_CASTER, PassFilter::Opaque, Some(vec![14, 15, 19])),
                stage("transparents", StageKind::Draw, T::STRUCTURE.union(T::OBJECT), PassFilter::Transparent, None),
                stage("screen fog", StageKind::Draw, T::SCREEN, PassFilter::All, Some(vec![24])),
                stage("fog", StageKind::Draw, T::STRUCTURE, PassFilter::Opaque, None),
                stage("particles", StageKind::Draw, T::PARTICLES, PassFilter::All, Some(vec![20, 21])),
            ],
            ..FrameDesc::default()
        }
    }

    /// What a stage draws, for comparing frames.
    fn shape(frame: &FrameDesc) -> Vec<(&'static str, u32, Option<Vec<u32>>, bool)> {
        frame
            .stages
            .iter()
            .map(|s| {
                let own = s.view.as_ref().and_then(|v| v.visible.as_ref()).map(|v| v.instances.iter().map(|&(i, _)| i).collect());
                (s.name, s.select.tags.0, own, s.clear.is_some())
            })
            .collect()
    }

    /// Every layer shown leaves the frame as it was; a hidden layer empties
    /// its instances from the per-view stages' own sets, and only its own
    /// game's named stages; transparent geometry hidden empties the
    /// transparent-pass stages. Clears always stay.
    #[test]
    fn each_toggle_changes_only_its_stages() {
        let scene = scene();
        let original = shape(&frame());
        let mut same = frame();
        filter(LevelLayers::ALL_ON).filter_frame(&scene, &mut same);
        assert_eq!(shape(&same), original);

        let changed = |game: LevelGame, layer: Layer| -> Vec<(&'static str, u32, Option<Vec<u32>>, bool)> {
            let mut f = frame();
            LayerFilter::with(game, LevelLayers::ALL_ON.without(layer), HashSet::from([WEATHER])).filter_frame(&scene, &mut f);
            shape(&f).into_iter().zip(&original).filter(|(a, b)| a != *b).map(|(a, _)| a).collect()
        };
        assert_eq!(changed(LevelGame::Halo3, Layer::Objects), vec![("shadow generate", DrawableTags::SHADOW_CASTER.0, Some(vec![15]), true)]);
        assert_eq!(changed(LevelGame::Halo3, Layer::Shadows), vec![("shadow generate", DrawableTags::SHADOW_CASTER.0, Some(vec![]), true)]);
        assert_eq!(changed(LevelGame::Halo3, Layer::Weather), vec![("particles", DrawableTags::PARTICLES.0, Some(vec![20]), true)]);
        assert_eq!(changed(LevelGame::Halo3, Layer::Particles), vec![("particles", DrawableTags::PARTICLES.0, Some(vec![21]), true)]);
        assert_eq!(changed(LevelGame::Halo3, Layer::Transparents), vec![("transparents", 0, None, true)]);
        // Reach's screen fog is a stage; Halo 3's fog is a setter and its
        // sheets, so its frame keeps a stage called "screen fog".
        assert_eq!(changed(LevelGame::Reach, Layer::Fog), vec![("screen fog", 0, Some(vec![24]), true)]);
        assert!(changed(LevelGame::Halo3, Layer::Fog).is_empty());
        assert_eq!(changed(LevelGame::HaloCe, Layer::Fog), vec![("fog", 0, None, true)]);
        assert_eq!(changed(LevelGame::Halo4, Layer::Fog), vec![("screen fog", 0, Some(vec![24]), true)]);
        // A layer with nothing in this frame changes nothing.
        assert!(changed(LevelGame::Halo3, Layer::Decorators).is_empty());
        // A clear stage is never emptied, even by name.
        let mut f = FrameDesc { stages: vec![stage("screen fog", StageKind::Clear, DrawableTags::SCREEN, PassFilter::All, None)], ..FrameDesc::default() };
        LayerFilter::with(LevelGame::Reach, LevelLayers::ALL_ON.without(Layer::Fog), HashSet::new()).filter_frame(&scene, &mut f);
        assert_eq!(f.stages[0].select.tags, DrawableTags::SCREEN);
    }

    /// A level with no game frame: every layer shown is today's frame, and
    /// the debug frame keeps its stages with a layer hidden.
    #[test]
    fn every_layer_shown_is_todays_frame() {
        let level = LevelScene {
            scene: scene(),
            meshes: Vec::new(),
            origins: Vec::new(),
            material_base: Vec::new(),
            cluster_counts: Vec::new(),
            bucket_instances: Default::default(),
            halo3: None,
            reach: None,
            halo4: None,
            halo2: None,
            ce: None,
            walk: LevelWalk::default(),
            cloth: Default::default(),
        };
        for colour in DebugColour::ALL {
            assert_eq!(shape(&layered_frame(&level, colour, LevelLayers::ALL_ON)), shape(&level.frame(colour)), "{colour:?}");
            let hidden = layered_frame(&level, colour, LevelLayers::ALL_ON.without(Layer::Sky));
            assert_eq!(hidden.stages.len(), level.frame(colour).stages.len());
        }
        assert_eq!(LevelGame::of(&level), LevelGame::Plain);
        let available = available_layers(&level);
        // Its instances' layers; no weather (no game part names any), no
        // game setter, no VISR.
        assert!(available.has(Layer::Structure) && available.has(Layer::Particles) && !available.has(Layer::Weather));
        assert!(!available.has(Layer::Post) && !available.has(Layer::Mirrors) && !available.visr);
    }

    #[test]
    fn layer_lists_parse_and_round_trip() {
        assert_eq!(LevelLayers::parse_off(""), Ok(LevelLayers::ALL_ON));
        let parsed = LevelLayers::parse_off("sky, objects,+visr").expect("known names");
        assert!(!parsed.shown(Layer::Sky) && !parsed.shown(Layer::Objects) && parsed.shown(Layer::Structure) && parsed.visr);
        assert!(LevelLayers::parse_off("skye").is_err(), "a misspelt layer is refused");
        for layer in Layer::ALL {
            assert_eq!(Layer::from_key(layer.key()), Some(layer));
            assert!(Layer::GROUPS.iter().filter(|(_, m)| m.contains(&layer)).count() == 1, "{layer:?} is in one group");
        }
        assert_eq!(LevelLayers::default(), LevelLayers::ALL_ON, "a new tab draws every layer");
        let mut layers = LevelLayers::ALL_ON;
        layers.set(Layer::Fog, false);
        assert!(!layers.all_shown());
        layers.set(Layer::Fog, true);
        assert!(layers.all_shown());
        // Halo 2's toggles: all shown is its default frame.
        assert_eq!(halo2_toggles(LevelLayers::ALL_ON), H2FrameToggles::default());
        let h2 = halo2_toggles(LevelLayers::ALL_ON.without(Layer::Weather));
        assert!(!h2.weather && !h2.weather_plates && h2.fog && h2.lights);
    }

    /// The Layers & render card's body, headless: a click on a layer's
    /// checkbox hides exactly that layer, a layer the level lacks has no
    /// checkbox, and Show every layer brings it back.
    #[test]
    fn the_card_body_toggles_only_the_clicked_layer() {
        let ctx = egui::Context::default();
        let available = AvailableLayers { mask: Layer::Sky.bit() | Layer::Objects.bit() | Layer::Fog.bit(), visr: false };
        let mut layers = LevelLayers::ALL_ON;
        let mut time = 0.0;
        let mut frame = |events: Vec<egui::Event>, layers: &mut LevelLayers| {
            time += 1.0 / 60.0;
            crate::app::run_ui_test(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 400.0))),
                    time: Some(time),
                    focused: true,
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| draw_layers_body(ui, layers, available));
                },
            )
        };
        let output = frame(Vec::new(), &mut layers);
        let texts: Vec<String> = crate::app::painted_texts(&output).into_iter().map(|(text, _)| text).collect();
        assert!(texts.iter().any(|t| t == Layer::Objects.label()));
        // Control: Structure is not in the level, so it has no checkbox.
        assert!(!texts.iter().any(|t| t == Layer::Structure.label()), "{texts:?}");
        assert!(!texts.iter().any(|t| t == "Show every layer"), "nothing hidden yet");
        let objects = crate::app::text_rect(&output, Layer::Objects.label()).expect("the Objects checkbox");
        let at = objects.center();
        frame(vec![egui::Event::PointerMoved(at)], &mut layers);
        frame(
            vec![egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() }],
            &mut layers,
        );
        let output = frame(
            vec![egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() }],
            &mut layers,
        );
        assert_eq!(layers, LevelLayers::ALL_ON.without(Layer::Objects), "only Objects went off");
        assert_eq!(hidden_count(layers, available), 1);
        // The filter the view runs reads the same value: unchanged path.
        let scene = scene();
        let mut visible = every_instance(&scene);
        filter(layers).filter_visible(&scene, &mut visible);
        let mut expected = every_instance(&scene);
        filter(LevelLayers::ALL_ON.without(Layer::Objects)).filter_visible(&scene, &mut expected);
        assert_eq!(visible.instances, expected.instances);
        assert!(visible.instances.len() < every_instance(&scene).instances.len(), "the objects left the set");
        let show_all = crate::app::text_rect(&output, "Show every layer").expect("offered once a layer is hidden").center();
        frame(vec![egui::Event::PointerMoved(show_all)], &mut layers);
        frame(
            vec![egui::Event::PointerButton { pos: show_all, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() }],
            &mut layers,
        );
        frame(
            vec![egui::Event::PointerButton { pos: show_all, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() }],
            &mut layers,
        );
        assert_eq!(layers, LevelLayers::ALL_ON);
    }
}

/// Riverworld through the app's path (`visible_level_layered`,
/// `layered_frame`, the executor): hiding the sky changes the sky's pixels
/// and leaves no sky instance drawn; hiding the objects leaves no object
/// instance in the visible set or any stage's own set and changes the
/// picture, every other layer's count unchanged. The control: every layer
/// shown, drawn twice, agrees with itself.
#[cfg(test)]
mod kit {
    use super::*;
    use blam_render::cache::Budget;
    use blam_render::cache::ResourceCaches;
    use blam_render::rasterizer::Gpu;
    use blam_render::rasterizer::SceneTargets;
    use blam_render::harness::shot::shoot_into;
    use crate::app::model_preview::next::level::debug_frame::{LevelMoment, advance_level, scene_at};
    use crate::app::model_preview::next::level::load::{LevelRequest, LoadedLevel, load_level};
    use blam_render::render::run_frame;
    use crate::core::game::GameId;

    const SIZE: [u32; 2] = [480, 270];
    const SCENARIO: &str = "levels\\multi\\riverworld\\riverworld";

    /// `loaded` from `camera` with `layers` (every cluster, the still at
    /// time 0): the picture, the visible set and the frame.
    fn shoot(loaded: &LoadedLevel, gpu: &Gpu, caches: &mut ResourceCaches, camera: &FlyingCamera, layers: LevelLayers) -> (Vec<[u8; 4]>, VisibleLevel, FrameDesc) {
        let mut walk = CameraClusterState::default();
        let visible = visible_level_layered(&loaded.level, &loaded.scene, camera, SIZE, true, &mut walk, layers);
        advance_level(&loaded.scene, camera, SIZE, LevelMoment::still(0.0));
        let scene = scene_at(&loaded.scene.scene, 0.0);
        let frame = layered_frame(&loaded.scene, DebugColour::Game, layers);
        let view = camera.view(SIZE);
        let targets = SceneTargets::new(gpu, SIZE);
        // The picture is a frame drawn after a whole frame: a frame with
        // draws still waiting on their pipelines leaves state the next one
        // reads (1-LSB sky pixels, through the bloom), so after the first
        // whole frame one more is drawn, the steady state the live view
        // reaches on its own. Without it the first shot of a fresh cache
        // differed from the next by up to 9 px.
        let mut last = Vec::new();
        let mut waited = false;
        for _ in 0..12 {
            let shot = shoot_into(gpu, &targets, |encoder| run_frame(gpu, &frame, &scene, &visible.visible, caches, &view, encoder, &targets));
            last = shot.ldr;
            if shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0 {
                if waited {
                    last = shoot_into(gpu, &targets, |encoder| run_frame(gpu, &frame, &scene, &visible.visible, caches, &view, encoder, &targets)).ldr;
                }
                break;
            }
            waited = true;
            caches.pipelines.wait_idle();
        }
        (last.as_chunks::<4>().0.to_vec(), visible, frame)
    }

    /// The visible instances per layer.
    fn counts(loaded: &LoadedLevel, visible: &VisibleSet) -> Vec<(Layer, usize)> {
        let scene = &loaded.scene.scene;
        Layer::ALL
            .into_iter()
            .map(|layer| (layer, visible.instances.iter().filter(|&&(i, _)| classify(scene.instances[i as usize].tags, scene.instances[i as usize].pick, false) == Some(layer)).count()))
            .collect()
    }

    fn differing(a: &[[u8; 4]], b: &[[u8; 4]]) -> usize {
        a.iter().zip(b).filter(|(x, y)| x != y).count()
    }

    /// Pixels where some channel differs by more than 1.
    fn differing_beyond_one(a: &[[u8; 4]], b: &[[u8; 4]]) -> usize {
        a.iter().zip(b).filter(|(x, y)| x.iter().zip(y.iter()).any(|(p, q)| p.abs_diff(*q) > 1)).count()
    }

    #[test]
    fn riverworld_sky_and_objects_toggle_off() {
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("levels/multi/riverworld/riverworld.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let Some(gpu) = blam_render::harness::device::gpu_for("riverworld_sky_and_objects_toggle_off") else { return };
        let request = LevelRequest {
            tags_root: tags,
            kit_root: None,
            game: GameId::Halo3,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: SCENARIO.to_owned(),
            document: None,
            selection: None,
        };
        let loaded = load_level(request).expect("riverworld loads");
        let available = available_layers(&loaded.scene);
        let offered: Vec<&str> = Layer::ALL.into_iter().filter(|&l| available.has(l)).map(Layer::key).collect();
        println!("riverworld offers {offered:?} (VISR {})", available.visr);
        assert!(available.has(Layer::Sky) && available.has(Layer::Objects) && available.has(Layer::Fog) && available.has(Layer::Post));
        assert!(!available.has(Layer::Mirrors) && !available.has(Layer::Imposters) && !available.visr, "no Halo CE, Reach or ODST layer");
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        let start = loaded.start_camera();

        // The sky: looking up from the spawn.
        let mut best_sky = 0;
        for pitch in [0.5, 0.25, 0.0] {
            let camera = FlyingCamera { pitch, ..start };
            let (on, on_visible, _) = shoot(&loaded, gpu, &mut caches, &camera, LevelLayers::ALL_ON);
            let (again, _, _) = shoot(&loaded, gpu, &mut caches, &camera, LevelLayers::ALL_ON);
            let (off, off_visible, off_frame) = shoot(&loaded, gpu, &mut caches, &camera, LevelLayers::ALL_ON.without(Layer::Sky));
            // An intermittent 1-LSB difference between identical command
            // streams (cause unknown: timing or the GPU, F15-STRIP) is not
            // counted; anything larger is.
            let control = differing_beyond_one(&on, &again);
            let changed = differing(&on, &off);
            let sky = |visible: &VisibleSet| counts(&loaded, visible).into_iter().find(|(l, _)| *l == Layer::Sky).map_or(0, |(_, n)| n);
            println!("  pitch {pitch}: sky instances {} shown, {} hidden; {changed} px change without the sky; the same frame twice {control} px", sky(&on_visible.visible), sky(&off_visible.visible));
            assert!(control <= 4, "every layer shown, drawn twice, must agree ({control} px)");
            assert_eq!(sky(&off_visible.visible), 0, "no sky instance drawn with the sky hidden");
            for stage in &off_frame.stages {
                if let Some(own) = stage.view.as_ref().and_then(|v| v.visible.as_ref()) {
                    assert_eq!(sky(own), 0, "stage {:?} draws no sky instance with the sky hidden", stage.name);
                }
            }
            if sky(&on_visible.visible) > 0 {
                best_sky = best_sky.max(changed);
            }
        }
        assert!(best_sky >= 1000, "hiding riverworld's sky must change its pixels (best {best_sky} px)");

        // The objects: the spawn's own view, every cluster.
        let (on, on_visible, _) = shoot(&loaded, gpu, &mut caches, &start, LevelLayers::ALL_ON);
        let (off, off_visible, off_frame) = shoot(&loaded, gpu, &mut caches, &start, LevelLayers::ALL_ON.without(Layer::Objects));
        let (on_counts, off_counts) = (counts(&loaded, &on_visible.visible), counts(&loaded, &off_visible.visible));
        println!("  objects: shown {on_counts:?}");
        println!("  objects: hidden {off_counts:?}");
        let objects = |c: &[(Layer, usize)]| c.iter().find(|(l, _)| *l == Layer::Objects).map_or(0, |(_, n)| *n);
        assert!(objects(&on_counts) > 0, "riverworld's spawn sees objects with every cluster drawn");
        assert_eq!(objects(&off_counts), 0, "no object instance drawn with the objects hidden");
        for ((layer, a), (_, b)) in on_counts.iter().zip(&off_counts) {
            // The objects' caster mirrors go with them.
            if !matches!(layer, Layer::Objects | Layer::Shadows) {
                assert_eq!(a, b, "{layer:?}: hiding the objects leaves the other layers");
            }
        }
        let scene = &loaded.scene.scene;
        for stage in &off_frame.stages {
            if let Some(own) = stage.view.as_ref().and_then(|v| v.visible.as_ref()) {
                let left = own.instances.iter().filter(|&&(i, _)| {
                    let instance = &scene.instances[i as usize];
                    classify(instance.tags, instance.pick, false) == Some(Layer::Objects)
                        || (instance.tags.intersects(COPY_TAGS) && source_layer(scene, instance.pick) == Some(Layer::Objects))
                });
                assert_eq!(left.count(), 0, "stage {:?} draws no object (or object mirror) with the objects hidden", stage.name);
            }
        }
        let changed = differing(&on, &off);
        println!("  objects: {changed} px change without them");
        assert!(changed >= 50, "hiding riverworld's objects must change the picture ({changed} px)");
    }
}
