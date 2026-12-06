//! Point lights, baked to the register rows the shader passes read.

use crate::app::model_preview::frame::ModelGpuFrame;
use crate::app::model_preview::load::TagReader;
use crate::app::model_preview::dx9::binds::Dx9Binds;
use crate::app::model_preview::dx9::passes::Dx9DrawPass;
use crate::app::model_preview::dx9::stage::Dx9VertexStage;
use crate::app::model_preview::gl::program::Linked;
use super::flare::read_flare;
use super::light::CeLight;
use super::{UNSET, argb, dot, has_flag, RgbInterpolation};
use eframe::glow::{self, HasContext as _};
use std::sync::Arc;

pub(crate) use crate::app::model_preview::dx9::stage::CE_POINT_LIGHT_ROWS;

/// `lights_prepare_for_object_dynamic` for one object: the two lights strongest
/// at `center`, within `reach` of their radius.
pub(in crate::app::model_preview) fn point_light_rows(
    lights: &[CeLight],
    object: u8,
    center: [f32; 3],
    reach: f32,
    state: impl Fn(u8) -> ([f32; 4], [[f32; 3]; 4]),
    bones: Option<&[[f32; 4]]>,
) -> [[f32; 4]; CE_POINT_LIGHT_ROWS] {
    let mut found: Vec<([[f32; 4]; 3], f32)> = Vec::new();
    for light in lights {
        if light.spares_owner && light.object == object {
            continue;
        }
        let (outputs, colors) = state(light.object);
        let Some((rows, radius)) = light.point_rows(&outputs, &colors, bones) else {
            continue;
        };
        let offset: [f32; 3] = std::array::from_fn(|axis| rows[0][axis] - center[axis]);
        let distance = dot(offset, offset).sqrt();
        if distance >= radius + reach {
            continue;
        }
        let brightness = (rows[2][0] + rows[2][1] + rows[2][2]) / 3.0;
        found.push((
            rows,
            brightness * (1.0 - distance * distance / (radius * radius)),
        ));
    }
    found.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut out = [[0.0; 4]; CE_POINT_LIGHT_ROWS];
    for (index, (rows, _)) in found.iter().take(2).enumerate() {
        out[index * 3..index * 3 + 3].copy_from_slice(rows);
    }
    out
}

/// What tool's light postprocess makes of a pair of `falloff` and `cutoff`
/// angles: their cosines, or none for a light that shines all ways.
pub(super) fn baked_cone(falloff: f32, cutoff: f32) -> Option<[f32; 2]> {
    use std::f32::consts::PI;
    let (falloff, cutoff) = if cutoff < UNSET {
        (PI, PI)
    } else {
        (falloff.min(PI), cutoff.min(PI))
    };
    let falloff = if falloff > cutoff { 0.0 } else { falloff };
    (falloff < PI).then(|| [falloff.cos(), cutoff.cos()])
}

/// The same for color bounds with nothing in them, which turn white. Only the
/// color channels count; alpha stays.
pub(super) fn baked_colors(mut lower: [f32; 4], mut upper: [f32; 4]) -> ([f32; 4], [f32; 4]) {
    if lower[..3]
        .iter()
        .chain(&upper[..3])
        .all(|channel| *channel < UNSET)
    {
        lower[..3].fill(1.0);
        upper[..3].fill(1.0);
    }
    (lower, upper)
}

/// A `light` tag as tool's postprocess leaves it, placed nowhere yet.
pub(super) fn read_light_tag(reader: &TagReader, path: &str) -> Option<CeLight> {
    let light = reader.load(path, "light", *b"ligh").ok()?;
    let root = light.root();
    let flare_path = root
        .read_tag_ref_path("lens flare")
        .filter(|flare| !flare.is_empty());
    let flare = flare_path
        .and_then(|flare| read_flare(reader, &flare))
        .map(Arc::new);
    // Tags on disk lack what tool's postprocess gives them for the game.
    let modifier = root.read_real_bounds("radius modifier");
    let radius_bounds = if modifier.lower < UNSET && modifier.upper < UNSET {
        [1.0, 1.0]
    } else {
        [modifier.lower, modifier.upper]
    };
    let radius = root
        .read_real("radius")
        .filter(|radius| *radius != 0.0)
        .unwrap_or(1.0);
    let angle = |name: &str| root.read_real(name).unwrap_or(0.0);
    let (lower, upper) = baked_colors(
        argb(root, "color lower bound"),
        argb(root, "color upper bound"),
    );
    Some(CeLight {
        object: 0,
        node: 0,
        position: [0.0; 3],
        forward: [1.0, 0.0, 0.0],
        marker_scale: 1.0,
        primary: None,
        change_color: None,
        lower,
        upper,
        interpolation: RgbInterpolation {
            hsv: has_flag(root, "interpolation flags", "blend in hsv"),
            long_way: has_flag(root, "interpolation flags", "...more colors"),
        },
        dynamic: has_flag(root, "flags", "dynamic"),
        spares_owner: has_flag(root, "flags", "don't light own object"),
        radius,
        radius_bounds,
        cone: baked_cone(angle("falloff angle"), angle("cutoff angle")),
        flare,
        fixed: None,
    })
}

/// Halo CE's own part of a dx9 pass's uniforms: the two point lights on each
/// object, and the key light that follows the camera.
#[derive(Default)]
pub(in crate::app::model_preview) struct CePointBinds {
    /// The frame's point lights with those its effects have made, which
    /// only the drawing knows; none while effects make no lights.
    pub(in crate::app::model_preview) now: Option<Vec<[[f32; 4]; CE_POINT_LIGHT_ROWS]>>,
}

/// Whether `pass` is lit through Halo CE's model stages.
fn is_ce_lit(pass: &Dx9DrawPass) -> bool {
    matches!(
        pass.stage,
        Dx9VertexStage::CeModel | Dx9VertexStage::CeGlassLit
    )
}

impl Dx9Binds for CePointBinds {
    /// A Halo CE detail object's vertex constants.
    unsafe fn bind_own_stage(
        &self,
        gl: &glow::Context,
        frame: &ModelGpuFrame,
        program: &Linked,
        pass: &Dx9DrawPass,
    ) {
        if let (Dx9VertexStage::DetailObject(_), Some(set)) = (pass.stage, frame.preview.decorators.as_ref())
            && let Some(collection) = &set.halo_ce
        {
            let constants =
                crate::app::model_preview::decorators::halo_ce_vertex_constants(frame, collection, set.layout.fade);
            // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
            unsafe {
                let location = program.location(gl, "c");
                gl.uniform_4_f32_slice(location.as_ref(), constants.as_flattened());
            }
        }
    }

    /// Halo CE's game shaders keep their constants in one register array
    /// (`shader_translate::ce`).
    unsafe fn own_register_location(
        &self,
        gl: &glow::Context,
        program: glow::NativeProgram,
        register: u32,
    ) -> Option<glow::NativeUniformLocation> {
        // SAFETY: the GL context is current: the `gl` module's `# Safety` contract.
        unsafe {
            gl.get_uniform_location(
                program,
                &format!("{}[{register}]", crate::core::shader_translate::ce::REGISTER_ARRAY),
            )
        }
    }

    unsafe fn bind_own_lights(
        &self,
        gl: &glow::Context,
        frame: &ModelGpuFrame,
        material: usize,
        program: &Linked,
        pass: &Dx9DrawPass,
    ) {
        if !is_ce_lit(pass) {
            return;
        }
        let object = frame
            .preview
            .materials
            .get(material)
            .map_or(0, |material| material.object);
        unsafe {
            let location = program.location(gl, "u_ce_point");
            let points = self.now.as_ref().unwrap_or(&frame.ce.points);
            let rows = points.get(usize::from(object)).copied().unwrap_or_default();
            gl.uniform_4_f32_slice(location.as_ref(), rows.as_flattened());
        }
    }

    fn light_follows_camera(&self, frame: &ModelGpuFrame, pass: &Dx9DrawPass) -> bool {
        is_ce_lit(pass) && frame.light_follows_camera
    }
}
