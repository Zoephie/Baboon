//! Halo 3's (and ODST's) light volumes and beams on a level's objects (FX-AUDIT).
//!
//! `event_generate_part` (MCC halo3.dll 0x180154288) makes a `ltvl` part of
//! every effect an object starts (`effect_new_looping` from
//! `attachments_update`), as it makes the particle systems; a level's
//! compose drew only the particle systems, so the man cannons', lifts' and
//! running vehicles' volumes were missing from every Halo 3 level (census:
//! 140 placements of 33 effects across the H3 MCC levels).
//!
//! - **What.** Each started attachment's volumes, as the object preview reads
//!   them (`gen3.light_volumes` of the placed object's preview, the
//!   attachment filter [`EffectSceneryLoader`]'s particle systems take),
//!   at the placement ([`LevelVolume`]).
//! - **Quads.** Worked on the CPU per view as the object view works them
//!   (`Gen3LightVolumeAt::quads`, `c_light_volume_gpu::render`'s profiles):
//!   the view is taken into the object's space, the profiles built there,
//!   and their corners carried to the world.
//! - **Colour.** `light_volume_fx.hlsl` l.147–163: `m_color * m_intensity`,
//!   times `V_ILLUM_EXPOSURE` unless the blend multiplies; the object
//!   preview's quads hold Halo 3's colour at its fixed exposure, so they are
//!   scaled to the view's. With `fog` `on`, `compute_scattering(Camera_
//!   Position, STATE.m_position)` (the profile's centre): the colour times
//!   the extinction, and the in-scatter at `v_exposure.x` added after the map
//!   (`blended.xyz += m_color_add`, but under a multiply).
//! - **Beams.** `beam` parts the same way (census: 17 placements of 3
//!   effects): `Gen3StripAt`'s beam vertices from the view in the object's
//!   space, carried to the world; `effects__beam.hlsl` (kit `beam_fx`
//!   l.235–256) exposes the colour as a particle's (`V_ILLUM_EXPOSURE` for
//!   the self-illuminating blends, `v_exposure.x` for the rest, none for a
//!   multiply) and fogs each vertex at its world place. A contrail on a
//!   still object draws nothing (the strips module), so contrails are left
//!   out.
//! - **Drawing.** Through the particle program ([`ParticleMaterial`]) with a
//!   plain look of the volume's map, sampler, blend and sort layer: its pixel
//!   is `sample_diffuse * m_color + m_color_add`, the volume's own
//!   (`default_ps`). One part each, tagged `PARTICLES`, sorting from the
//!   volume's place in the world.
//!
//! [`EffectSceneryLoader`]: crate::app::model_preview::next::effects::scenery::EffectSceneryLoader

use std::sync::{Arc, Mutex, PoisonError};

use crate::app::model_preview::functions::FunctionValues;
use blam_sim::effects::strips::Gen3StripAt;
use blam_sim::effects::strips::Gen3StripField;
use blam_sim::effects::strips::StripKind;
use crate::app::model_preview::next::games::halo3::objects::{compose, frame};
use blam_sim::effects::effects::projectiles::{Flight, ProjectilePartAt, contrail_along};
use blam_sim::effects::particles::PRE_ROLL;
use crate::app::model_preview::next::effects::systems::fog_corner;
use blam_sim::math::bounds::normalize;
use blam_sim::math::bounds::transform_vector;
use blam_sim::effects::particles::ParticleDraw;
use blam_sim::effects::particles::particle_exposure;
use crate::app::model_preview::gen3::effects::light_volumes::Gen3LightVolumeAt;
use crate::app::model_preview::gen3::probe::H3_RENDER_EXPOSURE;
use crate::app::model_preview::gen3::shaders::Gen3Blend;
use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::effects::layer::{add_part, placeholder_mesh};
use crate::app::model_preview::next::effects::material::{CornerFeed, MaterialFeed, ParticleMaterial};
use crate::app::model_preview::next::effects::scenery::{ce_world_corners, local_frame};
use crate::app::model_preview::next::effects::shader::pack_corners;
use crate::app::model_preview::next::effects::systems::view_frame_of;
use crate::app::model_preview::next::games::halo3::atmosphere::{AtmosphereConstants, compute_scattering};
use blam_sim::math::bounds::Aabb;
use blam_sim::math::bounds::transform_point;
use crate::app::model_preview::next::scene::material::StorageData;
use crate::app::model_preview::next::scene::{MaterialEntry, MaterialId, Scene};
use crate::app::model_preview::next::stages::desc::TargetRef;
use blam_sim::effects::particles::ParticleCorner;
use blam_sim::effects::particles::SpriteShader;

/// Where a volume's corners reach: anywhere (no bounds to cull by).
const REACH: f32 = 1.0e5;

/// The most profiles a volume's row holds (`MOST_PROFILES`), as corners.
const CORNERS: u32 = 128 * 6;

/// One volume of a placed object.
pub struct LevelVolume {
    pub(in crate::app::model_preview) at: Gen3LightVolumeAt,
    /// The object's space to the world.
    pub to_world: [f32; 12],
    /// The object's function values (its own, owner 0), as its particle
    /// systems read them.
    pub values: Option<Arc<FunctionValues>>,
    /// The level's clock, which the volume's functions and event read.
    pub time: f32,
    /// On a projectile the object's effect fires: the volume is the
    /// projectile's own effect's, drawn on each live flight ([`LevelFlights`]).
    pub flights: Option<Arc<LevelFlights>>,
}

impl LevelVolume {
    /// Its place in the world, which it sorts from: on a projectile, where
    /// the part fires it.
    pub fn origin(&self) -> [f32; 3] {
        match &self.flights {
            Some(flights) => flights.origin(),
            None => transform_point(&self.to_world, self.at.origin(None)),
        }
    }

    /// Its quads seen from `view` (world space): the object view's,
    /// re-exposed from the preview's fixed exposure to `exposure`
    /// (`v_exposure.x`, `V_ILLUM_EXPOSURE`) and fogged through `atmosphere`
    /// where its `fog` is on (module doc).
    pub(in crate::app::model_preview) fn corners(&self, view: &View, atmosphere: Option<&AtmosphereConstants>, exposure: [f32; 2], time: f32) -> Vec<ParticleCorner> {
        let Some(flights) = &self.flights else {
            return self.corners_on(&self.to_world, 0.0, view, atmosphere, exposure, time);
        };
        // Its effect is made with the projectile, so its events run from
        // the flight's start.
        let alive = flights.alive_at(time);
        alive.iter().flat_map(|(fired, to_world)| self.corners_on(to_world, *fired, view, atmosphere, exposure, time)).collect()
    }

    /// [`Self::corners`] placed by `to_world`, its effect begun at `onset`.
    fn corners_on(&self, to_world: &[f32; 12], onset: f32, view: &View, atmosphere: Option<&AtmosphereConstants>, exposure: [f32; 2], time: f32) -> Vec<ParticleCorner> {
        let world = view_frame_of(view);
        let local = local_frame(to_world, &world);
        let values = self.values.as_deref();
        let quads = self.at.quads(values, None, &local, time, onset, 0.0);
        let rescale = volume_exposure_scale(self.at.blend(), exposure);
        let fog = atmosphere.filter(|_| self.at.definition.fog);
        let mut corners = Vec::with_capacity(quads.len() * 6);
        for quad in &quads {
            let [r, g, b, a] = quad.color;
            let mut color = [r * rescale, g * rescale, b * rescale, a];
            let mut add = [0.0; 3];
            if let Some(atmosphere) = fog {
                let centre: [f32; 3] = std::array::from_fn(|k| quad.corners.iter().map(|corner| corner[k]).sum::<f32>() * 0.25);
                let (extinction, inscatter) = compute_scattering(atmosphere, world.eye, transform_point(to_world, centre));
                for k in 0..3 {
                    color[k] *= extinction[k];
                    add[k] = if self.at.blend() == Gen3Blend::Multiply { 0.0 } else { inscatter[k] * exposure[0] };
                }
            }
            for mut corner in ce_world_corners(quad.corners, color, to_world, [0.0, 0.0, 1.0]) {
                corner.add = add;
                corners.push(corner);
            }
        }
        corners
    }
}

/// One beam of a placed object.
pub struct LevelBeam {
    pub(in crate::app::model_preview) strip: Arc<Gen3StripAt>,
    pub to_world: [f32; 12],
    pub values: Option<Arc<FunctionValues>>,
    pub time: f32,
    /// Its object's lighting constants (`ravi_constants`), which a lit
    /// beam's look reads; none until the compose gives the object's probe.
    pub lighting: [[f32; 4]; 10],
}

impl LevelBeam {
    /// Its place in the world, which it sorts from.
    pub fn origin(&self) -> [f32; 3] {
        transform_point(&self.to_world, self.strip.origin(None))
    }

    /// Its triangles seen from `view`, at `exposure` and fogged through
    /// `atmosphere` where its look's `fog` is on (module doc).
    #[allow(clippy::needless_range_loop, reason = "the index reads parallel arrays")]
    pub(in crate::app::model_preview) fn corners(&self, view: &View, atmosphere: Option<&AtmosphereConstants>, exposure: [f32; 2], time: f32) -> Vec<ParticleCorner> {
        let world = view_frame_of(view);
        let local = local_frame(&self.to_world, &world);
        let draw = ParticleDraw { values: self.values.as_deref(), bones: None, view: &local, lighting: &self.lighting, time, onset: 0.0, stops: 0.0, diffuse: [0.0; 3] };
        // A beam is worked out whole: the field keeps nothing for it.
        let mut corners = Gen3StripField::default().vertices(0, &self.strip, draw);
        let look = self.strip.shader();
        let rescale = strip_exposure_scale(look.blend, exposure);
        let fog = atmosphere.filter(|_| look.fog);
        for corner in &mut corners {
            corner.place = transform_point(&self.to_world, corner.place);
            corner.normal = normalize(transform_vector(&self.to_world, corner.normal));
            corner.lean = corner.lean.map(|side| transform_vector(&self.to_world, side));
            for k in 0..3 {
                corner.color[k] *= rescale;
            }
            if let Some(atmosphere) = fog {
                fog_corner(atmosphere, world.eye, exposure[0], corner);
            }
        }
        corners
    }
}

/// The projectiles an effect part of a placed object fires
/// (`event_generate_part`'s object case, MCC halo3.dll 0x180154288; blam-sim
/// [`ProjectilePartAt`]), whose own effect's volumes and contrails draw on
/// each one while it flies.
pub struct LevelFlights {
    pub(in crate::app::model_preview) part: Arc<ProjectilePartAt>,
    /// The object's space to the world.
    pub to_world: [f32; 12],
}

impl LevelFlights {
    /// Where the part fires them, in the world.
    pub fn origin(&self) -> [f32; 3] {
        transform_point(&self.to_world, self.part.frame.position)
    }

    /// Every projectile fired by `time`, oldest first, counted from the
    /// pre-roll a looping effect's run steps from (`EffectTimes::since_offset`).
    pub fn flights(&self, time: f32) -> Vec<Flight> {
        self.part.flights(-PRE_ROLL, time)
    }

    /// The projectile slot `slot` of `slots` shows at `time` (the last of
    /// every `slots`-th flight fired by then, from `slot`), while it is
    /// alive: when it was fired, and its space to the world.
    pub fn slot_at(&self, time: f32, slot: usize, slots: usize) -> Option<(f32, [f32; 12])> {
        let (_, flight) = self.flights(time).into_iter().enumerate().rfind(|(index, _)| index % slots.max(1) == slot)?;
        let at = flight.frame_at(time)?;
        Some((flight.fired, compose(&self.to_world, &frame(at.axes, at.position, 1.0))))
    }

    /// Each projectile alive at `time`: when it was fired, and its space to
    /// the world.
    pub fn alive_at(&self, time: f32) -> Vec<(f32, [f32; 12])> {
        self.flights(time)
            .iter()
            .filter_map(|flight| {
                let at = flight.frame_at(time)?;
                Some((flight.fired, compose(&self.to_world, &frame(at.axes, at.position, 1.0))))
            })
            .collect()
    }
}

/// A contrail of a projectile's own effect, laid along each of its flights
/// ([`contrail_along`]): a contrail on a still object draws nothing, one on a
/// projectile trails it, and its profiles outlive it.
pub struct LevelContrail {
    pub(in crate::app::model_preview) strip: Arc<Gen3StripAt>,
    pub flights: Arc<LevelFlights>,
    /// Its object's lighting constants, as a beam's.
    pub lighting: [[f32; 4]; 10],
    /// The still's moment on the level's clock, until the clock runs.
    pub time: f32,
}

impl LevelContrail {
    /// Where it sorts from: where its projectiles are fired.
    pub fn origin(&self) -> [f32; 3] {
        self.flights.origin()
    }

    /// Its triangles seen from `view`, as a beam's are made and lit.
    pub(in crate::app::model_preview) fn corners(&self, view: &View, atmosphere: Option<&AtmosphereConstants>, exposure: [f32; 2], time: f32) -> Vec<ParticleCorner> {
        let StripKind::Contrail(contrail) = &*self.strip.kind else {
            return Vec::new();
        };
        let to_world = &self.flights.to_world;
        let world = view_frame_of(view);
        let local = local_frame(to_world, &world);
        let look = self.strip.shader();
        let rescale = strip_exposure_scale(look.blend, exposure);
        let fog = atmosphere.filter(|_| look.fog);
        let mut corners = Vec::new();
        for flight in self.flights.flights(time) {
            let running = contrail_along(&self.strip, contrail, &flight, time);
            let draw = ParticleDraw { values: None, bones: None, view: &local, lighting: &self.lighting, time, onset: flight.fired, stops: 0.0, diffuse: [0.0; 3] };
            corners.extend(self.strip.contrail_vertices(contrail, &running, draw));
        }
        for corner in &mut corners {
            corner.place = transform_point(to_world, corner.place);
            corner.normal = normalize(transform_vector(to_world, corner.normal));
            corner.lean = corner.lean.map(|side| transform_vector(to_world, side));
            for channel in &mut corner.color[..3] {
                *channel *= rescale;
            }
            if let Some(atmosphere) = fog {
                fog_corner(atmosphere, world.eye, exposure[0], corner);
            }
        }
        corners
    }
}

/// What a Halo 3 beam's colour, built at the particles' fixed exposure
/// (`particle_exposure`), is scaled by to stand at the view's: `beam_fx`'s
/// `V_ILLUM_EXPOSURE` for additive and `add_src_times_srcalpha`
/// (`BLEND_MODE_SELF_ILLUM`), `v_exposure.x` for the rest, none for a multiply.
pub(in crate::app::model_preview) fn strip_exposure_scale(blend: Gen3Blend, [exposure, illum]: [f32; 2]) -> f32 {
    if blend == Gen3Blend::Multiply {
        return 1.0;
    }
    let fixed = particle_exposure(blend, true, false, 0.0);
    let wanted = if matches!(blend, Gen3Blend::Additive | Gen3Blend::AddSrcTimesSrcAlpha) { illum } else { exposure };
    wanted / fixed
}

/// A part a level draws through [`Halo3LevelVolumes`].
pub enum LevelPart {
    Volume(LevelVolume),
    Beam(LevelBeam),
    Contrail(LevelContrail),
}

impl LevelPart {
    fn origin(&self) -> [f32; 3] {
        match self {
            Self::Volume(volume) => volume.origin(),
            Self::Beam(beam) => beam.origin(),
            Self::Contrail(contrail) => contrail.origin(),
        }
    }

    fn corners(&self, view: &View, atmosphere: Option<&AtmosphereConstants>, exposure: [f32; 2], time: Option<f32>) -> Vec<ParticleCorner> {
        match self {
            Self::Volume(volume) => volume.corners(view, atmosphere, exposure, time.unwrap_or(volume.time)),
            Self::Beam(beam) => beam.corners(view, atmosphere, exposure, time.unwrap_or(beam.time)),
            Self::Contrail(contrail) => contrail.corners(view, atmosphere, exposure, time.unwrap_or(contrail.time)),
        }
    }
}

/// What a Halo 3 volume's colour, built at the object preview's fixed
/// exposure ([`H3_RENDER_EXPOSURE`]), is scaled by to stand at the view's:
/// `V_ILLUM_EXPOSURE` (`[1]`) unless the blend multiplies, which takes none.
pub(in crate::app::model_preview) fn volume_exposure_scale(blend: Gen3Blend, [_, illum]: [f32; 2]) -> f32 {
    if blend == Gen3Blend::Multiply { 1.0 / H3_RENDER_EXPOSURE } else { illum / H3_RENDER_EXPOSURE }
}

#[derive(Default)]
struct FeedState {
    view: Option<View>,
    /// The view's atmosphere and its exposure, `v_exposure.x` and
    /// `V_ILLUM_EXPOSURE` (the object preview's until a view gives them).
    atmosphere: Option<AtmosphereConstants>,
    exposure: Option<[f32; 2]>,
    /// The level's live clock (`advance_level`), in place of each part's
    /// own still moment once it runs.
    time: Option<f32>,
    parts: Vec<StorageData>,
    drawn: Vec<usize>,
}

/// The volumes' corners for the views they are drawn from.
pub struct LevelVolumeFeed {
    parts: Vec<LevelPart>,
    state: Mutex<FeedState>,
}

impl LevelVolumeFeed {
    fn lock(&self) -> std::sync::MutexGuard<'_, FeedState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Draw through the view's atmosphere and at its exposure, dropping the
    /// corners kept when either changes (the particle sets' `set_view_terms`).
    pub fn set_view_terms(&self, atmosphere: Option<AtmosphereConstants>, exposure: Option<[f32; 2]>) {
        let mut state = self.lock();
        if state.atmosphere != atmosphere || state.exposure != exposure {
            state.atmosphere = atmosphere;
            state.exposure = exposure;
            state.view = None;
        }
    }

    fn refresh(&self, state: &mut FeedState, view: &View) {
        let same = state.view.as_ref().is_some_and(|last| View { size: [0, 0], ..*last } == View { size: [0, 0], ..*view });
        if same {
            return;
        }
        let exposure = state.exposure.unwrap_or([H3_RENDER_EXPOSURE; 2]);
        let built: Vec<Vec<ParticleCorner>> = self.parts.iter().map(|part| part.corners(view, state.atmosphere.as_ref(), exposure, state.time)).collect();
        state.drawn = built.iter().map(Vec::len).collect();
        state.parts = built.iter().map(|corners| StorageData::new(Arc::from(pack_corners(corners)))).collect();
        state.view = Some(*view);
    }

    /// Draw at the level's clock `time` (`advance_level`: the still's moment
    /// plus the live time), dropping the corners kept for another.
    pub fn advance_to(&self, time: f32) {
        let mut state = self.lock();
        if state.time != Some(time) {
            state.time = Some(time);
            state.view = None;
        }
    }

}

impl CornerFeed for LevelVolumeFeed {
    fn corners(&self, part: usize, view: &View) -> StorageData {
        let mut state = self.lock();
        self.refresh(&mut state, view);
        state.parts.get(part).cloned().unwrap_or_else(|| StorageData::new(Arc::from(Vec::new())))
    }
}

/// A level's light volumes in its scene (module doc).
pub struct Halo3LevelVolumes {
    pub feed: Arc<LevelVolumeFeed>,
    /// Each volume's scene instance, in volume order.
    pub instances: Vec<u32>,
    pub notes: Vec<String>,
}

impl Halo3LevelVolumes {
    /// Each of `parts` that draws as its own part of `scene`: a volume with
    /// a map, a beam; its soft fade reading `depth` (a volume's look has no
    /// depth fade); none when none draws.
    pub fn attach(parts: Vec<LevelPart>, scene: &mut Scene, depth: Option<TargetRef>) -> Option<Self> {
        let mut notes = Vec::new();
        let mut kept = Vec::new();
        let mut looks = Vec::new();
        let mut offsets = Vec::new();
        for part in parts {
            let volume = match part {
                LevelPart::Beam(beam) => {
                    // `add_element` takes the look's sort bias off its view depth.
                    offsets.push(-beam.strip.sort_bias());
                    looks.push(Arc::clone(beam.strip.shader_shared()));
                    kept.push(LevelPart::Beam(beam));
                    continue;
                }
                LevelPart::Contrail(contrail) => {
                    offsets.push(-contrail.strip.sort_bias());
                    looks.push(Arc::clone(contrail.strip.shader_shared()));
                    kept.push(LevelPart::Contrail(contrail));
                    continue;
                }
                LevelPart::Volume(volume) => volume,
            };
            if volume.at.circular().is_some() || volume.at.depth_fade().is_some() {
                notes.push("light volume: a disc or a depth fade (Reach's and Halo 4's terms), which Halo 3's levels do not draw".to_owned());
                continue;
            }
            let Some(bitmap) = volume.at.bitmap() else {
                // `draw_volume`: no map and no disc draws nothing.
                continue;
            };
            let mut look = SpriteShader::plain(volume.at.blend());
            look.base_map = Some(bitmap.clone());
            look.samplers[0] = volume.at.sampler();
            look.sort_layer = volume.at.sort_layer();
            looks.push(Arc::new(look));
            offsets.push(0.0);
            kept.push(LevelPart::Volume(volume));
        }
        if kept.is_empty() {
            return None;
        }
        let origins: Vec<[f32; 3]> = kept.iter().map(LevelPart::origin).collect();
        let lighting: Vec<[[f32; 4]; 10]> = kept.iter().map(|part| match part {
            LevelPart::Beam(beam) => beam.lighting,
            LevelPart::Contrail(contrail) => contrail.lighting,
            LevelPart::Volume(_) => [[0.0; 4]; 10],
        }).collect();
        // A beam's strips hold as many as the object view's strip parts.
        let capacities: Vec<u32> = kept.iter().map(|part| match part {
            LevelPart::Beam(_) | LevelPart::Contrail(_) => super::object_strips::STRIP_CORNERS,
            LevelPart::Volume(_) => CORNERS,
        }).collect();
        let feed = Arc::new(LevelVolumeFeed { parts: kept, state: Mutex::new(FeedState::default()) });
        let mut instances = Vec::with_capacity(looks.len());
        for (part, ((((look, origin), sort_offset), lighting), capacity)) in looks.into_iter().zip(origins).zip(offsets).zip(lighting).zip(capacities).enumerate() {
            let material = ParticleMaterial::new(look, lighting, 0.0, depth, MaterialFeed { feed: feed.clone(), part, sort_offset });
            let id = MaterialId(scene.materials.len() as u32);
            scene.materials.push(MaterialEntry { passes: Arc::new(material) });
            let mesh = placeholder_mesh(capacity, id, origin, Aabb { min: [-REACH; 3], max: [REACH; 3] });
            instances.push(add_part(scene, mesh, None));
        }
        Some(Self { feed, instances, notes })
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    /// A volume stands at the view's `V_ILLUM_EXPOSURE` in place of the
    /// preview's fixed one, and a multiply at none. Control: at the
    /// preview's own exposure nothing changes.
    #[test]
    fn volumes_stand_at_the_views_illumination_exposure() {
        let fixed = [H3_RENDER_EXPOSURE; 2];
        assert!((volume_exposure_scale(Gen3Blend::AddSrcTimesSrcAlpha, fixed) - 1.0).abs() < 1e-6, "control: the preview's own");
        assert!((volume_exposure_scale(Gen3Blend::AddSrcTimesSrcAlpha, [0.1, 1.8]) * H3_RENDER_EXPOSURE - 1.8).abs() < 1e-5, "illum, not v_exposure.x");
        assert!((volume_exposure_scale(Gen3Blend::Multiply, [0.1, 1.8]) * H3_RENDER_EXPOSURE - 1.0).abs() < 1e-6, "a multiply takes no exposure");
    }
}
