//! Reach's shield impact: the model's `shield_impact` with both its explicit
//! passes, translated to read the preview's depth. The settings and constants
//! it shares with Halo 4 are in `gen3::shield`.

use crate::app::model_preview::load::TagReader;
use std::sync::Arc;

use crate::app::model_preview::frame::ModelGpuFrame;
use crate::app::model_preview::gen3::pipeline::SHIELD_DAMAGE;
use crate::app::model_preview::gen3::shield::{ShieldDraw, shield_parts};
use crate::app::model_preview::gen3::state::Gen3State;
use crate::app::model_preview::renderer::RenderCore;
use eframe::glow;

use blam_tags::TagFile;

use crate::app::model_preview::gen3::shaders::{Gen3Pass, Gen3Sources};
use crate::app::model_preview::gen3::shield::{
    DepthDecode, OSCILLATION, PLASMA, ShieldSettings, rewire_depth_decode, shield_impact_path,
};
use crate::core::hlsl::parse::TextureKind;

/// The two explicit shaders and the settings that pick between them.
#[derive(Debug)]
pub(crate) struct ReachShield {
    pub(crate) settings: ShieldSettings,
    /// Explicit shader 61, `shield_impact`.
    pass: Arc<Gen3Pass>,
    /// 119, `shield_impact_procedural_uv`.
    procedural: Option<Arc<Gen3Pass>>,
}

impl ReachShield {
    pub(crate) fn pass(&self) -> &Arc<Gen3Pass> {
        self.procedural
            .as_ref()
            .filter(|_| self.settings.procedural)
            .unwrap_or(&self.pass)
    }

    /// 61, then 119 if it translated.
    #[cfg(all(test, target_os = "macos"))]
    pub(crate) fn passes(&self) -> impl Iterator<Item = &Arc<Gen3Pass>> {
        std::iter::once(&self.pass).chain(&self.procedural)
    }
}

/// The model's shield, with both its passes, if it has one.
pub(crate) fn read_reach_shield(reader: &TagReader, model: &TagFile) -> Option<Arc<ReachShield>> {
    read_reach_shield_at(reader, &shield_impact_path(model)?)
}

/// The `shield_impact` at `path`, with both its passes (an effect's
/// `shit` part names one).
pub(crate) fn read_reach_shield_at(reader: &TagReader, path: &str) -> Option<Arc<ReachShield>> {
    let settings = ShieldSettings::read(reader, path)?;
    let mut sources = Gen3Sources::new(&reader.source);
    let pass = sources
        .explicit_pass("shield_impact")
        .and_then(|pass| shield_pass(&pass))
        .map_err(|error| reader.note(format!("Reach shield pass not translated: {error}")))
        .ok()?;
    let pass = Arc::new(pass);
    let procedural = sources
        .explicit_pass("shield_impact_procedural_uv")
        .ok()
        .and_then(|pass| shield_pass(&pass).ok())
        .map(Arc::new);
    Some(Arc::new(ReachShield {
        settings,
        pass,
        procedural,
    }))
}

/// The translated pass, made to read the preview's depth and to give its
/// vertex stage the oscillation textures; an error when the depth decode
/// it rewires is not in the translation.
fn shield_pass(pass: &Gen3Pass) -> Result<Gen3Pass, String> {
    let mut vertex = pass.vertex.clone();
    for (plasma, oscillation) in PLASMA.iter().zip(OSCILLATION) {
        vertex = vertex.replace(plasma, oscillation);
    }
    // `compute_depth_fade`: Reach's reversed float depth, in the preview's
    // terms. Its view depth (`view_depth` of the soft particles) runs from the
    // orbit point; the eye sits `.w` before it, and `.z` scales to world units.
    let mut textures = pass.textures.clone();
    textures.extend(
        OSCILLATION
            .iter()
            .map(|name| ((*name).to_owned(), TextureKind::Flat)),
    );
    let mut shield = Gen3Pass {
        fullscreen: false,
        vertex,
        pixel: pass.pixel.clone(),
        uniforms: pass.uniforms.clone(),
        textures,
    };
    rewire_depth_decode(
        &mut shield,
        DepthDecode {
            line: "float l_scene_depth = (1.0 / (depth_constants.z - (l_depth_value.x * depth_constants.y)));",
            sampled: "l_depth_value",
            scene: "l_scene_depth",
            anchor: "uniform sampler2D depth_buffer;",
        },
    )?;
    Ok(shield)
}

/// `c_render_shield::render_object_internal`: every part that takes the
/// shield, through 61 or 119, added over what lies behind with no depth
/// written and no face culled.
///
/// # Safety
///
/// The context must be current on this thread, and the GL names used made in it.
pub(in crate::app::model_preview) unsafe fn draw_reach_shield(
    pipeline: &mut Gen3State,
    core: &mut RenderCore,
    gl: &glow::Context,
    frame: &ModelGpuFrame,
    slot: usize,
) {
    let Some(shield) = frame.preview.reach.shield.clone() else {
        return;
    };
    let damage = frame
        .function_values
        .as_ref()
        .and_then(|values| values.get(SHIELD_DAMAGE))
        .copied()
        .unwrap_or(0.0);
    if !shield.settings.showing(damage) {
        return;
    }
    let parts = shield_parts(core, frame);
    if parts.is_empty() {
        return;
    }
    let (low, high) = (frame.preview.bounds_min, frame.preview.bounds_max);
    let center = std::array::from_fn(|axis| (low[axis] + high[axis]) * 0.5);
    let state = shield
        .settings
        .state(damage, frame.time, frame.function_values.as_ref());
    let values = shield.settings.values(&state, center);
    let draw = ShieldDraw {
        parts: &parts,
        pass: shield.pass(),
        values,
    };
    unsafe { pipeline.draw_shield_parts(core, gl, frame, slot, &draw) }
}
