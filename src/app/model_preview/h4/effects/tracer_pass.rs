//! Halo 4's tracers on the GPU (`TracerGpu::Render`, X360 0x83B3E870, MCC
//! 0x1408E9A10): a tracer's packed profiles in a buffer texture, each strip
//! of its shape an instance of a `2N`-vertex triangle strip, through its
//! material's `tracer` pass with `SetMaterialState`'s overall state (X360
//! 0x829E14B0) and a strip of rows in order.

use super::super::super::h4::materials::H4EffectMaterial;
use super::super::effects::gl::{EffectStates, H4EffectCx, MaterialValues, material_functions};
use super::super::tracers::H4TracerDraw;
use crate::core::hlsl::parse::Type;
use eframe::glow::{self, HasContext};

/// `k_maxRowsPerInstance`.
const ROWS_PER_STRIP: usize = 8;

/// `vs_tracerStrip.row`: the profiles fill the buffer in strip order, so
/// row `n` of the strip is buffer row `n`.
fn strip_rows() -> [f32; ROWS_PER_STRIP] {
    std::array::from_fn(|row| row as f32)
}

/// `vs_tracerOverallState.inputs[n].value`, spelled once rather than
/// formatted per tracer per frame. `inputs[18]`, the invalid state, is past
/// the 32 registers and not sent.
const INPUTS: [&str; 18] = [
    "vs_tracerOverallState.inputs[0].value",
    "vs_tracerOverallState.inputs[1].value",
    "vs_tracerOverallState.inputs[2].value",
    "vs_tracerOverallState.inputs[3].value",
    "vs_tracerOverallState.inputs[4].value",
    "vs_tracerOverallState.inputs[5].value",
    "vs_tracerOverallState.inputs[6].value",
    "vs_tracerOverallState.inputs[7].value",
    "vs_tracerOverallState.inputs[8].value",
    "vs_tracerOverallState.inputs[9].value",
    "vs_tracerOverallState.inputs[10].value",
    "vs_tracerOverallState.inputs[11].value",
    "vs_tracerOverallState.inputs[12].value",
    "vs_tracerOverallState.inputs[13].value",
    "vs_tracerOverallState.inputs[14].value",
    "vs_tracerOverallState.inputs[15].value",
    "vs_tracerOverallState.inputs[16].value",
    "vs_tracerOverallState.inputs[17].value",
];

/// `vs_tracerOverallState`, member by member, in `SetMaterialState`'s order,
/// each handed to `visit` by its full uniform name.
fn each_overall_member(draw: &H4TracerDraw, mut visit: impl FnMut(&'static str, &[f32])) {
    visit("vs_tracerOverallState.profileShape", &[draw.shape]);
    visit("vs_tracerOverallState.ngonSides", &[draw.ngon_sides]);
    visit("vs_tracerOverallState.appearanceFlags", &[draw.appearance]);
    visit("vs_tracerOverallState.numProfiles", &[draw.states.len() as f32]);
    visit("vs_tracerOverallState.percentileStep", &[draw.percentile_step]);
    visit("vs_tracerOverallState.cappedLength", &[draw.capped_length]);
    visit("vs_tracerOverallState.offset", &[draw.offset]);
    visit(
        "vs_tracerOverallState.localSpaceOffset_gameTime",
        &[0.0, 0.0, 0.0, draw.game_time],
    );
    visit("vs_tracerOverallState.uvTilingRate", &draw.uv_tiling);
    visit("vs_tracerOverallState.uvScrollRate", &draw.uv_scroll);
    visit("vs_tracerOverallState.uvOffset", &draw.uv_offset);
    visit("vs_tracerOverallState.origin", &draw.origin);
    visit("vs_tracerOverallState.direction", &draw.direction);
    visit(
        "vs_tracerOverallState.fade._originRange_originCutoff_edgeRange_edgeCutoff",
        &draw.fade,
    );
    for (name, value) in INPUTS.iter().zip(&draw.inputs) {
        visit(name, &[*value]);
    }
}

/// Draw one tracer, through `material`, into the bound light target.
///
/// # Safety
///
/// The context must be current on this thread, and the GL names used made in it.
pub(in crate::app::model_preview) unsafe fn draw_h4_tracer(
    cx: &mut H4EffectCx<'_>,
    material: &H4EffectMaterial,
    draw: &H4TracerDraw,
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
    let pass = &*material.pass;
    // `Render` skips one profile or fewer.
    let count = draw.states.len();
    if count <= 1 || draw.strips == 0 {
        return;
    }
    unsafe {
        if state.begin(gl, material).is_none() {
            return;
        }
        let buffer = "vs_tracer_profile_state_buffer";
        if state
            .bind_textures(gl, material, EffectStates { buffer, states: &draw.states }, None, depth, placeholder)
            .is_none()
        {
            // `begin` has set the effect's blend, mask and culling: put them
            // back as a drawn one does, as the particle pass does.
            state.end(gl);
            return;
        }
        let functions = material_functions(frame, material, object);
        for (name, ty) in &pass.uniforms {
            match name.as_str() {
                "vs_tracerOverallState" => {
                    each_overall_member(draw, |member, value| {
                        state.set_floats(gl, pass, member, value);
                    });
                }
                "vs_tracerStrip" => {
                    let location = state.location(gl, pass, "vs_tracerStrip.row[0]");
                    gl.uniform_1_f32_slice(location.as_ref(), &strip_rows());
                }
                _ => {
                    if state.location(gl, pass, name).is_none() && !matches!(ty, Type::Named(_)) {
                        continue;
                    }
                    let values = MaterialValues { material, functions: &functions };
                    state.set_shared_uniform(gl, frame, values, name, ty, size);
                }
            }
        }
        gl.draw_arrays_instanced(
            glow::TRIANGLE_STRIP,
            0,
            2 * count as i32,
            draw.strips as i32,
        );
        state.end(gl);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draw() -> H4TracerDraw {
        H4TracerDraw {
            shape: 1.0,
            ngon_sides: 0.0,
            appearance: 64.0,
            percentile_step: 0.25,
            capped_length: 4.0,
            offset: 0.0,
            game_time: 2.5,
            uv_tiling: [1.0, 1.0],
            uv_scroll: [-7.0, 0.0],
            uv_offset: [0.3, 0.0],
            origin: [1.0, 2.0, 3.0],
            direction: [0.0, 0.0, 1.0],
            fade: [0.2, 3.0, 0.0, 0.0],
            inputs: std::array::from_fn(|index| index as f32),
            strips: 2,
            states: vec![[0; 16]; 5],
        }
    }

    /// The members go by the names the translated struct gives them; the
    /// game time rides in `.w` of the local-space offset, and the invalid
    /// state is not sent.
    #[test]
    fn the_overall_state_goes_member_by_member() {
        let mut members = Vec::new();
        each_overall_member(&draw(), |member, value| members.push((member, value.to_vec())));
        let value = |name: &str| {
            members
                .iter()
                .find(|(member, _)| *member == format!("vs_tracerOverallState.{name}"))
                .map(|(_, value)| value.clone())
        };
        assert_eq!(value("numProfiles"), Some(vec![5.0]));
        assert_eq!(
            value("localSpaceOffset_gameTime"),
            Some(vec![0.0, 0.0, 0.0, 2.5])
        );
        assert_eq!(value("uvScrollRate"), Some(vec![-7.0, 0.0]));
        assert_eq!(value("inputs[17].value"), Some(vec![17.0]));
        assert_eq!(value("inputs[18].value"), None);
        assert_ne!(value("inputs[16].value"), value("inputs[17].value"));
    }

    #[test]
    fn the_strip_puts_each_profile_at_its_own_state() {
        let rows = strip_rows();
        for profile in [0usize, 15, 16, 127] {
            assert_eq!(rows[profile / 16] as usize * 16 + profile % 16, profile);
        }
    }
}
