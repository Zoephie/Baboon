//! Halo 3's (and ODST's) object light volumes on the wgpu renderer (OF-H3):
//! the GL preview's `SpritePass::draw_volume` (`gen3/sprites.rs`), each of
//! the object's `gen3.light_volumes` a row of camera-facing profiles
//! (`c_light_volume_gpu::render`, worked on the CPU by the GL preview's own
//! `Gen3LightVolumeAt::quads`), drawn through the GL preview's sprite
//! program, whose wgpu twin is the shared sprite quads
//! ([`super::super::halo_ce::sprite_quads`]).
//!
//! - **What draws.** A volume the panel shows (`GEN3_LIGHT_VOLUMES`) whose
//!   definition has a map: Halo 3's volumes always sample their map, and
//!   none of Reach's disc (`circular`) or depth fade reach them (`own_terms`
//!   is Reach's and Halo 4's: `read_definition`; the H3EK kit test
//!   `kit_halo_3_volumes_keep_their_map`). So the sprite program's plain
//!   colour-times-map branch is the whole fragment, which the shared quads
//!   already have. A Reach or Halo 4 volume handed here (a disc or a fade)
//!   is left out and noted.
//! - **Quads.** `quads(values, bones, view, time, onset, stops)` from the
//!   frame's camera (`camera_view_frame`), the object's function values and
//!   pose, the frame's time; the onset from an [`EffectOnsets`] kept across
//!   bakes, as the GL slot keeps `effect_onsets` (a fresh store gives 0 to a
//!   function on when first seen, so a still takes onset 0 as the GL's first
//!   frame does); Halo 3 has no area screen effect stops (0).
//! - **State.** `gen3_set_blend(blend)` under the sprites' depth state: the
//!   shared quads' [`QuadLook::Widget`] (tested at or nearer, not written,
//!   both faces; alpha written unless the blend only adds).
//! - **Map.** The definition's bitmap as `upload_image_linear` uploads it
//!   (its texels' format, its stored levels, its baked sampler), through
//!   the particle maps' texture source (`next::effects::material`).
//! - **Sort.** `c_transparency_renderer` sorts the volumes with the
//!   particle systems, strips and leaves far to near from each one's
//!   location, in its look's layer (`SpritePass::sorted`). Each volume is
//!   its own part tagged `PARTICLES` answering [`PARTICLE_ENTRY`], so the
//!   frame's particle stage draws it among the particles in the
//!   executor's back-to-front order. The part sorts from the world's origin
//!   (its instance is the identity: the records are world space) and the
//!   material's sort offset is set each bake to `forward · origin`, which
//!   makes the executor's `z_sort` (`−forward · (point − eye) − offset`)
//!   the volume's own eye distance.
//!
//! The GL preview draws these sprites from inside its blended sort
//! (`FartherThan`); the wgpu object frame draws its particle stage after
//! the transparents (the existing divergence its module doc names), and the
//! volumes go with them.
//!
//! The module also holds the sprite gates' shared runner
//! ([`sprite_gate`]), which the other OF-H3 files' gates call.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use crate::app::model_preview::common::features::paths::GEN3_LIGHT_VOLUMES;
use crate::app::model_preview::common::sprites::GlobalSortLayer;
use crate::app::model_preview::common::view::camera_view_frame;
use crate::app::model_preview::effects::EffectOnsets;
use crate::app::model_preview::frame::ModelGpuFrame;
use crate::app::model_preview::gen3::shaders::Gen3Blend;
use crate::app::model_preview::next::cache::shaders::{ShaderStage, StageSource};
use crate::app::model_preview::next::effects::PARTICLE_ENTRY;
use crate::app::model_preview::next::effects::layer::{add_part, placeholder_mesh};
use crate::app::model_preview::next::effects::material::map_texture;
use crate::app::model_preview::next::effects::shader::particle_layout;
use crate::app::model_preview::next::games::halo_ce::sprite_quads::{QUADS_PER_SLOT, QuadLook, QuadSprite, quad_records, quad_state, quad_wgsl};
use crate::app::model_preview::next::gpu::{PassState, SamplerState, ShaderId};
use crate::app::model_preview::next::scene::bounds::Aabb;
use crate::app::model_preview::next::scene::material::{MaterialTexture, SortLayer, StorageData};
use crate::app::model_preview::next::scene::{DrawContext, EntryName, MaterialEntry, MaterialId, MaterialPasses, PassRef, Scene, VertexKind};
use crate::app::model_preview::next::stages::desc::TargetRef;

/// Where every volume's records reach: anywhere the object's markers take
/// them (no bounds to cull by).
const REACH: f32 = 1.0e5;

/// The renderer's layer for a look's `sort layer` (the particle
/// materials' rule).
pub(in crate::app::model_preview) fn sort_layer_of(layer: GlobalSortLayer) -> SortLayer {
    match layer {
        GlobalSortLayer::PrePass => SortLayer::PRE,
        GlobalSortLayer::PostPass => SortLayer::POST,
        _ => SortLayer::NORMAL,
    }
}

/// The sort offset that makes a part sorting from the world's origin sort
/// as a sprite at `origin` seen along `forward`, `bias` nearer (`add_element`'s
/// `z_sort` is `−forward · (point − eye) − offset`; the GL preview's
/// distance is `forward · (origin − eye) − bias`).
pub(in crate::app::model_preview) fn origin_sort_offset(forward: [f32; 3], origin: [f32; 3], bias: f32) -> f32 {
    (0..3).map(|axis| forward[axis] * origin[axis]).sum::<f32>() - bias
}

/// A volume's quads as the shared quad records: each profile's corners and
/// colour, under `blend`.
pub(in crate::app::model_preview) fn volume_records(quads: &[crate::app::model_preview::common::sprites::AntennaQuad], image: &Arc<crate::app::model_preview::common::image::Image>, blend: Gen3Blend) -> Vec<u8> {
    let mut floats = Vec::with_capacity(quads.len().min(QUADS_PER_SLOT) * 6 * 32);
    for quad in quads.iter().take(QUADS_PER_SLOT) {
        let sprite = QuadSprite { image: Arc::clone(image), look: QuadLook::Widget(blend), corners: quad.corners, colors: [quad.color; 4], flare: None };
        quad_records(&sprite, &mut floats);
    }
    floats.iter().flat_map(|value| value.to_le_bytes()).collect()
}

#[derive(Default)]
struct VolumeState {
    /// Per volume, this bake's records (`None`: nothing drawn).
    records: Vec<Option<StorageData>>,
    /// Per volume, the quads drawn this bake.
    quads: Vec<usize>,
    onsets: EffectOnsets,
}

/// The frame's volume records, which the materials draw.
pub struct VolumeFeed {
    state: Mutex<VolumeState>,
}

impl VolumeFeed {
    fn lock(&self) -> std::sync::MutexGuard<'_, VolumeState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn records(&self, index: usize) -> Option<StorageData> {
        self.lock().records.get(index).cloned().flatten()
    }
}

/// One volume's material (module doc).
pub struct Halo3VolumeMaterial {
    index: usize,
    feed: Arc<VolumeFeed>,
    vertex: ShaderStage,
    fragment: ShaderStage,
    map: MaterialTexture,
    state: PassState,
    layer: SortLayer,
    /// `forward · origin` as last baked, as f32 bits.
    offset: AtomicU32,
}

impl MaterialPasses for Halo3VolumeMaterial {
    /// None while the volume draws nothing this bake.
    fn pass(&self, entry: EntryName, _vertex: VertexKind) -> Option<PassRef> {
        if entry != PARTICLE_ENTRY {
            return None;
        }
        self.feed.records(self.index)?;
        Some(PassRef { vertex: self.vertex.id(), fragment: Some(self.fragment.id()), layout: particle_layout().id(), interface: None, state: self.state.clone() })
    }

    /// Its map, and the depth (the shared quad program binds it for the
    /// flares' count; a volume's quad reads nothing from it).
    fn draw_textures(&self, entry: EntryName, _draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        if entry != PARTICLE_ENTRY {
            return Vec::new();
        }
        vec![self.map.clone(), MaterialTexture::frame(TargetRef::Depth, SamplerState::point_clamp())]
    }

    fn draw_storage(&self, entry: EntryName, _draw: &DrawContext<'_>) -> Vec<StorageData> {
        if entry != PARTICLE_ENTRY {
            return Vec::new();
        }
        vec![self.feed.records(self.index).unwrap_or_else(|| StorageData::new(Arc::from(Vec::new())))]
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        [&self.vertex, &self.fragment].into_iter().find(|stage| stage.id() == id).cloned()
    }

    fn sort_layer(&self) -> SortLayer {
        self.layer
    }

    fn sort_offset(&self) -> f32 {
        f32::from_bits(self.offset.load(Ordering::Relaxed))
    }
}

/// The object's light volumes in a scene (module doc).
pub struct Halo3ObjectVolumes {
    feed: Arc<VolumeFeed>,
    /// Per volume drawn, its index in `gen3.light_volumes` and material.
    materials: Vec<(usize, Arc<Halo3VolumeMaterial>)>,
    /// The parts' scene instances.
    pub instances: Vec<u32>,
    pub notes: Vec<String>,
}

impl Halo3ObjectVolumes {
    /// Each of `frame`'s light volumes with a map as its own part of
    /// `scene` (none without volumes).
    pub(in crate::app::model_preview) fn attach(frame: &ModelGpuFrame, scene: &mut Scene) -> Self {
        let feed = Arc::new(VolumeFeed { state: Mutex::new(VolumeState::default()) });
        let source: Arc<str> = Arc::from(quad_wgsl());
        let vertex = ShaderStage { label: "halo3 object volumes", source: StageSource::Wgsl(Arc::clone(&source)), entry: "vs_quad".to_owned() };
        let fragment = ShaderStage { label: "halo3 object volumes", source: StageSource::Wgsl(source), entry: "fs_quad".to_owned() };
        let mut out = Self { feed, materials: Vec::new(), instances: Vec::new(), notes: Vec::new() };
        for (index, at) in frame.preview.gen3.light_volumes.iter().enumerate() {
            if at.circular().is_some() || at.depth_fade().is_some() {
                out.notes.push(format!("light volume {index}: a disc or a depth fade (Reach's and Halo 4's terms), which Halo 3's object frame does not draw"));
                continue;
            }
            let Some(bitmap) = at.bitmap() else {
                // `draw_volume`: no map and no disc draws nothing.
                continue;
            };
            let material = Arc::new(Halo3VolumeMaterial {
                index,
                feed: Arc::clone(&out.feed),
                vertex: vertex.clone(),
                fragment: fragment.clone(),
                map: map_texture(Some(bitmap), at.sampler()),
                state: quad_state(QuadLook::Widget(at.blend())),
                layer: sort_layer_of(at.sort_layer()),
                offset: AtomicU32::new(0.0f32.to_bits()),
            });
            let id = MaterialId(scene.materials.len() as u32);
            scene.materials.push(MaterialEntry { passes: material.clone() });
            let mesh = placeholder_mesh((QUADS_PER_SLOT * 6) as u32, id, [0.0; 3], Aabb { min: [-REACH; 3], max: [REACH; 3] });
            out.instances.push(add_part(scene, mesh, None));
            out.materials.push((index, material));
        }
        out
    }

    /// Whether any volume is attached.
    pub fn is_empty(&self) -> bool {
        self.materials.is_empty()
    }

    /// The parts for the frame's visible set, drawn whole.
    pub fn visible(&self) -> Vec<(u32, f32)> {
        self.instances.iter().map(|&instance| (instance, 1.0)).collect()
    }

    /// `frame`'s quads for each volume (module doc), and each part's sort
    /// offset from the frame's camera.
    pub(in crate::app::model_preview) fn bake(&self, frame: &ModelGpuFrame) {
        let view = camera_view_frame(&frame.camera);
        let bones = frame.bones.as_ref().map(|bones| bones.as_slice());
        let volumes = &frame.preview.gen3.light_volumes;
        let mut state = self.feed.lock();
        let VolumeState { records, quads, onsets } = &mut *state;
        records.clear();
        records.resize(volumes.len(), None);
        quads.clear();
        quads.resize(volumes.len(), 0);
        for (index, material) in &self.materials {
            let Some(at) = volumes.get(*index) else { continue };
            material.offset.store(origin_sort_offset(view.forward, at.origin(bones), 0.0).to_bits(), Ordering::Relaxed);
            if !frame.shown.is(GEN3_LIGHT_VOLUMES, *index) {
                continue;
            }
            let Some((image, ..)) = at.bitmap() else { continue };
            let values = frame.function_values_of_object(at.object);
            let onset = onsets.of(at.object, at.scale_name(), values, frame.time);
            let made = at.quads(values, bones, &view, frame.time, onset, 0.0);
            if made.is_empty() {
                continue;
            }
            quads[*index] = made.len();
            records[*index] = Some(StorageData::new(Arc::from(volume_records(&made, image, at.blend()))));
        }
    }

    /// The volumes drawing this bake, and the quads they hold.
    pub fn counts(&self) -> (usize, usize) {
        let state = self.feed.lock();
        (state.records.iter().flatten().count(), state.quads.iter().sum())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::common::image::Image;
    use crate::app::model_preview::common::sprites::AntennaQuad;
    use crate::app::model_preview::materials::TextureImage;
    use crate::app::model_preview::next::games::halo_ce::sprite_quads::RECORD_FLOATS;

    fn image() -> Arc<Image> {
        Arc::new(Image::Flat(TextureImage { rgba: Arc::new(vec![255; 4]), width: 1, height: 1, repeat_x: true, repeat_y: true, scale: [1.0; 2] }))
    }

    /// The offset makes the origin-sorting part's `z_sort` the volume's own:
    /// for a camera anywhere, `−forward · (0 − eye) − offset` is
    /// `−forward · (origin − eye)`, and a bias brings it nearer. Control: no
    /// offset sorts the volume at the world's origin.
    #[test]
    fn the_offset_sorts_the_part_at_the_volume() {
        let forward = [0.6, 0.8, 0.0];
        let eye = [3.0, -2.0, 1.0];
        let origin = [10.0, 4.0, -1.0];
        let z = |point: [f32; 3], offset: f32| -(0..3).map(|k| forward[k] * (point[k] - eye[k])).sum::<f32>() - offset;
        let own = z(origin, 0.0);
        assert!((z([0.0; 3], origin_sort_offset(forward, origin, 0.0)) - own).abs() < 1e-4);
        assert!((z([0.0; 3], origin_sort_offset(forward, origin, 0.5)) - (own + 0.5)).abs() < 1e-4, "a bias sorts it nearer (greater z_sort)");
        assert!((z([0.0; 3], 0.0) - own).abs() > 1.0, "the control: unoffset, the part sorts at the world's origin");
    }

    /// Each profile is one quad of six records under the volume's blend,
    /// coloured by the profile; past the slot's size the rest are left out.
    #[test]
    fn records_are_one_widget_quad_a_profile() {
        let quad = AntennaQuad { corners: [[0.0, 0.0, 0.0, 0.0, 0.0], [1.0, 0.0, 0.0, 1.0, 0.0], [0.0, 1.0, 0.0, 0.0, 1.0], [1.0, 1.0, 0.0, 1.0, 1.0]], color: [0.5, 0.25, 1.0, 0.75] };
        let bytes = volume_records(&[quad, quad], &image(), Gen3Blend::Additive);
        assert_eq!(bytes.len(), 2 * 6 * RECORD_FLOATS * 4);
        let first: Vec<f32> = bytes.chunks(4).take(RECORD_FLOATS).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
        assert_eq!(first[3], 0.0, "a plain quad, not a flare");
        assert_eq!(&first[8..12], &[0.5, 0.25, 1.0, 0.75]);
        let many = vec![quad; QUADS_PER_SLOT + 3];
        assert_eq!(volume_records(&many, &image(), Gen3Blend::Additive).len(), QUADS_PER_SLOT * 6 * RECORD_FLOATS * 4);
    }

    /// The layers map as the particle materials map them.
    #[test]
    fn layers_follow_the_particles() {
        assert_eq!(sort_layer_of(GlobalSortLayer::PrePass), SortLayer::PRE);
        assert_eq!(sort_layer_of(GlobalSortLayer::PostPass), SortLayer::POST);
        assert_eq!(sort_layer_of(GlobalSortLayer::Normal), SortLayer::NORMAL);
    }
}

/// The OF-H3 sprite gates' runner: a kit object drawn by the GL preview with
/// only the features a case keeps, and by Halo 3's featured object frame
/// with the case's feature attached ([`Attached`]); ≥98% of drawn pixels
/// within 1.5/255, with the camera turned 0.3 rad and the feature's stages
/// left out as controls (both must disagree).
#[cfg(all(test, target_os = "macos"))]
pub(in crate::app::model_preview) mod sprite_gate {
    use super::super::object_features::gate::{DRAWN_MATCH, TOLERANCE};
    use super::super::object_features::{Halo3ObjectFeatures, halo3_featured_object_frame, halo3_frame_lights};
    use super::super::object_frame::{CompositeSettings, Halo3ObjectScene, halo3_object_scene_with};
    use crate::app::model_preview::common::features::paths::H3_LIGHTS;
    use crate::app::model_preview::frame::ModelGpuFrame;
    use crate::app::model_preview::harness::kit::kit_source;
    use crate::app::model_preview::harness::shot::{SHOT_SIZE, Shot, ShotOptions, shoot, shot_frame};
    use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
    use crate::app::model_preview::next::camera::View;
    use crate::app::model_preview::next::camera::projection::DepthConvention;
    use crate::app::model_preview::next::games::halo3::materials::Halo3MaterialExtras;
    use crate::app::model_preview::next::games::halo3::shaders::Halo3Shaders;
    use crate::app::model_preview::next::gpu::{Gpu, SceneTargets};
    use crate::app::model_preview::next::harness::device;
    use crate::app::model_preview::next::harness::shot::shoot_into;
    use crate::app::model_preview::next::scene::{Scene, VisibleSet};
    use crate::app::model_preview::next::stages::{FrameDesc, FrameStats, run_frame};
    use crate::core::game::GameId;
    use crate::core::source::TagSource;

    /// Every sprite feature the GL preview draws, of which a case keeps some.
    pub(in crate::app::model_preview) const SPRITES: [&str; 7] = ["particles", "antennas", "gen3.cheap_emitters", "gen3.flares", "gen3.light_volumes", "gen3.strips", "gen3.screen_effects"];

    /// What a case's feature put in the scene, and how it draws.
    pub(in crate::app::model_preview) struct Attached {
        /// Its scene instances, drawn whole.
        pub(in crate::app::model_preview) instances: Vec<(u32, f32)>,
        /// Its per-frame work (after the object's own bake).
        pub(in crate::app::model_preview) bake: Box<dyn Fn(&ModelGpuFrame)>,
        /// Its stages and targets into the object's frame.
        pub(in crate::app::model_preview) stages: Box<dyn Fn(&mut FrameDesc)>,
        /// The off control's stages (none: the object's frame alone).
        pub(in crate::app::model_preview) off_stages: Option<Box<dyn Fn(&mut FrameDesc)>>,
        /// How many of its things drew at the last bake (0 fails the case).
        pub(in crate::app::model_preview) drawn: Box<dyn Fn() -> usize>,
        /// A step between the object's draw and the feature's (the flares'
        /// CPU count of the drawn depth), given the targets of the draw.
        pub(in crate::app::model_preview) between: Option<Box<dyn Fn(&Gpu, &SceneTargets, &View)>>,
        pub(in crate::app::model_preview) notes: Vec<String>,
    }

    /// One object and what it keeps.
    pub(in crate::app::model_preview) struct SpriteCase {
        pub(in crate::app::model_preview) model: &'static str,
        pub(in crate::app::model_preview) kind: &'static str,
        /// The sprite features the GL picture keeps ([`SPRITES`]' names).
        pub(in crate::app::model_preview) keep: &'static [&'static str],
        /// The functions to force to 1 in both pictures (an effect's scale,
        /// which a still at rest leaves off), read off the loaded frame.
        pub(in crate::app::model_preview) force: fn(&ModelGpuFrame) -> Vec<String>,
        /// The shot's time.
        pub(in crate::app::model_preview) time: f32,
        /// The camera's yaw about the object (0.6, the shots' usual, looks
        /// from behind its left; −π/2 is head on, 0 its right side). A
        /// feature that faces one way (a flare's cone) is looked at from
        /// where the game shows it.
        pub(in crate::app::model_preview) yaw: f32,
        /// Where both pictures look, read off the loaded frame (with the
        /// case's functions forced): the point
        /// orbited (the model's space) and the zoom (times the fit); none
        /// fits the whole object. A feature too small to see in the
        /// object's fit (Halo 3's leaves) is looked at where it is.
        pub(in crate::app::model_preview) aim: Option<fn(&ModelGpuFrame) -> Option<([f32; 3], f32)>>,
    }

    /// The case's GL picture and the feature-on, feature-off and turned
    /// wgpu pictures compared.
    pub(in crate::app::model_preview) struct SpriteOutcome {
        pub(in crate::app::model_preview) union: usize,
        pub(in crate::app::model_preview) drawn: f64,
        pub(in crate::app::model_preview) off: f64,
        pub(in crate::app::model_preview) turned: f64,
        pub(in crate::app::model_preview) things: usize,
        /// Pixels the feature's stages change in the wgpu picture (on
        /// against off, beyond the tolerance).
        pub(in crate::app::model_preview) changed: usize,
        /// Drawn pixels that miss the GL picture, and their box
        /// (`[x0, y0, x1, y1]`, in rows as read back).
        pub(in crate::app::model_preview) misses: (usize, Option<[usize; 4]>),
        pub(in crate::app::model_preview) stats: FrameStats,
        pub(in crate::app::model_preview) notes: Vec<String>,
    }

    /// `scene` drawn by `desc` from `view` with `visible`, redrawn until a
    /// frame draws with nothing waiting and nothing pending; the LDR
    /// picture, the stats and the targets it drew into.
    pub(in crate::app::model_preview) fn draw_visible(gpu: &Gpu, caches: &mut ResourceCaches, desc: &FrameDesc, scene: &Scene, visible: &VisibleSet, view: &View) -> (Vec<u8>, FrameStats, SceneTargets) {
        let targets = SceneTargets::new(gpu, SHOT_SIZE);
        let mut last = None;
        for _ in 0..8 {
            let shot = shoot_into(gpu, &targets, |encoder| run_frame(gpu, desc, scene, visible, caches, view, encoder, &targets));
            let settled = shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0;
            last = Some((shot.ldr, shot.stats));
            if settled {
                break;
            }
            caches.pipelines.wait_idle();
        }
        let (ldr, stats) = last.expect("at least one round");
        (ldr, stats, targets)
    }

    /// How many pixels either picture draws, and the share of those that match.
    pub(in crate::app::model_preview) fn drawn_match(gl: &[u8], wgpu: &[u8], background: [u8; 3]) -> (usize, f64) {
        let drawn = |pixel: &[u8]| pixel[..3].iter().zip(background).any(|(channel, clear)| channel.abs_diff(clear) > 1);
        let (mut union, mut matched) = (0usize, 0usize);
        for (a, b) in gl.as_chunks::<4>().0.iter().zip(wgpu.as_chunks::<4>().0.iter()) {
            if drawn(a) || drawn(b) {
                union += 1;
                if a.iter().zip(b).all(|(x, y)| f32::from(x.abs_diff(*y)) / 255.0 <= TOLERANCE) {
                    matched += 1;
                }
            }
        }
        (union, matched as f64 / union.max(1) as f64)
    }

    /// Whether two pixels agree within the gates' tolerance.
    fn agrees(a: &[u8; 4], b: &[u8; 4]) -> bool {
        a.iter().zip(b).all(|(x, y)| f32::from(x.abs_diff(*y)) / 255.0 <= TOLERANCE)
    }

    /// How many pixels of `a` and `b` disagree.
    fn disagreeing(a: &[u8], b: &[u8]) -> usize {
        a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0.iter()).filter(|(x, y)| !agrees(x, y)).count()
    }

    /// The drawn pixels (either picture off the background) where `wgpu`
    /// misses `gl`: how many, and their box, in rows as read back.
    fn missed_box(gl: &[u8], wgpu: &[u8], background: [u8; 3]) -> (usize, Option<[usize; 4]>) {
        let drawn = |pixel: &[u8; 4]| pixel[..3].iter().zip(background).any(|(channel, clear)| channel.abs_diff(clear) > 1);
        let width = SHOT_SIZE[0] as usize;
        let mut count = 0;
        let mut bounds: Option<[usize; 4]> = None;
        for (index, (a, b)) in gl.as_chunks::<4>().0.iter().zip(wgpu.as_chunks::<4>().0.iter()).enumerate() {
            if (drawn(a) || drawn(b)) && !agrees(a, b) {
                count += 1;
                let (x, y) = (index % width, index / width);
                bounds = Some(bounds.map_or([x, y, x, y], |[x0, y0, x1, y1]| [x0.min(x), y0.min(y), x1.max(x), y1.max(y)]));
            }
        }
        (count, bounds)
    }

    /// One case (struct doc).
    pub(in crate::app::model_preview) fn compare_sprites(
        gpu: &Gpu,
        source: &TagSource,
        game: GameId,
        case: &SpriteCase,
        attach: &dyn Fn(&mut Halo3ObjectScene, &ModelGpuFrame) -> Result<Attached, String>,
    ) -> Result<SpriteOutcome, String> {
        let shot = Shot { model: case.model.to_owned(), shaders: true, lights: true, yaw: case.yaw, pitch: 0.25, kind: Some(case.kind.to_owned()) };
        let mut options = ShotOptions::new(game);
        let mut notes_aim = None;
        options.no_prt = true;
        options.time = case.time;
        options.dropped = SPRITES.iter().filter(|feature| !case.keep.contains(feature)).map(|feature| (*feature).to_owned()).collect();
        options.dropped.push(H3_LIGHTS.to_owned());
        let first = shot_frame(source, &shot, &options);
        for name in (case.force)(&first.frame) {
            if !options.forced.iter().any(|(known, _)| *known == name) {
                options.forced.push((name, 1.0));
            }
        }
        if let Some(aim) = case.aim {
            // Read off a frame with the case's functions forced, as both
            // pictures draw it (an effect forced on is there to aim at).
            let forced = shot_frame(source, &shot, &options);
            let (focus, scale) = aim(&forced.frame).ok_or_else(|| format!("{}: nothing of the feature to look at", case.model))?;
            options.focus = Some(focus);
            options.scale = Some(scale);
            notes_aim = Some(format!("looking at {focus:?}, {scale} times the fit"));
        }
        let gl = shoot(source, &[(shot.clone(), options.clone())]).remove(0).pixels;
        let loaded = shot_frame(source, &shot, &options);
        let frame = &loaded.frame;
        let mut shaders = Halo3Shaders::new(source);
        let mut built = halo3_object_scene_with(source, frame, &mut shaders, DepthConvention::GlFixup, Halo3MaterialExtras { prt: false, ..Halo3MaterialExtras::FEATURED })
            .map_err(|why| format!("{}: the scene did not build: {why}", case.model))?;
        let attached = attach(&mut built, frame)?;
        let lights = halo3_frame_lights(frame);
        let features = Halo3ObjectFeatures { particles: false, ..Halo3ObjectFeatures::of(&built, frame, lights.len()) };
        let mut notes = built.notes.clone();
        notes.extend(attached.notes.iter().cloned());
        notes.push(format!("forced {:?}", options.forced));
        notes.extend(notes_aim);
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        built.register(&mut caches.shaders);
        let background = frame.background;
        let background_bytes = background.map(|channel| (channel * 255.0).round() as u8);
        let settings = CompositeSettings::default();
        let plain = halo3_featured_object_frame(&features, &settings, background, SHOT_SIZE);
        let mut desc = plain.clone();
        (attached.stages)(&mut desc);
        let mut visible = built.visible();
        visible.instances.extend(attached.instances.iter().copied());
        let bake = |at: &ModelGpuFrame| {
            built.bake_lit(at, SHOT_SIZE, &halo3_frame_lights(at));
            (attached.bake)(at);
        };
        let view = View::from_model_camera(&frame.camera, SHOT_SIZE);
        bake(frame);
        if let Some(between) = &attached.between {
            let (_, _, targets) = draw_visible(gpu, &mut caches, &plain, &built.scene, &built.visible(), &view);
            between(gpu, &targets, &view);
        }
        let (ours, stats, _) = draw_visible(gpu, &mut caches, &desc, &built.scene, &visible, &view);
        // After the draw: a feed that makes its corners for the view it is
        // drawn from (the strips' and leaves') has none until then.
        let things = (attached.drawn)();
        let (union, drawn) = drawn_match(&gl, &ours, background_bytes);
        let mut off_desc = plain.clone();
        if let Some(off_stages) = &attached.off_stages {
            off_stages(&mut off_desc);
        }
        let off_picture = draw_visible(gpu, &mut caches, &off_desc, &built.scene, &visible, &view).0;
        let off = drawn_match(&gl, &off_picture, background_bytes).1;
        let changed = disagreeing(&ours, &off_picture);
        let misses = missed_box(&gl, &ours, background_bytes);
        let mut turned = frame.clone();
        turned.camera.yaw += 0.3;
        let turned_view = View::from_model_camera(&turned.camera, SHOT_SIZE);
        bake(&turned);
        if let Some(between) = &attached.between {
            let (_, _, targets) = draw_visible(gpu, &mut caches, &plain, &built.scene, &built.visible(), &turned_view);
            between(gpu, &targets, &turned_view);
        }
        let turned_picture = draw_visible(gpu, &mut caches, &desc, &built.scene, &visible, &turned_view).0;
        bake(frame);
        let turned = drawn_match(&gl, &turned_picture, background_bytes).1;
        Ok(SpriteOutcome { union, drawn, off, turned, things, changed, misses, stats, notes })
    }

    /// Every case on `game`'s kit, failing with each case's reasons; the
    /// counts and controls are printed.
    pub(in crate::app::model_preview) fn run_sprite_cases(
        test: &str,
        game: GameId,
        cases: &[SpriteCase],
        attach: &dyn Fn(&mut Halo3ObjectScene, &ModelGpuFrame) -> Result<Attached, String>,
    ) {
        let Some(source) = kit_source(game) else {
            eprintln!("{test}: kit skipped (no {game:?} kit)");
            return;
        };
        let Some(gpu) = device::gpu_for(test) else {
            return;
        };
        let mut failures = Vec::new();
        for case in cases {
            let model = case.model;
            match compare_sprites(gpu, &source, game, case, attach) {
                Ok(outcome) => {
                    for note in &outcome.notes {
                        eprintln!("NOTE {model}: {note}");
                    }
                    let stats = &outcome.stats;
                    eprintln!(
                        "NOTE {model}: {} drawn by the feature; {} draws, {} waiting, {} failed, {} without pass, errors {:?}",
                        outcome.things, stats.draws, stats.draws_waiting, stats.pipelines_failed, stats.parts_without_pass, stats.errors
                    );
                    eprintln!(
                        "NOTE {model}: drawn {} pixels, {:.2}% match; off {:.2}%; turned {:.2}%",
                        outcome.union,
                        100.0 * outcome.drawn,
                        100.0 * outcome.off,
                        100.0 * outcome.turned
                    );
                    eprintln!("NOTE {model}: the feature changes {} pixels of the wgpu picture; {} drawn pixels miss the GL, within {:?}", outcome.changed, outcome.misses.0, outcome.misses.1);
                    if outcome.things == 0 {
                        failures.push(format!("{model}: the feature drew nothing to prove"));
                    }
                    if stats.pipelines_failed > 0 || !stats.errors.is_empty() {
                        failures.push(format!("{model}: {} pipelines failed: {:?}", stats.pipelines_failed, stats.errors));
                    }
                    if outcome.union < 1000 {
                        failures.push(format!("{model}: only {} pixels drawn", outcome.union));
                    }
                    if outcome.drawn < DRAWN_MATCH {
                        failures.push(format!("{model}: {:.2}% of drawn pixels match, under {:.0}%", 100.0 * outcome.drawn, 100.0 * DRAWN_MATCH));
                    }
                    if outcome.off >= DRAWN_MATCH {
                        failures.push(format!("{model}: with the feature off it still matched {:.2}%: the feature is not seen", 100.0 * outcome.off));
                    }
                    if outcome.turned >= DRAWN_MATCH {
                        failures.push(format!("{model}: the turned control matched {:.2}%", 100.0 * outcome.turned));
                    }
                }
                Err(why) => failures.push(why),
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    /// The particle stage (which draws the volumes, strips and leaves among
    /// the particles) into the frame, before the composite, as the featured
    /// frame places it, unless it has one.
    pub(in crate::app::model_preview) fn with_particle_stage(desc: &mut FrameDesc) {
        use crate::app::model_preview::next::effects::particle_stage;
        use crate::app::model_preview::next::stages::desc::TargetRef;
        if desc.stages.iter().any(|stage| stage.name == "particles") {
            return;
        }
        let at = desc
            .stages
            .iter()
            .position(|stage| stage.name == "camo bloom source" || super::super::object_features::is_bloom_stage(stage.name) || stage.name == "composite")
            .unwrap_or(desc.stages.len());
        desc.stages.insert(at, particle_stage(TargetRef::Hdr, TargetRef::Depth));
    }
}

/// The volume gate: the Sentinel constructor's `running` effect (a light
/// volume, a beam and an eye flare; only the volume kept) and the Master
/// Chief's flashlight, each effect's scale forced on.
///
/// The constructor's volume is the `running` effect's `light` event, which
/// waits out a delay of 10..40 s and then runs 3..5 s (the beam's `scan`
/// event: the same delay, 1..3 s; the effect runs its events in parallel).
/// The game rolls the bounds (`effect_compute_event_runtime_data`); the
/// preview takes their middles to hold still (`EventTime::of`), so the
/// volume shows from 25 to 29 s of each 29 s cycle and at no time before:
/// the still at 0 s drew nothing in the game's rule, in the GL preview or
/// here (switch failures 5). The case is a still at 26 s, inside both
/// events.
///
/// The Master Chief's flashlight covered under 2% of the fitted picture
/// (the off control matched 98.06%), so both pictures look at the volumes
/// themselves (`volume_aim`), from the Chief's right (yaw 0: the beam
/// runs across the picture, not into it, and the Chief stands beside it,
/// not between it and the eye).
#[cfg(all(test, target_os = "macos"))]
mod gate {
    use super::sprite_gate::{Attached, SpriteCase, run_sprite_cases, with_particle_stage};
    use super::*;
    use crate::core::game::GameId;

    fn volume_scales(frame: &ModelGpuFrame) -> Vec<String> {
        frame.preview.gen3.light_volumes.iter().map(|at| at.scale_name().to_owned()).filter(|name| !name.is_empty()).collect()
    }

    /// How much of the picture's half height the volumes' reach takes.
    const VOLUME_SHARE: f32 = 0.8;

    /// Where the volume shots look: the middle of every shown volume's
    /// profile corners at the frame's time (as [`Halo3ObjectVolumes::bake`]
    /// makes them, from the loaded camera), zoomed so the farthest corner
    /// from it is [`VOLUME_SHARE`] of the half height (at scale 1 the fit
    /// shows `1 / clip_scale[1]` either side of the focus vertically).
    fn volume_aim(frame: &ModelGpuFrame) -> Option<([f32; 3], f32)> {
        let view = camera_view_frame(&frame.camera);
        let bones = frame.bones.as_ref().map(|bones| bones.as_slice());
        let mut places: Vec<[f32; 3]> = Vec::new();
        for (index, at) in frame.preview.gen3.light_volumes.iter().enumerate() {
            if !frame.shown.is(GEN3_LIGHT_VOLUMES, index) || at.bitmap().is_none() {
                continue;
            }
            let values = frame.function_values_of_object(at.object);
            for quad in at.quads(values, bones, &view, frame.time, 0.0, 0.0) {
                places.extend(quad.corners.iter().map(|corner| [corner[0], corner[1], corner[2]]));
            }
        }
        if places.is_empty() {
            return None;
        }
        let count = places.len() as f32;
        let middle: [f32; 3] = std::array::from_fn(|axis| places.iter().map(|place| place[axis]).sum::<f32>() / count);
        let reach = places.iter().map(|place| (0..3).map(|axis| (place[axis] - middle[axis]).powi(2)).sum::<f32>().sqrt()).fold(0.0f32, f32::max);
        (reach > 0.0).then(|| (middle, VOLUME_SHARE / (frame.camera.clip_scale[1] * reach)))
    }

    fn attach(built: &mut super::super::object_frame::Halo3ObjectScene, frame: &ModelGpuFrame) -> Result<Attached, String> {
        let volumes = Arc::new(Halo3ObjectVolumes::attach(frame, &mut built.scene));
        let mut notes = volumes.notes.clone();
        notes.push(format!("{} of {} light volumes attached", volumes.materials.len(), frame.preview.gen3.light_volumes.len()));
        let (baked, counted) = (Arc::clone(&volumes), Arc::clone(&volumes));
        Ok(Attached {
            instances: volumes.visible(),
            bake: Box::new(move |frame: &ModelGpuFrame| baked.bake(frame)),
            stages: Box::new(with_particle_stage),
            off_stages: None,
            drawn: Box::new(move || counted.counts().1),
            between: None,
            notes,
        })
    }

    #[test]
    fn halo3_object_light_volumes_match_the_gl_preview() {
        run_sprite_cases(
            "halo3_object_light_volumes_match_the_gl_preview",
            GameId::Halo3,
            &[
                SpriteCase {
                    model: "objects\\levels\\multi\\s3d_edge\\sentinel_edge\\sentinel_constructor_edge",
                    kind: "creature",
                    keep: &["gen3.light_volumes"],
                    force: volume_scales,
                    time: 26.0,
                    yaw: 0.6,
                    aim: None,
                },
                SpriteCase {
                    model: "objects\\characters\\masterchief\\masterchief",
                    kind: "biped",
                    keep: &["gen3.light_volumes"],
                    force: volume_scales,
                    time: 0.0,
                    yaw: 0.0,
                    aim: Some(volume_aim),
                },
            ],
            &attach,
        );
    }
}
