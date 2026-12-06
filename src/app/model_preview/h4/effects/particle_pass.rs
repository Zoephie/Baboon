//! Halo 4's particles on the GPU (`c_particle_emitter_gpu::render`, X360
//! 0x82A88A30, MCC 0x1408E5560): each emitter's packed particles in a buffer
//! texture, one instanced strip each (four vertices, or a particle model's
//! longest variant), through the particle's material with
//! `SetMaterialRenderState`'s constants. See
//! `docs/h4-preview-research/particles.md`.

use crate::app::model_preview::gen3::shaders::{Gen3Pass, Gen3Value};
use crate::app::model_preview::particles::LiveEmitter;
use crate::app::model_preview::h4::effects::gl::{EffectStates, H4EffectCx, MaterialValues, H4EffectGl, material_functions};
use crate::app::model_preview::h4::effects::particles::{
    H4ParticleRender, custom_vert_registers, pack_particle_state,
};
use crate::core::hlsl::parse::Type;
use eframe::glow::{self, HasContext};

/// `effect_lightprobe_setup_lighting_constants` with the default probe
/// (`particles.md` §4): bright direction, bright and dark colours, ambient.
const DEFAULT_LIGHTING: [[f32; 3]; 4] = [
    [0.0, 0.0, 1.0],
    [0.413_803, 0.381_972, 0.381_972],
    [1.177_747, 1.145_916, 1.145_916],
    [0.5, 0.48, 0.48],
];

/// One Halo 4 emitter's draw: its particles packed as the card holds them,
/// and the matrix from their space to the world.
#[derive(Debug, Clone)]
pub(in crate::app::model_preview) struct H4EmitterDraw {
    /// `vs_emitter_to_world_matrix`: forward, left, up and position.
    pub(in crate::app::model_preview) to_world: [[f32; 3]; 4],
    pub(in crate::app::model_preview) states: Vec<[u32; 20]>,
    /// `near fade range` and its cutoff.
    pub(in crate::app::model_preview) near: [f32; 2],
    /// `psBlackOrWhitePointEnabled`.
    pub(in crate::app::model_preview) black_or_white: bool,
}

impl H4EmitterDraw {
    /// An emitter's live particles, each packed as `pack_particle_state`
    /// writes it.
    pub(in crate::app::model_preview) fn packed(live: &LiveEmitter) -> Self {
        Self {
            to_world: live.to_world,
            states: live.particles.iter().map(pack_particle_state).collect(),
            near: live.near,
            black_or_white: live.black_or_white,
        }
    }
}

/// The system postprocess's far fade when the tag has none:
/// range at its floor, the cutoff 10000.
const NO_FAR_FADE: [f32; 2] = [1e-4, 10_000.0];

/// Draw `draws` of one particle system, whose look is `render`, into the
/// bound light target. `depth` is a copy of the scene's depth for the fade.
///
/// # Safety
///
/// The context must be current on this thread, and the GL names used made in it.
pub(in crate::app::model_preview) unsafe fn draw_h4_particles(
    cx: &mut H4EffectCx<'_>,
    render: &H4ParticleRender,
    draws: &[H4EmitterDraw],
) {
    let H4EffectCx {
        gl,
        ref mut state,
        frame,
        depth,
        size,
        placeholder,
        object,
    } = *cx;
    let material = &render.material;
    let pass = &*material.pass;
    unsafe {
        if state.begin(gl, material).is_none() {
            return;
        }
        let floats = |value: [f32; 4]| Some(Gen3Value::Floats(value));
        let bools = render.pixel_bools();
        let lit = |index: usize| {
            let [r, g, b] = DEFAULT_LIGHTING[index];
            [r, g, b, 0.0]
        };
        let functions = material_functions(frame, material, object);
        let model = render.model.as_ref();
        let mesh = model.map(|model| model.vertices.as_slice());
        // A billboard's four corners, or a model's longest variant.
        let vertex_count = model.map_or(4, |model| model.vertex_count);
        for draw in draws {
            let buffer = "vs_particle_state_buffer";
            if state
                .bind_textures(gl, material, EffectStates { buffer, states: &draw.states }, mesh, depth, placeholder)
                .is_none()
            {
                continue;
            }
            for (name, ty) in &pass.uniforms {
                let location = state.location(gl, pass, name);
                if location.is_none() && !matches!(ty, Type::Named(_)) {
                    continue;
                }
                match name.as_str() {
                    "vsRenderState" => {
                        set_render_state(gl, state, pass, render, draw, frame.time, vertex_count);
                        continue;
                    }
                    // A model's vertex finds its particle as `index /
                    // vertexCount`, from `instance · range.y + vertex`.
                    "particle_index_range" => {
                        let stride = if model.is_some() { vertex_count } else { 0 };
                        gl.uniform_2_u32(location.as_ref(), 0, stride);
                        continue;
                    }
                    "vsMeshVariantList" => {
                        if let Some(model) = model {
                            let [count_and_max, variants @ ..] = &model.variants;
                            state.set_floats(
                                gl,
                                pass,
                                "vsMeshVariantList.m_meshVariantList_count_maxSize",
                                &count_and_max[..2],
                            );
                            for (name, variant) in MESH_VARIANTS.iter().zip(variants) {
                                state.set_floats(gl, pass, name, variant);
                            }
                        }
                        continue;
                    }
                    "vs_emitter_to_world_matrix" => {
                        let [forward, left, up, position] = draw.to_world;
                        let rows: [f32; 12] =
                            std::array::from_fn(|at| [forward, left, up, position][at % 4][at / 4]);
                        gl.uniform_matrix_3x4_f32_slice(location.as_ref(), false, &rows);
                        continue;
                    }
                    "vs_sprite_list_sprites" => {
                        let mut sprites = [[0.0f32; 4]; 15];
                        for (at, sprite) in render.sprites.iter().take(15).enumerate() {
                            sprites[at] = *sprite;
                        }
                        gl.uniform_4_f32_slice(location.as_ref(), sprites.as_flattened());
                        continue;
                    }
                    _ => {}
                }
                let value = match name.as_str() {
                    "vs_sprite_offset_and_scale" => floats(render.sprite),
                    "vs_mesh_position_compression_scale" => {
                        model.map(|model| Gen3Value::Floats(model.position[0]))
                    }
                    "vs_mesh_position_compression_offset" => {
                        model.map(|model| Gen3Value::Floats(model.position[1]))
                    }
                    "vs_mesh_uv_compression_scale_offset" => {
                        model.map(|model| Gen3Value::Floats(model.texcoord))
                    }
                    "vs_cameraVelocity" => floats([0.0; 4]),
                    "vs_sprite_list_count_and_max" => floats([render.sprite_count, 0.0, 0.0, 0.0]),
                    "vsLightingBrightDirection" | "psLightingBrightDirection" => floats(lit(0)),
                    "vsLightingBrightColor" | "psLightingBrightColor" => floats(lit(1)),
                    "vsLightingDarkColor" | "psLightingDarkColor" => floats(lit(2)),
                    "vsLightingAmbient" | "psLightingAmbient" => floats(lit(3)),
                    "psDepthFadeEnabled" => {
                        Some(Gen3Value::Integer(i32::from(bools[0] && depth.is_some())))
                    }
                    "psSphereWarpEnabled" => Some(Gen3Value::Integer(i32::from(bools[1]))),
                    "psNewSchoolFrameIndex" => Some(Gen3Value::Integer(i32::from(bools[2]))),
                    "psBlackOrWhitePointEnabled" => {
                        Some(Gen3Value::Integer(i32::from(draw.black_or_white)))
                    }
                    "psTintFactor" => floats([render.tint_factor, 0.0, 0.0, 0.0]),
                    _ => None,
                };
                match value {
                    Some(value) => crate::app::model_preview::gen3::pipeline::set_value(
                        gl,
                        location.as_ref(),
                        ty,
                        &value,
                    ),
                    None => {
                        let values = MaterialValues { material, functions: &functions };
                        state.set_shared_uniform(gl, frame, values, name, ty, size);
                    }
                }
            }
            gl.draw_arrays_instanced(
                glow::TRIANGLE_STRIP,
                0,
                vertex_count as i32,
                draw.states.len() as i32,
            );
        }
        state.end(gl);
    }
}

/// `vsRenderState.customVerts[n / 2].customVertex{n % 2}`, by register,
/// spelled once rather than formatted per system per frame.
const CUSTOM_VERTS: [&str; 10] = [
    "vsRenderState.customVerts[0].customVertex0",
    "vsRenderState.customVerts[0].customVertex1",
    "vsRenderState.customVerts[1].customVertex0",
    "vsRenderState.customVerts[1].customVertex1",
    "vsRenderState.customVerts[2].customVertex0",
    "vsRenderState.customVerts[2].customVertex1",
    "vsRenderState.customVerts[3].customVertex0",
    "vsRenderState.customVerts[3].customVertex1",
    "vsRenderState.customVerts[4].customVertex0",
    "vsRenderState.customVerts[4].customVertex1",
];

/// `vsMeshVariantList.m_meshVariants[n].m_data`, likewise.
const MESH_VARIANTS: [&str; 15] = [
    "vsMeshVariantList.m_meshVariants[0].m_data",
    "vsMeshVariantList.m_meshVariants[1].m_data",
    "vsMeshVariantList.m_meshVariants[2].m_data",
    "vsMeshVariantList.m_meshVariants[3].m_data",
    "vsMeshVariantList.m_meshVariants[4].m_data",
    "vsMeshVariantList.m_meshVariants[5].m_data",
    "vsMeshVariantList.m_meshVariants[6].m_data",
    "vsMeshVariantList.m_meshVariants[7].m_data",
    "vsMeshVariantList.m_meshVariants[8].m_data",
    "vsMeshVariantList.m_meshVariants[9].m_data",
    "vsMeshVariantList.m_meshVariants[10].m_data",
    "vsMeshVariantList.m_meshVariants[11].m_data",
    "vsMeshVariantList.m_meshVariants[12].m_data",
    "vsMeshVariantList.m_meshVariants[13].m_data",
    "vsMeshVariantList.m_meshVariants[14].m_data",
];

/// `SetMaterialRenderState` (X360 0x83AD5618): `vsRenderState`, member by
/// member.
///
/// # Safety
///
/// The context must be current on this thread, and the GL names used made in it.
unsafe fn set_render_state(
    gl: &glow::Context,
    state: &mut H4EffectGl,
    pass: &Gen3Pass,
    render: &H4ParticleRender,
    draw: &H4EmitterDraw,
    time: f32,
    vertex_count: u32,
) {
    unsafe {
        each_render_state_member(render, draw, time, vertex_count, |member, value| {
            state.set_floats(gl, pass, member, value);
        });
    }
}

/// `vsRenderState`'s members in `SetMaterialRenderState`'s order, each
/// handed to `visit` by its full uniform name.
fn each_render_state_member(
    render: &H4ParticleRender,
    draw: &H4EmitterDraw,
    time: f32,
    vertex_count: u32,
    mut visit: impl FnMut(&'static str, &[f32]),
) {
    let [main, appearance, animation] = render.flags.map(|flags| flags as f32);
    let [near_range, near_cutoff] = draw.near;
    let [edge_range, edge_cutoff] = render.edge_fade;
    visit("vsRenderState.flags_main_appearance_animation", &[main, appearance, animation]);
    // Third person, at the unzoomed field of view.
    visit("vsRenderState.firstPerson_fadeDepthMultiplier", &[0.0, 1.0]);
    // `camera offset` is not in the kit's system layout.
    visit("vsRenderState.curvature_cameraOffset", &[render.curvature, 0.0]);
    visit("vsRenderState.uvScrollRate", &[0.0, 0.0]);
    // Render seconds, coming round at four hours.
    visit("vsRenderState.gameTime", &[time.rem_euclid(14_400.0)]);
    visit("vsRenderState.billboardType", &[render.billboard as f32]);
    visit("vsRenderState.vertexCount", &[vertex_count as f32]);
    visit(
        "vsRenderState.fade.nearRange_nearCutoff_edgeRange_edgeCutoff",
        &[near_range.max(1e-4), near_cutoff, edge_range, edge_cutoff],
    );
    visit("vsRenderState.fade.farRange_farCutoff", &NO_FAR_FADE);
    for (name, value) in CUSTOM_VERTS.iter().zip(&custom_vert_registers(&render.custom_verts)) {
        visit(name, value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The spelled-out names are the ones the translated structs give the
    /// registers, so no member goes unset for a typo.
    #[test]
    fn the_spelled_out_member_names_are_the_translated_structs() {
        for (register, name) in CUSTOM_VERTS.iter().enumerate() {
            let expected = format!(
                "vsRenderState.customVerts[{}].customVertex{}",
                register / 2,
                register % 2
            );
            assert_eq!(*name, expected);
        }
        for (at, name) in MESH_VARIANTS.iter().enumerate() {
            assert_eq!(*name, format!("vsMeshVariantList.m_meshVariants[{at}].m_data"));
        }
        assert_eq!(
            CUSTOM_VERTS.len(),
            custom_vert_registers(&[[[0.0; 2]; 4]; 5]).len(),
            "a name for every register"
        );
    }
}
