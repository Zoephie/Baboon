//! Halo 2 pixel shaders as GLSL, for the model preview.
//!
//! The kit ships each pass's pixel shader as generated HLSL
//! (`tags/rasterizer/pixel_shaders_dx9/*.psh`), and the game compiles those
//! same files at map bake. They are read from the user's kit and translated
//! when needed, so no shader source lives in this repo.
//!
//! A file is a header of `#const` bindings followed by `#case` sections, one
//! per variant. Selection follows the game's DX11 path: `DX11` is defined, and
//! `ALPHA_TEST` comes from the pass's alpha-test state.

use std::collections::HashMap;
use std::fmt::Write as _;

use super::*;

#[derive(Debug, Clone, Default)]
pub(crate) struct PixelShaderOptions {
    /// `$name` values selecting a `#case` section. A name left out reads 0.
    pub(crate) cases: HashMap<String, i32>,
    pub(crate) alpha_test: Option<AlphaTest>,
}

/// `#const C1.rgb= $change_color_primary`: what fills a constant register.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ConstantBinding {
    pub(crate) register: u32,
    pub(crate) components: String,
    pub(crate) source: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TranslatedPixelShader {
    pub(crate) glsl: String,
    pub(crate) constants: Vec<ConstantBinding>,
    pub(crate) samplers: Vec<SamplerBinding>,
    /// What the stage binds and reads, for [`Target::Wgpu450`].
    pub(crate) interface: Option<crate::core::shader_interface::WgpuInterface>,
}

/// Each input's semantic: the vertex stage's `oD0`, `oD1`, `oT0`..`oT7` and fog.
const WGPU_VARYINGS: [(&str, &str); 11] = [
    ("v_color0", "COLOR0"), ("v_color1", "COLOR1"), ("v_tc0", "TEXCOORD0"), ("v_tc1", "TEXCOORD1"),
    ("v_tc2", "TEXCOORD2"), ("v_tc3", "TEXCOORD3"), ("v_tc4", "TEXCOORD4"), ("v_tc5", "TEXCOORD5"),
    ("v_tc6", "TEXCOORD6"), ("v_tc7", "TEXCOORD7"), ("v_fog", "FOG0"),
];

/// What the game's vertex stage hands the pixel stage. HLSL may write to its
/// parameters and GLSL may not, so the body gets local copies.
const INPUTS: [&str; 10] = [
    "color0", "color1", "tc0", "tc1", "tc2", "tc3", "tc4", "tc5", "tc6", "tc7",
];

/// Some kit files stop before their `return` or hold only combiner source, so
/// they could not compile in the game either.
pub(crate) const INCOMPLETE: &str = "The pixel shader file is incomplete.";

pub(crate) fn translate(
    source: &str,
    version_declaration: &str,
    options: &PixelShaderOptions,
) -> Result<TranslatedPixelShader, String> {
    translate_for(Target::Gl330, source, version_declaration, options)
}

/// [`translate`] for `target`. `version_declaration` is OpenGL's; wgpu's
/// stage is `#version 450`.
pub(crate) fn translate_for(
    target: Target,
    source: &str,
    version_declaration: &str,
    options: &PixelShaderOptions,
) -> Result<TranslatedPixelShader, String> {
    // wgpu's text is rewritten from OpenGL's (`wgpu_pixel_stage`).
    let version_declaration = if target == Target::Wgpu450 { "#version 330\n" } else { version_declaration };
    let source = strip_block_comments(&source.replace("\r\n", "\n"));
    let (header, section) = select_section(&source, &options.cases)?;
    if !section.contains("main(") {
        return Err(INCOMPLETE.to_owned());
    }
    let constants = header
        .lines()
        .filter_map(|line| line.strip_prefix("#const"))
        .map(parse_constant)
        .collect::<Result<Vec<_>, _>>()?;
    let lines = preprocess(section, options.alpha_test)?;

    let mut samplers = Vec::new();
    let mut uniforms = String::new();
    let mut body = String::new();
    let mut in_signature = false;
    let mut in_struct = false;
    let mut brace_depth = 0usize;
    let mut widths = HashMap::new();
    // A helper function a hand-written pass declares before `main` (Halo 2
    // Rebalanced's scopes), and those finished.
    let mut helper: Option<Helper> = None;
    let mut helpers = String::new();
    for line in &lines {
        let code = line.split("//").next().unwrap_or("").trim();
        if code.is_empty() || code.starts_with(';') {
            continue;
        }
        if let Some(open) = helper.as_mut() {
            let opens = code.matches('{').count();
            let closes = code.matches('}').count();
            if open.in_signature {
                open.text.push_str(&translate_statement(code, None));
                open.text.push('\n');
                if opens > 0 {
                    open.in_signature = false;
                    open.depth = opens.saturating_sub(closes);
                }
            } else {
                open.depth = (open.depth + opens).saturating_sub(closes);
                let statement = translate_statement(code, options.alpha_test);
                open.text.push_str("    ");
                open.text.push_str(&convert_assignments(&statement, &mut open.widths));
                open.text.push('\n');
            }
            if !open.in_signature && open.depth == 0 {
                helpers.push_str(&open.text);
                helper = None;
            }
            continue;
        }
        if in_struct {
            in_struct = !code.starts_with('}');
            continue;
        }
        if code.starts_with("struct ") {
            in_struct = true;
            continue;
        }
        if brace_depth == 0 {
            if in_signature {
                if code == "{" {
                    in_signature = false;
                    brace_depth = 1;
                }
                continue;
            }
            if code.contains("main(") {
                in_signature = true;
                continue;
            }
            if is_helper_signature(code) {
                let mut open = Helper { text: translate_statement(code, None), in_signature: true, depth: 0, widths: HashMap::new() };
                open.text.push('\n');
                let (opens, closes) = (code.matches('{').count(), code.matches('}').count());
                if opens > 0 {
                    open.in_signature = false;
                    open.depth = opens.saturating_sub(closes);
                }
                if !open.in_signature && open.depth == 0 {
                    helpers.push_str(&open.text);
                } else {
                    helper = Some(open);
                }
                continue;
            }
            // A constant of the file's own: `static const float scale = 1;`.
            if let Some(constant) = code.strip_prefix("static const ").or_else(|| code.strip_prefix("const ")) {
                uniforms.push_str("const ");
                uniforms.push_str(&translate_statement(constant, None));
                uniforms.push('\n');
                continue;
            }
            if let Some(uniform) = translate_declaration(code, &mut samplers)? {
                uniforms.push_str(&uniform);
            }
            continue;
        }
        brace_depth += code.matches('{').count();
        brace_depth -= code.matches('}').count().min(brace_depth);
        if brace_depth == 0 {
            continue;
        }
        body.push_str("    ");
        let statement = translate_statement(code, options.alpha_test);
        body.push_str(&convert_assignments(&statement, &mut widths));
        body.push('\n');
    }
    if !body.contains("return ") {
        return Err(INCOMPLETE.to_owned());
    }

    let mut glsl = version_declaration.to_owned();
    for input in INPUTS {
        let _ = writeln!(glsl, "in vec4 v_{input};");
    }
    glsl.push_str("in float v_fog;\nout vec4 out_color;\n");
    glsl.push_str(&uniforms);
    glsl.push_str(HELPERS);
    glsl.push_str(&promoting_helpers());
    glsl.push_str(&helpers);
    glsl.push_str("vec4 pixel_main() {\n");
    for input in INPUTS {
        let _ = writeln!(glsl, "    vec4 {input} = v_{input};");
    }
    glsl.push_str(
        "    vec4 tc[8] = vec4[8](tc0, tc1, tc2, tc3, tc4, tc5, tc6, tc7);\n\
         \x20   float fog = v_fog;\n    vec4 pos_unused = gl_FragCoord;\n",
    );
    glsl.push_str(&body);
    glsl.push_str("}\nvoid main() { out_color = pixel_main(); }\n");
    if target == Target::Wgpu450 {
        let (glsl, interface) = wgpu_pixel_stage(&glsl, &WGPU_VARYINGS)?;
        return Ok(TranslatedPixelShader { glsl, constants, samplers, interface: Some(interface) });
    }
    Ok(TranslatedPixelShader { glsl, constants, samplers, interface: None })
}

/// A helper function being read: its GLSL so far, whether its signature
/// is still open, how deep its braces are, and its locals' widths.
struct Helper {
    text: String,
    in_signature: bool,
    depth: usize,
    widths: HashMap<String, usize>,
}

/// Whether `code` opens a function's signature: a return type, a name and
/// its parameters, and no register or semicolon (a declaration has those).
fn is_helper_signature(code: &str) -> bool {
    const TYPES: [&str; 11] =
        ["void", "float", "float2", "float3", "float4", "half", "half2", "half3", "half4", "bool", "int"];
    let mut words = code.split_whitespace();
    let (Some(ty), Some(name)) = (words.next(), words.next()) else {
        return false;
    };
    TYPES.contains(&ty)
        && name.contains('(')
        && !code.contains(':')
        && !code.trim_end().ends_with(';')
}

/// Split a file into its shared header and the section `cases` selects. A
/// file with no `#case` is one section. Sections name every value they depend
/// on, so an unselected variant is an error rather than a guess.
fn select_section<'a>(
    source: &'a str,
    cases: &HashMap<String, i32>,
) -> Result<(&'a str, &'a str), String> {
    let mut starts = source
        .match_indices("#case")
        .filter(|(at, _)| *at == 0 || source.as_bytes()[at - 1] == b'\n')
        .map(|(at, _)| at)
        .peekable();
    let Some(&first) = starts.peek() else {
        return Ok((source, source));
    };
    let starts: Vec<usize> = starts.collect();
    for (index, &start) in starts.iter().enumerate() {
        let end = starts.get(index + 1).copied().unwrap_or(source.len());
        let (line, rest) = source[start..end].split_once('\n').unwrap_or((&source[start..end], ""));
        let matches = line.split_whitespace().skip(1).all(|pair| {
            let Some((name, value)) = pair.split_once('=') else {
                return false;
            };
            let wanted = cases.get(name.trim_start_matches('$')).copied().unwrap_or(0);
            value.parse::<i32>() == Ok(wanted)
        });
        if matches {
            return Ok((&source[..first], rest));
        }
    }
    Err("No #case section matches the shader's values.".to_owned())
}

fn parse_constant(text: &str) -> Result<ConstantBinding, String> {
    let bad = || format!("Unreadable #const:{text}");
    let (target, source) = text.split_once('=').ok_or_else(bad)?;
    let (register, components) = target.trim().split_once('.').ok_or_else(bad)?;
    let register = register
        .strip_prefix(['C', 'c'])
        .and_then(|number| number.parse().ok())
        .ok_or_else(bad)?;
    Ok(ConstantBinding {
        register,
        components: components.to_owned(),
        source: source.trim().trim_start_matches('$').to_owned(),
    })
}

/// Resolve the `#ifdef` family. The files use no `#define` of their own, and
/// `#elif NAME` means "NAME is defined" as the game's compile defines it.
fn preprocess(section: &str, alpha_test: Option<AlphaTest>) -> Result<Vec<String>, String> {
    let mut defines = vec!["DX11"];
    if let Some(test) = alpha_test {
        defines.push("ALPHA_TEST");
        defines.push(match test.compare {
            AlphaCompare::Greater => "ALPHA_TEST_GREATER",
            AlphaCompare::Less => "ALPHA_TEST_LESS",
            AlphaCompare::NotEqual => "ALPHA_TEST_NOT_EQUAL",
        });
    }
    let defined = |name: &str| defines.contains(&name);

    // (branch is live, some branch of this #if has already been taken)
    let mut stack: Vec<(bool, bool)> = Vec::new();
    let mut lines = Vec::new();
    for line in section.lines() {
        let trimmed = line.trim_start();
        let word = trimmed.split_whitespace().nth(1).unwrap_or("");
        let enclosing = stack.iter().all(|(live, _)| *live);
        if trimmed.starts_with("#ifdef") {
            stack.push((defined(word), defined(word)));
        } else if trimmed.starts_with("#ifndef") {
            stack.push((!defined(word), !defined(word)));
        } else if trimmed.starts_with("#elif") {
            let (live, taken) = stack.last_mut().ok_or("#elif with no #if")?;
            *live = !*taken && defined(word);
            *taken |= *live;
        } else if trimmed.starts_with("#else") {
            let (live, taken) = stack.last_mut().ok_or("#else with no #if")?;
            *live = !*taken;
            *taken = true;
        } else if trimmed.starts_with("#endif") {
            stack.pop().ok_or("#endif with no #if")?;
        } else if trimmed.starts_with("#if") && !enclosing {
            // A conditional this code can't read is harmless while dead,
            // but its `#endif` must close it rather than the one around it.
            stack.push((false, true));
        } else if trimmed.starts_with('#') {
            // `#const` binds a constant in the header and changes no code;
            // any other directive would be silently dropped here.
            if enclosing && !trimmed.starts_with("#const") {
                return Err(format!("Unsupported directive: {}", trimmed.trim_end()));
            }
        } else if enclosing {
            lines.push(line.to_owned());
        }
    }
    if stack.is_empty() {
        Ok(lines)
    } else {
        Err("An #if is never closed.".to_owned())
    }
}

/// A global declaration: textures and constant registers become uniforms, and
/// `SamplerState` has no GLSL counterpart.
fn translate_declaration(
    code: &str,
    samplers: &mut Vec<SamplerBinding>,
) -> Result<Option<String>, String> {
    for (prefix, kind, glsl_type) in [
        ("DX11_sampler2D(", SamplerKind::Texture2D, "sampler2D"),
        ("DX11_samplerCUBE(", SamplerKind::Cube, "samplerCube"),
    ] {
        if let Some(rest) = code.strip_prefix(prefix) {
            let slot = rest
                .split(')')
                .next()
                .and_then(|number| number.trim().parse().ok())
                .ok_or_else(|| format!("Unreadable sampler: {code}"))?;
            samplers.push(SamplerBinding { slot, kind });
            return Ok(Some(format!("uniform {glsl_type} s{slot};\n")));
        }
    }
    let declaration = code.split(':').next().unwrap_or(code).trim();
    let mut words = declaration.trim_end_matches(';').split_whitespace();
    let (Some(kind), Some(name)) = (words.next(), words.next()) else {
        return Ok(None);
    };
    let texture = match kind {
        "SamplerState" => return Ok(None),
        "Texture2D" => Some((SamplerKind::Texture2D, "sampler2D")),
        "TextureCube" => Some((SamplerKind::Cube, "samplerCube")),
        "Texture3D" => Some((SamplerKind::Volume, "sampler3D")),
        _ => None,
    };
    if let Some((kind, glsl_type)) = texture {
        let slot = name
            .strip_prefix('s')
            .and_then(|rest| rest.strip_suffix("tex"))
            .and_then(|number| number.parse().ok())
            .ok_or_else(|| format!("Unreadable texture name: {name}"))?;
        samplers.push(SamplerBinding { slot, kind });
        return Ok(Some(format!("uniform {glsl_type} s{slot};\n")));
    }
    match kind {
        "float4" => Ok(Some(format!("uniform vec4 {name};\n"))),
        "float3" => Ok(Some(format!("uniform vec3 {name};\n"))),
        "float2" => Ok(Some(format!("uniform vec2 {name};\n"))),
        "float" => Ok(Some(format!("uniform float {name};\n"))),
        // Its members follow as ordinary declarations.
        "cbuffer" => Ok(None),
        _ if code.contains('$') => Ok(None),
        _ => Err(format!("Unsupported declaration: {code}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Hand-written in the shape of a generated file, with both API branches.
    const FIXTURE: &str = "; generated\n\
        #const C1.rgb= $tint\n\
        #case $variant=0\n\
        #ifndef DX11\n\
        sampler2D s0 : register(s0);\n\
        #else\n\
        SamplerState s0 : register(s0);\n\
        Texture2D s0tex : register(t0);\n\
        #endif\n\
        float4 c1 : register(C1);\n\
        struct MRT_return\n{\n    float4 color :COLOR0;\n};\n\
        float4 main(\n    float4 tc0 : TEXCOORD0\n)\n    : COLOR\n{\n\
        \x20   float4 r0;\n\
        \x20   r0= s0tex.Sample(s0, tc0.xy/tc0.w);\n\
        \x20   r0.rgb= frac(saturate(r0.rgb)*2) * c1.rgb; // scale\n\
        #ifdef ALPHA_TEST\n\
        \x20   clip(r0.a - ALPHA_TEST);\n\
        #endif\n\
        \x20   return r0;\n}\n\
        #case $variant=1\n\
        float4 main()\n{\n    return 1;\n}\n";

    /// A hand-written pass (Halo 2 Rebalanced's scrolling compass) may call
    /// HLSL intrinsics GLSL spells otherwise; the control is `frac`, which
    /// already was.
    #[test]
    fn hlsl_intrinsics_become_glsls() {
        let source = FIXTURE.replacen(
            "r0= s0tex.Sample(s0, tc0.xy/tc0.w);",
            "float yaw = atan2(c1.g, c1.r); float s = rsqrt(fmod(yaw, 2.0)); r0= s0tex.Sample(s0, tc0.xy/tc0.w) * s;",
            1,
        );
        let shader = translate(&source, "#version 330\n", &Default::default()).unwrap();
        assert!(shader.glsl.contains("atan(c1.g, c1.r)"), "{}", shader.glsl);
        assert!(shader.glsl.contains("inversesqrt(hlsl_fmod(yaw, 2.0))"), "{}", shader.glsl);
        assert!(shader.glsl.contains("fract("), "{}", shader.glsl);
        assert!(!shader.glsl.contains("atan2"), "{}", shader.glsl);
    }

    /// A hand-written pass's own constant and helper function (Halo 2
    /// Rebalanced's scopes), declared before `main`, come across; the
    /// control is that `main` reads them as before.
    #[test]
    fn a_files_own_constants_and_functions_come_across() {
        let source = FIXTURE
            .replacen(
                "float4 c1 : register(C1);\n",
                "float4 c1 : register(C1);\nstatic const float scrollScale = 2;\nfloat2 scrolled(float2 uv,\n    float amount)\n{\n    float2 moved = uv;\n    moved.x = frac(moved.x + amount * scrollScale);\n    float2x2 turn = float2x2(1, 0, 0, 1);\n    moved = mul(moved, turn);\n    return moved;\n}\n",
                1,
            )
            .replacen("r0= s0tex.Sample(s0, tc0.xy/tc0.w);", "r0= s0tex.Sample(s0, scrolled(tc0.xy, c1.x));", 1);
        let shader = translate(&source, "#version 330\n", &Default::default()).unwrap();
        assert!(shader.glsl.contains("const float scrollScale = 2.0;"), "{}", shader.glsl);
        assert!(shader.glsl.contains("vec2 scrolled(vec2 uv,"), "{}", shader.glsl);
        assert!(shader.glsl.contains("fract(moved.x + amount * scrollScale)"), "{}", shader.glsl);
        assert!(shader.glsl.contains("mat2 turn= mat2(1.0, 0.0, 0.0, 1.0);"), "{}", shader.glsl);
        assert!(shader.glsl.contains("moved= to2(hlsl_mul(moved, turn));"), "{}", shader.glsl);
        assert!(shader.glsl.contains("texture(s0, scrolled(tc0.xy, c1.x))"), "{}", shader.glsl);
        assert!(!shader.glsl.contains("float2"), "{}", shader.glsl);
        let helper = shader.glsl.find("vec2 scrolled(").unwrap();
        assert!(helper < shader.glsl.find("vec4 pixel_main()").unwrap(), "{}", shader.glsl);
    }

    #[test]
    fn the_dx11_branch_of_the_selected_case_is_translated() {
        let shader = translate(FIXTURE, "#version 330\n", &Default::default()).unwrap();
        assert!(shader.glsl.contains("texture(s0, tc0.xy/tc0.w)"), "{}", shader.glsl);
        assert!(shader.glsl.contains("fract(saturate(r0.rgb)*2.0)"), "{}", shader.glsl);
        assert!(!shader.glsl.contains("sampler2D s0 :"), "{}", shader.glsl);
        assert!(!shader.glsl.contains("clip(r0.a"), "no alpha test was asked for");
        assert_eq!(shader.samplers, [SamplerBinding { slot: 0, kind: SamplerKind::Texture2D }]);
        assert_eq!(
            shader.constants,
            [ConstantBinding { register: 1, components: "rgb".into(), source: "tint".into() }]
        );
    }

    #[test]
    fn cases_select_a_section_and_an_unknown_value_is_an_error() {
        let pick = |value| {
            let cases = HashMap::from([("variant".to_owned(), value)]);
            translate(FIXTURE, "", &PixelShaderOptions { cases, alpha_test: None })
        };
        assert!(pick(1).unwrap().glsl.contains("return 1.0;"));
        assert!(pick(0).unwrap().glsl.contains("return r0;"));
        assert!(pick(2).is_err());
    }

    #[test]
    fn alpha_test_uses_the_pass_reference() {
        let options = PixelShaderOptions {
            alpha_test: Some(AlphaTest { compare: AlphaCompare::Greater, reference: 0.5 }),
            ..Default::default()
        };
        let shader = translate(FIXTURE, "", &options).unwrap();
        assert!(shader.glsl.contains("clip(r0.a - 0.5);"), "{}", shader.glsl);
    }

    #[test]
    fn assignments_convert_as_hlsl_does() {
        let mut widths = HashMap::new();
        let convert = |text: &str, widths: &mut _| convert_assignments(text, widths);
        assert_eq!(convert("vec3 a, b;", &mut widths), "vec3 a, b;");
        assert_eq!(convert("a= 1.0;", &mut widths), "a= to3(1.0);");
        assert_eq!(convert("vec4 c= b.r;", &mut widths), "vec4 c= to4(b.r);");
        assert_eq!(
            convert("a.r= b.g= 0.0;", &mut widths),
            "a.r= to1(b.g= to1(0.0));"
        );
        assert_eq!(convert("a.rg= f(x == 1.0);", &mut widths), "a.rg= to2(f(x == 1.0));");
    }

    #[test]
    fn block_comments_do_not_reach_the_body() {
        assert_eq!(strip_block_comments("a/*\nb\n*/c/* open"), "ac");
        let source = format!("{FIXTURE}/*\nR0a= C0a*C1a\n*/");
        assert!(translate(&source, "", &Default::default()).is_ok());
    }

    #[test]
    fn array_indices_and_loop_counters_stay_integers() {
        assert_eq!(translate_statement("r0= tc[1].xy;", None), "r0= tc[1].xy;");
        assert_eq!(translate_statement("r0= 1.5 + 2;", None), "r0= 1.5 + 2.0;");
        assert_eq!(translate_statement("r0= 1.f / 2.f;", None), "r0= 1. / 2.;");
        assert_eq!(
            translate_statement("for (int i = 0; i < 3; i++)", None),
            "for (int i = 0; i < 3; i++)"
        );
    }

    #[test]
    fn unbalanced_conditionals_are_errors() {
        assert!(preprocess("#ifdef DX11\n", None).is_err());
        assert!(preprocess("#endif\n", None).is_err());
    }

    #[test]
    fn an_unknown_directive_in_live_code_is_refused_rather_than_dropped() {
        assert!(preprocess("#if X\na\n#endif\n", None).is_err());
        assert!(preprocess("#define X 1\n", None).is_err());
        // A `#const` binding changes no code, and dead code may hold anything.
        assert_eq!(preprocess("#const C1.rgb= $tint\na\n", None).unwrap(), ["a"]);
        let dead = "#ifdef NOPE\n#if X\nb\n#endif\nc\n#endif\nd\n";
        assert_eq!(preprocess(dead, None).unwrap(), ["d"]);
    }

    #[test]
    fn an_exponent_stays_part_of_its_number() {
        assert_eq!(translate_statement("x = 1e-3 * y;", None), "x = 1e-3 * y;");
        assert_eq!(translate_statement("x = 2.5E+2;", None), "x = 2.5E+2;");
        assert_eq!(translate_statement("x = 2;", None), "x = 2.0;");
    }

    #[test]
    fn a_reference_that_is_not_finite_still_spells_a_glsl_float() {
        assert_eq!(float_literal(0.5), "0.5");
        assert!(!float_literal(f32::NAN).contains("NaN"));
        assert!(!float_literal(f32::INFINITY).contains("inf"));
        assert!(!float_literal(f32::NEG_INFINITY).contains("inf"));
    }

    /// Every `#case` of a file as option sets.
    fn variants(source: &str) -> Vec<HashMap<String, i32>> {
        let found: Vec<_> = source
            .lines()
            .filter(|line| line.starts_with("#case"))
            .map(|line| {
                line.split_whitespace()
                    .skip(1)
                    .filter_map(|pair| {
                        let (name, value) = pair.split_once('=')?;
                        Some((name.trim_start_matches('$').to_owned(), value.parse().ok()?))
                    })
                    .collect()
            })
            .collect();
        if found.is_empty() { vec![HashMap::new()] } else { found }
    }

    /// With `BLAM_TEST_H2EK` and `glslangValidator`, compile every variant of
    /// every shader the kit ships.
    #[test]
    fn every_kit_pixel_shader_compiles_under_glslang() {
        let Ok(root) = std::env::var("BLAM_TEST_H2EK") else {
            eprintln!("skipping: BLAM_TEST_H2EK is not set");
            return;
        };
        if std::process::Command::new("glslangValidator").arg("--version").output().is_err() {
            eprintln!("skipping: glslangValidator is not on PATH");
            return;
        }
        let shaders = std::path::Path::new(&root).join("rasterizer/pixel_shaders_dx9");
        let dir = crate::core::test_kits::unique_temp_dir("h2_pixel_shaders");
        let (mut compiled, mut incomplete, mut failures) = (0usize, 0usize, Vec::new());
        for entry in std::fs::read_dir(&shaders).unwrap().flatten() {
            let path = entry.path();
            if path.extension().is_none_or(|extension| extension != "psh") {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            let source = String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned();
            let tests = [
                None,
                Some(AlphaTest { compare: AlphaCompare::Greater, reference: 0.5 }),
                Some(AlphaTest { compare: AlphaCompare::NotEqual, reference: 0.0 }),
            ];
            let variants = variants(&source);
            let runs = variants.iter().enumerate().flat_map(|(index, cases)| {
                tests.iter().map(move |alpha_test| (index, cases.clone(), *alpha_test))
            });
            for (index, cases, alpha_test) in runs {
                let options = PixelShaderOptions { cases, alpha_test };
                let glsl = match translate(&source, "#version 330\n", &options) {
                    Ok(shader) => shader.glsl,
                    Err(error) if error == INCOMPLETE => {
                        incomplete += 1;
                        continue;
                    }
                    Err(error) => {
                        failures.push(format!("{name}#{index}: {error}"));
                        continue;
                    }
                };
                let file = dir.join("shader.frag");
                std::fs::write(&file, glsl).unwrap();
                let output = std::process::Command::new("glslangValidator").arg(&file).output().unwrap();
                if output.status.success() {
                    compiled += 1;
                } else {
                    let log = String::from_utf8_lossy(&output.stdout).into_owned();
                    let first = log.lines().find(|line| line.starts_with("ERROR")).unwrap_or("").to_owned();
                    failures.push(format!("{name}#{index}: {first}"));
                }
            }
        }
        eprintln!("{compiled} variants compiled, {incomplete} incomplete in the kit");
        assert!(compiled > 0, "no shaders under {}", shaders.display());
        assert!(
            failures.is_empty(),
            "{compiled} compiled, {incomplete} incomplete, {} failed:\n{}",
            failures.len(),
            failures.join("\n")
        );
    }

    /// With `BLAM_TEST_H2EK`, every variant of every kit pixel shader the
    /// OpenGL target translates also translates for wgpu and passes naga.
    #[test]
    fn wgpu_every_kit_pixel_shader_validates_in_naga() {
        let Ok(root) = std::env::var("BLAM_TEST_H2EK") else {
            eprintln!("skipping: BLAM_TEST_H2EK is not set");
            return;
        };
        let shaders = std::path::Path::new(&root).join("rasterizer/pixel_shaders_dx9");
        let (mut validated, mut failures) = (0usize, Vec::new());
        for entry in std::fs::read_dir(&shaders).unwrap().flatten() {
            let path = entry.path();
            if path.extension().is_none_or(|extension| extension != "psh") {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            let source = String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned();
            for (index, cases) in variants(&source).into_iter().enumerate() {
                for alpha_test in [None, Some(AlphaTest { compare: AlphaCompare::Greater, reference: 0.5 })] {
                    let options = PixelShaderOptions { cases: cases.clone(), alpha_test };
                    if translate(&source, "#version 330\n", &options).is_err() {
                        continue;
                    }
                    let shader = match translate_for(Target::Wgpu450, &source, "", &options) {
                        Ok(shader) => shader,
                        Err(error) => {
                            failures.push(format!("{name}#{index}: {error}"));
                            continue;
                        }
                    };
                    match crate::core::hlsl::wgpu_tests::naga_check(&shader.glsl, crate::core::hlsl::emit::Stage::Pixel) {
                        Ok(_) => validated += 1,
                        Err(error) => failures.push(format!("{name}#{index}: {}", error.lines().take(3).collect::<Vec<_>>().join(" "))),
                    }
                }
            }
        }
        eprintln!("NOTE H2 WGPU {validated} variants validated, {} failed", failures.len());
        assert!(validated > 0, "no shaders under {}", shaders.display());
        assert!(failures.is_empty(), "{} failed:\n{}", failures.len(), failures.join("\n"));
    }

    /// The fixture for wgpu: its uniforms in the block, its texture and
    /// sampler apart and paired by the macro, its inputs at fixed locations.
    #[test]
    fn wgpu_a_pixel_shader_is_bound_by_the_convention() {
        let shader = translate_for(Target::Wgpu450, FIXTURE, "", &Default::default()).unwrap();
        let interface = shader.interface.clone().unwrap();
        assert_eq!(interface.textures[0].name, "s0");
        assert_eq!(interface.varyings.iter().find(|varying| varying.semantic == "FOG0").map(|varying| varying.location), Some(15));
        crate::core::hlsl::wgpu_tests::naga_check(&shader.glsl, crate::core::hlsl::emit::Stage::Pixel)
            .unwrap_or_else(|error| panic!("{error}\n{}", shader.glsl));
        // The OpenGL text is no wgpu stage.
        let gl = translate(FIXTURE, "#version 330\n", &Default::default()).unwrap();
        assert!(gl.interface.is_none());
        assert!(crate::core::hlsl::wgpu_tests::naga_check(&gl.glsl, crate::core::hlsl::emit::Stage::Pixel).is_err());
    }
}
