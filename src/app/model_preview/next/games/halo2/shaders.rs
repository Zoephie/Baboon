//! Halo 2's dx9 passes as wgpu stages (H2-B): the GL preview's own vertex
//! stage text (`dx9/stage`, `Dx9VertexStage::source`) and its translated
//! pixel stage (`shader_translate::h2`, the `Dx9DrawPass`'s fragment),
//! rewritten for the binding convention (`blam_shade::interface`) and
//! linked into one pass with one uniform block.
//!
//! What the rewrite does, and nothing more, so the GL preview stays the
//! pixel oracle of the same text:
//!
//! - **Uniforms.** Every loose `uniform` of either stage becomes a member of
//!   one std140 block (`hlsl_Params`, group 0 binding 0), declared alike in
//!   both stages, with the executor's 96-byte header first
//!   ([`HEADER_MEMBERS`]): view-projection, eye, params.
//! - **Attributes and varyings.** The vertex stage's `a_*` inputs sit at the
//!   fixed locations of their semantics (`core::hlsl::wgpu`), its `v_*`
//!   outputs at the locations the pixel stage's inputs have
//!   ([`H2_VARYINGS`], the same table `shader_translate::h2` uses). The GL
//!   prelude's own outputs (`v_uv`, `v_normal`, ...), which no pass reads,
//!   become private globals.
//! - **Clip space.** `gl_Position = clip_position(...)` becomes
//!   [`BABOON_CLIP`]: under the object view's `GlFixup` (header `params.x`)
//!   the GL preview's own projection with the reversed-depth fix-up
//!   `z = (w - z) / 2`; under the level view's `Direct` depth the header's
//!   view-projection. Then the pass's decal bias (`baboon_depth_bias`, the
//!   GL `polygon_offset` of `depth_bias × DEPTH_UNITS`, which moves window
//!   depth by `depth_bias`; reversed depth moves it the other way), then the
//!   y turn every renderer stage makes (FrontFace `Cw`). The turn keeps the
//!   targets in GL's rows, so a varying computed from `gl_Position` (the
//!   texaccum and frame-copy reads) must read GL's clip: every pass, the
//!   object path's ([`pass_stages`], SW-H2CE) and the level path's
//!   ([`level_pass_stages`], [`link`], F3-H2CE), turns after the GL `main`
//!   ([`ClipTurn::AfterMain`]); read after the turn it would land on the
//!   mirror row (`1 − v`). [`ClipTurn::InClip`] is kept for the tests'
//!   control.
//!
//! - **PRT** (SW-H2b): the PRT stages' cluster and weights inputs are rows
//!   of [`H2_ATTRIBUTES`] (`TEXCOORD1`, `TEXCOORD2`: the level's world
//!   lightmap inputs' locations, which no object stage reads), fed by the
//!   object mesh's PRT stream (`materials::h2_prt_stream`). The level path
//!   ([`level_pass_stages`]) refuses them: the level vertex carries no PRT
//!   stream.
//! - **Self shadow** (SW-H2b, `dx9::shadow`): the caster's own clip write
//!   (`gl_Position = u_shadow_matrix * …`, after the camera's) goes through
//!   [`BABOON_SHADOW_CLIP`] (reversed depth, the y turn) into the shadow
//!   map; the mask's read of the map is turned back into GL's depth
//!   ([`SHADOW_MASK_READ`]), the map storing reversed depth.
//! - **Gel mask** (`h2/shaders/gel_mask.frag`): its output `color` gets
//!   location 0.
//!
//! Refused: a decorator's own vertex source and Halo CE's stages.

use std::fmt::Write as _;
use std::sync::Arc;

use blam_render::render_methods::render_method_submit_dx9::Dx9DrawPass;
use blam_render::render_methods::render_method_submit_dx9::PASS_GLSL_VERSION;
use blam_render::rasterizer::dx9::compile_vertex_shaders::vertex_stage::Dx9VertexStage;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
use blam_render::render::render::HEADER_BYTES;
use blam_shade::hlsl::wgpu_layout::{Layout, attribute_location, uniform_block, varying_location};
use blam_shade::interface::{Attribute, ValueType, WgpuInterface};
use blam_shade::translate::wgpu_pixel_stage;

/// Each `v_` varying's semantic: the vertex stage's `oD0`, `oD1`, `oT0`..`oT7`
/// and fog, as `shader_translate::h2` names the pixel stage's inputs.
pub const H2_VARYINGS: [(&str, &str); 11] = [
    ("v_color0", "COLOR0"),
    ("v_color1", "COLOR1"),
    ("v_tc0", "TEXCOORD0"),
    ("v_tc1", "TEXCOORD1"),
    ("v_tc2", "TEXCOORD2"),
    ("v_tc3", "TEXCOORD3"),
    ("v_tc4", "TEXCOORD4"),
    ("v_tc5", "TEXCOORD5"),
    ("v_tc6", "TEXCOORD6"),
    ("v_tc7", "TEXCOORD7"),
    ("v_fog", "FOG0"),
];

/// The GL prelude's attributes (`renderer/shaders/model.vert`) by semantic:
/// the preview's own vertex, which [`h2_skinned_layout`](super::materials::h2_skinned_layout) lays out.
/// The last three are the level's world lightmap stages' (LV-2,
/// `h2::shader::level_resolve`): the lightmap UV, the incident radiosity and
/// the bucket colour, which `structure::h2_level_layout` lays out.
/// The last two are the PRT stages' cluster and weights (`dx9/stage/shaders/
/// prt.glsl`, the GL preview's attributes 14 and 15, fed by `H2PrtStream`),
/// at the level's lightmap UV and radiosity locations, which no object stage
/// reads (SW-H2b; SW-H2 renamed them in `materials` instead).
pub const H2_ATTRIBUTES: [(&str, &str); 12] = [
    ("a_position", "POSITION0"),
    ("a_normal", "NORMAL0"),
    ("a_texcoord", "TEXCOORD0"),
    ("a_tangent", "TANGENT0"),
    ("a_binormal", "BINORMAL0"),
    ("a_node_indices", "BLENDINDICES0"),
    ("a_node_weights", "BLENDWEIGHT0"),
    ("a_lightmap_texcoord", "TEXCOORD1"),
    ("a_incident_radiosity", "TEXCOORD2"),
    ("a_lightmap_color", "COLOR0"),
    ("a_prt_cluster", "TEXCOORD1"),
    ("a_prt_weights", "TEXCOORD2"),
];

/// The header the executor writes first in every block
/// (`stages/executor.rs`, `header`), as block members.
pub const HEADER_MEMBERS: [(&str, ValueType); 3] =
    [("baboon_draw_view_projection", ValueType::Mat4), ("baboon_draw_eye", ValueType::Vec4), ("baboon_draw_params", ValueType::Vec4)];
const _: () = assert!(HEADER_BYTES == 64 + 16 + 16, "HEADER_MEMBERS must cover the executor's header exactly");

/// The member carrying the pass's decal bias (window depth, GL's sign).
pub const DEPTH_BIAS_MEMBER: &str = "baboon_depth_bias";

/// The member that, above 0.5, puts the vertex on the far plane (reversed
/// depth 0): what the `*_sky` vertex shaders do for a sky (LV-2). Objects
/// leave it 0.
pub const PIN_FAR_MEMBER: &str = "baboon_pin_far";

/// The line that opens the linked block.
const BLOCK_OPENING: &str = "layout(std140, set = 0, binding = 0) uniform hlsl_Params {";

/// What replaces `clip_position` (see the module doc). Placed just before
/// the vertex stage's `main`, after the prelude's `clip_position`.
pub const BABOON_CLIP: &str = "\
vec4 baboon_clip(vec3 p) {
    vec4 clip;
    if (baboon_draw_params.x > 0.5) {
        clip = clip_position(p);
        clip.z = (clip.w - clip.z) * 0.5;
    } else {
        clip = baboon_draw_view_projection * vec4(p, 1.0);
    }
    clip.z -= baboon_depth_bias * clip.w;
    if (baboon_pin_far > 0.5) {
        clip.z = 0.0;
    }
    clip.y = -clip.y;
    return clip;
}
";

/// What the self-shadow caster's clip write goes through (SW-H2b): the GL
/// preview's orthographic light clip (`dx9::shadow::shadow_matrix`, `w` 1)
/// with GL's window depth `(z + 1) / 2` stored reversed, `(w − z) / 2`, so
/// the caster's `LessOrEqual` (reversed `GreaterEqual`) over a map cleared
/// to 0 keeps the nearest, and the renderer's y turn, so the map's rows lie
/// as GL's (row 0 at the light's bottom, read at `v` 0).
pub const BABOON_SHADOW_CLIP: &str = "\
vec4 baboon_shadow_clip(vec4 clip) {
    clip.z = (clip.w - clip.z) * 0.5;
    clip.y = -clip.y;
    return clip;
}
";

/// Where a linked stage turns its clip position's y over.
///
/// SW-H2CE: the renderer's targets keep OpenGL's rows (the y turn,
/// `camera/projection.rs`, finding 7: row 0 is the picture's bottom, as
/// `gl_FragCoord` and a texture's `v` 0 are in both pictures). A stage that
/// reads `gl_Position` after writing it (the texaccum and frame-copy reads:
/// `LightmapTarget`, `Prt`, `Hologram`, the `*Target` lights, `ActiveCamo`,
/// `Water`) must read GL's clip to sample its own pixel: read after the
/// turn, `(y + w) / 2w` is `1 − v`, the mirror of its row. The object path
/// turns after the stage's `main` (as Halo CE's `OBJECT_MAIN` does), and so
/// does the level path (F3-H2CE: its stages are the same GL text, a world
/// lightmap pass's from its dynamic twin's stage, so `lightmap_env`'s
/// `LightmapTarget` reads the level's texaccum from `gl_Position` too).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipTurn {
    /// `baboon_clip` / `baboon_shadow_clip` turn y themselves: a stage
    /// reading `gl_Position` reads the mirror row (the tests' control: no
    /// path builds it since F3-H2CE).
    #[cfg_attr(not(test), allow(dead_code))]
    InClip,
    /// The stage's `main` becomes `h2_stage_main`, and [`TURN_AFTER_MAIN`]
    /// turns y once it returns.
    AfterMain,
}

/// [`BABOON_CLIP`] without the y turn, for [`ClipTurn::AfterMain`].
pub const BABOON_CLIP_HELD: &str = "\
vec4 baboon_clip(vec3 p) {
    vec4 clip;
    if (baboon_draw_params.x > 0.5) {
        clip = clip_position(p);
        clip.z = (clip.w - clip.z) * 0.5;
    } else {
        clip = baboon_draw_view_projection * vec4(p, 1.0);
    }
    clip.z -= baboon_depth_bias * clip.w;
    if (baboon_pin_far > 0.5) {
        clip.z = 0.0;
    }
    return clip;
}
";

/// [`BABOON_SHADOW_CLIP`] without the y turn, for [`ClipTurn::AfterMain`].
pub const BABOON_SHADOW_CLIP_HELD: &str = "\
vec4 baboon_shadow_clip(vec4 clip) {
    clip.z = (clip.w - clip.z) * 0.5;
    return clip;
}
";

/// The `main` a [`ClipTurn::AfterMain`] stage ends with: the GL stage's
/// own, then the renderer's y turn.
pub const TURN_AFTER_MAIN: &str = "void main() {
    h2_stage_main();
    gl_Position.y = -gl_Position.y;
}
";

/// The caster stage's clip write, as `Dx9VertexStage::ShadowCaster` writes it.
pub const SHADOW_CASTER_WRITE: &str = "gl_Position = u_shadow_matrix * vec4(position, 1.0);";

/// The mask's read of the map (`dx9/passes/shaders/shadow_mask.frag`), and
/// what replaces it: the map holds reversed depth, the mask compares GL's.
pub const SHADOW_MASK_READ: (&str, &str) = ("texture(u_shadow_map, place.xy).r", "(1.0 - texture(u_shadow_map, place.xy).r)");

/// The gel mask's output (`h2/shaders/gel_mask.frag`), and its placed form.
pub const GEL_MASK_OUTPUT: (&str, &str) = ("out vec4 color;", "layout(location = 0) out vec4 color;");

/// A pass's two stages and the one interface they share.
#[derive(Debug, Clone)]
pub struct H2Stages {
    pub vertex: ShaderStage,
    pub fragment: ShaderStage,
    pub interface: Arc<WgpuInterface>,
}

/// Why `stage` cannot be drawn on wgpu yet, if it cannot.
pub fn refused_stage(stage: Dx9VertexStage) -> Option<&'static str> {
    match stage {
        Dx9VertexStage::Decorator(_) => Some("a decorator's own vertex source (not ported)"),
        _ if is_ce(stage) => Some("a Halo CE stage"),
        _ => None,
    }
}

/// Halo CE's stages, which share the enum.
fn is_ce(stage: Dx9VertexStage) -> bool {
    matches!(
        stage,
        Dx9VertexStage::CeModel
            | Dx9VertexStage::CeTransparent
            | Dx9VertexStage::CeTransparentReflection
            | Dx9VertexStage::CeTransparentObject
            | Dx9VertexStage::CeTransparentViewer
            | Dx9VertexStage::CeTransparentScreen
            | Dx9VertexStage::CeGlassLit
            | Dx9VertexStage::CeGlassFlat
            | Dx9VertexStage::CeMeter
            | Dx9VertexStage::CeWaterOpacity
            | Dx9VertexStage::CePlasma
            | Dx9VertexStage::CeActiveCamo
            | Dx9VertexStage::DetailObject(_)
    )
}

/// `pass` as linked wgpu stages for the object frame, or why not: its clip
/// turned after its `main` ([`ClipTurn::AfterMain`]).
pub fn pass_stages(pass: &Dx9DrawPass) -> Result<H2Stages, String> {
    pass_stages_turned(pass, ClipTurn::AfterMain)
}

/// `pass` as linked wgpu stages turned as `turn` says, or why not.
pub fn pass_stages_turned(pass: &Dx9DrawPass, turn: ClipTurn) -> Result<H2Stages, String> {
    if let Some(why) = refused_stage(pass.stage) {
        return Err(format!("{:?}: {why}", pass.stage));
    }
    if pass.vertex_source.is_some() {
        return Err(format!("{:?}: a vertex stage translated from its tag (not ported)", pass.stage));
    }
    let mut vertex = pass.stage.source(PASS_GLSL_VERSION);
    let mut pixel = pass.fragment.glsl().to_string();
    match pass.stage {
        Dx9VertexStage::ShadowCaster => {
            if vertex.matches(SHADOW_CASTER_WRITE).count() != 1 {
                return Err("the shadow caster's clip write is not the GL preview's".to_owned());
            }
            vertex = vertex.replace(SHADOW_CASTER_WRITE, "gl_Position = baboon_shadow_clip(u_shadow_matrix * vec4(position, 1.0));");
        }
        Dx9VertexStage::ShadowMask => {
            if pixel.matches(SHADOW_MASK_READ.0).count() != 1 {
                return Err("the shadow mask's map read is not the GL preview's".to_owned());
            }
            pixel = pixel.replace(SHADOW_MASK_READ.0, SHADOW_MASK_READ.1);
        }
        _ => {}
    }
    if pixel.contains("uniform sampler2D u_gel_map;") {
        pixel = pixel.replace(GEL_MASK_OUTPUT.0, GEL_MASK_OUTPUT.1);
    }
    link_parts(vertex_parts(&vertex, turn)?, &pixel)
}

/// A level pass (LV-2) as linked wgpu stages: [`pass_stages`], and a world
/// lightmap pass through the GL stage its pass carries (written by
/// `h2::shader::level_resolve` from its dynamic twin's, so it goes through
/// `clip_position` like every written-out stage); a decorator's translated
/// stage through [`link_translated`]. Every one turned after its `main`
/// ([`ClipTurn::AfterMain`], F3-H2CE), as the object path's.
pub fn level_pass_stages(pass: &Dx9DrawPass) -> Result<H2Stages, String> {
    // A PRT pass draws through its level stage (`level_resolve::
    // level_prt_stage`: the cluster and weights in the level vertex's
    // world-lightmap slots, F16 H2-MAT); without it the level vertex carries
    // no PRT data.
    if matches!(pass.stage, Dx9VertexStage::Prt | Dx9VertexStage::PrtDetail) && !pass.vertex_source.as_deref().is_some_and(|s| s.contains("vec4(a_lightmap_texcoord.y, a_incident_radiosity)")) {
        return Err(format!("{:?}: a PRT stage (the level vertex carries no PRT stream)", pass.stage));
    }
    match pass.vertex_source.as_deref() {
        Some(source) if source.starts_with("#version") && source.contains("gl_Position = clip_position(") => {
            if let Some(why) = refused_stage(pass.stage) {
                return Err(format!("{:?}: {why}", pass.stage));
            }
            link(source, pass.fragment.glsl())
        }
        Some(source) if matches!(pass.stage, Dx9VertexStage::Decorator(_)) => link_translated(source, pass.fragment.glsl()),
        // A water pool pass carries the kit's translated stage
        // (`level_resolve::water_pool_static_stage`, H2-TUNNEL), which
        // projects the frame copy's read from its clip position: linked
        // turned in its bank (the level material turns `c[1]`,
        // [`level_bank_is_turned`]).
        Some(source) if level_bank_is_turned(pass) => link_translated_turned_in_bank(source, pass.fragment.glsl()),
        _ => pass_stages_turned(pass, ClipTurn::AfterMain),
    }
}

/// Whether a level pass's translated stage reads the engine bank with its
/// clip turned in it ([`turn_bank_clip`]): a water pool's kit stage.
pub fn level_bank_is_turned(pass: &Dx9DrawPass) -> bool {
    pass.stage == Dx9VertexStage::Water && pass.vertex_source.as_deref().is_some_and(|source| !source.contains("gl_Position = clip_position("))
}

/// A GL vertex stage, its uniforms taken out.
#[derive(Debug, Default)]
struct VertexParts {
    /// The text after the `#version` line, rewritten (no block yet).
    body: String,
    members: Vec<(String, Layout)>,
    attributes: Vec<Attribute>,
}

fn value_type(ty: &str) -> Option<ValueType> {
    Some(match ty {
        "float" => ValueType::Float,
        "vec2" => ValueType::Vec2,
        "vec3" => ValueType::Vec3,
        "vec4" => ValueType::Vec4,
        "mat4" => ValueType::Mat4,
        _ => return None,
    })
}

fn glsl_type(ty: ValueType) -> Result<&'static str, String> {
    Ok(match ty {
        ValueType::Float => "float",
        ValueType::Vec2 => "vec2",
        ValueType::Vec3 => "vec3",
        ValueType::Vec4 => "vec4",
        ValueType::Mat4 => "mat4",
        other => return Err(format!("a block member of {other:?}")),
    })
}

/// `uniform <ty> <name>;` or `uniform <ty> <name>[N];` as a member.
fn uniform_member(rest: &str) -> Result<(String, Layout), String> {
    let (ty, name) = rest.trim_end_matches(';').trim().split_once(' ').ok_or_else(|| format!("unreadable uniform: {rest}"))?;
    let value = value_type(ty).ok_or_else(|| format!("a uniform of {ty}: {rest}"))?;
    match name.split_once('[') {
        Some((name, count)) => {
            let count: u32 = count.trim_end_matches(']').parse().map_err(|_| format!("unreadable uniform array: {rest}"))?;
            if value != ValueType::Vec4 {
                return Err(format!("a uniform array of {ty}: {rest}"));
            }
            Ok((name.to_owned(), Layout::Array(Box::new(Layout::Value(value)), count)))
        }
        None => Ok((name.trim().to_owned(), Layout::Value(value))),
    }
}

/// The GL vertex text's parts (see the module doc).
fn vertex_parts(gl: &str, turn: ClipTurn) -> Result<VertexParts, String> {
    let mut parts = VertexParts::default();
    let mut lines = gl.lines();
    lines.next().filter(|line| line.starts_with("#version")).ok_or("the vertex stage has no #version line")?;
    let (mut clips, mut mains) = (0, 0);
    for line in lines {
        let code = line.trim();
        if let Some(rest) = code.strip_prefix("uniform ") {
            parts.members.push(uniform_member(rest)?);
            continue;
        }
        if let Some(rest) = code.strip_prefix("in ") {
            let (ty, name) = rest.trim_end_matches(';').split_once(' ').ok_or_else(|| format!("unreadable input: {line}"))?;
            let semantic = H2_ATTRIBUTES
                .iter()
                .find(|(known, _)| *known == name)
                .map(|(_, semantic)| *semantic)
                .ok_or_else(|| format!("no vertex stream feeds {name}"))?;
            let location = attribute_location(semantic).ok_or_else(|| format!("no location for {semantic}"))?;
            let value = value_type(ty).filter(|value| *value != ValueType::Mat4).ok_or_else(|| format!("an input of {ty}"))?;
            let _ = writeln!(parts.body, "layout(location = {location}) {code}");
            parts.attributes.push(Attribute { semantic: semantic.to_owned(), location, ty: value });
            continue;
        }
        if let Some(rest) = code.strip_prefix("out ") {
            let (ty, name) = rest.trim_end_matches(';').split_once(' ').ok_or_else(|| format!("unreadable output: {line}"))?;
            match H2_VARYINGS.iter().find(|(known, _)| *known == name) {
                Some((_, semantic)) => {
                    let location = varying_location(semantic).ok_or_else(|| format!("no location for {semantic}"))?;
                    let _ = writeln!(parts.body, "layout(location = {location}) {code}");
                }
                // The prelude's own outputs: written by no stage's `main`.
                None => {
                    let _ = writeln!(parts.body, "{ty} {name};");
                }
            }
            continue;
        }
        if code.starts_with("void main()") {
            let held = turn == ClipTurn::AfterMain;
            parts.body.push_str(if held { BABOON_CLIP_HELD } else { BABOON_CLIP });
            if gl.contains("baboon_shadow_clip(") {
                parts.body.push_str(if held { BABOON_SHADOW_CLIP_HELD } else { BABOON_SHADOW_CLIP });
            }
            mains += 1;
            if held {
                parts.body.push_str(&line.replacen("void main()", "void h2_stage_main()", 1));
                parts.body.push('\n');
                continue;
            }
        }
        if line.contains("gl_Position = clip_position(") {
            parts.body.push_str(&line.replace("gl_Position = clip_position(", "gl_Position = baboon_clip("));
            parts.body.push('\n');
            clips += 1;
            continue;
        }
        parts.body.push_str(line);
        parts.body.push('\n');
    }
    if mains != 1 {
        return Err(format!("the vertex stage has {mains} mains"));
    }
    if clips != 1 {
        return Err(format!("the vertex stage writes its clip position {clips} times through clip_position"));
    }
    if turn == ClipTurn::AfterMain {
        parts.body.push_str(TURN_AFTER_MAIN);
    }
    Ok(parts)
}

/// The pixel stage's members, as its interface reports them.
fn pixel_members(interface: &WgpuInterface) -> Vec<(String, Layout)> {
    interface
        .block
        .iter()
        .flat_map(|block| &block.members)
        .map(|member| {
            let layout = if member.count > 1 {
                Layout::Array(Box::new(Layout::Value(member.ty)), member.count)
            } else {
                Layout::Value(member.ty)
            };
            (member.name.clone(), layout)
        })
        .collect()
}

/// The block holding `members`, as both stages declare it.
fn block_text(members: &[(String, Layout)]) -> Result<String, String> {
    let mut text = format!("{BLOCK_OPENING}\n");
    for (name, layout) in members {
        match layout {
            Layout::Value(ty) => {
                let _ = writeln!(text, "    {} {name};", glsl_type(*ty)?);
            }
            Layout::Array(element, count) => match **element {
                Layout::Value(ty) => {
                    let _ = writeln!(text, "    {} {name}[{count}];", glsl_type(ty)?);
                }
                _ => return Err(format!("member {name}: an array of arrays")),
            },
            _ => return Err(format!("member {name}: not a value or an array of values")),
        }
    }
    text.push_str("};\n");
    Ok(text)
}

/// `pixel` (the wgpu pixel stage) with its block replaced by `block`, or
/// `block` put after its `#version` line where it has none.
fn with_block(pixel: &str, block: &str) -> Result<String, String> {
    match pixel.find(BLOCK_OPENING) {
        Some(start) => {
            let close = pixel[start..].find("};\n").ok_or("the pixel stage's block never closes")? + start + 3;
            Ok(format!("{}{block}{}", &pixel[..start], &pixel[close..]))
        }
        None => {
            let line = pixel.find('\n').ok_or("an empty pixel stage")? + 1;
            Ok(format!("{}{block}{}", &pixel[..line], &pixel[line..]))
        }
    }
}

/// Link a GL vertex stage and a GL pixel stage of `shader_translate::h2`'s
/// shape into one wgpu pass (see the module doc), the y turned after its
/// `main` ([`ClipTurn::AfterMain`], F3-H2CE: a level stage that reads
/// `gl_Position`, `LightmapTarget`'s texaccum read, reads GL's row).
pub fn link(gl_vertex: &str, gl_pixel: &str) -> Result<H2Stages, String> {
    link_parts(vertex_parts(gl_vertex, ClipTurn::AfterMain)?, gl_pixel)
}

/// The semantics the level vertex (`level::h2_level_layout`) feeds a
/// translated stage as the kit's HLSL names them: the object vertex and
/// `TEXCOORD1` (`secondary texcoord`), `COLOR0` (`color`). The level
/// vertex's `TEXCOORD2` holds the incident radiosity, which the HLSL calls
/// `COLOR1` (location 29, past WebGPU's 16): a stage reading `COLOR1` or
/// `TEXCOORD2` (`isq select`) gets D3D's unfed default.
pub const TRANSLATED_FED: [&str; 11] =
    ["POSITION0", "NORMAL0", "TEXCOORD0", "TANGENT0", "BINORMAL0", "BLENDINDICES0", "BLENDWEIGHT0", "TEXCOORD1", "COLOR0", "TEXCOORD4", "TEXCOORD5"];

/// What replaces a translated stage's `gl_Position = …`: the HLSL computes
/// its clip position from the engine bank (`c[0..3]`, which the level
/// material fills with the view's own reversed-depth view-projection rows),
/// so only the decal bias, the far pin and the renderer's y turn follow.
pub const BABOON_TRANSLATED_CLIP: &str = "\
vec4 baboon_translated_clip(vec4 clip) {
    clip.z -= baboon_depth_bias * clip.w;
    if (baboon_pin_far > 0.5) {
        clip.z = 0.0;
    }
    clip.y = -clip.y;
    return clip;
}
";

/// D3D's value for an input no stream feeds: `(0, 0, 0, 1)`.
fn unfed_default(ty: &str) -> &'static str {
    match ty {
        "vec4" => "vec4(0.0, 0.0, 0.0, 1.0)",
        "vec3" => "vec3(0.0)",
        "vec2" => "vec2(0.0)",
        _ => "0.0",
    }
}

/// A stage translated from a vertex shader tag's HLSL (`core::hlsl` GL
/// text, a decorator's classification, `h2::shader::decorator_stage`)
/// linked with a GL pixel stage (LV-2): its loose uniforms (the engine bank
/// `vec4 c[208]`) join the one block; its `a_<SEMANTIC>` inputs sit at
/// their semantics' locations where the level vertex feeds them
/// ([`TRANSLATED_FED`]), else become globals holding D3D's default; its
/// outputs at [`H2_VARYINGS`]' locations; its clip position through
/// [`BABOON_TRANSLATED_CLIP`].
pub fn link_translated(translated_vertex: &str, gl_pixel: &str) -> Result<H2Stages, String> {
    link_parts(translated_parts(translated_vertex, BABOON_TRANSLATED_CLIP)?, gl_pixel)
}

/// [`BABOON_TRANSLATED_CLIP`] without the y turn: for a stage whose bank
/// rows `c[0..3]` already hold the turned view-projection
/// ([`turn_bank_clip`]).
pub const BABOON_TRANSLATED_CLIP_TURNED_IN_BANK: &str = "\
vec4 baboon_translated_clip(vec4 clip) {
    clip.z -= baboon_depth_bias * clip.w;
    if (baboon_pin_far > 0.5) {
        clip.z = 0.0;
    }
    return clip;
}
";

/// [`link_translated`] for a stage that projects screen texcoords from its
/// clip position (the water's `oT1`/`oT2`: `((x + w), (w − y)) / 2w` through
/// c21, or `−r10.y·½ + ½w` written out): D3D's texture row 0 is the top of
/// the screen, but the renderer's targets keep GL's rows (the top of the
/// view at the last row), so read from the unturned clip that formula lands
/// on the mirror row `1 − v` and the reflection and refraction show the
/// scene upside down. Here the turn moves into the bank (the caller turns
/// `c[1]` with [`turn_bank_clip`]): the clip the HLSL computes is the turned
/// one, the formulas give the target's own row, and the position the
/// rasterizer gets is the same as [`link_translated`]'s.
pub fn link_translated_turned_in_bank(translated_vertex: &str, gl_pixel: &str) -> Result<H2Stages, String> {
    link_parts(translated_parts(translated_vertex, BABOON_TRANSLATED_CLIP_TURNED_IN_BANK)?, gl_pixel)
}

/// The y turn in the engine bank: `c[1]`, the view-projection's y row,
/// negated (for [`link_translated_turned_in_bank`]).
pub fn turn_bank_clip(bank: &mut [[f32; 4]]) {
    if let Some(row) = bank.get_mut(1) {
        *row = row.map(|v| -v);
    }
}

fn translated_parts(text: &str, clip: &str) -> Result<VertexParts, String> {
    let mut parts = VertexParts::default();
    let mut lines = text.lines();
    lines.next().filter(|line| line.starts_with("#version")).ok_or("the translated stage has no #version line")?;
    parts.body.push_str("invariant gl_Position;\n");
    let (mut positions, mut mains) = (0, 0);
    for line in lines {
        let code = line.trim();
        if code == "invariant gl_Position;" {
            continue;
        }
        if let Some(rest) = code.strip_prefix("uniform ") {
            parts.members.push(uniform_member(rest)?);
            continue;
        }
        if let Some(rest) = code.strip_prefix("in ") {
            let (ty, name) = rest.trim_end_matches(';').split_once(' ').ok_or_else(|| format!("unreadable input: {line}"))?;
            let semantic = name.strip_prefix("a_").ok_or_else(|| format!("an input not named by its semantic: {line}"))?;
            if TRANSLATED_FED.contains(&semantic) {
                let location = attribute_location(semantic).ok_or_else(|| format!("no location for {semantic}"))?;
                let value = value_type(ty).filter(|value| *value != ValueType::Mat4).ok_or_else(|| format!("an input of {ty}"))?;
                let _ = writeln!(parts.body, "layout(location = {location}) {code}");
                parts.attributes.push(Attribute { semantic: semantic.to_owned(), location, ty: value });
            } else {
                let _ = writeln!(parts.body, "{ty} {name} = {};", unfed_default(ty));
            }
            continue;
        }
        if let Some(rest) = code.strip_prefix("out ") {
            let (ty, name) = rest.trim_end_matches(';').split_once(' ').ok_or_else(|| format!("unreadable output: {line}"))?;
            match H2_VARYINGS.iter().find(|(known, _)| *known == name) {
                Some((_, semantic)) => {
                    let location = varying_location(semantic).ok_or_else(|| format!("no location for {semantic}"))?;
                    let _ = writeln!(parts.body, "layout(location = {location}) {code}");
                }
                None => {
                    let _ = writeln!(parts.body, "{ty} {name};");
                }
            }
            continue;
        }
        if code.starts_with("void main()") {
            parts.body.push_str(clip);
            mains += 1;
        }
        if let Some(expression) = code.strip_prefix("gl_Position = ").and_then(|rest| rest.strip_suffix(';')) {
            let _ = writeln!(parts.body, "    gl_Position = baboon_translated_clip({expression});");
            positions += 1;
            continue;
        }
        parts.body.push_str(line);
        parts.body.push('\n');
    }
    if mains != 1 {
        return Err(format!("the translated stage has {mains} mains"));
    }
    if positions != 1 {
        return Err(format!("the translated stage writes its clip position {positions} times"));
    }
    Ok(parts)
}

fn link_parts(vertex: VertexParts, gl_pixel: &str) -> Result<H2Stages, String> {
    let (pixel, pixel_interface) = wgpu_pixel_stage(gl_pixel, &H2_VARYINGS)?;
    let mut members: Vec<(String, Layout)> = HEADER_MEMBERS.iter().map(|(name, ty)| ((*name).to_owned(), Layout::Value(*ty))).collect();
    members.push((DEPTH_BIAS_MEMBER.to_owned(), Layout::Value(ValueType::Float)));
    members.push((PIN_FAR_MEMBER.to_owned(), Layout::Value(ValueType::Float)));
    for (name, layout) in vertex.members.into_iter().chain(pixel_members(&pixel_interface)) {
        match members.iter().find(|(known, _)| *known == name) {
            Some((_, known)) if *known == layout => {}
            Some(_) => return Err(format!("the two stages declare {name} differently")),
            None => members.push((name, layout)),
        }
    }
    let block = block_text(&members)?;
    let vertex_text = format!("#version 450 core\n{block}{}", vertex.body);
    let pixel_text = with_block(&pixel, &block)?;
    let interface = WgpuInterface {
        block: Some(uniform_block(&members)),
        textures: pixel_interface.textures,
        samplers: pixel_interface.samplers,
        buffers: Vec::new(),
        attributes: vertex.attributes,
        varyings: pixel_interface.varyings,
    };
    Ok(H2Stages {
        vertex: ShaderStage { label: "halo 2 vertex", source: StageSource::Glsl { source: Arc::from(vertex_text), fragment: false }, entry: "main".to_owned() },
        fragment: ShaderStage { label: "halo 2 pixel", source: StageSource::Glsl { source: Arc::from(pixel_text), fragment: true }, entry: "main".to_owned() },
        interface: Arc::new(interface),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const VERTEX: &str = "#version 330\nin vec3 a_position;\nin vec2 a_texcoord;\nuniform vec3 u_center;\nuniform vec4 u_bones[6];\nout vec2 v_uv;\nvec4 clip_position(vec3 p) { return vec4(p - u_center, 1.0); }\ninvariant gl_Position;\nout vec4 v_tc0;\nout float v_fog;\nuniform vec4 u_texture_rows[10];\nvoid main() {\n    vec3 position = a_position;\n    gl_Position = clip_position(position);\n    v_tc0 = vec4(a_texcoord, 0.0, 1.0) * u_texture_rows[0];\n    v_fog = 1.0;\n}\n";

    const PIXEL: &str = "#version 330\nin vec4 v_color0;\nin vec4 v_tc0;\nin float v_fog;\nout vec4 out_color;\nuniform vec4 c1;\nuniform sampler2D s0;\nvec4 pixel_main() {\n    return texture(s0, v_tc0.xy) * c1;\n}\nvoid main() { out_color = pixel_main(); }\n";

    /// One block in both stages: the header first, then the bias, the
    /// vertex stage's uniforms and the pixel stage's; inputs and outputs at
    /// their semantics' locations; the prelude's own output a private
    /// global; the clip write through `baboon_clip`, placed before `main`.
    #[test]
    fn a_pass_links_into_one_block_and_fixed_locations() {
        let linked = link(VERTEX, PIXEL).unwrap();
        let StageSource::Glsl { source: vertex, .. } = &linked.vertex.source else { panic!("GLSL") };
        let StageSource::Glsl { source: pixel, .. } = &linked.fragment.source else { panic!("GLSL") };
        let block_of = |text: &str| {
            let start = text.find(BLOCK_OPENING).expect("a block");
            text[start..start + text[start..].find("};\n").unwrap()].to_owned()
        };
        assert_eq!(block_of(vertex), block_of(pixel), "both stages declare the same block");
        assert_eq!(pixel.matches(BLOCK_OPENING).count(), 1);
        let block = linked.interface.block.as_ref().unwrap();
        let names: Vec<&str> = block.members.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(
            names,
            ["baboon_draw_view_projection", "baboon_draw_eye", "baboon_draw_params", DEPTH_BIAS_MEMBER, PIN_FAR_MEMBER, "u_center", "u_bones", "u_texture_rows", "c1"]
        );
        assert_eq!(block.members[3].offset as usize, HEADER_BYTES, "the bias right after the header");
        let bones = &block.members[6];
        assert_eq!((bones.count, bones.stride), (6, 16));
        assert!(vertex.contains("layout(location = 0) in vec3 a_position;"), "{vertex}");
        assert!(vertex.contains("layout(location = 2) in vec2 a_texcoord;"));
        assert!(vertex.contains("layout(location = 0) out vec4 v_tc0;"), "TEXCOORD0 is varying 0");
        assert!(vertex.contains("layout(location = 15) out float v_fog;"));
        assert!(vertex.contains("\nvec2 v_uv;\n"), "the prelude's output is a global");
        assert!(vertex.contains("gl_Position = baboon_clip(position);"));
        assert!(vertex.find("vec4 baboon_clip(").unwrap() < vertex.find("void main()").unwrap());
        assert!(vertex.find("vec4 clip_position(").unwrap() < vertex.find("vec4 baboon_clip(").unwrap());
        assert!(!vertex.contains("uniform vec3") && !vertex.contains("#version 330"));
        assert_eq!(linked.interface.textures.len(), 1);
        assert_eq!(linked.interface.attributes.len(), 2);
    }

    /// The controls: an attribute no stream feeds, a stage that never goes
    /// through `clip_position`, and a uniform the two stages declare with
    /// two types are refused.
    #[test]
    fn what_cannot_link_is_refused() {
        assert!(link(&VERTEX.replace("a_texcoord", "a_bucket_weights"), PIXEL).is_err());
        assert!(link(&VERTEX.replace("gl_Position = clip_position(position);", "gl_Position = vec4(position, 1.0);"), PIXEL).is_err());
        assert!(link(&VERTEX.replace("uniform vec3 u_center;", "uniform vec3 u_center;\nuniform vec3 c1;"), PIXEL).is_err());
        assert!(refused_stage(Dx9VertexStage::CeModel).is_some() && refused_stage(Dx9VertexStage::Lightmap).is_none());
        assert!(refused_stage(Dx9VertexStage::Prt).is_none() && refused_stage(Dx9VertexStage::ShadowMask).is_none(), "SW-H2b links PRT and the self shadow");
    }

    /// A world lightmap stage (LV-2) links with its three extra attributes
    /// at their semantics' locations and validates in naga; a level pass
    /// carrying such a stage links through it, one carrying a translated
    /// stage is refused; the control, an attribute no stream feeds, is
    /// refused.
    #[test]
    fn world_lightmap_stages_link_and_validate() {
        use crate::app::model_preview::h2::shader::level_resolve::world_stage_source;
        use blam_shade::hlsl::emit::Stage;
        use blam_shade::hlsl::naga_check::naga_check;
        for per_vertex in [false, true] {
            let source = world_stage_source(Dx9VertexStage::Lightmap, per_vertex);
            let linked = link(&source, PIXEL).unwrap();
            let StageSource::Glsl { source: vertex, .. } = &linked.vertex.source else { panic!("GLSL") };
            assert!(vertex.contains("layout(location = 8) in vec2 a_lightmap_texcoord;"), "{vertex}");
            assert!(vertex.contains("layout(location = 9) in vec3 a_incident_radiosity;"));
            assert!(vertex.contains("layout(location = 7) in vec3 a_lightmap_color;"));
            assert_eq!(linked.interface.attributes.len(), 10);
            naga_check(vertex, Stage::Vertex).unwrap_or_else(|why| panic!("per vertex {per_vertex}: {why}"));
        }
        let mut pass = Dx9DrawPass::new(Dx9VertexStage::Lightmap, String::from(PIXEL), blam_sim::render_methods::render_state_dx9::Dx9Depth::default());
        pass.vertex_source = Some(Arc::from(world_stage_source(Dx9VertexStage::Lightmap, false)));
        assert!(level_pass_stages(&pass).is_ok());
        assert!(pass_stages(&pass).is_err(), "the object path refuses a carried stage");
        pass.vertex_source = Some(Arc::from("#version 410 core\nvoid main() {}\n"));
        assert!(level_pass_stages(&pass).is_err(), "a translated stage on a world stage is refused");
        let renamed = world_stage_source(Dx9VertexStage::Lightmap, false).replace("a_lightmap_color", "a_bucket_colour");
        assert!(link(&renamed, PIXEL).is_err());
    }

    /// A translated stage links: the engine bank joins the block, fed
    /// inputs sit at their locations, unfed ones become D3D's default, the
    /// clip write goes through the translated fix-up, and it validates in
    /// naga; the controls: two clip writes, or none, are refused.
    #[test]
    fn translated_stages_link_with_their_bank() {
        use blam_shade::hlsl::emit::Stage;
        use blam_shade::hlsl::naga_check::naga_check;
        const TRANSLATED: &str = "#version 410 core\nuniform vec4 c[208];\nin vec4 a_POSITION0;\nin vec4 a_TEXCOORD0;\nin vec4 a_COLOR1;\nout vec4 v_tc0;\nout vec4 v_color0;\nvoid main() {\n    vec4 p = a_POSITION0;\n    v_tc0 = a_TEXCOORD0 * c[18] + a_COLOR1;\n    v_color0 = vec4(1.0);\n    gl_Position = vec4(dot(p, c[0]), dot(p, c[1]), dot(p, c[2]), dot(p, c[3]));\n}\n";
        let linked = link_translated(TRANSLATED, PIXEL).unwrap();
        let StageSource::Glsl { source: vertex, .. } = &linked.vertex.source else { panic!("GLSL") };
        assert!(vertex.contains("    vec4 c[208];"), "{vertex}");
        assert!(vertex.contains("layout(location = 0) in vec4 a_POSITION0;"));
        assert!(vertex.contains("vec4 a_COLOR1 = vec4(0.0, 0.0, 0.0, 1.0);"), "COLOR1 is not fed: {vertex}");
        assert!(vertex.contains("gl_Position = baboon_translated_clip(vec4(dot(p, c[0])"));
        assert_eq!(linked.interface.attributes.len(), 2);
        let bank = linked.interface.block.as_ref().unwrap().members.iter().find(|m| m.name == "c").expect("the bank");
        assert_eq!(bank.count, 208);
        naga_check(vertex, Stage::Vertex).unwrap();
        let twice = TRANSLATED.replace("    gl_Position = ", "    gl_Position = vec4(0.0);\n    gl_Position = ");
        assert!(link_translated(&twice, PIXEL).is_err());
        let none = TRANSLATED.replace("    gl_Position = ", "    vec4 unused = ");
        assert!(link_translated(&none, PIXEL).is_err());
    }

    /// The kit's decorator vertex shader, translated for each class, links
    /// and validates (`h2::shader::decorator_stage`'s translation).
    #[test]
    fn kit_decorator_stages_link_translated() {
        use crate::app::model_preview::h2::shader::decorator_stage::{decorator_vertex_source};
        use blam_sim::decorators::decorators_halo2::DecoratorSlot;
        use crate::app::model_preview::harness::kit::kit_source;
        use crate::app::model_preview::load::TagReader;
        use crate::core::game::GameId;
        use blam_shade::hlsl::emit::Stage;
        use blam_shade::hlsl::naga_check::naga_check;
        let Some(source) = kit_source(GameId::Halo2) else {
            eprintln!("kit_decorator_stages_link_translated: kit skipped (no Halo 2 kit)");
            return;
        };
        let reader = TagReader::new(&source);
        let mut linked = 0;
        for slot in [DecoratorSlot::World, DecoratorSlot::Rigid, DecoratorSlot::ScreenFacing, DecoratorSlot::AxisRotating] {
            let translated = decorator_vertex_source(&reader, "rasterizer\\vertex_shaders_dx9\\decorator", slot).unwrap_or_else(|why| panic!("{slot:?}: {why}"));
            let stages = link_translated(&translated, PIXEL).unwrap_or_else(|why| panic!("{slot:?}: {why}"));
            let StageSource::Glsl { source: vertex, .. } = &stages.vertex.source else { panic!("GLSL") };
            naga_check(vertex, Stage::Vertex).unwrap_or_else(|why| panic!("{slot:?}: {why}\n{vertex}"));
            linked += 1;
        }
        eprintln!("NOTE {linked} decorator classifications linked and valid");
    }

    /// The self shadow's stages (SW-H2b) link from the GL preview's own
    /// text: the caster's clip write goes through `baboon_shadow_clip`
    /// (defined before `main`), the mask reads the map turned back into GL's
    /// depth, and both validate in naga; the gel mask's output is placed.
    /// The controls: a caster whose write is not the GL preview's, and a
    /// mask whose read is not, are refused; the shadow clip stores GL's
    /// near (`z` −1) as reversed 1 and far as 0.
    #[test]
    fn self_shadow_and_gel_stages_link_and_validate() {
        use blam_render::render::render_lightmap_shadows_dx9::dx9_shadow_passes;
        use blam_shade::hlsl::emit::Stage;
        use blam_shade::hlsl::naga_check::naga_check;
        let [(_, caster), (_, mask)] = dx9_shadow_passes();
        let linked = pass_stages(&caster).unwrap_or_else(|why| panic!("caster: {why}"));
        let StageSource::Glsl { source: vertex, .. } = &linked.vertex.source else { panic!("GLSL") };
        assert!(vertex.contains("gl_Position = baboon_shadow_clip(u_shadow_matrix * vec4(position, 1.0));"), "{vertex}");
        assert!(vertex.find("vec4 baboon_shadow_clip(").unwrap() < vertex.find("void main()").unwrap());
        assert!(linked.interface.block.as_ref().unwrap().members.iter().any(|m| m.name == "u_shadow_matrix"));
        validate(&linked).unwrap_or_else(|why| panic!("caster: {why}"));
        let linked = pass_stages(&mask).unwrap_or_else(|why| panic!("mask: {why}"));
        let StageSource::Glsl { source: pixel, .. } = &linked.fragment.source else { panic!("GLSL") };
        assert!(pixel.contains(SHADOW_MASK_READ.1), "{pixel}");
        assert!(linked.interface.textures.iter().any(|t| t.name == "u_shadow_map"));
        validate(&linked).unwrap_or_else(|why| panic!("mask: {why}"));
        let StageSource::Glsl { source: plain, .. } = &pass_stages(&mask).unwrap().vertex.source else { panic!("GLSL") };
        assert!(!plain.contains("vec4 baboon_shadow_clip("), "only the caster carries the shadow clip");
        let (_, gel) = crate::app::model_preview::h2::gel_mask::gel_mask_pass();
        let linked = pass_stages(&gel).unwrap_or_else(|why| panic!("gel mask: {why}"));
        let StageSource::Glsl { source: pixel, .. } = &linked.fragment.source else { panic!("GLSL") };
        assert!(pixel.contains(GEL_MASK_OUTPUT.1), "{pixel}");
        validate(&linked).unwrap_or_else(|why| panic!("gel mask: {why}"));
        naga_check(pixel, Stage::Pixel).unwrap();
        // The controls: a mask that reads no map is not the GL preview's.
        let wrong = Dx9DrawPass::new(Dx9VertexStage::ShadowMask, String::from("#version 330\nvoid main() {}\n"), mask.depth);
        assert!(pass_stages(&wrong).is_err());
        let clip = |z: f32| (1.0 - z) * 0.5;
        assert_eq!((clip(-1.0), clip(1.0)), (1.0, 0.0));
        assert!(BABOON_SHADOW_CLIP.contains("clip.z = (clip.w - clip.z) * 0.5;") && BABOON_SHADOW_CLIP.contains("clip.y = -clip.y;"));
    }

    /// SW-H2CE: an object stage that reads its clip position (the texaccum
    /// read of `LightmapTarget`) reads GL's, before the y turn, which comes
    /// once, after the GL `main` (renamed `h2_stage_main`); the clip
    /// function holds y; the stage validates in naga. F3-H2CE: the level
    /// path's link of the same pass, and of a world lightmap stage written
    /// from `LightmapTarget`, does the same. The control: the same pass
    /// turned in its clip function ([`ClipTurn::InClip`]), whose read lands
    /// on `1 − v` (the mirror row: `v(y) + v(−y) = 1`).
    #[test]
    fn object_stages_read_the_clip_before_the_turn() {
        use blam_sim::render_methods::render_state_dx9::Dx9Depth;
        let pass = Dx9DrawPass::new(Dx9VertexStage::LightmapTarget, String::from(PIXEL), Dx9Depth::default());
        let object = pass_stages(&pass).unwrap_or_else(|why| panic!("{why}"));
        let StageSource::Glsl { source: vertex, .. } = &object.vertex.source else { panic!("GLSL") };
        let read = vertex.find("v_tc0 = vec4((gl_Position.xy + gl_Position.w)").expect("the texaccum read");
        let own = vertex.find("void h2_stage_main()").expect("the GL main, renamed");
        let turn = vertex.rfind("gl_Position.y = -gl_Position.y;").expect("the turn");
        assert!(own < read && read < turn, "{vertex}");
        assert_eq!(vertex.matches("gl_Position.y = -gl_Position.y;").count(), 1);
        assert!(vertex.trim_end().ends_with(TURN_AFTER_MAIN.trim_end()));
        assert!(!vertex.contains("clip.y = -clip.y;"), "the clip function holds y");
        validate(&object).unwrap_or_else(|why| panic!("{why}"));
        let level = level_pass_stages(&pass).unwrap_or_else(|why| panic!("{why}"));
        let StageSource::Glsl { source: level_vertex, .. } = &level.vertex.source else { panic!("GLSL") };
        assert_eq!(level_vertex, vertex, "the level path links the object path's stage");
        let world = crate::app::model_preview::h2::shader::level_resolve::world_stage_source(Dx9VertexStage::LightmapTarget, false);
        let world = link(&world, PIXEL).unwrap_or_else(|why| panic!("{why}"));
        let StageSource::Glsl { source: world_vertex, .. } = &world.vertex.source else { panic!("GLSL") };
        let read = world_vertex.find("v_tc0 = vec4((gl_Position.xy + gl_Position.w)").expect("the world stage's texaccum read");
        let turn = world_vertex.rfind("gl_Position.y = -gl_Position.y;").expect("the world stage's turn");
        assert!(read < turn && !world_vertex.contains("clip.y = -clip.y;"), "{world_vertex}");
        let control = pass_stages_turned(&pass, ClipTurn::InClip).unwrap_or_else(|why| panic!("{why}"));
        let StageSource::Glsl { source: control, .. } = &control.vertex.source else { panic!("GLSL") };
        assert!(control.contains("clip.y = -clip.y;") && !control.contains("h2_stage_main"), "the control turns in its clip");
        let v = |y: f32, w: f32| (y + w) * 0.5 / w;
        assert!((v(0.5, 1.0) + v(-0.5, 1.0) - 1.0).abs() < 1e-6);
        // The caster's own clip holds y too: one turn, after its main.
        let [(_, caster), _] = blam_render::render::render_lightmap_shadows_dx9::dx9_shadow_passes();
        let StageSource::Glsl { source: caster, .. } = &pass_stages(&caster).unwrap().vertex.source else { panic!("GLSL") };
        assert!(caster.contains(BABOON_SHADOW_CLIP_HELD) && caster.matches("gl_Position.y = -gl_Position.y;").count() == 1);
    }

    /// The fix-up: under `GlFixup` near (z = -w) lands on 1 and far on 0; a
    /// positive GL bias (farther) lowers reversed depth by the same amount.
    #[test]
    fn the_clip_fixup_reverses_depth_and_biases_it_away() {
        let fix = |z: f32, w: f32, bias: f32| ((w - z) * 0.5 - bias * w) / w;
        assert_eq!(fix(-2.0, 2.0, 0.0), 1.0);
        assert_eq!(fix(2.0, 2.0, 0.0), 0.0);
        let gl_window = |z: f32, w: f32| (z / w + 1.0) * 0.5;
        assert!((fix(0.5, 2.0, 0.0) - (1.0 - gl_window(0.5, 2.0))).abs() < 1e-6, "wgpu depth is one minus GL's");
        assert!((fix(0.5, 2.0, 0.001) - (fix(0.5, 2.0, 0.0) - 0.001)).abs() < 1e-6);
        assert!(BABOON_CLIP.contains("clip.z = (clip.w - clip.z) * 0.5;") && BABOON_CLIP.contains("clip.y = -clip.y;"));
    }

    /// Every object pass of the kit's masterchief and warthog (the gate's
    /// objects) that is not refused links, and both stages validate in naga:
    /// the GL preview's own text is what the wgpu passes draw.
    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn kit_object_passes_link_and_validate_in_naga() {
        use super::super::object_frame::{H2FrameOptions, h2_object_layers};
        use crate::app::model_preview::harness::kit::kit_source;
        use crate::core::game::GameId;
        let Some(source) = kit_source(GameId::Halo2) else {
            eprintln!("kit_object_passes_link_and_validate_in_naga: kit skipped (no Halo 2 kit)");
            return;
        };
        let (mut linked, mut refused, mut failures) = (0usize, 0usize, Vec::new());
        let mut seen = std::collections::HashSet::new();
        // The layers the object frame draws (both lighting looks).
        use blam_sim::render::render_layers_dx9::Dx9Layer;
        let mut layers: Vec<_> = h2_object_layers(H2FrameOptions { default_lights: true, prt: false, self_shadow: false }).into_iter().map(|(layer, _)| layer).collect();
        // The object path's lightmap, and SW-H2b's: PRT, the self shadow, the
        // gel lights and the bloom layers.
        layers.extend([
            Dx9Layer::ObjectLightmap,
            Dx9Layer::Prt,
            Dx9Layer::ShadowCaster,
            Dx9Layer::ShadowMask,
            Dx9Layer::GelMask,
            Dx9Layer::LightGel,
            Dx9Layer::LightFrustum,
            Dx9Layer::Bloom,
            Dx9Layer::HologramBloom,
        ]);
        for (model, kind) in super::super::object_frame::GATE_OBJECTS {
            let frame = super::super::object_frame::tests::kit_frame(&source, model, kind);
            for material in frame.textures.as_ref().unwrap().iter() {
                for &layer in &layers {
                    for pass in &material.dx9_layers[layer as usize] {
                        if !seen.insert((pass.stage, pass.fragment.key())) {
                            continue;
                        }
                        if refused_stage(pass.stage).is_some() || pass.vertex_source.is_some() {
                            refused += 1;
                            continue;
                        }
                        match pass_stages(pass).and_then(|stages| validate(&stages)) {
                            Ok(()) => linked += 1,
                            Err(why) => failures.push(format!("{model} {layer:?} {:?}: {why}", pass.stage)),
                        }
                    }
                }
            }
        }
        eprintln!("NOTE halo 2 object passes: {linked} linked and valid, {refused} refused, {} failed", failures.len());
        assert!(linked > 0, "no pass linked");
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    /// Both stages through naga as wgpu takes them, and every writer a wgpu
    /// back end uses (B-3's `naga_check`).
    pub(super) fn validate(stages: &H2Stages) -> Result<(), String> {
        use blam_shade::hlsl::emit::Stage;
        use blam_shade::hlsl::naga_check::naga_check;
        for (stage, kind) in [(&stages.vertex, Stage::Vertex), (&stages.fragment, Stage::Pixel)] {
            let StageSource::Glsl { source, .. } = &stage.source else { return Err("not GLSL".to_owned()) };
            naga_check(source, kind).map_err(|why| format!("{kind:?}: {why}"))?;
        }
        Ok(())
    }
}
