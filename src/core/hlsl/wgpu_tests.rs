//! The emitters' wgpu back end checked in naga 30, as wgpu 30 reads GLSL:
//! the front end, the validator, and the Metal, SPIR-V and HLSL writers
//! (3-wgpu-proof.md section 1.1's steps, without the GPU). The kit sweeps
//! that use [`naga_check`] live beside the passes they reach
//! (`model_preview/harness/wgpu_sweeps.rs`, and the Halo CE and Halo 2
//! translators' own tests).

use std::panic::{AssertUnwindSafe, catch_unwind};

use super::emit::{Backend, Stage, TranslateOptions, Translated, link, translate};
use super::parse::parse;
use super::pre::Preprocessor;
use crate::core::shader_interface::{Interpolation, ValueType, WgpuInterface};

fn panic_text(panic: &(dyn std::any::Any + Send)) -> String {
    panic
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| panic.downcast_ref::<&str>().map(|text| (*text).to_owned()))
        .unwrap_or_else(|| "a panic".to_owned())
}

/// `source` through naga as wgpu would take it, and every writer a wgpu
/// back end uses: the module, or the first step that refused it (a panic
/// counts as a refusal).
pub(crate) fn naga_check(source: &str, stage: Stage) -> Result<naga::Module, String> {
    let shader_stage = match stage {
        Stage::Vertex => naga::ShaderStage::Vertex,
        Stage::Pixel => naga::ShaderStage::Fragment,
    };
    let caught = catch_unwind(AssertUnwindSafe(|| -> Result<naga::Module, String> {
        let module = naga::front::glsl::Frontend::default()
            .parse(&naga::front::glsl::Options::from(shader_stage), source)
            .map_err(|errors| format!("parse: {}", errors.emit_to_string(source)))?;
        let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
            .validate(&module)
            .map_err(|error| format!("validate: {}", error.emit_to_string(source)))?;
        let options = naga::back::msl::Options { lang_version: (2, 4), ..Default::default() };
        naga::back::msl::write_string(&module, &info, &options, &naga::back::msl::PipelineOptions::default())
            .map_err(|error| format!("msl: {error}"))?;
        naga::back::spv::write_vec(&module, &info, &naga::back::spv::Options::default(), None)
            .map_err(|error| format!("spv: {error}"))?;
        let mut text = String::new();
        naga::back::hlsl::Writer::new(&mut text, &Default::default(), &Default::default())
            .write(&module, &info, None)
            .map_err(|error| format!("hlsl: {error}"))?;
        Ok(module)
    }));
    caught.unwrap_or_else(|panic| Err(format!("panic: {}", panic_text(&*panic))))
}

/// Why a pixel stage's inputs are not what its vertex stage writes, by the
/// two interfaces: each input needs an output at its location, of its type.
pub(crate) fn interface_mismatch(vertex: &WgpuInterface, pixel: &WgpuInterface) -> Option<String> {
    for input in &pixel.varyings {
        match vertex.varyings.iter().find(|output| output.location == input.location) {
            Some(output) if output.ty == input.ty && output.semantic == input.semantic => {}
            Some(output) => return Some(format!("{} reads {:?}, the vertex stage writes {output:?}", input.semantic, input.ty)),
            None => return Some(format!("{} is read and never written", input.semantic)),
        }
    }
    None
}

/// The block's members as naga laid them out: name and byte offset.
pub(crate) fn naga_block_offsets(module: &naga::Module) -> Vec<(String, u32)> {
    for (_, global) in module.global_variables.iter() {
        if global.space != naga::AddressSpace::Uniform {
            continue;
        }
        if let naga::TypeInner::Struct { members, .. } = &module.types[global.ty].inner {
            return members.iter().map(|member| (member.name.clone().unwrap_or_default(), member.offset)).collect();
        }
    }
    Vec::new()
}

/// Each top-level member of a translation's block at the offset naga gives
/// it: the interface reports a converted member by its uniform's name, which
/// the block declares as `hlsl_u_<name>`.
pub(crate) fn block_disagreement(module: &naga::Module, interface: &WgpuInterface) -> Option<String> {
    let block = interface.block.as_ref()?;
    for (name, offset) in naga_block_offsets(module) {
        let uniform = name.strip_prefix("hlsl_u_").unwrap_or(&name);
        // A struct or an array of structs reports its first leaf.
        let first = block.members.iter().find(|member| {
            member.name == uniform
                || member.name.strip_prefix(uniform).is_some_and(|rest| rest.starts_with('.') || rest.starts_with('['))
        });
        match first {
            Some(member) if member.offset == offset => {}
            Some(member) => return Some(format!("{name}: naga puts it at {offset}, the interface at {}", member.offset)),
            None => return Some(format!("{name} is not in the interface")),
        }
    }
    None
}

fn translated(source: &str, entry: &str, stage: Stage, options: &TranslateOptions<'_>) -> Result<Translated, String> {
    let mut include = |_: &str, _: &str| None;
    let tokens = Preprocessor::new(&[], &mut include).run(source)?;
    translate(&parse(&tokens)?, entry, stage, options)
}

fn wgpu(source: &str, entry: &str, stage: Stage) -> Translated {
    translated(source, entry, stage, &TranslateOptions { backend: Backend::Wgpu450, ..TranslateOptions::default() })
        .unwrap()
}

/// `source` translated for wgpu, through naga, its block where naga puts it.
fn checked(source: &str, entry: &str, stage: Stage) -> Translated {
    let done = wgpu(source, entry, stage);
    let module = naga_check(&done.source, stage).unwrap_or_else(|error| panic!("{error}\n{}", done.source));
    let interface = done.interface.as_ref().expect("a wgpu translation reports its interface");
    assert_eq!(block_disagreement(&module, interface), None, "{}", done.source);
    done
}

/// The OpenGL text of every case here is refused by naga, so these checks
/// can disagree: what passes passes because of the wgpu back end.
#[test]
fn wgpu_the_opengl_text_is_what_naga_refuses() {
    let source = "float4 tint; Texture2D t; SamplerState s;\n\
        float4 main_ps(float2 uv : TEXCOORD0) : SV_Target { return t.Sample(s, uv) * tint; }\n";
    let gl = translated(source, "main_ps", Stage::Pixel, &TranslateOptions::default()).unwrap();
    assert!(gl.interface.is_none());
    assert!(naga_check(&gl.source, Stage::Pixel).is_err(), "{}", gl.source);
    let done = checked(source, "main_ps", Stage::Pixel);
    let interface = done.interface.unwrap();
    assert_eq!(interface.textures.len(), 1);
    assert_eq!((interface.textures[0].binding, interface.samplers[0].binding), (0, 1));
    assert_eq!(interface.varyings[0].location, 0);
}

/// Scalar, 2-vector and `bool` arrays, `bool`s and a struct holding a float
/// array go into the block widened, at the offsets std140 and naga agree on,
/// and read back as their own types.
#[test]
fn wgpu_uniforms_are_one_std140_block_with_no_narrow_arrays() {
    let source = "struct strip { float row[8]; float4 color; };\n\
        float filmic[5]; float4 after; bool enabled; bool2 pair; int pattern[4]; float2 offsets[3]; strip s;\n\
        float4x3 m; float3x4 n; float3 v; float w;\n\
        float4 main_ps(float2 uv : TEXCOORD0) : SV_Target {\n\
            float4 r = after * filmic[2] + s.color * s.row[uv.x > 0.5 ? 1 : 3];\n\
            if (enabled && pair.y) { r.x += pattern[1] + offsets[2].y; }\n\
            return r + float4(mul(float4(uv, 0, 1), m), 1) + mul(n, float4(v, w)).xyzz;\n\
        }\n";
    let done = checked(source, "main_ps", Stage::Pixel);
    let text = &done.source;
    assert!(text.contains("vec4 hlsl_u_filmic[5];"), "{text}");
    assert!(text.contains("uint hlsl_u_enabled;"), "{text}");
    assert!(text.contains("struct U_strip {\n    vec4 row[8];"), "{text}");
    let block = done.interface.unwrap().block.unwrap();
    let member = |name: &str| block.members.iter().find(|member| member.name == name).cloned().unwrap();
    assert_eq!((member("filmic").ty, member("filmic").stride, member("filmic").count), (ValueType::Float, 16, 5));
    assert_eq!(member("after").offset, 80);
    assert_eq!(member("s.color").offset - member("s.row").offset, 128);
    assert_eq!(member("n").count, 3, "a 3x4 matrix is its three rows");
}

/// A texture passed to a function travels with its sampler; a 2D array's
/// layer rounds; textures beyond the states share slots; a 17th slot is an
/// error.
#[test]
fn wgpu_textures_and_samplers_are_bound_apart_and_shared_by_state() {
    let source = "Texture2D a; Texture2D b; Texture2DArray c; TextureCube d; SamplerState s;\n\
        float4 look(Texture2D t, float2 uv) { return t.Sample(s, uv); }\n\
        float4 main_ps(float2 uv : TEXCOORD0) : SV_Target {\n\
            float2 size; a.GetDimensions(size.x, size.y);\n\
            return look(a, uv) + look(b, uv / size) + c.Sample(s, float3(uv, 2.7)) + d.Sample(s, uv.xyx) + a.Load(int3(0, 0, 0));\n\
        }\n";
    let done = checked(source, "main_ps", Stage::Pixel);
    assert!(done.source.contains("in texture2D l_t, in sampler l_t_s"), "{}", done.source);
    assert!(done.source.contains("hlsl_layer(vec3("), "{}", done.source);
    let states = [("a", 3), ("d", 3)];
    let options = TranslateOptions { backend: Backend::Wgpu450, sampler_states: &states, ..TranslateOptions::default() };
    let shared = translated(source, "main_ps", Stage::Pixel, &options).unwrap();
    naga_check(&shared.source, Stage::Pixel).unwrap();
    let interface = shared.interface.unwrap();
    let slots: Vec<u32> = interface.textures.iter().map(|texture| texture.sampler_slot).collect();
    assert_eq!(slots, [0, 1, 2, 0]);
    assert_eq!(interface.samplers.len(), 3);
    let many: String = (0..17).map(|at| format!("Texture2D t{at}; ")).collect();
    let reads: Vec<String> = (0..17).map(|at| format!("t{at}.Sample(s, uv)")).collect();
    let source = format!("{many}SamplerState s;\nfloat4 main_ps(float2 uv : TEXCOORD0) : SV_Target {{ return {}; }}\n", reads.join(" + "));
    let error = translated(&source, "main_ps", Stage::Pixel, &TranslateOptions { backend: Backend::Wgpu450, ..TranslateOptions::default() })
        .unwrap_err();
    assert!(error.contains("17 sampler states"), "{error}");
    let one: Vec<(String, u32)> = (0..17).map(|at| (format!("t{at}"), 0)).collect();
    let one: Vec<(&str, u32)> = one.iter().map(|(name, id)| (name.as_str(), *id)).collect();
    let options = TranslateOptions { backend: Backend::Wgpu450, sampler_states: &one, ..TranslateOptions::default() };
    let fitted = translated(&source, "main_ps", Stage::Pixel, &options).unwrap();
    naga_check(&fitted.source, Stage::Pixel).unwrap();
}

/// `StructuredBuffer` and `ByteAddressBuffer` are read-only storage
/// buffers; a vertex stage gets `invariant gl_Position`, its attributes and
/// varyings fixed locations, `gl_VertexIndex`; a `_centroid` semantic meets
/// its plain-named output.
#[test]
fn wgpu_vertex_stages_bind_buffers_and_fixed_locations() {
    let source = "struct profile { float3 offset; uint flags; };\n\
        StructuredBuffer<profile> profiles; ByteAddressBuffer words; float4x4 view;\n\
        struct v2p { float4 p : SV_Position; float4 t : TEXCOORD4_centroid; float4 c : COLOR0; };\n\
        v2p main_vs(float3 p : POSITION, float2 uv : TEXCOORD0, uint id : SV_VertexID) {\n\
            v2p o; profile x = profiles[id];\n\
            o.p = mul(float4(p + x.offset, 1), view); o.t = float4(uv, asfloat(words.Load(id * 4)), x.flags); o.c = 1;\n\
            return o;\n\
        }\n\
        float4 main_ps(v2p i) : SV_Target { return i.t * i.c; }\n";
    let vertex = checked(source, "main_vs", Stage::Vertex);
    let text = &vertex.source;
    assert!(text.starts_with("#version 450 core\ninvariant gl_Position;\n"), "{text}");
    assert!(text.contains("readonly buffer hlsl_buffer_profiles { uint profiles[]; };"), "{text}");
    assert!(text.contains("int(gl_VertexIndex)"), "{text}");
    let pixel = checked(source, "main_ps", Stage::Pixel);
    let (vertex, pixel) = (vertex.interface.unwrap(), pixel.interface.unwrap());
    assert_eq!(vertex.buffers.len(), 2);
    assert_eq!(vertex.attributes.iter().map(|attribute| attribute.location).collect::<Vec<_>>(), [0, 2]);
    assert_eq!(interface_mismatch(&vertex, &pixel), None);
    let centroid = pixel.varyings.iter().find(|varying| varying.semantic == "TEXCOORD4").unwrap();
    assert_eq!((centroid.location, centroid.interpolation), (4, Interpolation::Centroid));
    // The OpenGL text keeps the suffix in the name, as its dump requires.
    let gl = translated(source, "main_ps", Stage::Pixel, &TranslateOptions::default()).unwrap();
    assert!(gl.source.contains("v_TEXCOORD4_CENTROID0"), "{}", gl.source);
}

/// A function that can fall off its end returns zero; an `out` argument
/// that is not a plain variable goes through one; an entry input nothing
/// assigns starts at zero.
#[test]
fn wgpu_naga_gets_a_return_on_every_path_and_plain_out_arguments() {
    let source = "struct pair { float4 a; float4 b; };\n\
        float4 pick(float x, float4 a, float4 b) { if (x > 0) { return a; } if (x < 0) { return b; } }\n\
        void fill(out float4 v, inout float w) { v = 1; w += 1; }\n\
        float4 main_ps(float2 uv : TEXCOORD0, pair unused) : SV_Target {\n\
            pair p; float4 m[2]; fill(p.a, m[1].y); fill(m[0], p.b.x);\n\
            return pick(uv.x, p.a, m[0]) + unused.a;\n\
        }\n";
    let done = checked(source, "main_ps", Stage::Pixel);
    assert!(done.source.contains("return vec4(0);"), "{}", done.source);
    assert!(done.source.contains("T_pair hlsl_p1 = T_pair(vec4(0), vec4(0));"), "{}", done.source);
    let gl = translated(source, "main_ps", Stage::Pixel, &TranslateOptions::default()).unwrap();
    assert!(!gl.source.contains("return vec4(0);"), "the OpenGL text is unchanged");
}

/// A pass's stages read different uniforms and textures; linked, each
/// declares both stages' bindings, so a uniform both read sits at one
/// offset and a texture at one binding. Unlinked, the shared uniform sits at
/// different offsets: what the link is for. A uniform the two stages type
/// differently cannot link.
#[test]
fn wgpu_a_linked_pass_agrees_on_every_binding() {
    let source = "float4x4 view; float4 tint; float fade[3]; Texture2D a; Texture2D b; SamplerState s;\n\
        struct v2p { float4 p : SV_Position; float2 uv : TEXCOORD0; };\n\
        v2p main_vs(float3 p : POSITION, float2 uv : TEXCOORD0) { v2p o; o.p = mul(float4(p, 1), view) * fade[1]; o.uv = uv + a.SampleLevel(s, uv, 0).xy; return o; }\n\
        float4 main_ps(v2p i) : SV_Target { return b.Sample(s, i.uv) * tint * fade[2]; }\n";
    let vertex = wgpu(source, "main_vs", Stage::Vertex);
    let pixel = wgpu(source, "main_ps", Stage::Pixel);
    let offset_of = |translated: &Translated, name: &str| {
        translated.interface.as_ref().unwrap().block.as_ref().unwrap().members.iter().find(|member| member.name == name).map(|member| member.offset)
    };
    assert_ne!(offset_of(&vertex, "fade"), offset_of(&pixel, "fade"), "each stage alone lays out only its own");
    let linked = link(&vertex, &pixel, &[]).unwrap();
    for (text, stage) in [(&linked.vertex, Stage::Vertex), (&linked.pixel, Stage::Pixel)] {
        let module = naga_check(text, stage).unwrap_or_else(|error| panic!("{error}\n{text}"));
        assert_eq!(block_disagreement(&module, &linked.interface), None, "{text}");
        assert!(text.contains("uniform texture2D a;") && text.contains("uniform texture2D b;"), "{text}");
    }
    let names: Vec<&str> = linked.interface.textures.iter().map(|texture| texture.name.as_str()).collect();
    assert_eq!(names, ["a", "b"]);
    assert_eq!(linked.interface.attributes.len(), 2);
    assert_eq!(linked.interface.varyings.len(), 1);
    let shared = link(&vertex, &pixel, &[("a", 0), ("b", 0)]).unwrap();
    assert_eq!(shared.interface.samplers.len(), 1);
    naga_check(&shared.pixel, Stage::Pixel).unwrap();
    let clash = wgpu("float4 tint; float4 main_ps(float2 uv : TEXCOORD0) : SV_Target { return tint; }\n", "main_ps", Stage::Pixel);
    let other = wgpu("float tint; float4 main_vs(float3 p : POSITION) : SV_Position { return float4(p, tint); }\n", "main_vs", Stage::Vertex);
    let error = link(&other, &clash, &[]).unwrap_err();
    assert!(error.contains("tint"), "{error}");
}

/// A texture passed to a function that never reads it (terrain's
/// `detail_bump` with four materials active) is neither bound nor passed on
/// wgpu, as fxc strips it; one the callee reads still is. OpenGL keeps
/// declaring both, as before.
#[test]
fn wgpu_a_texture_nothing_samples_is_not_bound() {
    let source = "Texture2D used; Texture2D unused; SamplerState s;\n\
        float4 look(Texture2D a, Texture2D b, float2 uv) { return a.Sample(s, uv); }\n\
        float4 main_ps(float2 uv : TEXCOORD0) : SV_Target { return look(used, unused, uv); }\n";
    let done = checked(source, "main_ps", Stage::Pixel);
    let interface = done.interface.unwrap();
    let names: Vec<&str> = interface.textures.iter().map(|texture| texture.name.as_str()).collect();
    assert_eq!(names, ["used"]);
    assert!(!done.source.contains("unused"), "{}", done.source);
    assert!(done.source.contains("in texture2D l_a, in sampler l_a_s, in vec2 l_uv)"), "{}", done.source);
    let gl = translated(source, "main_ps", Stage::Pixel, &TranslateOptions::default()).unwrap();
    assert!(gl.source.contains("uniform sampler2D unused;"), "{}", gl.source);
}

/// Code after a `return` is not written on wgpu: naga's front end culls it
/// but keeps the expressions it built for it, and its validator refuses a
/// call's result no statement visits ("Expression not visited by the
/// appropriate statement"). Halo 4's `srf_ward` defines
/// `DISABLE_SHARPEN_FALLOFF`, so `sh.fxh`'s `LinearSHClampedCosineConvolution`
/// returns before an `if` whose branch calls `sample2D`; this is its shape.
/// Controls: the OpenGL text keeps the dead `if`, and the wgpu text with a
/// dead call put back is refused by naga.
#[test]
fn wgpu_code_after_a_return_is_not_written() {
    let source = "float4 tint; Texture2D t; SamplerState s;\n\
        float half_of(float x) { return x * 0.5; }\n\
        float conv(float4 sh, float3 n, bool notProbe) {\n\
            const float c0 = 0.28;\n\
            float f = half_of(dot(sh, float4(n, c0)));\n\
            return saturate(f);\n\
            if (!notProbe) { float g = dot(sh, float4(n * 2, c0)); return saturate(g); }\n\
            else { float g = dot(sh, float4(n, 1)); { float h = g * 2; return half_of(t.Sample(s, float2(g, h)).x); } }\n\
        }\n\
        float4 main_ps(float2 uv : TEXCOORD0) : SV_Target { return conv(tint, float3(uv, 1), uv.x > 0.5); }\n";
    let done = checked(source, "main_ps", Stage::Pixel);
    assert!(!done.source.contains("!l_notProbe"), "{}", done.source);
    assert!(done.interface.as_ref().unwrap().textures.is_empty(), "the dead branch's texture is not bound: {}", done.source);
    let gl = translated(source, "main_ps", Stage::Pixel, &TranslateOptions::default()).unwrap();
    assert!(gl.source.contains("!l_notProbe"), "the OpenGL text is unchanged: {}", gl.source);
    // The helper as the translation names it, and a dead call to it.
    let call = done.source.find("half_of(").unwrap_or_else(|| panic!("no helper: {}", done.source));
    let start = done.source[..call].rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).map_or(0, |i| i + 1);
    let helper = done.source[start..call + "half_of".len()].to_owned();
    let at = done.source.find("return clamp(l_f").unwrap_or_else(|| panic!("no saturate return: {}", done.source));
    let end = at + done.source[at..].find('\n').unwrap() + 1;
    let mut dead = done.source;
    dead.insert_str(end, &format!("if (!l_notProbe) {{ return {helper}(l_f); }}\n"));
    let error = naga_check(&dead, Stage::Pixel).expect_err("naga refuses a call after a return");
    assert!(error.contains("not visited"), "{error}\n{dead}");
}

/// fxc leaves out a local nothing reads, and with it a texture sampled only
/// into it (blend.fx's `opacity_texture` in a halogram, whose definition has
/// no `alpha_blend_source`: no branch reads the sample, and the game's
/// templates bind no such texture). Chains go too (`b` reads only `a`, and
/// nothing reads `b`). The controls: the same sample read keeps its
/// texture; a local passed to an `out` parameter is kept; the OpenGL back
/// end is left as it was.
#[test]
fn wgpu_a_texture_only_a_dead_local_samples_is_no_binding() {
    let dead = "Texture2D o; Texture2D a; SamplerState s;\n\
        float4 main_ps(float2 uv : TEXCOORD0) : SV_Target { float4 opacity = o.Sample(s, uv); float4 x = a.Sample(s, uv); float4 y = x * 2; return 1; }\n";
    let done = checked(dead, "main_ps", Stage::Pixel);
    let interface = done.interface.unwrap();
    assert!(interface.textures.is_empty(), "{:?}\n{}", interface.textures, done.source);
    assert!(!done.source.contains("l_opacity"), "{}", done.source);

    let read = "Texture2D o; SamplerState s;\n\
        float4 main_ps(float2 uv : TEXCOORD0) : SV_Target { float4 opacity = o.Sample(s, uv); return opacity; }\n";
    assert_eq!(checked(read, "main_ps", Stage::Pixel).interface.unwrap().textures.len(), 1);

    let out = "void set(out float v) { v = 2; }\n\
        float4 main_ps(float2 uv : TEXCOORD0) : SV_Target { float v; set(v); float w = v; return 1; }\n";
    let kept = checked(out, "main_ps", Stage::Pixel).source;
    assert!(kept.contains("l_v"), "{kept}");

    let gl = translated(dead, "main_ps", Stage::Pixel, &TranslateOptions::default()).unwrap();
    assert!(gl.source.contains("l_opacity"), "{}", gl.source);
}

/// A struct value with a semantic of its own and none on its members
/// (Halo 4's `out s_vmf_sample_data vmf_sample_vertex : TEXCOORD6`, `float4
/// coefficients[4]`, read by `static_per_vertex_default_ps`) numbers them
/// from it as HLSL does: `TEXCOORD6`..`TEXCOORD9` on both stages, each
/// element wired. Before (F18) the members wired to nothing, the pixel
/// stage read its zero start and every per-vertex lit surface drew black.
/// An array with a semantic numbers its elements alike. The controls: a
/// member with its own semantic keeps it, and the OpenGL text is unchanged
/// (it wires none of them, as before).
#[test]
fn wgpu_a_struct_semantic_numbers_its_members() {
    let source = "struct vmf { float4 coefficients[4]; };\n\
        struct ao { float4 c; };\n\
        struct v2p { float4 t : TEXCOORD0; };\n\
        float4x4 view;\n\
        void main_vs(float3 p : POSITION, out float4 position : SV_Position, out v2p o, out vmf v : TEXCOORD6, out float2 pair[2] : TEXCOORD2) {\n\
            position = mul(float4(p, 1), view); o.t = 1;\n\
            v.coefficients[0] = 1; v.coefficients[1] = 2; v.coefficients[2] = 3; v.coefficients[3] = 4; pair[0] = 5; pair[1] = 6;\n\
        }\n\
        float4 main_ps(v2p i, in vmf v : TEXCOORD6, in float2 pair[2] : TEXCOORD2) : SV_Target { return i.t * v.coefficients[3] + v.coefficients[0] + pair[1].x; }\n";
    let vertex = checked(source, "main_vs", Stage::Vertex);
    let pixel = checked(source, "main_ps", Stage::Pixel);
    for k in 6..10 {
        assert!(vertex.source.contains(&format!("v_TEXCOORD{k} = hlsl_p3.coefficients[{}];", k - 6)), "{}", vertex.source);
        assert!(pixel.source.contains(&format!("hlsl_p1.coefficients[{}] = v_TEXCOORD{k};", k - 6)), "{}", pixel.source);
    }
    assert!(vertex.source.contains("v_TEXCOORD3 = hlsl_p4[1];"), "{}", vertex.source);
    assert!(pixel.source.contains("hlsl_p2[0] = v_TEXCOORD2;"), "{}", pixel.source);
    let (vertex, pixel) = (vertex.interface.unwrap(), pixel.interface.unwrap());
    let semantics: Vec<&str> = pixel.varyings.iter().map(|varying| varying.semantic.as_str()).collect();
    assert_eq!(semantics, ["TEXCOORD0", "TEXCOORD6", "TEXCOORD7", "TEXCOORD8", "TEXCOORD9", "TEXCOORD2", "TEXCOORD3"]);
    assert_eq!(interface_mismatch(&vertex, &pixel), None);
    // Control: `v2p`'s member keeps its own TEXCOORD0 (and is not renumbered).
    assert_eq!(pixel.varyings.iter().find(|varying| varying.semantic == "TEXCOORD0").map(|varying| varying.location), Some(0));
    // Control: the OpenGL back end is as it was, wiring no member.
    let gl = translated(source, "main_ps", Stage::Pixel, &TranslateOptions::default());
    assert!(gl.as_ref().map_or(true, |gl| !gl.source.contains("v_TEXCOORD6")), "{:?}", gl.map(|gl| gl.source));
}
