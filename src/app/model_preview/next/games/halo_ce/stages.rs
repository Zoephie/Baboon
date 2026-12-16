//! Halo CE's shader stages for the wgpu renderer, and how a pass's two
//! stages are made to agree on one uniform block.
//!
//! - **Object stages** are the GL preview's own hand-written dx9 vertex
//!   stages (`dx9/stage`, `Dx9VertexStage::source`), whatever their pass:
//!   the same text, so the object view keeps the GL preview as its pixel
//!   oracle. [`object_vertex_stage`] replaces only the prelude (the GL
//!   preview's orbit camera and skinning) with [`OBJECT_PRELUDE`]: the same
//!   skinning, then the instance's placement (`u_object`), then the view's
//!   matrix (`u_view_projection`), and rewrites the loose uniforms into the
//!   block, the attributes and varyings to their fixed locations.
//! - **Structure stages** are the kit's own `shaders\vsh` source translated
//!   by the HLSL emitter's wgpu back end ([`kit_vertex_stage`]): the
//!   game's register array `c[]` as the block, filled per draw in the
//!   game's register map (`vsh/rasterizer_dx9_vsh_constants.h`). The plan's
//!   question "hand-write about 20 vertex stages, or translate the kit's
//!   `.vsh`?" (4-ce-digest §8 #4) is answered with the translation.
//! - **Pixel stages** are the CE `.fx` translator's (`shader_translate::ce`)
//!   with its wgpu rewrite (`wgpu_pixel_stage`), B-3's: `ce_registers[32]`
//!   and `cN` in the block, `sN` textures.
//!
//! Both stages of a pass bind one block at group 0 binding 0, so
//! [`link`] declares the union of their members in both (the pixel stage's
//! first): each stage reads its own members at the offsets the union gives.
//! A pixel input nothing reads is dropped (the CE translator declares all
//! seven varyings; WebGPU wants each fragment input written by the vertex
//! stage), and every input left must be one the vertex stage writes.
//!
//! Clip space: every stage turns y over (`FrontFace::Cw`, the renderer's
//! convention, `camera/projection.rs`), which also keeps every target's
//! rows in the GL preview's memory order, so screen-space coordinates a
//! stage computes the GL way sample the same texels.

use std::fmt::Write as _;
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;

use blam_render::render_methods::render_method_submit_dx9::PASS_GLSL_VERSION;
use blam_render::rasterizer::dx9::compile_vertex_shaders::vertex_stage::Dx9VertexStage;
use blam_shade::hlsl::emit::{Backend, Stage, TranslateOptions, translate};
use blam_shade::hlsl::parse::parse;
use blam_shade::hlsl::pre::{Lines, Preprocessor};
use blam_shade::hlsl::wgpu_layout::{Layout, attribute_location, uniform_block, varying_location};
use blam_shade::interface::{
    Attribute, Interpolation, UniformBlock, ValueType, Varying, WgpuInterface,
};

/// The line that opens a wgpu stage's uniform block (B-3's emitters and
/// `wgpu_pixel_stage` both write it so).
pub const BLOCK_OPENING: &str = "layout(std140, set = 0, binding = 0) uniform hlsl_Params {";

/// The bones the object stages hold: the game's own cap
/// (`NODEMATRIX_COUNT` = 63 × 3 in `vsh/rasterizer_dx9_vsh_constants.h`),
/// rounded up to 64.
pub const OBJECT_BONES: usize = 64;

// `OBJECT_PRELUDE` declares `u_bones[192]`.
const _: () = assert!(OBJECT_BONES * 3 == 192);

/// What replaces the GL preview's prelude in an object stage: its
/// attributes (the preview's 88-byte vertex), its skinning
/// (`renderer/shaders/model.vert`'s `skinned_pose`, verbatim), then the
/// instance's placement and the view's matrix. The orbit camera's loose
/// uniforms are gone: the view's matrix stands for `clip_position`'s
/// arithmetic (B-2's `View::of_orbit` is that matrix).
pub const OBJECT_PRELUDE: &str = "#version 330
in vec3 a_position;
in vec3 a_normal;
in vec2 a_texcoord;
in vec3 a_tangent;
in vec3 a_binormal;
in vec4 a_node_indices;
in vec4 a_node_weights;
uniform mat4 u_view_projection;
uniform vec4 u_object[3];
uniform float u_depth_fixup;
uniform float u_animated;
uniform vec4 u_bones[192];
void skin_influence(float index_f, float weight, vec4 point_h,
inout vec3 skinned_pos, inout vec3 skinned_nrm,
inout vec3 skinned_tan, inout vec3 skinned_bin) {
if (weight <= 0.0) { return; }
int base = int(index_f + 0.5) * 3;
vec4 r0 = u_bones[base];
vec4 r1 = u_bones[base + 1];
vec4 r2 = u_bones[base + 2];
skinned_pos += weight * vec3(dot(r0, point_h), dot(r1, point_h), dot(r2, point_h));
skinned_nrm += weight * vec3(dot(r0.xyz, a_normal), dot(r1.xyz, a_normal), dot(r2.xyz, a_normal));
skinned_tan += weight * vec3(dot(r0.xyz, a_tangent), dot(r1.xyz, a_tangent), dot(r2.xyz, a_tangent));
skinned_bin += weight * vec3(dot(r0.xyz, a_binormal), dot(r1.xyz, a_binormal), dot(r2.xyz, a_binormal));
}
void ce_skinned_pose(out vec3 position, out vec3 normal_in, out vec3 tangent_in, out vec3 binormal_in) {
position = a_position;
normal_in = a_normal;
tangent_in = a_tangent;
binormal_in = a_binormal;
float weight_total = a_node_weights.x + a_node_weights.y + a_node_weights.z + a_node_weights.w;
if (u_animated > 0.5 && weight_total > 0.0001) {
vec4 point_h = vec4(a_position, 1.0);
vec3 sp = vec3(0.0);
vec3 sn = vec3(0.0);
vec3 st = vec3(0.0);
vec3 sb = vec3(0.0);
skin_influence(a_node_indices.x, a_node_weights.x, point_h, sp, sn, st, sb);
skin_influence(a_node_indices.y, a_node_weights.y, point_h, sp, sn, st, sb);
skin_influence(a_node_indices.z, a_node_weights.z, point_h, sp, sn, st, sb);
skin_influence(a_node_indices.w, a_node_weights.w, point_h, sp, sn, st, sb);
position = sp / weight_total;
normal_in = sn;
tangent_in = st;
binormal_in = sb;
}
}
vec3 ce_place_vector(vec3 value) {
return vec3(dot(u_object[0].xyz, value), dot(u_object[1].xyz, value), dot(u_object[2].xyz, value));
}
void skinned_pose(out vec3 position, out vec3 normal_in, out vec3 tangent_in, out vec3 binormal_in) {
ce_skinned_pose(position, normal_in, tangent_in, binormal_in);
vec4 point_h = vec4(position, 1.0);
position = vec3(dot(u_object[0], point_h), dot(u_object[1], point_h), dot(u_object[2], point_h));
normal_in = ce_place_vector(normal_in);
tangent_in = ce_place_vector(tangent_in);
binormal_in = ce_place_vector(binormal_in);
}
vec4 clip_position(vec3 position) {
return u_view_projection * vec4(position, 1.0);
}
";

/// The object stages' attributes by GLSL name: the semantics of
/// `halo3::materials::skinned_layout`, the preview's own vertex.
const OBJECT_ATTRIBUTES: [(&str, &str); 7] = [
    ("a_position", "POSITION0"),
    ("a_normal", "NORMAL0"),
    ("a_texcoord", "TEXCOORD0"),
    ("a_tangent", "TANGENT0"),
    ("a_binormal", "BINORMAL0"),
    ("a_node_indices", "BLENDINDICES0"),
    ("a_node_weights", "BLENDWEIGHT0"),
];

/// The dx9 stages' varyings by GLSL name, and the semantics the CE pixel
/// stages read them by (`shader_translate::ce`'s `WGPU_VARYINGS`).
const OBJECT_VARYINGS: [(&str, &str); 11] = [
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

/// The CE pixel stages' inputs by GLSL name and semantic, as
/// `shader_translate::ce` declares them.
pub const PIXEL_VARYINGS: [(&str, &str); 7] = [
    ("v_color0", "COLOR0"),
    ("v_color1", "COLOR1"),
    ("v_tc0", "TEXCOORD0"),
    ("v_tc1", "TEXCOORD1"),
    ("v_tc2", "TEXCOORD2"),
    ("v_tc3", "TEXCOORD3"),
    ("v_tc4", "TEXCOORD4"),
];

/// What closes every object stage: the GL text's `main`, then the depth
/// fix-up of a GL-form view (`DepthConvention::GlFixup`: `z = (z + w) / 2`
/// of `View::of_orbit`'s negated depth) and the y turn.
const OBJECT_MAIN: &str = "void main() {
    ce_stage_main();
    if (u_depth_fixup > 0.5) {
        gl_Position.z = (gl_Position.z + gl_Position.w) * 0.5;
    }
    gl_Position.y = -gl_Position.y;
}
";

/// A uniform declaration's shape in the block: `type name;` or
/// `type name[count];`, of the types the CE stages declare. Arrays of
/// scalars or 2-vectors are refused (std140 strides them at 16, which the
/// back ends do not agree on: `blam_shade::hlsl::wgpu_layout`).
fn parse_member(code: &str) -> Result<(String, Layout), String> {
    let code = code.trim().trim_end_matches(';').trim();
    let (ty, name) = code.split_once(' ').ok_or_else(|| format!("unreadable uniform `{code}`"))?;
    let value = match ty {
        "float" => ValueType::Float,
        "vec2" => ValueType::Vec2,
        "vec3" => ValueType::Vec3,
        "vec4" => ValueType::Vec4,
        "int" => ValueType::Int,
        "uint" => ValueType::UInt,
        "ivec4" => ValueType::IVec4,
        "uvec4" => ValueType::UVec4,
        "mat3" => ValueType::Mat3,
        "mat4" => ValueType::Mat4,
        "mat4x3" => ValueType::Mat4x3,
        other => return Err(format!("a uniform of type {other} (`{code}`)")),
    };
    let name = name.trim();
    match name.split_once('[') {
        None => Ok((name.to_owned(), Layout::Value(value))),
        Some((array, count)) => {
            let count: u32 = count.trim_end_matches(']').trim().parse().map_err(|_| format!("unreadable array `{code}`"))?;
            if matches!(value, ValueType::Float | ValueType::Vec2 | ValueType::Int | ValueType::UInt) {
                return Err(format!("an array of scalars or 2-vectors in the block (`{code}`)"));
            }
            Ok((array.trim().to_owned(), Layout::Array(Box::new(Layout::Value(value)), count)))
        }
    }
}

/// A stage's uniform block: where its declaration lies, and its members
/// (name, declaration as written, layout), in order.
#[derive(Debug, Clone, Default)]
struct Block {
    range: Option<Range<usize>>,
    members: Vec<(String, String, Layout)>,
}

fn read_block(text: &str) -> Result<Block, String> {
    let Some(start) = text.find(BLOCK_OPENING) else {
        return Ok(Block::default());
    };
    if text[start + 1..].contains(BLOCK_OPENING) {
        return Err("two uniform blocks in one stage".to_owned());
    }
    let line_start = text[..start].rfind('\n').map_or(0, |at| at + 1);
    let after = start + BLOCK_OPENING.len();
    let close = text[after..].find("};").ok_or("a uniform block that does not close")? + after;
    let mut end = close + 2;
    if text[end..].starts_with('\n') {
        end += 1;
    }
    let mut members = Vec::new();
    for line in text[after..close].lines() {
        let code = line.trim();
        if code.is_empty() {
            continue;
        }
        let (name, layout) = parse_member(code)?;
        members.push((name, code.to_owned(), layout));
    }
    Ok(Block { range: Some(line_start..end), members })
}

/// `text` with `declaration` in its block's place, or after its
/// `#version` line where it had none.
fn with_block(text: &str, block: &Block, declaration: &str) -> Result<String, String> {
    match &block.range {
        Some(range) => Ok(format!("{}{declaration}{}", &text[..range.start], &text[range.end..])),
        None => {
            let end = text.find('\n').ok_or("a stage without a #version line")? + 1;
            Ok(format!("{}{declaration}{}", &text[..end], &text[end..]))
        }
    }
}

/// Whether `name` appears in `text` as a whole word.
fn word_count(text: &str, name: &str) -> usize {
    let is_word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    text.match_indices(name)
        .filter(|(at, _)| {
            let before = text[..*at].chars().next_back();
            let after = text[at + name.len()..].chars().next();
            !before.is_some_and(is_word) && !after.is_some_and(is_word)
        })
        .count()
}

/// A `layout(location = N) in|out <type> <name>;` line's parts.
fn located(line: &str, direction: &str) -> Option<(u32, String, String)> {
    let rest = line.trim().strip_prefix("layout(location = ")?;
    let (location, rest) = rest.split_once(')')?;
    // A qualifier such as `flat` or `centroid` may come before the direction.
    let words: Vec<&str> = rest.trim().trim_end_matches(';').split_whitespace().collect();
    let at = words.iter().position(|word| *word == direction)?;
    match &words[at + 1..] {
        [ty, name] => Some((location.trim().parse().ok()?, (*ty).to_owned(), (*name).to_owned())),
        _ => None,
    }
}

fn value_type(ty: &str) -> Option<ValueType> {
    Some(match ty {
        "float" => ValueType::Float,
        "vec2" => ValueType::Vec2,
        "vec3" => ValueType::Vec3,
        "vec4" => ValueType::Vec4,
        _ => return None,
    })
}

/// `pixel` without the inputs nothing in it reads.
pub fn strip_unread_inputs(pixel: &str) -> String {
    let mut out = String::with_capacity(pixel.len());
    for line in pixel.split_inclusive('\n') {
        if let Some((_, _, name)) = located(line, "in")
            && word_count(pixel, &name) <= 1
        {
            continue;
        }
        out.push_str(line);
    }
    out
}

/// The varyings a stage declares in `direction` (`in` or `out`), by location.
fn varyings(text: &str, direction: &str) -> Vec<(u32, String)> {
    text.lines().filter_map(|line| located(line, direction)).map(|(location, ty, _)| (location, ty)).collect()
}

/// Two stages of one pass, agreeing on their block, and what they bind and
/// pass.
#[derive(Debug, Clone)]
pub struct LinkedStages {
    pub vertex: String,
    pub pixel: String,
    pub block: UniformBlock,
    pub interface: WgpuInterface,
}

/// `vertex` and `pixel` (wgpu GLSL, each with at most one block) as one
/// pass: the pixel stage's unread inputs dropped, the union of the two
/// blocks declared in both (the pixel stage's members first), and the
/// pixel stage's inputs checked against what the vertex stage writes.
/// `textures` is the pixel stage's interface (its textures and samplers).
pub fn link(vertex: &str, pixel: &str, textures: &WgpuInterface) -> Result<LinkedStages, String> {
    let pixel = strip_unread_inputs(pixel);
    let written = varyings(vertex, "out");
    let mut read = Vec::new();
    for (location, ty) in varyings(&pixel, "in") {
        match written.iter().find(|(at, _)| *at == location) {
            Some((_, out)) if *out == ty => {}
            Some((_, out)) => return Err(format!("location {location} is read as {ty} and written as {out}")),
            None => return Err(format!("location {location} is read and never written")),
        }
        read.push((location, ty));
    }
    let (vertex_block, pixel_block) = (read_block(vertex)?, read_block(&pixel)?);
    let mut members = pixel_block.members.clone();
    for member in &vertex_block.members {
        match members.iter().find(|known| known.0 == member.0) {
            Some(known) if known.1 == member.1 => {}
            Some(known) => return Err(format!("the stages declare {} as `{}` and `{}`", member.0, known.1, member.1)),
            None => members.push(member.clone()),
        }
    }
    let mut declaration = String::new();
    if !members.is_empty() {
        let _ = writeln!(declaration, "{BLOCK_OPENING}");
        for (_, code, _) in &members {
            let _ = writeln!(declaration, "    {code}");
        }
        declaration.push_str("};\n");
    }
    let layouts: Vec<(String, Layout)> = members.iter().map(|(name, _, layout)| (name.clone(), layout.clone())).collect();
    let block = uniform_block(&layouts);
    let interface = WgpuInterface {
        block: (!members.is_empty()).then(|| block.clone()),
        textures: textures.textures.clone(),
        samplers: textures.samplers.clone(),
        buffers: Vec::new(),
        attributes: vertex
            .lines()
            .filter_map(|line| located(line, "in"))
            .map(|(location, ty, name)| Attribute { semantic: name, location, ty: value_type(&ty).unwrap_or(ValueType::Vec4) })
            .collect(),
        varyings: read
            .iter()
            .map(|(location, ty)| Varying {
                semantic: format!("location {location}"),
                location: *location,
                ty: value_type(ty).unwrap_or(ValueType::Vec4),
                interpolation: Interpolation::Smooth,
            })
            .collect(),
    };
    Ok(LinkedStages {
        vertex: with_block(vertex, &vertex_block, &declaration)?,
        pixel: with_block(&pixel, &pixel_block, &declaration)?,
        block,
        interface,
    })
}

/// `text` with the y turn after every write of `gl_Position` (the
/// renderer's convention); a stage that never writes it is refused. For
/// translated stages, drawn from a [`DepthConvention::Direct`] view, whose
/// matrix writes wgpu's depth itself.
///
/// [`DepthConvention::Direct`]: blam_sim::render::render_view::DepthConvention::Direct
pub fn turn_positions(text: &str) -> Result<String, String> {
    let mut out = String::with_capacity(text.len() + 64);
    let mut writes = 0;
    for line in text.split_inclusive('\n') {
        out.push_str(line);
        let code = line.trim();
        if code.starts_with("gl_Position = ") && code.ends_with(';') {
            if !line.ends_with('\n') {
                out.push('\n');
            }
            out.push_str("    gl_Position.y = -gl_Position.y;\n");
            writes += 1;
        }
    }
    if writes == 0 {
        return Err("a vertex stage that never writes gl_Position".to_owned());
    }
    Ok(out)
}

/// The GL text of a dx9 stage as wgpu GLSL: `#version 450 core`, the
/// uniforms in one block (in declaration order), each attribute and
/// varying at its fixed location by `attributes` / `outputs`, the GL
/// `main` renamed `ce_stage_main` and [`OBJECT_MAIN`] after it.
fn wgpu_vertex(gl: &str, attributes: &[(&str, &str)], outputs: &[(&str, &str)]) -> Result<String, String> {
    let mut block = Vec::new();
    let mut declarations = String::new();
    let mut body = String::new();
    let mut mains = 0;
    for line in gl.lines() {
        let code = line.trim();
        if code.starts_with("#version") || code.is_empty() {
            continue;
        }
        if let Some(rest) = code.strip_prefix("in ").or_else(|| code.strip_prefix("attribute ")) {
            let (_, name) = rest.trim_end_matches(';').split_once(' ').ok_or_else(|| format!("unreadable input `{code}`"))?;
            let semantic = attributes.iter().find(|(known, _)| *known == name).map(|(_, s)| *s).ok_or_else(|| format!("no semantic for input {name}"))?;
            let location = attribute_location(semantic).ok_or_else(|| format!("no location for {semantic}"))?;
            let _ = writeln!(declarations, "layout(location = {location}) in {rest}");
            continue;
        }
        if let Some(rest) = code.strip_prefix("out ").or_else(|| code.strip_prefix("varying ")) {
            let (_, name) = rest.trim_end_matches(';').split_once(' ').ok_or_else(|| format!("unreadable output `{code}`"))?;
            let semantic = outputs.iter().find(|(known, _)| *known == name).map(|(_, s)| *s).ok_or_else(|| format!("no semantic for output {name}"))?;
            let location = varying_location(semantic).ok_or_else(|| format!("no location for {semantic}"))?;
            let _ = writeln!(declarations, "layout(location = {location}) out {rest}");
            continue;
        }
        if let Some(rest) = code.strip_prefix("uniform ") {
            parse_member(rest)?;
            block.push(rest.to_owned());
            continue;
        }
        if code == "void main() {" || code == "void main()" {
            mains += 1;
            body.push_str(&line.replace("void main()", "void ce_stage_main()"));
            body.push('\n');
            continue;
        }
        body.push_str(line);
        body.push('\n');
    }
    if mains != 1 {
        return Err(format!("{mains} main functions in the stage"));
    }
    let mut out = String::from("#version 450 core\n");
    if !block.is_empty() {
        let _ = writeln!(out, "{BLOCK_OPENING}");
        for member in &block {
            let _ = writeln!(out, "    {member}");
        }
        out.push_str("};\n");
    }
    out.push_str(&declarations);
    out.push_str(&body);
    out.push_str(OBJECT_MAIN);
    Ok(out)
}

/// `stage`'s GL text (`Dx9VertexStage::source`) with [`OBJECT_PRELUDE`] in
/// place of the GL preview's, as wgpu GLSL. A stage that carries its own
/// translated source (a detail object's, a Halo 2 decorator's) is refused.
pub(in crate::app::model_preview) fn object_vertex_stage(stage: Dx9VertexStage) -> Result<String, String> {
    if matches!(stage, Dx9VertexStage::Decorator(_) | Dx9VertexStage::DetailObject(_)) {
        return Err(format!("{stage:?} carries its own vertex source"));
    }
    let gl = stage.source(PASS_GLSL_VERSION);
    let at = gl.find("invariant gl_Position;").ok_or("a dx9 stage without `invariant gl_Position`")?;
    let mut text = format!("{OBJECT_PRELUDE}{}", &gl[at..]);
    // Halo CE's passes on the shared `Bumped` stage (glass's bumped
    // reflection, water's reflection) fog as their own vsh do, at the end
    // of `main`, when the level feeds the fog.
    if stage == Dx9VertexStage::Bumped
        && let Some(end) = text.rfind('}')
    {
        text.insert_str(end, blam_render::rasterizer::dx9::compile_vertex_shaders::source_halo1::CE_BUMPED_FOG);
    }
    wgpu_vertex(&text, &OBJECT_ATTRIBUTES, &OBJECT_VARYINGS)
}

/// The kit's vertex shader `file` in `folder` (`shaders\vsh`), its includes
/// beside it, translated by the HLSL emitter for wgpu, with the y turn.
pub fn kit_vertex_stage(folder: &Path, file: &str) -> Result<String, String> {
    let path = folder.join(file);
    let text = std::fs::read_to_string(&path).map_err(|error| format!("{}: {error}", path.display()))?;
    let mut include = |name: &str, _: &str| {
        let text = std::fs::read_to_string(folder.join(name)).ok()?;
        Some((Arc::<str>::from(name), Arc::new(Lines::of(&text))))
    };
    let tokens = Preprocessor::new(&[], &mut include).run(&text)?;
    let options = TranslateOptions { backend: Backend::Wgpu450, ..TranslateOptions::default() };
    let translated = translate(&parse(&tokens)?, "main", Stage::Vertex, &options).map_err(|error| format!("{file}: {error}"))?;
    turn_positions(&translated.source)
}

/// The kit's file `name` in `folder`, as text.
pub fn read_source(folder: &Path, name: &str) -> Result<String, String> {
    let path = folder.join(name);
    let bytes = std::fs::read(&path).map_err(|error| format!("{}: {error}", path.display()))?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// The dx9 stages Halo CE's passes draw with (every `Dx9VertexStage` the
/// `ce::shaders` resolve names but the detail object's).
#[cfg(test)]
pub(in crate::app::model_preview) const CE_STAGES: [Dx9VertexStage; 13] = [
    Dx9VertexStage::CeModel,
    Dx9VertexStage::CeTransparent,
    Dx9VertexStage::CeTransparentReflection,
    Dx9VertexStage::CeTransparentObject,
    Dx9VertexStage::CeTransparentViewer,
    Dx9VertexStage::CeTransparentScreen,
    Dx9VertexStage::CeGlassLit,
    Dx9VertexStage::CeGlassFlat,
    Dx9VertexStage::CeMeter,
    Dx9VertexStage::CeWaterOpacity,
    Dx9VertexStage::CePlasma,
    Dx9VertexStage::CeActiveCamo,
    Dx9VertexStage::Bumped,
];

#[cfg(test)]
mod tests {
    use super::*;

    const PIXEL: &str = "#version 450 core
layout(std140, set = 0, binding = 0) uniform hlsl_Params {
    vec4 ce_registers[32];
    vec4 c0;
};
layout(location = 12) in vec4 v_color0;
layout(location = 0) in vec4 v_tc0;
layout(location = 4) in vec4 v_tc4;
layout(location = 0) out vec4 out_color;
void main() {
    out_color = v_color0 * v_tc0 * c0;
}
";

    const VERTEX: &str = "#version 450 core
layout(std140, set = 0, binding = 0) uniform hlsl_Params {
    vec4 c[218];
};
layout(location = 0) in vec3 hlsl_p0;
layout(location = 12) out vec4 o_d0;
layout(location = 0) out vec4 o_t0;
void main() {
    gl_Position = c[0] * hlsl_p0.x;
    o_d0 = c[1];
    o_t0 = c[2];
}
";

    /// The union is the pixel stage's members, then the vertex stage's,
    /// declared in both; the unread input goes; offsets follow std140.
    #[test]
    fn linked_stages_declare_one_block() {
        let linked = link(VERTEX, PIXEL, &WgpuInterface::default()).unwrap();
        assert!(!linked.pixel.contains("v_tc4"), "{}", linked.pixel);
        let names: Vec<_> = linked.block.members.iter().map(|m| (m.name.as_str(), m.offset)).collect();
        assert_eq!(names, [("ce_registers", 0), ("c0", 512), ("c", 528)]);
        assert_eq!(linked.block.size, 528 + 218 * 16);
        for text in [&linked.vertex, &linked.pixel] {
            assert_eq!(text.matches(BLOCK_OPENING).count(), 1);
            assert!(text.contains("    vec4 c[218];\n    ") || text.contains("    vec4 c[218];\n};"), "{text}");
            assert!(text.contains("vec4 ce_registers[32];"));
        }
        assert_eq!(linked.interface.varyings.len(), 2);
    }

    /// A pixel input the vertex stage does not write refuses the link (the
    /// control: the same pair with it written links).
    #[test]
    fn an_input_nobody_writes_refuses_the_link() {
        let reading = PIXEL.replace("out_color = v_color0", "out_color = v_tc4 * v_color0");
        let refused = link(VERTEX, &reading, &WgpuInterface::default());
        assert!(refused.is_err_and(|why| why.contains("location 4")));
        let writing = VERTEX.replace("void main() {", "layout(location = 4) out vec4 o_t4;\nvoid main() {");
        assert!(link(&writing, &reading, &WgpuInterface::default()).is_ok());
    }

    /// Two stages declaring one name differently do not link.
    #[test]
    fn a_member_declared_twice_differently_refuses() {
        let vertex = VERTEX.replace("vec4 c[218];", "vec4 c[218];\n    vec3 c0;");
        assert!(link(&vertex, PIXEL, &WgpuInterface::default()).is_err());
    }

    #[test]
    fn positions_turn_and_a_stage_without_one_is_refused() {
        let turned = turn_positions(VERTEX).unwrap();
        assert!(turned.contains("gl_Position = c[0] * hlsl_p0.x;\n    gl_Position.y = -gl_Position.y;\n"));
        assert!(turn_positions("#version 450 core\nvoid main() {}\n").is_err());
    }

    /// Every CE object stage becomes wgpu GLSL with one block holding the
    /// placement, the bones and the GL stage's own uniforms, and naga takes
    /// it; the GL text itself is what naga refuses (loose uniforms).
    #[test]
    fn ce_object_stages_translate_and_validate() {
        use blam_shade::hlsl::naga_check::naga_check;
        let gl = Dx9VertexStage::CeModel.source(PASS_GLSL_VERSION);
        assert!(naga_check(&gl, Stage::Vertex).is_err(), "the GL text must be what naga refuses");
        let mut failures = Vec::new();
        for stage in CE_STAGES {
            let text = match object_vertex_stage(stage) {
                Ok(text) => text,
                Err(why) => {
                    failures.push(format!("{stage:?}: {why}"));
                    continue;
                }
            };
            let block = read_block(&text).unwrap();
            for name in ["u_view_projection", "u_object", "u_bones", "u_texture_rows", "u_eye"] {
                if !block.members.iter().any(|(known, _, _)| known == name) {
                    failures.push(format!("{stage:?}: no {name} in the block"));
                }
            }
            if let Err(why) = naga_check(&text, Stage::Vertex) {
                failures.push(format!("{stage:?}: {why}\n{text}"));
            }
        }
        eprintln!("NOTE {} CE object stages checked", CE_STAGES.len());
        assert!(failures.is_empty(), "{}", failures.join("\n"));
        assert!(object_vertex_stage(Dx9VertexStage::DetailObject(Default::default())).is_err());
    }
}
