//! A Halo 4 tracer's draw: the overall state `SetMaterialState` sets and each
//! profile's packed state, for the renderer. The tracers themselves are the
//! engine's (`blam_sim::effects::tracers_halo4`).

use blam_sim::effects::particles::SimFrame;
use blam_sim::effects::tracer_properties_halo4::{RANDOM_U_OFFSET, RANDOM_V_OFFSET, STATE_COUNT, TracerState};
use blam_sim::effects::tracers_halo4::{
    H4TracerAt, H4TracerDefinition, H4TracerField, ProfileState, TracerFrame, TracerPath, percentile_step, profile_count,
};
use blam_sim::math::real_math::length;
use blam_sim::objects::object_functions::FunctionValues;
use crate::app::model_preview::h4::effects::particles::{pack_argb8, pack_half2, pack_ushort2n};
use crate::app::model_preview::h4::materials::H4EffectMaterial;

/// `RawTracerProfileState`'s sixteen words (`tracer_parameters.fxh`).
pub(in crate::app::model_preview) fn pack_profile(profile: &ProfileState) -> [u32; 16] {
    let [x, y, z] = profile.position.map(f32::to_bits);
    let [vx, vy, vz] = profile.velocity;
    let [r0, r1, r2, r3] = profile.random;
    [
        x,
        y,
        z,
        profile.age.to_bits(),
        pack_half2(vx, vy),
        pack_half2(vz, profile.initial_alpha),
        pack_ushort2n(r0, r1),
        pack_ushort2n(r2, r3),
        pack_half2(profile.size, profile.intensity),
        pack_half2(profile.offset[0], profile.offset[1]),
        pack_ushort2n(profile.rotation, profile.black_point),
        pack_ushort2n(profile.palette, profile.percentile),
        pack_half2(profile.length, profile.lifespan),
        pack_argb8(profile.color),
        pack_argb8(profile.initial_color),
        0,
    ]
}

/// One tracer's frame: `vs_tracerOverallState` and its profiles' packed
/// states, in strip order.
#[derive(Debug, Clone)]
pub(crate) struct H4TracerDraw {
    pub(crate) shape: f32,
    pub(crate) ngon_sides: f32,
    pub(crate) appearance: f32,
    pub(crate) percentile_step: f32,
    pub(crate) capped_length: f32,
    pub(crate) offset: f32,
    /// `localSpaceOffset_gameTime`: no offset, and the seconds since the
    /// system began.
    pub(crate) game_time: f32,
    pub(crate) uv_tiling: [f32; 2],
    pub(crate) uv_scroll: [f32; 2],
    pub(crate) uv_offset: [f32; 2],
    pub(crate) origin: [f32; 3],
    pub(crate) direction: [f32; 3],
    pub(crate) fade: [f32; 4],
    pub(crate) inputs: [f32; STATE_COUNT],
    pub(crate) strips: u32,
    pub(crate) states: Vec<[u32; 16]>,
}

/// The material a tracer draws through: always Halo 4's effect material,
/// which the preview resolved for it (`read_h4_tracers`).
pub(crate) trait H4TracerMaterial {
    fn h4_material(&self) -> &H4EffectMaterial;
}

impl H4TracerMaterial for H4TracerDefinition {
    fn h4_material(&self) -> &H4EffectMaterial {
        (*self.material).of().expect("a Halo 4 tracer's material is the preview's H4EffectMaterial")
    }
}

/// A tracer's draw for a frame.
pub(crate) trait H4TracerDraws {
    /// `SetMaterialState`'s overall state around `states`.
    fn draw_of(
        &self,
        state: &TracerState,
        since: f32,
        parts: [f32; 3],
        origin: [f32; 3],
        direction: [f32; 3],
        states: Vec<[u32; 16]>,
    ) -> H4TracerDraw;

    /// A point-to-point tracer's frame at `time`, or none while its event is
    /// not running, its effect is off or it can make no profiles.
    fn draw(
        &self,
        values: Option<&FunctionValues>,
        bones: Option<&[[f32; 4]]>,
        eye: [f32; 3],
        time: f32,
        onset: f32,
    ) -> Option<H4TracerDraw>;
}

impl H4TracerDraws for H4TracerAt {
    fn draw_of(
        &self,
        state: &TracerState,
        since: f32,
        [step, capped, offset]: [f32; 3],
        origin: [f32; 3],
        direction: [f32; 3],
        states: Vec<[u32; 16]>,
    ) -> H4TracerDraw {
        let tracer = &self.definition.tracer;
        let random = |flag: u32, seed: f32| {
            if tracer.appearance & flag != 0 {
                seed
            } else {
                0.0
            }
        };
        H4TracerDraw {
            shape: tracer.shape.shader_index(),
            ngon_sides: tracer.ngon_sides as f32,
            appearance: tracer.appearance as f32,
            percentile_step: step,
            capped_length: capped,
            offset,
            game_time: since.max(0.0),
            uv_tiling: tracer.uv_tiling,
            uv_scroll: tracer.uv_scroll,
            uv_offset: [
                random(RANDOM_U_OFFSET, self.seeds[0]),
                random(RANDOM_V_OFFSET, self.seeds[1]),
            ],
            origin,
            direction,
            fade: tracer.fade,
            inputs: std::array::from_fn(|index| {
                if index == 1 {
                    0.0
                } else {
                    state.of(index as u8)
                }
            }),
            strips: tracer.strips(),
            states,
        }
    }

    fn draw(
        &self,
        values: Option<&FunctionValues>,
        bones: Option<&[[f32; 4]]>,
        eye: [f32; 3],
        time: f32,
        onset: f32,
    ) -> Option<H4TracerDraw> {
        let TracerPath::PointToPoint { end } = self.path else {
            return None;
        };
        let tracer = &self.definition.tracer;
        if tracer.most_profiles <= 0 {
            return None;
        }
        let start = self.origin(bones);
        let TracerFrame {
            mut state,
            since,
            live,
        } = self.frame(values, start, eye, time, onset);
        if !live {
            return None;
        }
        let end = end.2.place(end.0, end.1, bones);
        // `SetStatelessPositionAndLength`: a beam of no length runs forward.
        let span: [f32; 3] = std::array::from_fn(|axis| end[axis] - start[axis]);
        let cap = length(span);
        let direction = if cap > 0.0 {
            span.map(|axis| axis / cap)
        } else {
            [1.0, 0.0, 0.0]
        };
        // `Tracer::FrameAdvance`: the length held to the gap between the two.
        let length = tracer.length.scalar(&state);
        let capped = if cap == 0.0 || cap > length {
            length
        } else {
            cap
        };
        state.length = capped;
        let offset = tracer.offset.scalar(&state);
        let density = tracer.density.scalar(&state);
        let count = profile_count(capped, density);
        let step = percentile_step(capped, density);
        // `tracer_stateless_setup.fx`: no age, velocity or random, the
        // initial colour white at an exponent of 1, the initial alpha 1.
        let states = (0..count)
            .map(|index| {
                let percentile = if index == count - 1 {
                    1.0
                } else {
                    index as f32 * step
                };
                state.percentile = percentile;
                let mut profile = ProfileState {
                    position: std::array::from_fn(|axis| {
                        start[axis] + direction[axis] * (offset + capped * percentile)
                    }),
                    initial_alpha: 1.0,
                    percentile,
                    length: percentile * capped,
                    initial_color: [1.0; 4],
                    ..Default::default()
                };
                tracer.apply_properties(&state, &mut profile);
                pack_profile(&profile)
            })
            .collect();
        Some(self.draw_of(
            &state,
            since,
            [step, capped, offset],
            start,
            direction,
            states,
        ))
    }}

/// A trailing tracer's draw for a frame.
pub(crate) trait H4TracerFieldDraw {
    /// The trailing tracer at `index`'s frame, or none while it has one
    /// profile or fewer (`TracerGpu::Render`).
    fn draw(
        &self,
        index: usize,
        tracer: &H4TracerAt,
        values: Option<&FunctionValues>,
        at: SimFrame<'_>,
        onset: f32,
    ) -> Option<H4TracerDraw>;
}

impl H4TracerFieldDraw for H4TracerField {
    fn draw(
        &self,
        index: usize,
        tracer: &H4TracerAt,
        values: Option<&FunctionValues>,
        at: SimFrame<'_>,
        onset: f32,
    ) -> Option<H4TracerDraw> {
        let SimFrame { bones, eye, time, .. } = at;
        let running = self.running.get(index)?;
        if running.count() <= 1 {
            return None;
        }
        let (origin, forward) = tracer.location(bones);
        let TracerFrame {
            mut state, since, ..
        } = tracer.frame(values, origin, eye, time, onset);
        state.speed = running.speed;
        state.length = running.length;
        let definition = &*tracer.definition;
        let step = percentile_step(running.length, definition.tracer.density.scalar(&state));
        let offset = definition.tracer.offset.scalar(&state);
        let states = running
            .rows
            .iter()
            .flat_map(|row| &row.slots)
            .map(pack_profile)
            .collect();
        let direction = {
            let length = length(forward).max(1e-6);
            forward.map(|axis| axis / length)
        };
        Some(tracer.draw_of(
            &state,
            since,
            [step, running.length, offset],
            origin,
            direction,
            states,
        ))
    }}
