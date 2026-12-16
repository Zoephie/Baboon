//! Halo 3's (and ODST's) object strips and leaves on the wgpu renderer
//! (OF-H3): the GL preview's `SpritePass::draw_strip` (`gen3/sprites.rs`:
//! beams and contrails, `gen3.strips`) and Halo 3's own sprite
//! `H3Game::draw_own_sprite(Leaves)` (`h3/render.rs`: leaf systems,
//! `h3.leaves`), both through the particle program, whose wgpu twin is the
//! effects layer's particle material ([`ParticleMaterial`]).
//!
//! - **Simulations.** Each keeps its GL state here, stepped by the GL
//!   preview's own code to each baked frame's time: the strips'
//!   [`Gen3StripField`] (`advance_strips`, after the particles, along the
//!   tracks of the particles that carry them) and the leaves'
//!   [`H3LeafField`] (`advance_own_sprites`). A still view holds one moment:
//!   a fresh field steps to the still's time as the GL slot's does on its
//!   first frame (a contrail on a still object has nothing behind it, so it
//!   draws nothing, as in the game; a beam is worked whole each frame; the
//!   leaves start settled, `MOST_SETTLE` of pre-roll), and a bake at the same
//!   time again steps nothing (`SimClock`).
//! - **Triangles.** `Gen3StripField::vertices` with the strip's object's
//!   function values, the pose, the frame's lighting constants, its time,
//!   the onset of its scale from an [`EffectOnsets`] kept across bakes (the
//!   GL slot's `effect_onsets`) and no area screen stops; the leaves'
//!   `H3LeafField::vertices`, one draw per look (each type's sprite image).
//!   Both from the draw's view (the particle feeds' rule), kept per view
//!   until the next bake.
//! - **Material.** The strip's shader, or the leaves' look (`alpha_tested`
//!   alpha blend), as a [`ParticleMaterial`] lit by the frame's constants,
//!   its soft fade reading the frame's depth: `ParticleGl::draw`'s state,
//!   maps and block.
//! - **Sort.** `c_transparency_renderer`'s order (`SpritePass::sorted`):
//!   a strip from its location less its sort bias, in its shader's layer;
//!   the leaves from their system's origin, in the normal layer, after the
//!   strips among equals. Each draw is a part tagged `PARTICLES`
//!   sorting from where its strip or leaves were at build (the particle
//!   layer's rule; a moving pose does not move the sort until the scene is
//!   built again), drawn by the frame's particle stage among the particles
//!   and light volumes.
//!
//! The GL preview draws these from inside its blended sort; the wgpu
//! object frame's particle stage follows the transparents (the existing
//! divergence the featured frame's module doc names).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use blam_sim::models::model_features::paths::GEN3_STRIPS;
use blam_sim::render::render_view::camera_view_frame;
use blam_sim::effects::effects::EffectOnsets;
use blam_render::render::render::ModelGpuFrame;
use blam_sim::objects::object_functions::FunctionValues;
use blam_sim::effects::strips::Gen3StripAt;
use blam_sim::effects::strips::Gen3StripField;
use crate::app::model_preview::gen3::probe::gen3_lighting_constants;
use blam_sim::effects::leaves_halo3::H3LeafField;
use blam_sim::effects::leaves_halo3::H3LeavesAt;
use blam_sim::render::render_view::View;
use crate::app::model_preview::next::effects::layer::{add_part, placeholder_mesh};
use crate::app::model_preview::next::effects::material::{CornerFeed, MaterialFeed, ParticleMaterial};
use crate::app::model_preview::next::effects::shader::pack_corners;
use blam_sim::render::render_view::view_frame_of;
use blam_sim::math::bounds::Aabb;
use blam_render::render_methods::render_method_submit::StorageData;
use blam_render::render_methods::render_method_submit::MaterialEntry;
use blam_render::render_methods::render_method_submit::MaterialId;
use blam_render::render::render_scene::Scene;
use blam_render::render::render_stages::TargetRef;
use blam_sim::effects::particles::ParticleCorner;
use blam_sim::effects::particles::ParticleDraw;
use blam_sim::effects::particles::SimFrame;

/// Corners a strip's part draws at most: 2048 quads.
pub const STRIP_CORNERS: u32 = 2048 * 6;
/// Corners a leaf look's part draws at most: `leaf_system`'s 64 leaves of
/// 14 triangles each (`h3::leaves`' `MOST_LEAVES` and `TRIANGLES`).
pub const LEAF_CORNERS: u32 = 64 * 14 * 3;
/// Where the parts reach: anywhere the markers take them.
const REACH: f32 = 1.0e5;

/// One draw of the feed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpritePart {
    /// Of `gen3.strips`.
    Strip(usize),
    /// Of `h3.leaves`: the system, and the look (its types on one image).
    Leaves { system: usize, look: usize },
}

/// What the feed keeps between bakes (module doc).
struct FeedState {
    strips: Vec<Arc<Gen3StripAt>>,
    leaves: Vec<Arc<H3LeavesAt>>,
    strip_field: Gen3StripField,
    leaf_field: H3LeafField,
    onsets: EffectOnsets,
    /// The strips' owners' function values this bake.
    values: HashMap<u8, FunctionValues>,
    bones: Option<Arc<Vec<[f32; 4]>>>,
    /// Per strip, whether the panel shows it.
    shown: Vec<bool>,
    time: f32,
    lighting: [[f32; 4]; 10],
    /// Per part, the corners for the last view asked since the bake.
    cache: Vec<Option<(View, StorageData, usize)>>,
}

/// The strips' and leaves' corners for the views they are drawn from.
pub struct StripFeed {
    parts: Vec<SpritePart>,
    state: Mutex<FeedState>,
}

impl StripFeed {
    fn lock(&self) -> std::sync::MutexGuard<'_, FeedState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Part `part`'s triangles from `view` (module doc).
    fn make(state: &mut FeedState, part: SpritePart, view: &View) -> Vec<ParticleCorner> {
        let frame_view = view_frame_of(view);
        let FeedState { strips, leaves, strip_field, leaf_field, onsets, values, bones, shown, time, lighting, .. } = state;
        let bones = bones.as_deref().map(Vec::as_slice);
        match part {
            SpritePart::Strip(index) => {
                let Some(strip) = strips.get(index) else { return Vec::new() };
                if !shown.get(index).copied().unwrap_or(false) {
                    return Vec::new();
                }
                let values = values.get(&strip.object);
                let onset = onsets.of(strip.object, strip.scale_name(), values, *time);
                let draw = ParticleDraw { values, bones, view: &frame_view, lighting, time: *time, onset, stops: 0.0, diffuse: [0.0; 3] };
                strip_field.vertices(index, strip, draw)
            }
            SpritePart::Leaves { system, look } => match leaves.get(system) {
                Some(at) => leaf_field.vertices(system, at, lighting, look),
                None => Vec::new(),
            },
        }
    }

    /// The corners each part drew at its last view, in part order.
    #[cfg(test)]
    pub fn drawn(&self) -> Vec<usize> {
        self.lock().cache.iter().map(|cached| cached.as_ref().map_or(0, |(_, _, corners)| *corners)).collect()
    }
}

impl CornerFeed for StripFeed {
    fn corners(&self, part: usize, view: &View) -> StorageData {
        let Some(&which) = self.parts.get(part) else {
            return StorageData::new(Arc::from(Vec::new()));
        };
        let mut state = self.lock();
        if let Some(Some((at, data, _))) = state.cache.get(part)
            && at == view
        {
            return data.clone();
        }
        let corners = Self::make(&mut state, which, view);
        let data = StorageData::new(Arc::from(pack_corners(&corners)));
        if let Some(slot) = state.cache.get_mut(part) {
            *slot = Some((*view, data.clone(), corners.len()));
        }
        data
    }
}

/// The object's strips and leaves in a scene (module doc).
pub struct Halo3ObjectStrips {
    pub feed: Arc<StripFeed>,
    /// Each part's scene instance, in part order.
    pub instances: Vec<u32>,
    pub notes: Vec<String>,
}

/// The particles a carried strip follows: id and place.
pub(in crate::app::model_preview) type StripTracks<'a> = dyn Fn(&Arc<Gen3StripAt>) -> Vec<(u64, [f32; 3])> + 'a;

impl Halo3ObjectStrips {
    /// Each of `frame`'s strips, and each look of each of its leaf systems,
    /// as its own part of `scene`; `None` with neither.
    pub(in crate::app::model_preview) fn attach(frame: &ModelGpuFrame, scene: &mut Scene) -> Option<Self> {
        let strips = frame.preview.gen3.strips.clone();
        let leaves = frame.preview.h3.leaves.clone();
        if strips.is_empty() && leaves.is_empty() {
            return None;
        }
        let bones = frame.bones.as_ref().map(|bones| bones.as_slice());
        let lighting = gen3_lighting_constants(frame);
        let mut parts = Vec::new();
        // (look, capacity, sort place, sort offset), in part order.
        let mut draws = Vec::new();
        for (index, strip) in strips.iter().enumerate() {
            parts.push(SpritePart::Strip(index));
            // `add_element` takes `get_sort_bias` off the strip's view depth:
            // the executor's offset is minus the bias.
            draws.push((Arc::clone(strip.shader_shared()), STRIP_CORNERS, strip.origin(bones), -strip.sort_bias()));
        }
        let mut notes = Vec::new();
        for (system, at) in leaves.iter().enumerate() {
            for (look, shader) in at.looks().iter().enumerate() {
                let Some(shader) = shader else {
                    notes.push(format!("leaf system {system}: look {look}'s image is missing from the plate (its types draw nothing, as in the GL preview)"));
                    continue;
                };
                parts.push(SpritePart::Leaves { system, look });
                draws.push((Arc::clone(shader), LEAF_CORNERS, at.origin(), 0.0));
            }
        }
        let count = parts.len();
        let feed = Arc::new(StripFeed {
            parts,
            state: Mutex::new(FeedState {
                strips,
                leaves,
                strip_field: Gen3StripField::default(),
                leaf_field: H3LeafField::default(),
                onsets: EffectOnsets::default(),
                values: HashMap::new(),
                bones: frame.bones.clone(),
                shown: Vec::new(),
                time: frame.time,
                lighting,
                cache: vec![None; count],
            }),
        });
        let mut instances = Vec::with_capacity(draws.len());
        for (part, (look, capacity, sort, offset)) in draws.into_iter().enumerate() {
            let material = ParticleMaterial::new(look, lighting, 0.0, Some(TargetRef::Depth), MaterialFeed { feed: feed.clone(), part, sort_offset: offset });
            let id = MaterialId(scene.materials.len() as u32);
            scene.materials.push(MaterialEntry { passes: Arc::new(material) });
            let mesh = placeholder_mesh(capacity, id, sort, Aabb { min: [-REACH; 3], max: [REACH; 3] });
            instances.push(add_part(scene, mesh, None));
        }
        Some(Self { feed, instances, notes })
    }

    /// The parts for the frame's visible set, drawn whole.
    pub fn visible(&self) -> Vec<(u32, f32)> {
        self.instances.iter().map(|&instance| (instance, 1.0)).collect()
    }

    /// The simulations stepped to `frame` (module doc); `tracks` gives the
    /// particles a carried strip follows (`ParticleField::tracks_of`: id and
    /// place), none where the object's particles are not drawn.
    pub(in crate::app::model_preview) fn bake(&self, frame: &ModelGpuFrame, tracks: &StripTracks<'_>) {
        let mut state = self.feed.lock();
        let FeedState { strips, leaves, strip_field, leaf_field, onsets, values, bones, shown, time, lighting, cache } = &mut *state;
        values.clear();
        for strip in strips.iter() {
            if let Some(found) = frame.function_values_of_object(strip.object) {
                values.entry(strip.object).or_insert_with(|| found.clone());
            }
        }
        bones.clone_from(&frame.bones);
        *shown = (0..strips.len()).map(|index| frame.shown.is(GEN3_STRIPS, index)).collect();
        *time = frame.time;
        *lighting = gen3_lighting_constants(frame);
        let eye = camera_view_frame(&frame.camera).eye;
        let posed = bones.as_deref().map(Vec::as_slice);
        let values = &*values;
        strip_field.advance(strips, |object| values.get(&object), onsets, tracks, SimFrame { bones: posed, eye, time: frame.time, load: frame.geometry_id });
        leaf_field.advance(leaves, frame.time, frame.geometry_id);
        cache.iter_mut().for_each(|cached| *cached = None);
    }

    /// The parts, and the corners they drew at their last view.
    #[cfg(test)]
    #[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "used only by the macOS-only tests"))]
    pub fn counts(&self) -> (usize, usize) {
        let drawn = self.feed.drawn();
        (drawn.len(), drawn.iter().sum())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The leaves' part holds a whole leaf system: 64 leaves of the leaf
    /// mesh's 14 triangles. The control: a strip's part is the larger.
    #[test]
    fn capacities_hold_what_the_gl_draws() {
        assert_eq!(LEAF_CORNERS, 2688);
        assert_eq!(LEAF_CORNERS % 3, 0);
        assert_eq!(STRIP_CORNERS % 6, 0);
        const { assert!(STRIP_CORNERS > LEAF_CORNERS) };
    }

    /// A feed without the part asked for gives no corners.
    #[test]
    fn an_unknown_part_gives_nothing() {
        let feed = StripFeed {
            parts: Vec::new(),
            state: Mutex::new(FeedState {
                strips: Vec::new(),
                leaves: Vec::new(),
                strip_field: Gen3StripField::default(),
                leaf_field: H3LeafField::default(),
                onsets: EffectOnsets::default(),
                values: HashMap::new(),
                bones: None,
                shown: Vec::new(),
                time: 0.0,
                lighting: [[0.0; 4]; 10],
                cache: Vec::new(),
            }),
        };
        let view = blam_sim::camera::flying_camera::FlyingCamera::default().view([64, 64]);
        assert!(feed.corners(0, &view).bytes.is_empty());
        assert!(feed.drawn().is_empty());
    }
}

/// The strip and leaf gates: the Sentinel constructor's `running` beam
/// (its scale forced on; of the sprites only the strips kept), and the
/// shared leaf widget scenery (every listed sprite feature dropped: the
/// leaves are `h3.leaves`, Halo 3's own sprite, which no dropped feature
/// covers).
#[cfg(all(test, target_os = "macos"))]
mod gate {
    use super::super::object_volumes::sprite_gate::{Attached, SpriteCase, run_sprite_cases, with_particle_stage};
    use super::*;
    use crate::core::game::GameId;

    fn strip_scales(frame: &ModelGpuFrame) -> Vec<String> {
        frame.preview.gen3.strips.iter().map(|strip| strip.scale_name().to_owned()).filter(|name| !name.is_empty()).collect()
    }

    fn nothing(_: &ModelGpuFrame) -> Vec<String> {
        Vec::new()
    }

    fn attach(built: &mut super::super::object_frame::Halo3ObjectScene, frame: &ModelGpuFrame) -> Result<Attached, String> {
        let attached = Halo3ObjectStrips::attach(frame, &mut built.scene).ok_or_else(|| "the object has no strips or leaves".to_owned())?;
        let attached = Arc::new(attached);
        let mut notes = attached.notes.clone();
        notes.push(format!("{} strips, {} leaf systems, {} parts", frame.preview.gen3.strips.len(), frame.preview.h3.leaves.len(), attached.instances.len()));
        let (baked, counted) = (Arc::clone(&attached), Arc::clone(&attached));
        Ok(Attached {
            instances: attached.visible(),
            // The GL picture's particles are dropped, so no particle
            // carries a strip there either.
            bake: Box::new(move |frame: &ModelGpuFrame| baked.bake(frame, &|_: &Arc<Gen3StripAt>| Vec::new())),
            stages: Box::new(with_particle_stage),
            off_stages: None,
            drawn: Box::new(move || counted.counts().1),
            between: None,
            notes,
        })
    }

    /// The constructor's beam is the `running` effect's `scan` event: a delay
    /// of 10..40 s, then 1..3 s (parallel with the volume's `light`, 3..5
    /// s). The game rolls both from the effect's seed (`effect_start_event`,
    /// MCC halo3.dll 0x1803063E0; FX-AUDIT batch 3, `effects::rolls`): with
    /// the preview's seed the beam runs from about 29.5 to 31.5 s, and again
    /// near 52 s (a GL `shot` sweep, H3-GATES). The old still at 26 s, from
    /// the bounds' middles, now draws no beam in either renderer. The still
    /// is at 30.5 s.
    #[test]
    fn halo3_object_strips_match_the_gl_preview() {
        run_sprite_cases(
            "halo3_object_strips_match_the_gl_preview",
            GameId::Halo3,
            &[SpriteCase {
                model: "objects\\levels\\multi\\s3d_edge\\sentinel_edge\\sentinel_constructor_edge",
                kind: "creature",
                keep: &["gen3.strips"],
                force: strip_scales,
                time: 30.5,
                yaw: 0.6,
                aim: None,
            }],
            &attach,
        );
    }

    /// Half the height the leaf shot sees at its leaf. At 0.3 (round 4)
    /// the leaf drew 899 pixels, under the gates' 1000 (both pictures
    /// agreed on all of them: switch failures 5): the leaf's alpha-tested
    /// shape covers less of its disc than its `geometry scale` (0.03..0.04,
    /// the half-width) suggests. Half that view is four times the area.
    const LEAF_VIEW: f32 = 0.15;

    /// Where the leaf shot looks: the leaf nearest the system's origin at
    /// the still's time (the newest, still falling through the emission
    /// sphere), from a field stepped as both pictures step theirs (a fresh
    /// `H3LeafField` to the frame's time and load: the same pre-roll and
    /// seeds), zoomed so [`LEAF_VIEW`] is half the height. The whole
    /// object's fit cannot show them: the fitted GL picture drew no pixel
    /// (switch failures 4). By the tag and `leaf_system_update_physics`
    /// (Ares `objects/widgets/leaf_system.cpp`) that is the game's rule,
    /// not a bug: `outskirts_leaf`'s leaves have no vertical drag (`air
    /// friction XY and Z` 0.2..0) and gain their `mass` (0.22) of falling
    /// speed every update, so (worked by hand, not run) a leaf falls out of
    /// the 3-unit emission sphere within about a second of letting go, and
    /// at 3-4 cm one is a few pixels in the object's fit.
    fn leaf_aim(frame: &ModelGpuFrame) -> Option<([f32; 3], f32)> {
        let systems = &frame.preview.h3.leaves;
        let mut field = H3LeafField::default();
        field.advance(systems, frame.time, frame.geometry_id);
        let lighting = [[0.0; 4]; 10];
        // Each leaf is `LEAF_CORNERS / 64` corners (its 14 triangles).
        let per_leaf = LEAF_CORNERS as usize / 64;
        let mut nearest: Option<([f32; 3], f32)> = None;
        for (index, system) in systems.iter().enumerate() {
            let origin = system.origin();
            // A look whose image is missing draws nothing in either picture.
            for (look, _) in system.looks().iter().enumerate().filter(|(_, shader)| shader.is_some()) {
                let corners = field.vertices(index, system, &lighting, look);
                for leaf in corners.chunks_exact(per_leaf) {
                    let middle: [f32; 3] = std::array::from_fn(|axis| leaf.iter().map(|corner| corner.place[axis]).sum::<f32>() / per_leaf as f32);
                    let away = (0..3).map(|axis| (middle[axis] - origin[axis]).powi(2)).sum::<f32>();
                    if nearest.is_none_or(|(_, known)| away < known) {
                        nearest = Some((middle, away));
                    }
                }
            }
        }
        let (middle, _) = nearest?;
        // At scale 1 the fit shows `1 / clip_scale[1]` either side of the
        // focus vertically (`PreviewCamera::gpu_uniforms`' `fit`).
        Some((middle, 1.0 / (frame.camera.clip_scale[1] * LEAF_VIEW)))
    }

    /// `out_leaves` (`levels\shared\widgets\outskirts_leaf`), a still at
    /// two seconds, looking at its newest leaf ([`leaf_aim`]): the leaves
    /// start settled and fall on.
    #[test]
    fn halo3_object_leaves_match_the_gl_preview() {
        run_sprite_cases(
            "halo3_object_leaves_match_the_gl_preview",
            GameId::Halo3,
            &[SpriteCase { model: "levels\\shared\\widgets\\out_leaves", kind: "scenery", keep: &[], force: nothing, time: 2.0, yaw: 0.6, aim: Some(leaf_aim) }],
            &attach,
        );
    }
}
