//! Reach rain on the wgpu renderer (FX-R): the drops of `render_rain`
//! (frame stage 14, `c_player_view::render_rain` X `0x8272EB40`, M's scope
//! `0x140836D70` → `render_rain_particles` M `0x14087F550`).
//!
//! What draws is chosen by the engine side (`blam_sim::effects::rain_reach`:
//! the weather palette and dumplings, the occlusion map, the drops' cube);
//! this module is the draw.
//!
//! - **The draw** (`render_drop_particles` M `0x14087F410`): explicit shader
//!   120 (`shaders\weather\render_rain_particles.hlsl_include`, `default`),
//!   the drop texture at stage 0, blend `alpha blend + 4` (5, premultiplied,
//!   with the definition's `alpha blend` flag; 4, double multiply, without),
//!   depth tested and not written, colour written without alpha (mask 7),
//!   both faces, 16384 instances of a 4-vertex strip.
//! - **The vertex stage**, ported to the processor ([`drop_corners`]): a drop
//!   is a quad along its motion (`position_to_previous_position` is a pure
//!   offset by `velocity × dt` under a still camera, so the motion is the
//!   velocity), turned to face the eye, `size` across and `size × aspect`
//!   long, aspect `min(max(speed / size, 1), max aspect)`; its alpha
//!   `alive / max(min aspect, aspect) × saturate(distance / near fade − 1) ×
//!   0.5`; texture coordinates the strip's corner swapped (`texcoord.yx`).
//! - **The pixel stage** (premultiplied form): `texture × (tint × intensity
//!   × alpha scale × exposure, alpha scale) × alpha`, then rgb × a. That is
//!   the particle program's diffuse albedo in its premultiplied blend with the
//!   corner colour `(tint × intensity × exposure, alpha scale × alpha)`, so
//!   the drops draw through [`ParticleMaterial`] (wrapped to write colour
//!   only). `exposure` is the frame's `g_exposure.x` at the camera effects'
//!   stops (`get_current_exposure` read as the value the frame's other draws
//!   scale by `[inferred]`).
//!
//! Not drawn (named in [`ReachRainLayer::notes`]): the double-multiply form
//! (a definition without `alpha blend`: its `lerp(0.5, rgb, a) / 32` against
//! the 360's high-quality blend target is not ported); splashes and splash
//! ripples (they come from the depth and normals of earlier frames); the rain
//! sheet (absent from MCC's frame); rain light volumes; wetness. The drops
//! meet the scene through the depth test only (the game also kills a drop
//! that touches the depth within half the collision range).

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use blam_sim::effects::rain_reach::{
    DROP_ALPHA_SCALE, DROP_COUNT, DROP_TEXTURE_SIZE, RainOccluder, RainOcclusion, RainParameters, STILL_FRAME_SECONDS, drop_alive_still, drop_cube, drop_world, rain_center,
    still_virtual_state, virtual_offset,
};

use super::layer::{add_part, placeholder_mesh};
use super::material::{CornerFeed, MaterialFeed, ParticleMaterial};
use super::shader::pack_corners;
use blam_sim::render::render_view::view_frame_of;
use blam_sim::bitmaps::bitmap_images::Image;
use blam_sim::render::render_view::ViewFrame;
use crate::app::model_preview::gen3::materials::read_gen3_bitmap;
use blam_sim::render::render_exposure::stops_exposure;
use blam_sim::render::render_blend::Gen3Blend;
use crate::app::model_preview::load::TagReader;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_sim::render::render_view::View;
use blam_render::rasterizer::ShaderId;
use blam_sim::math::bounds::Aabb;
use blam_render::render_methods::render_method_submit::DrawContext;
use blam_render::render_methods::render_method_submit::MaterialEntry;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render_methods::render_method_submit::SortLayer;
use blam_render::render_methods::render_method_submit::StorageData;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_render::render_methods::render_method_submit::MaterialId;
use blam_render::render_methods::render_method_submit::MaterialPasses;
use blam_render::render_methods::render_method_submit::PassRef;
use blam_render::render::render_scene::Scene;
use blam_render::render_methods::render_method_submit::VertexKind;
use blam_sim::effects::particles::ParticleCorner;
use blam_sim::effects::particles::SpriteShader;
use blam_tags::bitmap::SamplerKind;
use blam_sim::math::real_math::cross;
use blam_sim::math::real_math::length;

/// What the layer never draws, whatever the rain (module doc).
pub const NOT_DRAWN: &str = "rain: splashes and ripples (from earlier frames' depth and normals), the rain sheet (absent from MCC's frame), light volumes and wetness are not drawn";

/// The drop vertex stage (`render_rain_particles.hlsl` `default_vs`) for a
/// drop at `world` with `alive` (the state's `y`), seen from `eye`, moving
/// `motion` a frame: its quad as two triangles appended to `out`, each
/// corner coloured `(tint × exposure, alpha scale × alpha)` (module doc).
/// `false` where the drop draws nothing (alpha 0 or less: the shader's NaN
/// position; or no motion or no side to face).
pub(in crate::app::model_preview) fn drop_corners(world: [f32; 3], alive: f32, eye: [f32; 3], motion: [f32; 3], p: &RainParameters, exposure: f32, out: &mut Vec<ParticleCorner>) -> bool {
    let speed = length(motion);
    let to_eye = [world[0] - eye[0], world[1] - eye[1], world[2] - eye[2]];
    let distance = length(to_eye);
    if speed <= 0.0 || distance <= 0.0 || p.size <= 0.0 {
        return false;
    }
    let along = motion.map(|c| c / speed);
    let side = cross(along, to_eye.map(|c| c / distance));
    let side_length = length(side);
    if side_length <= 1.0e-12 {
        return false;
    }
    let side = side.map(|c| c / side_length);
    let aspect = (speed / p.size).max(1.0).min(p.max_aspect);
    let mut alpha = alive / p.min_aspect.max(aspect);
    alpha *= (distance / p.drop_near_fade.max(1.0e-4) - 1.0).clamp(0.0, 1.0);
    if alpha <= 0.0 || !alpha.is_finite() {
        return false;
    }
    let fade = alpha * DROP_ALPHA_SCALE;
    let color = [p.tint[0] * exposure, p.tint[1] * exposure, p.tint[2] * exposure, p.alpha_scale * fade];
    let corner = |q: [f32; 2]| {
        let local = [(q[0] * p.size - 0.5 * p.size) * aspect, q[1] * p.size - 0.5 * p.size];
        let place = std::array::from_fn(|k| world[k] + local[0] * along[k] + local[1] * side[k]);
        let uv = [q[1], q[0]];
        ParticleCorner { place, sprite: uv, next_sprite: uv, billboard: uv, color, ..ParticleCorner::default() }
    };
    // DX11's `generate_quad_point_2d` order, a 4-vertex strip.
    let quad = [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0]].map(corner);
    for k in [0, 1, 2, 2, 1, 3] {
        out.push(quad[k]);
    }
    true
}

/// The drops' noise: `initialize_rain_particles.hlsl` stores texel `(u, v)`'s
/// `x` of the weather globals' first global texture as drop `(u, v)`'s cube
/// height (point sampled, clamped).
pub(in crate::app::model_preview) fn rain_noise(reader: &TagReader, path: &str) -> Result<Vec<f32>, String> {
    let (image, _, _) = read_gen3_bitmap(reader, path, 0, SamplerKind::Texture2D).ok_or_else(|| format!("{path}: did not decode"))?;
    let Image::Flat(flat) = &*image else {
        return Err(format!("{path}: not a 2D bitmap"));
    };
    if flat.width == 0 || flat.height == 0 {
        return Err(format!("{path}: empty"));
    }
    Ok((0..DROP_COUNT)
        .map(|i| {
            let (u, v) = ((i % DROP_TEXTURE_SIZE).min(flat.width - 1), (i / DROP_TEXTURE_SIZE).min(flat.height - 1));
            flat.rgba.get((v * flat.width + u) * 4).map_or(0.0, |&r| f32::from(r) / 255.0)
        })
        .collect())
}

/// The last view's corners with the exposure bits they were made at, and
/// the storage they filled.
type RainCache = (Option<(View, u32)>, Option<StorageData>);

/// The drops' corners per view: each view's drop cube, occlusion map and
/// live drops (the engine side's still), kept while the view holds.
pub struct RainFeed {
    params: RainParameters,
    noise: Vec<f32>,
    occluders: Arc<[RainOccluder]>,
    /// The virtual offset state, from the load camera.
    state: [f32; 3],
    /// `g_exposure.x` at the view's stops (`f32` bits), set per view
    /// ([`Self::set_exposure_stops`]).
    exposure: AtomicU32,
    /// The last view's corners, with the exposure (bits) they were made at.
    cache: Mutex<RainCache>,
}

impl RainFeed {
    /// The drops' colour exposure from the next view on: `g_exposure.x` at
    /// `stops` (the level's camera effects for the view's cluster).
    pub fn set_exposure_stops(&self, stops: f32) {
        self.exposure.store(stops_exposure(stops)[0].to_bits(), Ordering::Relaxed);
    }

    /// The drops' colour exposure (`g_exposure.x`).
    pub fn exposure(&self) -> f32 {
        f32::from_bits(self.exposure.load(Ordering::Relaxed))
    }

    /// The live drops' quads seen from `view`.
    pub(in crate::app::model_preview) fn corners_for(&self, view: &ViewFrame) -> Vec<ParticleCorner> {
        let p = &self.params;
        let density = p.density;
        let center = rain_center(view.eye, view.forward, density);
        let offset = virtual_offset(self.state, center, density);
        let mut occlusion = RainOcclusion::cleared(view.eye, p.occlusion_size);
        occlusion.rasterize(&self.occluders);
        let velocity = p.velocity();
        let cube_velocity = velocity.map(|c| c / density);
        // `rain_sample_and_update`: a motion under 0.01 wu a frame is
        // replaced by the camera's up × −0.01.
        let mut motion = velocity.map(|c| c * STILL_FRAME_SECONDS);
        if length(motion) < 0.01 {
            motion = view.up.map(|c| c * -0.01);
        }
        let mut out = Vec::new();
        for (index, &noise) in self.noise.iter().enumerate() {
            let cube = drop_cube(index, noise, offset);
            if drop_alive_still(cube, cube_velocity, center, density, &occlusion) {
                drop_corners(drop_world(cube, center, density), 1.0, view.eye, motion, p, self.exposure(), &mut out);
            }
        }
        out
    }
}

impl CornerFeed for RainFeed {
    fn corners(&self, part: usize, view: &View) -> StorageData {
        let _ = part;
        let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        let key = (*view, self.exposure.load(Ordering::Relaxed));
        if cache.0 != Some(key) || cache.1.is_none() {
            let corners = self.corners_for(&view_frame_of(view));
            *cache = (Some(key), Some(StorageData::new(Arc::from(pack_corners(&corners)))));
        }
        cache.1.clone().unwrap_or_else(|| StorageData::new(Arc::from(Vec::new())))
    }
}

/// The drops' material: the particle program's, writing colour only (the
/// game's `set_color_write_enable(0, 7)`).
pub struct RainDropMaterial {
    inner: ParticleMaterial,
}

impl MaterialPasses for RainDropMaterial {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let mut pass = self.inner.pass(entry, vertex)?;
        pass.state.write_mask = [wgpu::ColorWrites::COLOR.bits() as u8; 4];
        Some(pass)
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        self.inner.textures(entry)
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        self.inner.draw_uniforms(entry, draw)
    }

    fn draw_storage(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<StorageData> {
        self.inner.draw_storage(entry, draw)
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        self.inner.stage(id)
    }

    fn sort_layer(&self) -> SortLayer {
        self.inner.sort_layer()
    }

    fn sort_offset(&self) -> f32 {
        self.inner.sort_offset()
    }
}

/// Reach's rain for a level: one drawable of the drops, tagged as the
/// particles are (drawn by `particle_stage` at the frame's stage 14).
pub struct ReachRainLayer {
    /// The rain the load camera sees.
    pub params: RainParameters,
    pub feed: Option<Arc<RainFeed>>,
    instances: Vec<u32>,
    /// What was left out, and why.
    pub notes: Vec<String>,
}

impl ReachRainLayer {
    /// The rain `params` (the engine side's sample at the load camera) as a
    /// material, placeholder mesh and instance in `scene`: the drop texture
    /// and noise read through `reader` (`noise`: the weather globals' first
    /// global texture), the occlusion map drawn from `occluders` per view,
    /// the exposure at the camera effects' `stops`. Nothing where it does not
    /// rain, or in a form not ported (module doc).
    pub(in crate::app::model_preview) fn build(
        reader: &TagReader,
        params: RainParameters,
        noise: Option<&str>,
        occluders: Arc<[RainOccluder]>,
        camera: &View,
        stops: f32,
        scene: &mut Scene,
    ) -> Self {
        let mut layer = Self { params, feed: None, instances: Vec::new(), notes: vec![NOT_DRAWN.to_owned()] };
        let p = &layer.params;
        if !p.raining() {
            layer.notes.push("rain: none at this camera (no palette entry, scripted weight or dumpling gives any)".to_owned());
            return layer;
        }
        if !p.alpha_blend {
            layer.notes.push("rain: the double-multiply drops (no `alpha blend` flag) are not ported".to_owned());
            return layer;
        }
        let Some(texture) = p.drop_texture.as_ref() else {
            layer.notes.push("rain: no drop texture".to_owned());
            return layer;
        };
        let Some(image) = read_gen3_bitmap(reader, &texture.path, 0, SamplerKind::Texture2D) else {
            layer.notes.push(format!("rain: {} did not decode", texture.path));
            return layer;
        };
        let noise = match noise.ok_or_else(|| "the weather globals name no noise".to_owned()).and_then(|path| rain_noise(reader, path)) {
            Ok(noise) => noise,
            Err(why) => {
                layer.notes.push(format!("rain: {why}"));
                return layer;
            }
        };
        let look = SpriteShader { base_map: Some(image), samplers: [None; 4], ..SpriteShader::plain(Gen3Blend::PreMultiplied) };
        let frame = view_frame_of(camera);
        let state = still_virtual_state(frame.eye, frame.forward, p.density, p.velocity(), STILL_FRAME_SECONDS);
        let feed = Arc::new(RainFeed { params: p.clone(), noise, occluders, state, exposure: AtomicU32::new(stops_exposure(stops)[0].to_bits()), cache: Mutex::new((None, None)) });
        let fed = MaterialFeed { feed: Arc::clone(&feed) as Arc<dyn CornerFeed>, part: 0, sort_offset: 0.0 };
        let inner = ParticleMaterial::new(Arc::new(look), [[0.0; 4]; 10], stops, None, fed);
        scene.materials.push(MaterialEntry { passes: Arc::new(RainDropMaterial { inner }) });
        let material = MaterialId(scene.materials.len() as u32 - 1);
        let half = p.density;
        let reach = Aabb { min: frame.eye.map(|c| c - half), max: frame.eye.map(|c| c + half) };
        layer.instances.push(add_part(scene, placeholder_mesh((DROP_COUNT * 6) as u32, material, frame.eye, reach), None));
        layer.feed = Some(feed);
        layer
    }

    /// The layer's instances, for a frame's visible set (the rain follows
    /// the camera: add them after the cull).
    pub fn instances(&self) -> Vec<(u32, f32)> {
        self.instances.iter().map(|&instance| (instance, 1.0)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::next::effects::shader::PARTICLE_ENTRY;

    fn params() -> RainParameters {
        RainParameters {
            amount: 1.0,
            alpha_blend: true,
            density: 20.0,
            direction: [0.0, 0.0, -1.0],
            fall_speed: 10.0,
            size: 0.015,
            max_aspect: 30.0,
            min_aspect: 0.0,
            tint: [0.2, 0.2, 0.25],
            alpha_scale: 1.0,
            drop_near_fade: 0.4,
            occlusion_size: 40.6,
            ..RainParameters::default()
        }
    }

    /// A drop is a quad `size × aspect` long along its motion and `size`
    /// across, facing the eye, its texture turned (`texcoord.yx`), its alpha
    /// over the aspect and the near fade; inside the near fade it draws
    /// nothing (the control).
    #[test]
    fn drops_streak_along_their_motion() {
        let p = params();
        let motion = [0.0, 0.0, -10.0 * STILL_FRAME_SECONDS];
        let mut out = Vec::new();
        assert!(drop_corners([0.0; 3], 1.0, [0.0, -10.0, 0.0], motion, &p, 2.0, &mut out));
        assert_eq!(out.len(), 6);
        let aspect = (10.0 * STILL_FRAME_SECONDS / p.size).min(p.max_aspect);
        let span = |k: usize| out.iter().map(|c| c.place[k]).fold(f32::MIN, f32::max) - out.iter().map(|c| c.place[k]).fold(f32::MAX, f32::min);
        assert!((span(2) - p.size * aspect).abs() < 1e-5, "long along the fall: {}", span(2));
        assert!((span(0) - p.size).abs() < 1e-5, "across, facing the eye: {}", span(0));
        assert!(span(1).abs() < 1e-6, "no depth toward the eye");
        // Strip corner 1 is q = (1, 0): its texture coordinate is (0, 1).
        assert_eq!(out[1].sprite, [0.0, 1.0]);
        let alpha = 1.0 / aspect * DROP_ALPHA_SCALE;
        assert!((out[0].color[3] - p.alpha_scale * alpha).abs() < 1e-6);
        assert!((out[0].color[0] - 0.4).abs() < 1e-6, "tint × exposure");
        let mut near = Vec::new();
        assert!(!drop_corners([0.0; 3], 1.0, [0.0, -0.3, 0.0], motion, &p, 2.0, &mut near), "inside the near fade: nothing");
        assert!(near.is_empty());
        assert!(!drop_corners([0.0; 3], 0.0, [0.0, -10.0, 0.0], motion, &p, 2.0, &mut near), "a dead drop: nothing");
    }

    struct NoCorners;
    impl CornerFeed for NoCorners {
        fn corners(&self, _: usize, _: &View) -> StorageData {
            StorageData::new(Arc::from(Vec::new()))
        }
    }

    /// The drops write colour only, premultiplied; the particle material
    /// under it writes alpha too (the control).
    #[test]
    fn the_drop_material_writes_colour_only() {
        let look = Arc::new(SpriteShader::plain(Gen3Blend::PreMultiplied));
        let make = || ParticleMaterial::new(Arc::clone(&look), [[0.0; 4]; 10], 0.0, None, MaterialFeed { feed: Arc::new(NoCorners), part: 0, sort_offset: 0.0 });
        let rain = RainDropMaterial { inner: make() };
        let ours = rain.pass(PARTICLE_ENTRY, VertexKind::World).expect("a pass");
        let theirs = make().pass(PARTICLE_ENTRY, VertexKind::World).expect("a pass");
        assert_eq!(ours.state.write_mask, [wgpu::ColorWrites::COLOR.bits() as u8; 4]);
        assert_eq!(theirs.state.write_mask, [wgpu::ColorWrites::ALL.bits() as u8; 4]);
        assert!(!ours.state.depth_write);
    }

    fn feed(occluders: Vec<RainOccluder>) -> RainFeed {
        let p = params();
        let noise = (0..DROP_COUNT).map(|i| ((i * 37) % 256) as f32 / 256.0).collect();
        let state = still_virtual_state([0.0; 3], [1.0, 0.0, 0.0], p.density, p.velocity(), STILL_FRAME_SECONDS);
        RainFeed { params: p, noise, occluders: Arc::from(occluders), state, exposure: AtomicU32::new(1.0f32.to_bits()), cache: Mutex::new((None, None)) }
    }

    /// In the open the drops draw around the camera; under a roof 50 wu up
    /// that covers the occlusion square every drop is dead (the must-fail
    /// control of the level gate below).
    #[test]
    fn a_roof_keeps_every_drop_out() {
        let view = ViewFrame { eye: [0.0; 3], forward: [1.0, 0.0, 0.0], right: [0.0, -1.0, 0.0], up: [0.0, 0.0, 1.0] };
        let open = feed(Vec::new()).corners_for(&view);
        println!("open: {} drops drawn", open.len() / 6);
        assert!(open.len() > 600, "drops in the open");
        let roof = roof_over([0.0; 3], 100.0);
        assert!(feed(vec![roof]).corners_for(&view).is_empty(), "under the roof: none");
    }

    /// Per view: the drops' colour takes the exposure set for the view
    /// (`g_exposure.x` at its stops); the control: the colour at the first
    /// exposure differs. The feed starts at `g_exposure.x` 1, which is 3
    /// stops (`2^3 / HDR_TARGET_DARK`), so the view's stops must not be 3.
    #[test]
    fn the_drops_take_the_views_exposure() {
        const STOPS: f32 = 1.0;
        let view = ViewFrame { eye: [0.0; 3], forward: [1.0, 0.0, 0.0], right: [0.0, -1.0, 0.0], up: [0.0, 0.0, 1.0] };
        let rain = feed(Vec::new());
        let first = rain.exposure();
        let before = rain.corners_for(&view);
        rain.set_exposure_stops(STOPS);
        let second = stops_exposure(STOPS)[0];
        assert_eq!(rain.exposure(), second);
        assert!((first - second).abs() > 1e-3, "the two exposures differ ({first} vs {second})");
        let after = rain.corners_for(&view);
        assert!(!before.is_empty() && before.len() == after.len());
        let ratio = after[0].color[0] / before[0].color[0];
        assert!((ratio - second / first).abs() < 1e-4, "exposure {first} → {second}: ratio {ratio}");
        assert_ne!(before[0].color, after[0].color, "control: the first exposure's colour");
    }

    /// Two triangles `half` wu about `camera`'s xy, 50 wu above it.
    fn roof_over(camera: [f32; 3], half: f32) -> RainOccluder {
        let z = camera[2] + 50.0;
        let (x0, x1, y0, y1) = (camera[0] - half, camera[0] + half, camera[1] - half, camera[1] + half);
        RainOccluder { center: [camera[0], camera[1], z], radius: half * 1.5, triangles: vec![[[x0, y0, z], [x1, y0, z], [x1, y1, z]], [[x0, y0, z], [x1, y1, z], [x0, y1, z]]] }
    }

    /// **Kit + GPU gate**: m30 rains at load (palette entry 0
    /// `m30_light_rain`): from the starting camera (and, should its view hold
    /// no drop in front of the scene, from turned and lowered cameras) the
    /// rain stage with the drops in the visible set changes the picture.
    /// Controls that must disagree: the drops left out of the visible set
    /// change nothing; the drops under a roof over the occlusion square draw
    /// nothing; m10's rain at load (entry 0 `off`) builds no drawable.
    #[test]
    fn m30_rain_changes_the_level_picture() {
        use blam_sim::effects::rain_reach::{rain_occluders_load, reach_weather_load, reach_weather_load_path};
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_level_assembly_reach::reach_level_assembly;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_tags::game::GameId;
        use blam_render::cache::Budget;
        use blam_render::cache::ResourceCaches;
        use crate::app::model_preview::next::effects::layer::particle_stage;
        use crate::app::model_preview::next::games::halo3::level_frame::LevelSource;
        use crate::app::model_preview::next::games::reach::level_frame::ReachSlot;
        use blam_render::rasterizer::Gpu;
        use blam_render::rasterizer::SceneTargets;
        use blam_render::harness::shot::shoot_into;
        use crate::app::model_preview::next::level::reach_compose::build_reach_level_scene;
        use crate::app::model_preview::next::level::scene_build::starting_camera;
        use blam_render::render::render_visibility::VisibleSet;
        use blam_render::render::render_stages::TargetRef;
        use blam_render::render::run_frame;
        const SIZE: [u32; 2] = [640, 360];
        let tags = crate::core::test_kits::kit_tags(GameId::HaloReach);
        let file = tags.join("levels/solo/m30/m30.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_HREK", &file);
            return;
        }
        let source = LevelSource { tags_root: tags, game: GameId::HaloReach, definitions_root: crate::core::bundled::locate_definitions_root(), kit_root: None };
        let provider = crate::core::source::store::loose_tags(&source.tags_root, source.game, &source.definitions_root);
        let reader = TagReader::new(&source.tag_source());
        let mut warnings = Vec::new();

        // The control level: m10 at load does not rain.
        let m10_weather = reach_weather_load_path(&provider, "levels\\solo\\m10\\m10", &mut warnings);
        let mut empty = Scene::default();
        let none = ReachRainLayer::build(&reader, m10_weather.sample([0.0; 3]), m10_weather.noise.as_ref().map(|n| n.path.as_str()), Arc::from(Vec::new()), &View::default(), 0.0, &mut empty);
        println!("m10: notes {:?}", none.notes);
        assert!(none.instances().is_empty(), "m10 at load: no rain drawable");

        let level = level_load(&provider, "levels\\solo\\m30\\m30", None, &CreationOptions::default()).expect("m30 loads");
        let assembly = reach_level_assembly(&level, &provider);
        let mut scene = build_reach_level_scene(&level, &source, &assembly);
        let weather = reach_weather_load(&provider, &level, &mut warnings);
        let occluders: Arc<[RainOccluder]> = Arc::from(rain_occluders_load(&provider, &level, &mut warnings));
        println!("m30: {} rain blockers, warnings {warnings:?}", occluders.len());
        let start = starting_camera(&scene.scene);
        let start_view = start.view(SIZE);
        let params = weather.sample(start_view.position);
        println!("m30: amount {}, density {}, occlusion {}, alpha blend {}", params.amount, params.density, params.occlusion_size, params.alpha_blend);
        assert!(params.raining(), "m30 rains at load");
        let noise = weather.noise.as_ref().map(|n| n.path.clone());
        let stops = scene.reach.as_ref().map_or(0.0, |part| part.camera_fx.stops());
        let rain = ReachRainLayer::build(&reader, params.clone(), noise.as_deref(), Arc::clone(&occluders), &start_view, stops, &mut scene.scene);
        let roofed = {
            let p = params;
            // Wide enough for the cameras 30 wu off too.
            let roof = roof_over(start_view.position, p.occlusion_size + 40.0);
            ReachRainLayer::build(&reader, p, noise.as_deref(), Arc::from(vec![roof]), &start_view, stops, &mut scene.scene)
        };
        println!("m30 rain notes {:?}", rain.notes);
        assert_eq!(rain.instances().len(), 1, "one drop drawable");
        let part = scene.reach.as_mut().expect("a Reach part");
        part.stages.push((ReachSlot::Particles, particle_stage(TargetRef::Hdr, TargetRef::Depth)));
        let frame = part.frame();

        let Ok(gpu) = Gpu::windowless() else {
            eprintln!("m30 rain: skip the frame: no wgpu adapter");
            return;
        };
        let mut caches = ResourceCaches::new(&gpu, Budget { limit_bytes: u64::MAX });
        let mut draw = |visible: &VisibleSet, view: &View| -> Vec<u8> {
            let targets = SceneTargets::new(&gpu, SIZE);
            let mut last = None;
            for _ in 0..40 {
                let shot = shoot_into(&gpu, &targets, |encoder| run_frame(&gpu, &frame, &scene.scene, visible, &mut caches, view, encoder, &targets));
                let settled = shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0;
                assert!(shot.stats.errors.is_empty(), "{:?}", shot.stats.errors);
                last = Some(shot.ldr);
                if settled {
                    break;
                }
                caches.pipelines.wait_idle();
            }
            last.expect("a round")
        };
        let differing = |a: &[u8], b: &[u8]| a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0.iter()).filter(|(x, y)| x[..3] != y[..3]).count();
        // The starting camera, turned and lowered; then the same from 30 wu
        // off each way (the start may stand under one of m30's rain blockers).
        let mut cameras = Vec::new();
        for (dx, dy) in [(0.0, 0.0), (30.0, 0.0), (-30.0, 0.0), (0.0, 30.0), (0.0, -30.0)] {
            let mut position = start.position;
            position.x += dx;
            position.y += dy;
            for (yaw, pitch) in [(0.0, start.pitch), (1.57, 0.0), (std::f32::consts::PI, 0.0), (-1.57, 0.0), (0.0, -0.5)] {
                cameras.push(blam_sim::camera::flying_camera::FlyingCamera { position, yaw: start.yaw + yaw, pitch, ..start });
            }
        }
        let mut changed_best = 0;
        for camera in &cameras {
            let mut state = blam_sim::visibility::visibility_collection::CameraClusterState::default();
            let culled = crate::app::model_preview::next::level::debug_frame::visible_level(&level, &scene, camera, SIZE, true, &mut state).visible;
            let view = camera.view(SIZE);
            // The cull may hold the drop drawables (their box is about the
            // starting camera): the bare set leaves both out.
            let ours: Vec<u32> = rain.instances().iter().chain(&roofed.instances()).map(|&(i, _)| i).collect();
            let base: Vec<(u32, f32)> = culled.instances.iter().copied().filter(|(i, _)| !ours.contains(i)).collect();
            let with_set = |extra: &[(u32, f32)]| VisibleSet { instances: base.iter().copied().chain(extra.iter().copied()).collect(), objects: culled.objects.clone() };
            let bare = draw(&with_set(&[]), &view);
            let again = draw(&with_set(&[]), &view);
            let wet = draw(&with_set(&rain.instances()), &view);
            let covered = draw(&with_set(&roofed.instances()), &view);
            let drops = rain.feed.as_ref().map_or(0, |f| f.corners_for(&view_frame_of(&view)).len() / 6);
            let changed = differing(&bare, &wet);
            println!(
                "camera yaw {:.2} pitch {:.2}: {drops} drops, {changed} px change with the rain, {} px with it roofed, {} px between two bare frames",
                camera.yaw,
                camera.pitch,
                differing(&bare, &covered),
                differing(&bare, &again)
            );
            assert_eq!(differing(&bare, &again), 0, "the bare frame repeats");
            assert_eq!(differing(&bare, &covered), 0, "control: the roofed rain draws nothing");
            if let Ok(dir) = std::env::var("BABOON_APP_SHOTS") {
                let path = std::path::Path::new(&dir).join(format!("level_reach_m30_rain_{:.0}.png", camera.yaw * 100.0));
                if let Some(image) = image::RgbaImage::from_raw(SIZE[0], SIZE[1], wet) {
                    let _ = image.save(&path);
                }
            }
            changed_best = changed_best.max(changed);
            if changed > 0 {
                break;
            }
        }
        assert!(changed_best > 0, "the rain changes the picture from at least one camera");
    }
}
