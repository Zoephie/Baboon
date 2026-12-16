//! What the object view draws for a frame of the GL preview (SW-1): the
//! game's object frame (`next/games/*/object_frame.rs`) when the GL preview
//! would draw the game's passes, else SW-2's plain look, then SW-2's
//! overlays; and the key that says when they must be built again.
//!
//! The choice follows the GL preview's: `renderer::game::Route::of` picks
//! the drawing by the preview's game (Halo 3 and ODST share one; a gen3 tag
//! of no game, or of a game with no route of its own such as Campaign
//! Evolved, draws as Halo 3's; anything else, Chimp's meshes, draws plainly
//! — a Campaign Evolved tab has no kit source, so it falls to the plain look
//! in `build_object_draws` with a note), and each game draws its own passes only
//! with Game Shaders on, the materials resolved and a textured look. Every
//! other look is the plain one.
//!
//! Each game's builder and frame is called as its gate calls it (the scene
//! for `DepthConvention::GlFixup`, the view from the model camera), so what
//! the gates prove of the frames holds here: Halo 3's (and ODST's) featured
//! frame with decals, the object's lights and the bloom (SW-H3's
//! `halo3_featured_object_frame`), the Halo 3 and Reach composites at the
//! default screen settings, Halo 4's at the default settings with the
//! preview's grading volume.
//!
//! The plain look is SW-2's `plain_object_frame` over `plain_object_scene`.
//! Over a game's frame SW-2's helpers draw as a second draw on the plain
//! scene (`helper_stages`: the wireframe over, the collision and physics
//! overlays, the material editor's hover), depth-tested against the game's
//! depth, which the targets keep between the two. With the grid shown the
//! grid draws inside the game's frame, under its composite, as GL laid it
//! before the game's passes with the composite over it ([`GridUnder`]): a
//! translucent part that lays no depth draws over the grid, not under it.

use std::sync::{Arc, Mutex, PoisonError, RwLock};

use blam_sim::models::model_features::paths::PARTICLES as PARTICLES_SHOWN;
use blam_sim::bitmaps::bitmap_images::Image;
use blam_sim::models::models::LoadedRenderModel;
use blam_render::render::render::ModelGpuFrame;
use blam_sim::effects::screen_effect::Gen3ScreenSettings;
use blam_sim::effects::strips::Gen3StripAt;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderCache;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_sim::render::render_view::DepthConvention;
use crate::app::model_preview::next::games::halo2::object_decorators::{h2_decorator_set_draw, halo2_set};
use crate::app::model_preview::next::games::halo2::object_frame::{H2ObjectScene, h2_object_scene_with};
use crate::app::model_preview::next::games::halo3::materials::{Halo3MaterialExtras, Halo3PassLight};
use crate::app::model_preview::next::effects::held_bloom::BloomSite;
use crate::app::model_preview::next::games::halo3::object_features::{Halo3ObjectFeatures, halo3_featured_object_frame, halo3_frame_lights, halo3_object_particles};
use crate::app::model_preview::next::effects::cloth::ClothPatch;
use crate::app::model_preview::next::effects::layer::EffectsLayer;
use blam_sim::render::render_view::View;
use blam_render::render::TargetRef;
use crate::app::model_preview::common::camera::eye_position;
use crate::app::model_preview::next::games::halo3::object_decorators::halo3_decorator_set_draw;
use crate::app::model_preview::next::games::halo3::object_distortion::add_halo3_distortion;
use crate::app::model_preview::next::games::halo3::object_flares::Halo3ObjectFlares;
use crate::app::model_preview::next::games::halo3::object_frame::{Halo3ObjectScene, halo3_object_scene_with};
use crate::app::model_preview::next::games::halo3::object_picture::{Halo3PictureEffects, add_picture_stages, picture_mask_pass};
use crate::app::model_preview::next::games::halo3::object_screen::{Halo3ScreenEffects, add_screen_stages};
use crate::app::model_preview::next::games::halo3::object_screen_shaders::Halo3ScreenShaders;
use crate::app::model_preview::next::games::halo3::object_strips::Halo3ObjectStrips;
use crate::app::model_preview::next::games::halo3::object_volumes::Halo3ObjectVolumes;
use crate::app::model_preview::next::games::halo3::shaders::Halo3Shaders;
use crate::app::model_preview::next::games::halo4::object_decorators::h4_decorator_set_draw;
use crate::app::model_preview::next::games::halo4::object_frame::{H4CompositeSettings, H4ObjectFeatures, H4ObjectScene, h4_object_scene};
use crate::app::model_preview::next::games::halo4::shaders::H4Shaders;
use crate::app::model_preview::next::games::halo_ce::object_detail_objects::{ce_collection, ce_detail_set_draw};
use crate::app::model_preview::next::games::halo_ce::object_frame::{CeObjectScene, ce_object_frame, ce_object_scene_after};
use crate::app::model_preview::next::games::reach::object_decorators::reach_decorator_set_draw;
use crate::app::model_preview::next::games::reach::object_features::{ObjectFeatureSwitches, ReachObjectFeatures};
use crate::app::model_preview::next::games::reach::object_frame::{ReachCompositeSettings, ReachObjectScene, reach_object_scene};
use crate::app::model_preview::next::games::reach::object_screen_shaders::ReachScreenShaders;
use crate::app::model_preview::next::games::reach::shaders::ReachShaders;
use blam_render::render::render_scene::Scene;
use blam_render::render::render_visibility::VisibleSet;
use blam_render::render::ClearValues;
use blam_render::render::FrameDesc;
use blam_render::render::StageDesc;
use blam_render::render::render_plain_object::PlainObjectScene;
use blam_render::render::render_plain_object::grid_stage;
use blam_render::render::render_plain_object::helper_stages;
use blam_render::render::render_plain_object::plain_object_frame;
use blam_render::render::render_plain_object::plain_object_scene;
use crate::app::model_preview::state::ModelRenderMode;
use crate::core::game::GameId;
use crate::core::source::TagSource;

use super::object_view::{FramePass, FramePassCx, ObjectDraw};

/// Which drawing a preview goes to: `renderer::game::Route` (private to the
/// GL renderer), mirrored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::app::model_preview) enum ObjectRoute {
    /// Halo 3's and ODST's, and a gen3 tag's of no game.
    Halo3,
    Reach,
    Halo4,
    HaloCe,
    Halo2,
    /// No game's passes: Chimp's meshes, and a tag of a game with no route
    /// of its own that is not gen3.
    Plain,
}

/// `Route::of`: by the preview's game, then (no game) by its tag's
/// generation.
pub(in crate::app::model_preview) fn route(preview: &LoadedRenderModel) -> ObjectRoute {
    match preview.game {
        Some(GameId::Halo3 | GameId::Halo3Odst) => ObjectRoute::Halo3,
        Some(GameId::HaloReach) => ObjectRoute::Reach,
        Some(GameId::Halo4 | GameId::Halo2Amp) => ObjectRoute::Halo4,
        Some(GameId::HaloCe) => ObjectRoute::HaloCe,
        Some(GameId::Halo2) => ObjectRoute::Halo2,
        _ if preview.generation == Some(blam_tags::game::Game::Halo3) => ObjectRoute::Halo3,
        _ => ObjectRoute::Plain,
    }
}

/// Whether `frame` draws through its game's passes, as the GL preview
/// decides: Game Shaders on, the materials resolved, a textured look.
pub(in crate::app::model_preview) fn draws_game_passes(frame: &ModelGpuFrame) -> bool {
    frame.game_shaders && frame.textures.is_some() && frame.render_mode.uses_textures() && route(&frame.preview) != ObjectRoute::Plain
}

/// What the object view's draws are built from: when any of it changes they
/// are built again; everything else (the camera, the pose, time, function
/// values) only bakes.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::app::model_preview) struct ObjectSceneKey {
    pub geometry_id: u64,
    pub mesh_id: u64,
    pub textures_id: u64,
    pub visible: Vec<usize>,
    pub overlay: Vec<usize>,
    pub highlight: Vec<usize>,
    pub render_mode: ModelRenderMode,
    /// Game Shaders, default lights, PRT, camo, self shadow, bloom,
    /// backfaces, grid, light follows camera, and whether a source was given.
    pub flags: [bool; 10],
    /// Halo CE's and Halo 2's numeric passes: whether each shows at the
    /// owner's outputs now (`PassVisibility::shows`, which the CE and Halo 2
    /// builders filter parts by).
    pub shown_passes: Vec<bool>,
    /// The frame's time, where the scene is built every frame: a Halo CE
    /// object with flags (their cloth is in the mesh; `notes-sw-ce.md`).
    pub every_frame: Option<u32>,
    /// What the game's builder decides to build of its features from the
    /// frame ([`feature_key`]), where that is decided at build.
    pub features: Option<FeatureKey>,
}

/// The features a game's object scene is built with, as its builder decides
/// them from the frame: Reach's `ObjectFeatureSwitches::of_frame` (self
/// shadow, bloom, camo, and whether the panel shows any of the object's
/// particle systems, and whether it has sprites or flares), Halo 4's `H4ObjectFeatures::of` (`h4_object_scene`'s:
/// self shadow, lights, bloom, camo, the shield showing by
/// `object_shield::shows_shield`, particles). Both are frozen into the
/// built scene and its frame, so a change must rebuild. Halo 3's features
/// are decided per frame (`Halo3ObjectFeatures::of` in `frame_desc`) over a
/// scene built with every feature's passes, so it needs none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::app::model_preview) enum FeatureKey {
    Reach(ObjectFeatureSwitches),
    Halo4(H4ObjectFeatures),
}

/// `frame`'s [`FeatureKey`]: `None` where no game frame with build-time
/// features draws (another route, or the game's passes not drawn).
pub(in crate::app::model_preview) fn feature_key(frame: &ModelGpuFrame) -> Option<FeatureKey> {
    if !draws_game_passes(frame) {
        return None;
    }
    match route(&frame.preview) {
        ObjectRoute::Reach => Some(FeatureKey::Reach(ObjectFeatureSwitches::of_frame(frame))),
        ObjectRoute::Halo4 => Some(FeatureKey::Halo4(H4ObjectFeatures::of(frame))),
        _ => None,
    }
}

/// `frame`'s key, `has_source` saying whether the view was given the kit.
pub(in crate::app::model_preview) fn scene_key(frame: &ModelGpuFrame, has_source: bool) -> ObjectSceneKey {
    let shown_passes = match (route(&frame.preview), frame.textures.as_ref()) {
        (ObjectRoute::HaloCe | ObjectRoute::Halo2, Some(textures)) => textures
            .iter()
            .enumerate()
            .flat_map(|(index, material)| {
                let outputs = frame.outputs_of(index);
                material
                    .dx9_layers
                    .iter()
                    .flatten()
                    .filter_map(move |pass| pass.numeric.as_ref().map(|numeric| numeric.shows(&outputs)))
            })
            .collect(),
        _ => Vec::new(),
    };
    ObjectSceneKey {
        geometry_id: frame.geometry_id,
        mesh_id: frame.mesh_id,
        textures_id: frame.textures_id,
        visible: frame.visible_batches.clone(),
        overlay: frame.overlay_batches.clone(),
        highlight: frame.highlight.clone(),
        render_mode: frame.render_mode,
        flags: [
            frame.game_shaders,
            frame.default_lights,
            frame.prt,
            frame.active_camo,
            frame.self_shadow,
            frame.bloom,
            frame.show_backfaces,
            frame.show_grid,
            frame.light_follows_camera,
            has_source,
        ],
        shown_passes,
        every_frame: rebuilds_every_frame(frame).then(|| frame.time.to_bits()),
        features: feature_key(frame),
    }
}

/// Whether `frame`'s draws are built again every frame: a Halo CE object
/// with flags drawn through its game's passes (SW-CE: the flags' cloth is
/// stepped into the mesh at each build, the previous scene's simulations
/// carried on).
pub(in crate::app::model_preview) fn rebuilds_every_frame(frame: &ModelGpuFrame) -> bool {
    route(&frame.preview) == ObjectRoute::HaloCe && !frame.preview.ce.flags.is_empty() && draws_game_passes(frame)
}

/// The object's draws and the notes on what they leave out.
pub(in crate::app::model_preview) type ObjectDraws = (Vec<Arc<dyn ObjectDraw>>, Vec<String>);

/// The draws for `frame`, in order, and the notes of what was left out: the
/// game's object frame then SW-2's helpers over it, or the plain look (a
/// game frame that does not build, or builds no part, falls back to the
/// plain look and says why). `source` is the tab's kit; without it the
/// games that read render methods from the kit (Halo 3, ODST, Reach, Halo
/// 4) draw plainly. `previous` are the draws built before for the same
/// view, whose simulations a Halo CE scene carries on.
pub(in crate::app::model_preview) fn build_object_draws(
    source: Option<&TagSource>,
    frame: &ModelGpuFrame,
    previous: &[Arc<dyn ObjectDraw>],
) -> Result<ObjectDraws, String> {
    let mut notes = Vec::new();
    let game = match game_draw(source, frame, previous) {
        Some(Ok(draw)) if draw.scene().meshes.first().is_some_and(|mesh| !mesh.desc.parts.is_empty()) => Some(draw),
        Some(Ok(draw)) => {
            notes.extend(draw.notes().iter().cloned());
            notes.push(format!("the {} frame drew no part of this model: drawn plainly", draw.name()));
            None
        }
        Some(Err(why)) => {
            notes.push(format!("the game frame did not build ({why}): drawn plainly"));
            None
        }
        None => {
            if draws_game_passes(frame) && source.is_none() {
                notes.push("no editing kit to read the shaders from: drawn plainly".to_owned());
            }
            None
        }
    };
    let plain = plain_object_scene(frame);
    let draws: Vec<Arc<dyn ObjectDraw>> = match game {
        Some(game) => {
            let plain = Arc::new(plain);
            let helpers = HelperDraw::new(Arc::clone(&plain), frame);
            let mut draws: Vec<Arc<dyn ObjectDraw>> = vec![Arc::new(GridUnder { game, plain, place: Mutex::new(None) })];
            if !helpers.stages_empty {
                draws.push(Arc::new(helpers));
            }
            draws
        }
        None => vec![Arc::new(PlainDraw { plain })],
    };
    for draw in &draws {
        notes.extend(draw.notes().iter().cloned());
    }
    Ok((draws, notes))
}

/// The game's object frame for `frame`, or `None` where the GL preview would
/// not draw the game's passes (or the game needs the kit and there is none).
fn game_draw(source: Option<&TagSource>, frame: &ModelGpuFrame, previous: &[Arc<dyn ObjectDraw>]) -> Option<Result<Arc<dyn ObjectDraw>, String>> {
    if !draws_game_passes(frame) {
        return None;
    }
    let depth = DepthConvention::GlFixup;
    let draw: Result<Arc<dyn ObjectDraw>, String> = match route(&frame.preview) {
        ObjectRoute::Plain => return None,
        // A Halo CE detail object collection opened on its own
        // (`object_detail_objects`).
        ObjectRoute::HaloCe if ce_collection(frame).is_some() => ce_detail_set_draw(source, frame)?.map(|draw| Arc::new(draw) as Arc<dyn ObjectDraw>),
        ObjectRoute::HaloCe => {
            let before = previous.iter().find_map(|draw| draw.as_any().downcast_ref::<CeDraw>()).map(|draw| &draw.built);
            ce_object_scene_after(frame, before).map(|built| Arc::new(CeDraw { built }) as Arc<dyn ObjectDraw>)
        }
        // A Halo 2 decorator set opened on its own (`object_decorators`).
        ObjectRoute::Halo2 if halo2_set(frame).is_some() => h2_decorator_set_draw(source, frame)?.map(|draw| Arc::new(draw) as Arc<dyn ObjectDraw>),
        ObjectRoute::Halo2 => h2_object_scene_with(frame, source).map(|built| Arc::new(H2Draw { built }) as Arc<dyn ObjectDraw>),
        ObjectRoute::Halo3 => {
            let source = source?;
            // A Halo 3 or ODST decorator set opened on its own: its patch,
            // as the level draws a set's groups (`object_decorators`).
            if let Some(built) = halo3_decorator_set_draw(source, frame) {
                return Some(built.map(|draw| Arc::new(draw) as Arc<dyn ObjectDraw>));
            }
            let mut shaders = Halo3Shaders::new(source);
            let extras = Halo3MaterialExtras::FEATURED;
            halo3_object_scene_with(source, frame, &mut shaders, depth, extras).map(|mut built| {
                // The object's particle systems in the scene, as SW-H3's
                // `halo3_object_particles` says to attach them; sorted from
                // the frame's camera at a nominal size (a set's quads follow
                // the view's frame, not its size).
                let particles = halo3_object_particles(frame).map(|mut set| {
                    // Only the shown permutations' systems draw (the GL
                    // preview's `draw_system`), each bake again.
                    set.set_shown(frame.shown.list(PARTICLES_SHOWN));
                    let view = View::of_orbit(&frame.camera, PARTICLE_VIEW_SIZE);
                    EffectsLayer::attach(vec![set], &mut built.scene, &view, Some(TargetRef::Depth))
                });
                if let Some(layer) = &particles {
                    built.notes.extend(layer.notes.iter().cloned());
                }
                // The light volumes, beams/contrails and leaves, and the lens
                // flares (OF-H3), decided per bake.
                let volumes = Halo3ObjectVolumes::attach(frame, &mut built.scene);
                let strips = Halo3ObjectStrips::attach(frame, &mut built.scene);
                let flares = Halo3ObjectFlares::attach(frame, &mut built.scene);
                built.notes.extend(volumes.notes.iter().cloned());
                built.notes.extend(strips.iter().flat_map(|strips| strips.notes.iter().cloned()));
                built.notes.extend(flares.iter().flat_map(|flares| flares.notes.iter().cloned()));
                // The frame-end screen shaders (S4-SCREEN), drawn after the
                // composite and before the blur.
                let screen_shaders = Halo3ScreenShaders::attach(source, &mut shaders, &mut built.scene, frame, depth);
                built.notes.extend(screen_shaders.iter().flat_map(|own| own.shaders.notes.iter().cloned()));
                let screen = Halo3ScreenEffects::with_shaders(screen_shaders);
                Arc::new(Halo3Draw { built, lights: RwLock::new(Arc::from(Vec::new())), particles, volumes, strips, flares, screen, picture: Halo3PictureEffects::default() }) as Arc<dyn ObjectDraw>
            })
        }
        ObjectRoute::Reach => {
            let source = source?;
            // A Reach decorator set opened on its own (`object_decorators`).
            if let Some(built) = reach_decorator_set_draw(source, frame) {
                return Some(built.map(|draw| Arc::new(draw) as Arc<dyn ObjectDraw>));
            }
            let mut shaders = ReachShaders::new(source);
            let screen = Gen3ScreenSettings::default();
            reach_object_scene(source, frame, &mut shaders, depth).map(|mut built| {
                let mut features = ReachObjectFeatures::build(&mut built, frame, ObjectFeatureSwitches::of_frame(frame));
                // The frame-end screen shaders (S4-SCREEN), drawn by the post.
                if let Some(post) = features.post.as_mut() {
                    let attached = ReachScreenShaders::attach(source, &mut shaders, &mut built.scene, frame, depth);
                    built.notes.extend(attached.iter().flat_map(|own| own.shaders.notes.iter().cloned()));
                    post.set_screen_shaders(attached);
                }
                let composite = features.composite_stage(&ReachCompositeSettings::from_screen(&screen));
                Arc::new(ReachDraw { built, features, composite, screen }) as Arc<dyn ObjectDraw>
            })
        }
        ObjectRoute::Halo4 => {
            let source = source?;
            // A Halo 4 decorator set opened on its own (`object_decorators`).
            if let Some(built) = h4_decorator_set_draw(source, frame) {
                return Some(built.map(|draw| Arc::new(draw) as Arc<dyn ObjectDraw>));
            }
            let mut shaders = H4Shaders::new(source);
            let grading = frame.preview.h4.color_grading.as_ref().and_then(|(image, ..)| match &**image {
                Image::Volume { width, height, depth, .. } => Some([*width, *height, *depth]),
                _ => None,
            });
            // H2AMP's grading and bloom (`H4CompositeSettings::for_engine`).
            let settings = H4CompositeSettings::new(&Gen3ScreenSettings::default(), grading).for_engine(source.game().unwrap_or(crate::core::game::GameId::Halo4));
            h4_object_scene(source, frame, &mut shaders, depth, &settings).map(|built| Arc::new(H4Draw { built }) as Arc<dyn ObjectDraw>)
        }
    };
    // The cloth runs on from the draw this one replaces (the GL slot kept
    // its simulations while the geometry stayed).
    if let (Ok(draw), Some(before)) = (&draw, previous.iter().find_map(|draw| draw.cloth()))
        && let Some(cloth) = draw.cloth()
    {
        cloth.carry_from(before);
    }
    Some(draw)
}

/// `move_cloth` at a bake: the cloth stepped to the frame (`effects::cloth`).
/// A sheet's records cannot fail (its vertices weigh no node, so ride the
/// spare); one that did would leave the sheet where it last stood.
fn bake_cloth(cloth: Option<&ClothPatch>, frame: &ModelGpuFrame) {
    if let Some(cloth) = cloth {
        let _ = cloth.bake(frame);
    }
}

/// Halo 3's (and ODST's) object frame: SW-H3's featured frame (decals, the
/// object's lights, particles' stage, bloom as the frame asks) composited
/// at the screen settings the object's screen effects give each bake
/// (OF-H3's `Halo3ScreenEffects`), with its light volumes, strips, leaves,
/// distortion and lens flares. The lights are the frame's own
/// (`halo3_frame_lights`), handed to the materials at each bake; the frame
/// has a stage per light, so it follows their count.
struct Halo3Draw {
    built: Halo3ObjectScene,
    /// The lights of the last bake.
    lights: RwLock<Arc<[Halo3PassLight]>>,
    /// The object's particle systems, attached to the scene, advanced to
    /// each baked frame's time.
    particles: Option<EffectsLayer>,
    /// The light volumes (drawn in the particle stage).
    volumes: Halo3ObjectVolumes,
    /// The beams, contrails and leaves (drawn in the particle stage).
    strips: Option<Halo3ObjectStrips>,
    /// The lens flares, resolved against the frame's depth by their pass.
    flares: Option<Halo3ObjectFlares>,
    /// The screen effects' composite settings and blur, sampled each bake.
    screen: Halo3ScreenEffects,
    /// ODST's motion suck and VISR over the picture, decided each bake.
    picture: Halo3PictureEffects,
}

/// Each game frame's bloom chains, which a snapshot builds once and holds
/// (`effects::held_bloom`, GL's `held_bloom`). Halo 3's, Reach's and Halo
/// 4's composites read the bloom by its size at their own place (WGSL
/// `bloom_at`, a linear sampler), so a tile takes it for each pixel; Halo
/// 2's composite and Halo 4's hologram combine are translated shaders,
/// whose reads keep the chain's size.
const HALO3_BLOOM: &[BloomSite] = &[BloomSite { key: "halo3 bloom", is_chain: crate::app::model_preview::next::games::halo3::object_features::is_bloom_stage, per_pixel: true }];
const REACH_BLOOM: &[BloomSite] = &[BloomSite { key: "reach bloom", is_chain: crate::app::model_preview::next::games::reach::level_frame::is_bloom_stage, per_pixel: true }];
const H4_BLOOM: &[BloomSite] = &[
    BloomSite { key: "halo4 bloom", is_chain: crate::app::model_preview::next::games::halo4::bloom::is_bloom_stage, per_pixel: true },
    BloomSite { key: "halo4 hologram bloom", is_chain: crate::app::model_preview::next::games::halo4::object_holograms::is_hologram_bloom_stage, per_pixel: false },
];
const H2_BLOOM: &[BloomSite] = &[BloomSite { key: "halo2 bloom", is_chain: crate::app::model_preview::next::games::halo2::object_screen::is_bloom_build_stage, per_pixel: false }];

/// The view size particle sets are attached at.
const PARTICLE_VIEW_SIZE: [u32; 2] = [1024, 768];

impl ObjectDraw for Halo3Draw {
    fn name(&self) -> &'static str {
        "Halo 3"
    }
    fn scene(&self) -> &Scene {
        &self.built.scene
    }
    fn visible(&self) -> VisibleSet {
        let mut visible = self.built.visible();
        if let Some(layer) = &self.particles {
            visible.instances.extend(layer.instances());
        }
        visible.instances.extend(self.volumes.visible());
        if let Some(strips) = &self.strips {
            visible.instances.extend(strips.visible());
        }
        if let Some(flares) = &self.flares {
            visible.instances.extend(flares.visible());
        }
        visible.instances.extend(self.screen.shader_instances());
        visible
    }
    fn register(&self, cache: &mut ShaderCache) {
        self.built.register(cache);
    }
    fn bake(&self, frame: &ModelGpuFrame, size: [u32; 2]) {
        bake_cloth(self.built.cloth.as_ref(), frame);
        if let Some(layer) = &self.particles {
            let eye = eye_position(&frame.camera);
            for feed in &layer.feeds {
                feed.with_set(|set| {
                    // The frame's values (a play's pulse, a slider) and the
                    // shown permutations, as the GL slot read them each frame.
                    set.take_values(frame);
                    set.set_shown(frame.shown.list(PARTICLES_SHOWN));
                    set.bones.clone_from(&frame.bones);
                });
                // Through the feed, which drops the quads it kept for the last
                // view: a still camera would otherwise keep the first frame's.
                feed.advance_to(frame.time, eye);
            }
        }
        self.screen.sample(frame);
        self.screen.bake_shaders(frame, size);
        self.picture.bake(frame, &self.screen.settings(), size);
        self.volumes.bake(frame);
        if let Some(strips) = &self.strips {
            let tracks = |strip: &Arc<Gen3StripAt>| -> Vec<(u64, [f32; 3])> {
                self.particles.as_ref().and_then(|layer| layer.feeds.first()).map(|feed| feed.with_set(|set| set.strip_tracks(strip))).unwrap_or_default()
            };
            strips.bake(frame, &tracks);
        }
        if let Some(flares) = &self.flares {
            flares.bake(frame, size);
        }
        let lights = halo3_frame_lights(frame);
        self.built.bake_lit(frame, size, &lights);
        *self.lights.write().unwrap_or_else(PoisonError::into_inner) = lights;
    }
    fn frame_desc(&self, frame: &ModelGpuFrame, size: [u32; 2]) -> FrameDesc {
        let lights = self.lights.read().unwrap_or_else(PoisonError::into_inner).len();
        let mut features = Halo3ObjectFeatures::of(&self.built, frame, lights);
        // The particle stage also draws the volumes, strips and leaves.
        features.particles |= !self.volumes.is_empty() || self.strips.is_some();
        let mut desc = halo3_featured_object_frame(&features, &self.screen.composite_settings(), frame.background, size);
        if self.particles.as_ref().is_some_and(|layer| layer.counts.distortions > 0) {
            add_halo3_distortion(&mut desc);
        }
        if let Some(flares) = &self.flares {
            flares.add_flare_stage(&mut desc);
        }
        self.screen.add_shader_stages(&mut desc);
        add_screen_stages(&mut desc, self.screen.blur());
        add_picture_stages(&mut desc, &self.picture.plan());
        desc
    }
    fn frame_passes(&self, frame: &ModelGpuFrame, size: [u32; 2]) -> Vec<(usize, Arc<dyn FramePass>)> {
        let desc = self.frame_desc(frame, size);
        let flares = self.flares.as_ref().and_then(|flares| flares.frame_pass(&desc));
        flares.into_iter().chain(picture_mask_pass(&desc, &self.picture.plan())).collect()
    }
    fn bloom_sites(&self) -> &'static [BloomSite] {
        HALO3_BLOOM
    }
    fn cloth(&self) -> Option<&ClothPatch> {
        self.built.cloth.as_ref()
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn notes(&self) -> &[String] {
        &self.built.notes
    }
}

/// Reach's object frame with its features (SW-RE's `ReachObjectFeatures`:
/// the self shadow, the object's lights, the bloom, as the frame asks),
/// composited at the default screen settings.
struct ReachDraw {
    built: ReachObjectScene,
    features: ReachObjectFeatures,
    composite: ShaderStage,
    screen: Gen3ScreenSettings,
}

impl ObjectDraw for ReachDraw {
    fn name(&self) -> &'static str {
        "Reach"
    }
    fn scene(&self) -> &Scene {
        &self.built.scene
    }
    fn visible(&self) -> VisibleSet {
        self.features.visible()
    }
    fn register(&self, cache: &mut ShaderCache) {
        self.built.register(cache);
    }
    fn bake(&self, frame: &ModelGpuFrame, size: [u32; 2]) {
        bake_cloth(self.built.cloth.as_ref(), frame);
        self.features.bake(&self.built, frame, size, &self.screen);
    }
    fn frame_desc(&self, frame: &ModelGpuFrame, size: [u32; 2]) -> FrameDesc {
        let mut desc = self.features.frame_at(self.composite.id(), frame.background, size);
        desc.shaders.push(self.composite.clone());
        desc
    }
    fn frame_passes(&self, frame: &ModelGpuFrame, size: [u32; 2]) -> Vec<(usize, Arc<dyn FramePass>)> {
        self.features.frame_passes(&self.frame_desc(frame, size))
    }
    fn bloom_sites(&self) -> &'static [BloomSite] {
        REACH_BLOOM
    }
    fn cloth(&self) -> Option<&ClothPatch> {
        self.built.cloth.as_ref()
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn notes(&self) -> &[String] {
        &self.built.notes
    }
}

/// Halo 4's object frame with its features (the self shadow, lights and
/// bloom `h4_object_scene` builds as the frame asks): the object, the screen
/// quad its composite draws on, and the features' instances.
struct H4Draw {
    built: H4ObjectScene,
}

impl ObjectDraw for H4Draw {
    fn name(&self) -> &'static str {
        "Halo 4"
    }
    fn scene(&self) -> &Scene {
        &self.built.scene
    }
    fn visible(&self) -> VisibleSet {
        self.built.visible()
    }
    fn register(&self, cache: &mut ShaderCache) {
        self.built.register(cache);
    }
    fn bake(&self, frame: &ModelGpuFrame, size: [u32; 2]) {
        bake_cloth(self.built.cloth.as_ref(), frame);
        self.built.bake(frame, size);
    }
    fn frame_desc(&self, frame: &ModelGpuFrame, _size: [u32; 2]) -> FrameDesc {
        self.built.frame_desc(frame.background)
    }
    fn frame_passes(&self, frame: &ModelGpuFrame, _size: [u32; 2]) -> Vec<(usize, Arc<dyn FramePass>)> {
        self.built.frame_passes(frame.background)
    }
    fn bloom_sites(&self) -> &'static [BloomSite] {
        H4_BLOOM
    }
    fn cloth(&self) -> Option<&ClothPatch> {
        self.built.cloth.as_ref()
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn notes(&self) -> &[String] {
        &self.built.notes
    }
}

/// Halo 2's object frame; its passes need no registering.
struct H2Draw {
    built: H2ObjectScene,
}

impl ObjectDraw for H2Draw {
    fn name(&self) -> &'static str {
        "Halo 2"
    }
    fn scene(&self) -> &Scene {
        &self.built.scene
    }
    fn visible(&self) -> VisibleSet {
        self.built.visible()
    }
    fn register(&self, _cache: &mut ShaderCache) {}
    fn bake(&self, frame: &ModelGpuFrame, size: [u32; 2]) {
        bake_cloth(self.built.cloth.as_ref(), frame);
        self.built.bake(frame, size);
    }
    fn frame_desc(&self, frame: &ModelGpuFrame, size: [u32; 2]) -> FrameDesc {
        self.built.frame_desc_sized(frame, size)
    }
    fn bloom_sites(&self) -> &'static [BloomSite] {
        H2_BLOOM
    }
    fn cloth(&self) -> Option<&ClothPatch> {
        self.built.cloth.as_ref()
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn notes(&self) -> &[String] {
        &self.built.notes
    }
}

/// Halo CE's object frame with what the object brings that moves
/// (`ce_object_scene_after`: its flags and sprite slots, stepped at each
/// bake by `bake_at`, their simulations carried from the previous scene).
struct CeDraw {
    built: CeObjectScene,
}

impl ObjectDraw for CeDraw {
    fn name(&self) -> &'static str {
        "Halo CE"
    }
    fn scene(&self) -> &Scene {
        &self.built.scene
    }
    fn visible(&self) -> VisibleSet {
        self.built.visible()
    }
    fn register(&self, cache: &mut ShaderCache) {
        self.built.register(cache);
    }
    fn bake(&self, frame: &ModelGpuFrame, size: [u32; 2]) {
        self.built.bake_at(frame, size);
    }
    fn frame_desc(&self, frame: &ModelGpuFrame, _size: [u32; 2]) -> FrameDesc {
        ce_object_frame(frame.background)
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn notes(&self) -> &[String] {
        &self.built.notes
    }
}

/// SW-2's plain look: the whole frame when no game shades the object.
struct PlainDraw {
    plain: PlainObjectScene,
}

impl ObjectDraw for PlainDraw {
    fn name(&self) -> &'static str {
        "plain"
    }
    fn scene(&self) -> &Scene {
        &self.plain.scene
    }
    fn visible(&self) -> VisibleSet {
        self.plain.visible()
    }
    fn register(&self, _cache: &mut ShaderCache) {}
    fn bake(&self, frame: &ModelGpuFrame, _size: [u32; 2]) {
        self.plain.bake(frame);
    }
    fn frame_desc(&self, frame: &ModelGpuFrame, _size: [u32; 2]) -> FrameDesc {
        plain_object_frame(frame)
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn notes(&self) -> &[String] {
        &self.plain.notes
    }
}

/// A game's object frame with the ground grid (when shown) laid under its
/// composite, as the GL preview laid it: GL drew the grid first, depth
/// tested and written, and the game's composite blended its picture over it
/// (premultiplied: what the accumulation's alpha leaves shows through). Here
/// the game's depth is laid first, so the grid is drawn just before the
/// composite (a [`FramePass`] over the plain scene), tested against the
/// object's depth without writing it (the composite reads that depth as
/// "drawn"), into the LDR the composite then blends over: the composite's
/// clear of the LDR to the background moves onto the grid's stage. So an
/// opaque part hides the lines behind it and a translucent one (a hologram,
/// which lays no depth) is drawn over them, not under them. A frame with no
/// such composite (Halo CE's, Halo 2's, which draw straight into the LDR)
/// has the grid drawn after its last stage, depth tested and written, as
/// the helpers drew it before.
struct GridUnder {
    game: Arc<dyn ObjectDraw>,
    plain: Arc<PlainObjectScene>,
    /// Where the last frame description put the grid: before stage `k`,
    /// clearing the LDR to the colour, or after the last stage (`None`
    /// colour), or nowhere (`None`: the grid hidden).
    place: Mutex<Option<(usize, Option<[f64; 4]>)>>,
}

/// Where the grid goes in a game's frame `desc`: before its composite (the
/// first stage after the first that clears the LDR's colour), taking that
/// clear; else after its last stage.
fn grid_place(desc: &FrameDesc) -> (usize, Option<[f64; 4]>) {
    desc.stages
        .iter()
        .enumerate()
        .skip(1)
        .find_map(|(at, stage)| {
            let colour = stage.clear.as_ref()?.color?;
            stage.targets.color.contains(&TargetRef::Ldr).then_some((at, Some(colour)))
        })
        .unwrap_or((desc.stages.len(), None))
}

/// The grid's stage under a composite (`clear` the LDR's background), or
/// after a frame (`None`).
fn grid_under_stage(clear: Option<[f64; 4]>) -> StageDesc {
    match clear {
        Some(colour) => StageDesc {
            clear: Some(ClearValues { color: Some(colour), depth: None, stencil: None }),
            depth_read_only: true,
            ..grid_stage()
        },
        None => grid_stage(),
    }
}

/// The grid drawn over the plain scene inside a game's frame ([`GridUnder`]).
struct GridPass {
    plain: Arc<PlainObjectScene>,
    clear: Option<[f64; 4]>,
}

impl FramePass for GridPass {
    fn encode(&self, cx: &mut FramePassCx<'_>) -> Result<(), String> {
        let desc = FrameDesc { targets: Vec::new(), stages: vec![grid_under_stage(self.clear)], shaders: Vec::new() };
        let stats = cx.run_scene(&desc, &self.plain.scene, &self.plain.visible());
        if stats.errors.is_empty() { Ok(()) } else { Err(format!("grid: {}", stats.errors.join("; "))) }
    }
}

impl ObjectDraw for GridUnder {
    fn name(&self) -> &'static str {
        self.game.name()
    }
    fn scene(&self) -> &Scene {
        self.game.scene()
    }
    fn visible(&self) -> VisibleSet {
        self.game.visible()
    }
    fn register(&self, cache: &mut ShaderCache) {
        self.game.register(cache);
    }
    fn bake(&self, frame: &ModelGpuFrame, size: [u32; 2]) {
        self.game.bake(frame, size);
        if frame.show_grid {
            self.plain.bake(frame);
        }
    }
    fn frame_desc(&self, frame: &ModelGpuFrame, size: [u32; 2]) -> FrameDesc {
        let mut desc = self.game.frame_desc(frame, size);
        let place = frame.show_grid.then(|| grid_place(&desc));
        if let Some((at, Some(_))) = place
            && let Some(clear) = desc.stages[at].clear.as_mut()
        {
            clear.color = None;
            if clear.depth.is_none() && clear.stencil.is_none() {
                desc.stages[at].clear = None;
            }
        }
        *self.place.lock().unwrap_or_else(PoisonError::into_inner) = place;
        desc
    }
    fn frame_passes(&self, frame: &ModelGpuFrame, size: [u32; 2]) -> Vec<(usize, Arc<dyn FramePass>)> {
        let mut passes = self.game.frame_passes(frame, size);
        // After the game's own passes at the same place (a stable sort).
        if let Some((at, clear)) = *self.place.lock().unwrap_or_else(PoisonError::into_inner) {
            passes.push((at, Arc::new(GridPass { plain: Arc::clone(&self.plain), clear })));
        }
        passes
    }
    fn bloom_sites(&self) -> &'static [BloomSite] {
        self.game.bloom_sites()
    }
    fn notes(&self) -> &[String] {
        self.game.notes()
    }
    fn cloth(&self) -> Option<&ClothPatch> {
        self.game.cloth()
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self.game.as_any()
    }
}

/// SW-2's helpers over a game's frame, on the plain scene:
/// `helper_stages` (the grid is [`GridUnder`]'s). Nothing here clears: it
/// draws over the game's LDR against its depth.
struct HelperDraw {
    plain: Arc<PlainObjectScene>,
    /// No helper draws: the draw is left out.
    stages_empty: bool,
}

impl HelperDraw {
    fn new(plain: Arc<PlainObjectScene>, frame: &ModelGpuFrame) -> Self {
        let stages_empty = Self::stages(frame).is_empty();
        Self { plain, stages_empty }
    }

    fn stages(frame: &ModelGpuFrame) -> Vec<StageDesc> {
        helper_stages(frame)
    }
}

impl ObjectDraw for HelperDraw {
    fn name(&self) -> &'static str {
        "helpers"
    }
    fn scene(&self) -> &Scene {
        &self.plain.scene
    }
    fn visible(&self) -> VisibleSet {
        self.plain.visible()
    }
    fn register(&self, _cache: &mut ShaderCache) {}
    fn bake(&self, frame: &ModelGpuFrame, _size: [u32; 2]) {
        self.plain.bake(frame);
    }
    fn frame_desc(&self, frame: &ModelGpuFrame, _size: [u32; 2]) -> FrameDesc {
        FrameDesc { targets: Vec::new(), stages: Self::stages(frame), shaders: Vec::new() }
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn notes(&self) -> &[String] {
        &self.plain.notes
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::data::model_preview_data;
    use crate::app::model_preview::frame::build_frame;
    use crate::app::model_preview::state::ModelPreviewState;
    use eframe::egui;

    /// Each game's preview goes to its own frame, as the GL preview's
    /// `Route::of`; a gen3 tag of a game with no route of its own (Campaign
    /// Evolved) or of no game to Halo 3's; anything else (Chimp's meshes) to
    /// the plain look.
    #[test]
    fn a_preview_routes_as_the_gl_preview_routes_it() {
        use blam_tags::game::Game;
        let route_of = |game: Option<GameId>, generation: Option<Game>| route(&LoadedRenderModel { game, generation, ..Default::default() });
        assert_eq!(route_of(Some(GameId::Halo3), Some(Game::Halo3)), ObjectRoute::Halo3);
        assert_eq!(route_of(Some(GameId::Halo3Odst), Some(Game::Halo3)), ObjectRoute::Halo3);
        assert_eq!(route_of(Some(GameId::HaloReach), Some(Game::Halo3)), ObjectRoute::Reach);
        assert_eq!(route_of(Some(GameId::Halo4), Some(Game::Halo3)), ObjectRoute::Halo4);
        assert_eq!(route_of(Some(GameId::HaloCe), Some(Game::Halo1)), ObjectRoute::HaloCe);
        assert_eq!(route_of(Some(GameId::Halo2), None), ObjectRoute::Halo2);
        assert_eq!(route_of(None, Some(Game::Halo3)), ObjectRoute::Halo3);
        assert_eq!(route_of(None, None), ObjectRoute::Plain);
        // Campaign Evolved's tags are gen3 files (`Game::of`: no classic
        // engine), so GL's `Route::of` falls through to the generation and
        // draws them as Halo 3's; a game of no route with no gen3 tag is plain.
        assert_eq!(route_of(Some(GameId::CampaignEvolved), Some(Game::Halo3)), ObjectRoute::Halo3);
        assert_eq!(route_of(Some(GameId::CampaignEvolved), None), ObjectRoute::Plain);
        assert_eq!(route_of(Some(GameId::CampaignEvolved), Some(Game::Halo1)), ObjectRoute::Plain);
        assert_eq!(route_of(None, Some(Game::Halo2)), ObjectRoute::Plain);
    }

    fn frame_of(state: &ModelPreviewState, time: f32) -> ModelGpuFrame {
        let data = model_preview_data("a.model".to_owned(), "a".to_owned(), LoadedRenderModel { game: Some(GameId::Halo3), ..Default::default() }, Vec::new());
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0));
        build_frame(&data, state, rect, time, [0.1, 0.2, 0.3], &[])
    }

    /// The camera, the time and the background only bake: the key is the
    /// same. What the builders read (the batches drawn, the look, Game
    /// Shaders, the source) changes it.
    #[test]
    fn only_what_the_builders_read_rebuilds() {
        let state = ModelPreviewState::default();
        let frame = frame_of(&state, 1.0);
        let key = scene_key(&frame, true);
        let turned = ModelPreviewState { yaw: state.yaw + 0.5, scale: state.scale * 2.0, ..ModelPreviewState::default() };
        let mut later = frame_of(&turned, 9.0);
        later.geometry_id = frame.geometry_id;
        later.mesh_id = frame.mesh_id;
        later.textures_id = frame.textures_id;
        later.background = [0.9, 0.9, 0.9];
        assert_eq!(scene_key(&later, true), key, "camera, time and background only bake");
        let mut fewer = frame.clone();
        fewer.visible_batches.push(7);
        assert_ne!(scene_key(&fewer, true), key, "another batch drawn rebuilds");
        let mut plain = frame.clone();
        plain.game_shaders = !plain.game_shaders;
        assert_ne!(scene_key(&plain, true), key, "Game Shaders rebuilds");
        assert_ne!(scene_key(&frame, false), key, "a source given or taken rebuilds");
        let mut wire = frame;
        wire.render_mode = ModelRenderMode::Wireframe;
        assert_ne!(scene_key(&wire, true), key, "another look rebuilds");
    }

    /// A game's passes draw only with Game Shaders on, the materials
    /// resolved and a textured look; a preview of no game never.
    #[test]
    fn game_passes_need_game_shaders_textures_and_a_textured_look() {
        let state = ModelPreviewState { game_shaders: true, render_mode: ModelRenderMode::Textured, ..Default::default() };
        let mut frame = frame_of(&state, 0.0);
        frame.textures = Some(Arc::new(Vec::new()));
        frame.game_shaders = true;
        frame.render_mode = ModelRenderMode::Textured;
        assert!(draws_game_passes(&frame));
        let mut off = frame.clone();
        off.game_shaders = false;
        assert!(!draws_game_passes(&off));
        let mut solid = frame.clone();
        solid.render_mode = ModelRenderMode::Solid;
        assert!(!draws_game_passes(&solid));
        let mut unresolved = frame.clone();
        unresolved.textures = None;
        assert!(!draws_game_passes(&unresolved));
        let mut chimp = frame;
        Arc::make_mut(&mut chimp.preview).game = None;
        assert!(!draws_game_passes(&chimp));
    }

    /// Reach's and Halo 4's scenes freeze the features their builders
    /// decide from the frame, so the key carries exactly those decisions
    /// (`ObjectFeatureSwitches::of_frame`, `H4ObjectFeatures::of`) and a
    /// change in them rebuilds; Halo 3 decides per frame and carries none,
    /// nor does a frame that draws no game passes.
    #[test]
    fn build_time_features_rebuild() {
        let state = ModelPreviewState { game_shaders: true, render_mode: ModelRenderMode::Textured, ..Default::default() };
        let mut frame = frame_of(&state, 0.0);
        frame.textures = Some(Arc::new(Vec::new()));
        frame.game_shaders = true;
        frame.render_mode = ModelRenderMode::Textured;
        let as_game = |frame: &ModelGpuFrame, game: GameId| {
            let mut frame = frame.clone();
            Arc::make_mut(&mut frame.preview).game = Some(game);
            frame
        };
        let reach = as_game(&frame, GameId::HaloReach);
        assert_eq!(feature_key(&reach), Some(FeatureKey::Reach(ObjectFeatureSwitches::of_frame(&reach))));
        let halo4 = as_game(&frame, GameId::Halo4);
        assert_eq!(feature_key(&halo4), Some(FeatureKey::Halo4(H4ObjectFeatures::of(&halo4))));
        assert_eq!(feature_key(&as_game(&frame, GameId::Halo3)), None, "Halo 3 decides per frame");
        let mut off = reach;
        off.game_shaders = false;
        assert_eq!(feature_key(&off), None, "no game passes, no features");
        for game in [GameId::HaloReach, GameId::Halo4] {
            let base = as_game(&frame, game);
            let key = scene_key(&base, true);
            let mut bloom = base.clone();
            bloom.bloom = !bloom.bloom;
            assert_ne!(feature_key(&bloom), feature_key(&base), "{game:?}: the bloom is a build-time feature");
            assert_ne!(scene_key(&bloom, true), key);
            let mut moved = base;
            moved.time += 3.0;
            assert_eq!(scene_key(&moved, true), key, "{game:?}: time alone does not rebuild");
        }
    }

    /// A stand-in game draw: an empty scene and `desc` as its frame.
    struct FakeGame(FrameDesc, Scene);

    impl ObjectDraw for FakeGame {
        fn name(&self) -> &'static str {
            "fake"
        }
        fn scene(&self) -> &Scene {
            &self.1
        }
        fn visible(&self) -> VisibleSet {
            VisibleSet::default()
        }
        fn register(&self, _cache: &mut ShaderCache) {}
        fn bake(&self, _frame: &ModelGpuFrame, _size: [u32; 2]) {}
        fn frame_desc(&self, _frame: &ModelGpuFrame, _size: [u32; 2]) -> FrameDesc {
            self.0.clone()
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
        fn notes(&self) -> &[String] {
            &[]
        }
    }

    /// OBJ-FX: the grid goes under a game's composite (Halo 4's: the stage
    /// after the first that clears the LDR's colour), taking the composite's
    /// clear to the background, so the composite blends the picture over
    /// it; the pass is depth tested without writing the depth the composite
    /// reads. Controls: with the grid hidden the game's frame is untouched
    /// and no pass is added; a frame with no composite (Halo CE's, which
    /// draws straight into the LDR) has the grid after its last stage, depth
    /// written, clearing nothing.
    #[test]
    fn the_grid_goes_under_the_games_composite() {
        use crate::app::model_preview::next::games::halo4::object_frame::h4_object_frame;
        use crate::app::model_preview::next::games::halo_ce::object_frame::ce_object_frame;
        let state = ModelPreviewState { show_grid: true, ..ModelPreviewState::default() };
        let frame = frame_of(&state, 1.0);
        let wrap = |desc: FrameDesc| GridUnder { game: Arc::new(FakeGame(desc, Scene::default())), plain: Arc::new(plain_object_scene(&frame)), place: Mutex::new(None) };
        let background = [0.1, 0.2, 0.3];
        let h4 = h4_object_frame(background);
        let composite = h4.stages.iter().position(|stage| stage.name == "composite").expect("a composite");
        let under = wrap(h4.clone());
        let desc = under.frame_desc(&frame, [64, 64]);
        assert_eq!(desc.stages.len(), h4.stages.len(), "no stage is added to the game's frame");
        assert!(desc.stages[composite].clear.is_none(), "the composite no longer clears the LDR");
        let passes = under.frame_passes(&frame, [64, 64]);
        assert_eq!(passes.iter().map(|(at, _)| *at).collect::<Vec<_>>(), [composite], "the grid just before the composite");
        assert_eq!(*under.place.lock().unwrap(), Some((composite, h4.stages[composite].clear.as_ref().and_then(|clear| clear.color))), "the composite's clear moves onto the grid");
        let stage = grid_under_stage(Some([0.0, 0.0, 0.0, 1.0]));
        assert!(stage.depth_read_only, "the grid tests the object's depth without writing it");
        assert_eq!(stage.targets.color, [TargetRef::Ldr]);
        // Control: the grid hidden.
        let hidden = frame_of(&ModelPreviewState { show_grid: false, ..ModelPreviewState::default() }, 1.0);
        let untouched = wrap(h4.clone());
        let desc = untouched.frame_desc(&hidden, [64, 64]);
        assert_eq!(desc.stages[composite].clear.as_ref().and_then(|clear| clear.color), h4.stages[composite].clear.as_ref().and_then(|clear| clear.color), "control: no grid, the composite clears");
        assert!(untouched.frame_passes(&hidden, [64, 64]).is_empty(), "control: no grid, no pass");
        // Control: no composite.
        let ce = ce_object_frame(background);
        let after = wrap(ce.clone());
        let desc = after.frame_desc(&frame, [64, 64]);
        assert_eq!(desc.stages.iter().map(|stage| stage.clear.as_ref().and_then(|clear| clear.color)).collect::<Vec<_>>(), ce.stages.iter().map(|stage| stage.clear.as_ref().and_then(|clear| clear.color)).collect::<Vec<_>>(), "control: Halo CE's clears are kept");
        assert_eq!(after.frame_passes(&frame, [64, 64]).iter().map(|(at, _)| *at).collect::<Vec<_>>(), [ce.stages.len()], "control: after Halo CE's last stage");
        assert!(!grid_under_stage(None).depth_read_only && grid_under_stage(None).clear.is_none(), "control: after a frame the grid writes depth and clears nothing");
    }
}
