//! The HUD's shader passes as wgpu stages: GLSL 450 that naga reads, under
//! the binding convention (`core/shader_interface.rs`).
//!
//! - **Halo 3, ODST and Reach** draw through the kit's own HUD shaders,
//!   translated and linked by the HLSL emitter's wgpu back end
//!   ([`chud_pass`]).
//! - **Halo 2 and CE** draw their pixel stage (Halo 2's translated
//!   `pixel_shaders_dx9` pass, CE's small pass of our own) through
//!   `wgpu_pixel_stage`, over [`FLAT_VERTEX`], our own stand-in for the
//!   game's `screen` vertex shader.
//! - **Bitmaps** ([`Look::Bitmaps`](super::scene::Look)) draw each bitmap as
//!   it is, bent through the curvature by [`BITMAPS_VERTEX`].
//!
//! Every vertex stage also reads the HUD's own block ([`HUD_BLOCK`], group 0
//! binding 1, beside the pass's own block at binding 0): its placement, for
//! our vertex stages, and [`HudVertex::clip`], which every stage applies
//! last. The preview draws the whole screen even where it reaches past the
//! window's edges (zoomed in), and a wgpu viewport can't reach past them,
//! so the stage maps the whole screen's clip space onto the part in view.

use std::fmt::Write as _;
use std::sync::{Arc, LazyLock};

use blam_render::rasterizer::rasterizer_shader_definitions_halo2::H2_VARYINGS;
use blam_shade::hlsl::emit::LinkedPass;
use blam_shade::hlsl::wgpu_layout::{attribute_location, varying_location};
use blam_shade::interface::{Attribute, ValueType, WgpuInterface};
use blam_shade::translate::wgpu_pixel_stage;
use blam_render::rasterizer::rasterizer_shader_definitions_gen3::Gen3Sources;
use blam_tags::render_method::dialect::RenderMethodDialect;

/// One of the HUD's shaders, `file` (`chud_meter`), translated and linked
/// for wgpu: Halo 3's `shaders\<file>`, Reach's `shaders\chud\<file>`. HUD
/// quads are `s_chud_vertex_simple`, a 2D position and a texture
/// coordinate; the motion sensor's carry a colour too (`fancy`).
pub(crate) fn chud_pass(sources: &mut Gen3Sources, file: &str) -> Result<LinkedPass, String> {
    use blam_shade::hlsl::emit::{Backend, Stage, TranslateOptions, link};
    use blam_shade::shader_compiler::{shader_compiler_gen3::VERTEX_SKINNED, shader_define_gen3::base_defines};
    let dialect = sources.dialect();
    let main = match dialect {
        RenderMethodDialect::Halo3 => format!("#include \"{file}.hlsl\"\n"),
        RenderMethodDialect::Reach => format!("#include \"chud\\{file}.hlsl\"\n"),
    };
    let vertex_type = if file == "chud_sensor" { "s_chud_vertex_fancy" } else { "s_chud_vertex_simple" };
    let defines = |stage| {
        let mut defines = base_defines(dialect, VERTEX_SKINNED, stage);
        for (name, value) in &mut defines {
            match name.as_str() {
                "vertex_type" => vertex_type.clone_into(value),
                "deform" => "deform_chud".clone_into(value),
                _ => {}
            }
        }
        defines
    };
    let wgpu = TranslateOptions { backend: Backend::Wgpu450, ..TranslateOptions::default() };
    let vertex = sources.compile_for(wgpu, &defines(Stage::Vertex), &main, "default_vs", Stage::Vertex)?;
    let pixel = sources.compile_for(wgpu, &defines(Stage::Pixel), &main, "default_ps", Stage::Pixel)?;
    // A widget draws its one bitmap through every sampler: one state.
    let states: Vec<(&str, u32)> =
        vertex.textures.iter().chain(&pixel.textures).map(|(name, _)| (name.as_str(), 0)).collect();
    link(&vertex, &pixel, &states)
}

/// A HUD pass, ready for a pipeline.
pub(crate) struct HudPass {
    pub(crate) vertex: String,
    pub(crate) pixel: String,
    /// The pass's own bindings (its block at group 0 binding 0, its
    /// textures in group 1) and the vertex stage's attributes.
    pub(crate) interface: WgpuInterface,
}

/// The HUD's own block: what [`HudVertex`] writes.
const HUD_BLOCK: &str = "layout(std140, set = 0, binding = 1) uniform HudVertex {
    vec4 clip;
    vec4 screen_size;
    vec4 scale_and_offset;
    vec4 transform1;
    vec4 transform2;
    vec4 texture_transform;
    vec4 basis_01;
    vec4 basis_23;
    vec4 basis_45;
    vec4 basis_67;
    vec4 basis_8;
} hud;
";

/// The HUD's own block's values, in [`HUD_BLOCK`]'s order.
#[derive(Clone, Copy, Default)]
pub(crate) struct HudVertex {
    /// The whole screen's clip space onto the part in view: `xy` the
    /// scale, `zw` the offset.
    pub(crate) clip: [f32; 4],
    /// The rest as the game's uniforms of the same names (`chud_*`).
    pub(crate) screen_size: [f32; 4],
    pub(crate) scale_and_offset: [f32; 4],
    pub(crate) transform1: [f32; 4],
    pub(crate) transform2: [f32; 4],
    pub(crate) texture_transform: [f32; 4],
    pub(crate) basis: [[f32; 4]; 5],
}

/// [`HUD_BLOCK`]'s size in bytes.
pub(crate) const HUD_BLOCK_BYTES: u64 = 176;

impl HudVertex {
    /// The block's bytes.
    pub(crate) fn bytes(&self) -> Vec<u8> {
        let rows = [
            self.clip,
            self.screen_size,
            self.scale_and_offset,
            self.transform1,
            self.transform2,
            self.texture_transform,
        ];
        rows.iter().chain(&self.basis).flatten().flat_map(|value| value.to_ne_bytes()).collect()
    }
}

/// What every vertex stage does last: [`HudVertex::clip`], and a depth
/// inside wgpu's range (0 to 1, where GL's runs from -1).
const FIT_CLIP: &str = "    gl_Position.xy = gl_Position.xy * hud.clip.xy + hud.clip.zw * gl_Position.w;
    gl_Position.z = 0.5 * gl_Position.w;
";

/// `vertex`, a 450 stage, with the HUD's block and [`FIT_CLIP`] after its
/// own `main`.
fn fitted(vertex: &str) -> Result<String, String> {
    let (version, rest) = vertex.split_once('\n').ok_or("an empty vertex stage")?;
    if !rest.contains("void main()") {
        return Err("a vertex stage with no main".to_owned());
    }
    let rest = rest.replacen("void main()", "void hud_stage_main()", 1);
    Ok(format!("{version}\n{HUD_BLOCK}{rest}\nvoid main() {{\n    hud_stage_main();\n{FIT_CLIP}}}\n"))
}

impl HudPass {
    /// A Halo 3, ODST or Reach HUD shader, as the emitter linked it.
    pub(crate) fn of_linked(linked: LinkedPass) -> Result<Self, String> {
        Ok(Self { vertex: fitted(&linked.vertex)?, pixel: linked.pixel, interface: linked.interface })
    }

    /// `pixel`, a GL pixel stage reading [`H2_VARYINGS`], over
    /// [`FLAT_VERTEX`].
    pub(crate) fn flat(pixel: &str) -> Result<Self, String> {
        let (pixel, mut interface) = wgpu_pixel_stage(pixel, &H2_VARYINGS)?;
        interface.attributes = attributes();
        Ok(Self { vertex: FLAT_VERTEX.clone(), pixel, interface })
    }
}

/// The vertex attributes of [`FLAT_VERTEX`] and [`BITMAPS_VERTEX`].
fn attributes() -> Vec<Attribute> {
    ["POSITION0", "TEXCOORD0"]
        .iter()
        .filter_map(|semantic| {
            let location = attribute_location(semantic)?;
            Some(Attribute { semantic: (*semantic).to_owned(), location, ty: ValueType::Vec2 })
        })
        .collect()
}

/// A vertex stage's head: its version, the HUD's block, its two attributes.
fn vertex_head() -> String {
    let mut head = format!("#version 450 core\n{HUD_BLOCK}");
    for attribute in attributes() {
        let _ = writeln!(head, "layout(location = {}) in vec2 a_{};", attribute.location, attribute.semantic);
    }
    head
}

/// The varying at `semantic`'s location.
fn varying(ty: &str, name: &str, semantic: &str) -> String {
    format!("layout(location = {}) out {ty} {name};\n", varying_location(semantic).unwrap_or_default())
}

/// The flat screen's vertex stage (Halo 2 and CE): placed and fitted as
/// the preview places its bitmaps, handing the pixel stage what Halo 2's
/// `screen` vertex shader does (the bitmap's coordinates, white).
static FLAT_VERTEX: LazyLock<String> = LazyLock::new(|| {
    let mut source = vertex_head();
    for (name, semantic) in H2_VARYINGS {
        let ty = if name == "v_fog" { "float" } else { "vec4" };
        source.push_str(&varying(ty, name, semantic));
    }
    source.push_str(
        "void main() {
    vec4 local = vec4(a_POSITION0, 0.0, 1.0);
    vec2 share = vec2(dot(local, hud.transform1), dot(local, hud.transform2)) / hud.screen_size.zw;
    vec2 pixel = hud.scale_and_offset.xz + hud.scale_and_offset.yw * 2.0 * share;
    gl_Position = vec4(2.0 * pixel.x / hud.screen_size.x - 1.0, 1.0 - 2.0 * pixel.y / hud.screen_size.y, 0.0, 1.0);
    v_tc0 = vec4(a_TEXCOORD0 * hud.texture_transform.xy + hud.texture_transform.zw, 0.0, 1.0);
    v_color0 = vec4(1.0);
    v_color1 = vec4(0.0);
    v_tc1 = v_tc0;
    v_tc2 = v_tc0;
    v_tc3 = v_tc0;
    v_tc4 = vec4(0.0);
    v_tc5 = vec4(0.0);
    v_tc6 = vec4(0.0);
    v_tc7 = vec4(0.0);
    v_fog = 0.0;
",
    );
    source.push_str(FIT_CLIP);
    source.push_str("}\n");
    source
});

/// [`Look::Bitmaps`](super::scene::Look): the quad placed as the HUD's own
/// vertex shader places it, bent through the curvature's basis as the
/// game's shaders bend it (a flat basis leaves it as it is).
static BITMAPS_VERTEX: LazyLock<String> = LazyLock::new(|| {
    let mut source = vertex_head();
    source.push_str(&varying("vec4", "v_tc0", "TEXCOORD0"));
    source.push_str(
        "void main() {
    vec4 local = vec4(a_POSITION0, 0.0, 1.0);
    vec2 share = vec2(dot(local, hud.transform1), dot(local, hud.transform2)) / hud.screen_size.zw;
    float x = 2.0 * share.x - 1.0;
    float y = 2.0 * share.y - 1.0;
    vec2 bent = x * x * y * y * hud.basis_01.xy + x * x * y * hud.basis_01.zw
        + x * x * hud.basis_23.xy + x * y * y * hud.basis_23.zw
        + x * y * hud.basis_45.xy + x * hud.basis_45.zw
        + y * y * hud.basis_67.xy + y * hud.basis_67.zw + hud.basis_8.xy;
    vec2 pixel = hud.scale_and_offset.xz + hud.scale_and_offset.yw * (1.0 + bent);
    gl_Position = vec4(2.0 * pixel.x / hud.screen_size.x - 1.0, 1.0 - 2.0 * pixel.y / hud.screen_size.y, 0.0, 1.0);
    v_tc0 = vec4(a_TEXCOORD0 * hud.texture_transform.xy + hud.texture_transform.zw, 0.0, 1.0);
",
    );
    source.push_str(FIT_CLIP);
    source.push_str("}\n");
    source
});

/// [`Look::Bitmaps`](super::scene::Look)' pixel stage: the bitmap's own
/// colour, faded by `c0.w`, the widget's alpha.
const BITMAPS_PIXEL: &str = "#version 330
uniform sampler2D s0;
uniform vec4 c0;
in vec4 v_tc0;
out vec4 out_color;
void main() {
    vec4 color = texture(s0, v_tc0.xy);
    out_color = vec4(color.rgb, color.a * c0.w);
}
";

/// [`BITMAPS_PIXEL`] over [`BITMAPS_VERTEX`], or why it couldn't be made.
pub(crate) static BITMAPS_PASS: LazyLock<Result<Arc<HudPass>, String>> = LazyLock::new(|| {
    let (pixel, mut interface) = wgpu_pixel_stage(BITMAPS_PIXEL, &[("v_tc0", "TEXCOORD0")])?;
    interface.attributes = attributes();
    Ok(Arc::new(HudPass { vertex: BITMAPS_VERTEX.clone(), pixel, interface }))
});

#[cfg(test)]
mod tests {
    use super::*;
    use blam_shade::hlsl::emit::Stage;
    use blam_shade::hlsl::naga_check::naga_check;

    /// The HUD's own passes are GLSL naga reads, and their block is the
    /// size [`HudVertex::bytes`] writes.
    #[test]
    fn the_huds_own_passes_validate() {
        let bitmaps = BITMAPS_PASS.as_ref().unwrap();
        for (source, stage) in [(&bitmaps.vertex, Stage::Vertex), (&bitmaps.pixel, Stage::Pixel), (&*FLAT_VERTEX, Stage::Vertex)] {
            naga_check(source, stage).unwrap_or_else(|error| panic!("{error}\n{source}"));
        }
        let ce = HudPass::flat(super::super::read_ce::CE_PIXEL).unwrap();
        naga_check(&ce.pixel, Stage::Pixel).unwrap_or_else(|error| panic!("{error}\n{}", ce.pixel));
        assert_eq!(HudVertex::default().bytes().len() as u64, HUD_BLOCK_BYTES);
    }
}
