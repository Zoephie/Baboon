//! Kit shader source as GLSL, for the model preview: Halo 2's generated
//! pixel shaders ([`h2`]) and Campaign Evolved's `.fx` effects ([`ce`]).
//!
//! What both translators share lives here: the sampler bindings they report,
//! the alpha test they fold in, the GLSL helpers spelling HLSL behaviour, and
//! the statement rewriting that turns HLSL lines into GLSL.

pub(crate) mod ce;
pub(crate) mod h2;

use std::collections::HashMap;
use std::fmt::Write as _;

use crate::core::hlsl::wgpu::{Layout, uniform_block, varying_location};
use crate::core::shader_interface::{
    Interpolation, SamplerBinding as WgpuSampler, TEXTURE_GROUP, TextureBinding, TextureKind, UNIFORM_GROUP, ValueType,
    Varying, WgpuInterface, sampler_binding, texture_binding,
};

/// How a pass's alpha test compares, as the game's shader defines name it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AlphaCompare {
    Greater,
    Less,
    NotEqual,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct AlphaTest {
    pub(crate) compare: AlphaCompare,
    pub(crate) reference: f32,
}

pub(crate) use blam_sim::bitmaps::bitmap_images::SamplerKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SamplerBinding {
    pub(crate) slot: u32,
    pub(crate) kind: SamplerKind,
}

/// Which GLSL the Halo CE and Halo 2 translators write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Target {
    /// OpenGL, under the `#version` line the caller gives (the preview's
    /// `#version 330`).
    Gl330,
    /// `#version 450` for naga and wgpu: the uniforms in one std140 block,
    /// textures and samplers apart, every stage input at its fixed location
    /// ([`crate::core::shader_interface`]).
    Wgpu450,
}

/// The `DX11_` sampling helpers as macros: a wgpu texture is two values, a
/// texture and a sampler, which a function cannot take as one `sampler2D`
/// argument. `to2`/`to3` make the same truncation the overloads made.
const WGPU_SAMPLING_MACROS: &str = "\
#define DX11_tex2D(s, c) texture(s, to2(c))
#define DX11_tex2Dproj(s, c) texture(s, (c).xy / (c).w)
#define DX11_texCUBE(s, c) texture(s, to3(c))
";

/// A pixel stage the CE or Halo 2 translator wrote for OpenGL, rewritten for
/// wgpu, with what it binds. `varyings` names each `v_` input's semantic.
///
/// The OpenGL text has a fixed shape these translators write and nothing
/// else: one `#version` line, `in vec4 v_<name>;` inputs, one `out vec4
/// out_color;`, `uniform` lines of a float vector, a float or a `vec4` array,
/// and `uniform sampler2D sN;` textures sampled only through `texture(sN,`
/// or the `DX11_` helpers. Each texture becomes `sN_t` with its own sampler
/// slot (at most 8 a pass, so no sharing is needed) and `sN` a macro
/// pairing the two, so every use reads as before.
pub(crate) fn wgpu_pixel_stage(glsl: &str, varyings: &[(&str, &str)]) -> Result<(String, WgpuInterface), String> {
    let mut interface = WgpuInterface::default();
    let mut members: Vec<(String, Layout)> = Vec::new();
    let mut block_lines = String::new();
    let mut resources = String::new();
    let mut body = String::new();
    let mut lines = glsl.lines();
    lines.next().filter(|line| line.starts_with("#version")).ok_or("no #version line")?;
    for line in lines {
        let code = line.trim();
        if let Some(rest) = code.strip_prefix("in ") {
            let (ty, name) = rest.trim_end_matches(';').split_once(' ').ok_or_else(|| format!("unreadable input: {line}"))?;
            let semantic = varyings
                .iter()
                .find(|(known, _)| *known == name)
                .map(|(_, semantic)| *semantic)
                .ok_or_else(|| format!("no semantic for {name}"))?;
            let location = varying_location(semantic).ok_or_else(|| format!("no location for {semantic}"))?;
            let value = match ty {
                "float" => ValueType::Float,
                "vec4" => ValueType::Vec4,
                other => return Err(format!("input of {other}")),
            };
            let _ = writeln!(body, "layout(location = {location}) {code}");
            interface.varyings.push(Varying {
                semantic: semantic.to_owned(),
                location,
                ty: value,
                interpolation: Interpolation::Smooth,
            });
            continue;
        }
        if code == "out vec4 out_color;" {
            body.push_str("layout(location = 0) out vec4 out_color;\n");
            continue;
        }
        let Some(rest) = code.strip_prefix("uniform ") else {
            if let Some(helper) = code.strip_prefix("vec4 DX11_")
                && helper.contains("sampler")
            {
                continue;
            }
            body.push_str(line);
            body.push('\n');
            continue;
        };
        let (ty, name) = rest.trim_end_matches(';').split_once(' ').ok_or_else(|| format!("unreadable uniform: {line}"))?;
        let kind = match ty {
            "sampler2D" => Some((TextureKind::D2, "texture2D", "sampler2D")),
            "samplerCube" => Some((TextureKind::Cube, "textureCube", "samplerCube")),
            "sampler3D" => Some((TextureKind::D3, "texture3D", "sampler3D")),
            _ => None,
        };
        if let Some((kind, texture, combined)) = kind {
            let index = interface.textures.len() as u32;
            let (binding, sampler) = (texture_binding(index), sampler_binding(index));
            let _ = write!(
                resources,
                "layout(set = {TEXTURE_GROUP}, binding = {binding}) uniform {texture} {name}_t;\n\
                 layout(set = {TEXTURE_GROUP}, binding = {sampler}) uniform sampler {name}_smp;\n\
                 #define {name} {combined}({name}_t, {name}_smp)\n"
            );
            interface.textures.push(TextureBinding { name: name.to_owned(), kind, binding, sampler_slot: index });
            interface.samplers.push(WgpuSampler { slot: index, binding: sampler });
            continue;
        }
        let (name, count) = match name.split_once('[') {
            Some((name, count)) => {
                (name, Some(count.trim_end_matches(']').parse::<u32>().map_err(|_| format!("unreadable uniform: {line}"))?))
            }
            None => (name, None),
        };
        let value = match ty {
            "float" => ValueType::Float,
            "vec2" => ValueType::Vec2,
            "vec3" => ValueType::Vec3,
            "vec4" => ValueType::Vec4,
            other => return Err(format!("uniform of {other}")),
        };
        let layout = match count {
            None => Layout::Value(value),
            Some(count) if value == ValueType::Vec4 => Layout::Array(Box::new(Layout::Value(value)), count),
            Some(_) => return Err(format!("uniform array of {ty}")),
        };
        let _ = writeln!(block_lines, "    {rest}");
        members.push((name.to_owned(), layout));
    }
    let mut out = String::from("#version 450 core\n");
    if !members.is_empty() {
        let _ = write!(
            out,
            "layout(std140, set = {UNIFORM_GROUP}, binding = 0) uniform hlsl_Params {{\n{block_lines}}};\n"
        );
        interface.block = Some(uniform_block(&members));
    }
    out.push_str(&resources);
    out.push_str(WGPU_SAMPLING_MACROS);
    out.push_str(&body);
    Ok((out, interface))
}

/// HLSL behaviour GLSL has no direct spelling for. `hlsl_any` keeps `any` of
/// a scalar, which the generated alpha tests subtract from. The `toN`
/// overloads are HLSL's implicit splat and truncation on assignment.
pub(crate) const HELPERS: &str = "\
float saturate(float x) { return clamp(x, 0.0, 1.0); }
vec2 saturate(vec2 x) { return clamp(x, 0.0, 1.0); }
vec3 saturate(vec3 x) { return clamp(x, 0.0, 1.0); }
vec4 saturate(vec4 x) { return clamp(x, 0.0, 1.0); }
float hlsl_any(float x) { return x != 0.0 ? 1.0 : 0.0; }
void clip(float x) { if (x < 0.0) discard; }
void clip(vec2 x) { if (any(lessThan(x, vec2(0.0)))) discard; }
void clip(vec3 x) { if (any(lessThan(x, vec3(0.0)))) discard; }
void clip(vec4 x) { if (any(lessThan(x, vec4(0.0)))) discard; }
float to1(float x) { return x; }
float to1(vec2 x) { return x.x; }
float to1(vec3 x) { return x.x; }
float to1(vec4 x) { return x.x; }
vec2 to2(float x) { return vec2(x); }
vec2 to2(vec2 x) { return x; }
vec2 to2(vec3 x) { return x.xy; }
vec2 to2(vec4 x) { return x.xy; }
vec3 to3(float x) { return vec3(x); }
vec3 to3(vec3 x) { return x; }
vec3 to3(vec4 x) { return x.xyz; }
vec4 to4(float x) { return vec4(x); }
vec4 to4(vec4 x) { return x; }
vec4 DX11_tex2D(sampler2D s, vec2 c) { return texture(s, c); }
vec4 DX11_tex2D(sampler2D s, vec3 c) { return texture(s, c.xy); }
vec4 DX11_tex2D(sampler2D s, vec4 c) { return texture(s, c.xy); }
vec4 DX11_tex2Dproj(sampler2D s, vec4 c) { return texture(s, c.xy / c.w); }
vec4 DX11_texCUBE(samplerCube s, vec3 c) { return texture(s, c); }
vec4 DX11_texCUBE(samplerCube s, vec4 c) { return texture(s, c.xyz); }
float hlsl_dot(float a, float b) { return a * b; }
float hlsl_lerp(float a, float b, float t) { return mix(a, b, t); }
float hlsl_max(float a, float b) { return max(a, b); }
float hlsl_pow(float a, float b) { return pow(a, b); }
float hlsl_fmod(float a, float b) { return a - b * trunc(a / b); }
vec2 hlsl_fmod(vec2 a, vec2 b) { return a - b * trunc(a / b); }
vec3 hlsl_fmod(vec3 a, vec3 b) { return a - b * trunc(a / b); }
// HLSL builds a matrix row by row and GLSL column by column, so the same
// list is each one's transpose, and HLSL's `mul(a, b)` is GLSL's `b * a`.
vec2 hlsl_mul(vec2 a, mat2 b) { return b * a; }
vec2 hlsl_mul(mat2 a, vec2 b) { return b * a; }
mat2 hlsl_mul(mat2 a, mat2 b) { return b * a; }
vec3 hlsl_mul(vec3 a, mat3 b) { return b * a; }
vec3 hlsl_mul(mat3 a, vec3 b) { return b * a; }
mat3 hlsl_mul(mat3 a, mat3 b) { return b * a; }
vec4 hlsl_mul(vec4 a, mat4 b) { return b * a; }
vec4 hlsl_mul(mat4 a, vec4 b) { return b * a; }
mat4 hlsl_mul(mat4 a, mat4 b) { return b * a; }
vec4 hlsl_fmod(vec4 a, vec4 b) { return a - b * trunc(a / b); }
";

/// `dot`, `lerp` and `max` promote scalar arguments in HLSL, in any position.
pub(crate) fn promoting_helpers() -> String {
    let mut out = String::new();
    for ty in ["vec2", "vec3", "vec4"] {
        let _ = write!(out, "float hlsl_dot({ty} a, {ty} b) {{ return dot(a, b); }}\n\
             float hlsl_dot({ty} a, float b) {{ return dot(a, {ty}(b)); }}\n\
             float hlsl_dot(float a, {ty} b) {{ return dot({ty}(a), b); }}\n\
             {ty} hlsl_max({ty} a, {ty} b) {{ return max(a, b); }}\n\
             {ty} hlsl_max({ty} a, float b) {{ return max(a, {ty}(b)); }}\n\
             {ty} hlsl_max(float a, {ty} b) {{ return max({ty}(a), b); }}\n\
             {ty} hlsl_pow({ty} a, float b) {{ return pow(a, {ty}(b)); }}\n\
             {ty} hlsl_pow({ty} a, {ty} b) {{ return pow(a, b); }}\n");
        for (a, b, t) in [
            (ty, ty, ty),
            (ty, ty, "float"),
            (ty, "float", ty),
            (ty, "float", "float"),
            ("float", ty, ty),
            ("float", ty, "float"),
            ("float", "float", ty),
        ] {
            let _ = writeln!(out, "{ty} hlsl_lerp({a} a, {b} b, {t} t) {{ return mix({ty}(a), {ty}(b), {ty}(t)); }}");
        }
    }
    out
}

/// Generated files can end in a `/* */` copy of their combiner source, which
/// reads as code to anything working line by line.
pub(crate) fn strip_block_comments(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut rest = source;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        rest = rest[start + 2..].split_once("*/").map_or("", |(_, after)| after);
    }
    out.push_str(rest);
    out
}

/// Rewrite one statement token by token. Integer literals become floats so
/// the result does not lean on implicit conversions, except a loop's counter.
pub(crate) fn translate_statement(code: &str, alpha_test: Option<AlphaTest>) -> String {
    let bytes = code.as_bytes();
    let integers = code.starts_with("for");
    let mut out = String::with_capacity(code.len());
    let mut at = 0;
    while at < bytes.len() {
        let byte = bytes[at];
        if byte.is_ascii_alphabetic() || byte == b'_' {
            let end = word_end(bytes, at);
            let word = &code[at..end];
            let after_dot = at > 0 && bytes[at - 1] == b'.';
            if !after_dot
                && word.ends_with("tex")
                && code[end..].starts_with(".Sample(")
            {
                let sampler = word.trim_end_matches("tex");
                let arguments = end + ".Sample(".len();
                let comma = code[arguments..].find(',').map_or(arguments, |at| arguments + at + 1);
                out.push_str("texture(");
                out.push_str(sampler);
                out.push(',');
                at = comma;
                continue;
            }
            match word {
                _ if after_dot => out.push_str(word),
                "float4" | "half4" => out.push_str("vec4"),
                "float3" | "half3" => out.push_str("vec3"),
                "float2" | "half2" => out.push_str("vec2"),
                "half" => out.push_str("float"),
                "frac" => out.push_str("fract"),
                "float2x2" | "half2x2" => out.push_str("mat2"),
                "float3x3" | "half3x3" => out.push_str("mat3"),
                "float4x4" | "half4x4" => out.push_str("mat4"),
                "mul" => out.push_str("hlsl_mul"),
                // HLSL's names for GLSL's own: `atan2(y, x)` takes its
                // arguments in GLSL's order.
                "atan2" => out.push_str("atan"),
                "rsqrt" => out.push_str("inversesqrt"),
                "ddx" => out.push_str("dFdx"),
                "ddy" => out.push_str("dFdy"),
                "fmod" => out.push_str("hlsl_fmod"),
                "lerp" => out.push_str("hlsl_lerp"),
                "dot" => out.push_str("hlsl_dot"),
                "max" => out.push_str("hlsl_max"),
                "pow" => out.push_str("hlsl_pow"),
                "any" => out.push_str("hlsl_any"),
                "ALPHA_TEST" => out.push_str(&float_literal(
                    alpha_test.map_or(0.0, |test| test.reference),
                )),
                _ => out.push_str(word),
            }
            at = end;
        } else if byte.is_ascii_digit() || (byte == b'.' && bytes.get(at + 1).is_some_and(u8::is_ascii_digit)) {
            let mut end = at;
            // A `.` before a letter is a swizzle: `tc[0].xy`.
            while end < bytes.len()
                && (bytes[end].is_ascii_digit()
                    || (bytes[end] == b'.'
                        && !bytes.get(end + 1).is_some_and(|next| b"rgbaxyzw".contains(next))))
            {
                end += 1;
            }
            // An exponent belongs to the number: `1e-3`, not `1` and `e`.
            let mut exponent = false;
            if matches!(bytes.get(end), Some(b'e' | b'E')) {
                let digits = end + 1 + usize::from(matches!(bytes.get(end + 1), Some(b'+' | b'-')));
                if bytes.get(digits).is_some_and(u8::is_ascii_digit) {
                    end = digits;
                    while bytes.get(end).is_some_and(u8::is_ascii_digit) {
                        end += 1;
                    }
                    exponent = true;
                }
            }
            let number = &code[at..end];
            let index = out.ends_with('[');
            out.push_str(number);
            if !number.contains('.') && !exponent && !integers && !index {
                out.push_str(".0");
            }
            if bytes.get(end) == Some(&b'f') {
                end += 1;
            }
            at = end;
        } else {
            out.push(byte as char);
            at += 1;
        }
    }
    out
}

/// The component count of a GLSL type name.
fn type_width(word: &str) -> Option<usize> {
    match word {
        "float" => Some(1),
        "vec2" => Some(2),
        "vec3" => Some(3),
        "vec4" => Some(4),
        _ => None,
    }
}

/// Split at each `=` that assigns, outside any parentheses.
fn split_assignments(statement: &str) -> Vec<&str> {
    let bytes = statement.as_bytes();
    let mut parts = Vec::new();
    let (mut depth, mut start) = (0usize, 0);
    for (at, &byte) in bytes.iter().enumerate() {
        match byte {
            b'(' | b'[' => depth += 1,
            b')' | b']' => depth = depth.saturating_sub(1),
            b'=' if depth == 0
                && !matches!(bytes.get(at + 1), Some(b'='))
                && !matches!(bytes[..at].last(), Some(b'=' | b'<' | b'>' | b'!')) =>
            {
                parts.push(&statement[start..at]);
                start = at + 1;
            }
            _ => {}
        }
    }
    parts.push(&statement[start..]);
    parts
}

/// The width of an assignment target: its swizzle, or its declared type.
fn target_width(target: &str, widths: &HashMap<String, usize>) -> Option<usize> {
    // A compound assignment (`x *= v`) converts `v` to the target's width
    // too: HLSL truncates `float3 *= float4`, which GLSL and WGSL refuse.
    let target = target.trim().trim_end_matches(['*', '/', '+', '-']).trim_end();
    match target.split_once('.') {
        Some((_, swizzle)) if swizzle.bytes().all(|byte| b"rgbaxyzw".contains(&byte)) => {
            Some(swizzle.len())
        }
        Some(_) => None,
        None => widths.get(target).copied(),
    }
}

/// Record declarations, and give each assignment HLSL's implicit conversion.
pub(crate) fn convert_assignments(statement: &str, widths: &mut HashMap<String, usize>) -> String {
    let Some(code) = statement.trim_end().strip_suffix(';') else {
        return statement.to_owned();
    };
    let mut parts = split_assignments(code);
    let first = parts[0].trim();
    let mut declaration = None;
    if let Some((word, names)) = first.split_once(char::is_whitespace)
        && let Some(width) = type_width(word)
    {
        for name in names.split(',') {
            widths.insert(name.trim().to_owned(), width);
        }
        declaration = Some((word, names.trim(), width));
    }
    if parts.len() == 1 {
        return statement.to_owned();
    }
    let value = parts.pop().unwrap_or("").trim();
    let mut converted = value.to_owned();
    for target in parts.iter().rev() {
        let width = match declaration {
            Some((_, name, width)) if std::ptr::eq(*target, parts[0]) && !name.contains(',') => Some(width),
            _ => target_width(target, widths),
        };
        converted = match width {
            Some(width) => format!("{}= to{width}({converted})", target.trim()),
            None => format!("{}= {converted}", target.trim()),
        };
    }
    format!("{converted};")
}

/// The end of the identifier (letters, digits, `_`) starting at `start`.
pub(super) fn word_end(bytes: &[u8], start: usize) -> usize {
    let mut end = start;
    while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
        end += 1;
    }
    end
}

/// A GLSL float literal. GLSL spells no NaN or infinity, so a value read
/// from a tag that isn't finite becomes the nearest literal that is: an
/// infinite reference is the largest float, and NaN, which no comparison
/// passes, is zero.
pub(crate) fn float_literal(value: f32) -> String {
    let value = if value.is_nan() { 0.0 } else { value.clamp(f32::MIN, f32::MAX) };
    format!("{value:?}")
}

#[cfg(test)]
mod compound_assignment_tests {
    use super::*;

    /// `x *= v` narrows `v` to the target's width, as HLSL truncates
    /// `float3 *= float4` (CE's `env_lm_no_illumination.psh`).
    #[test]
    fn a_compound_assignment_converts_to_the_targets_width() {
        let mut widths = HashMap::from([("final_color".to_owned(), 3usize)]);
        assert_eq!(convert_assignments("final_color *= c0;", &mut widths), "final_color *= to3(c0);");
        assert_eq!(convert_assignments("final_color.rg += v;", &mut widths), "final_color.rg += to2(v);");
    }
}
