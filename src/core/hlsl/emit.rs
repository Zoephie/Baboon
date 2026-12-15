//! Typed GLSL for one entry point, and what it reaches of the program.
//!
//! HLSL's rules that GLSL lacks all surface here: a value converts to any
//! narrower or wider shape on assignment, mixed shapes truncate in arithmetic,
//! an `in` scalar splats. Matrices keep each HLSL row as a GLSL column, so
//! `m[i]` and every constructor read the same, and `mul(m, v)` becomes `v * m`.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::parse::{
    Direction, Expression, Function, Interpolation, Program, Scalar, Statement, TextureKind, Type, Variable,
};
use super::pre::number_value;
use super::wgpu::{BlockMember, Layout, WgpuBindings, attribute_location, replace_bindings, varying_location};
use crate::core::shader_interface::{self, Attribute, ValueType, Varying, WgpuInterface};
use std::fmt::Write as _;

/// Which GLSL a translation writes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Backend {
    /// `#version 410 core` for the OpenGL preview: loose uniforms, combined
    /// samplers, buffer textures, attributes bound by name.
    #[default]
    Gl410,
    /// `#version 450` for naga and wgpu (docs/scenario-preview-build.md
    /// section 3): the uniforms in one std140 block with no array of
    /// scalars or 2-vectors and no `bool`; textures and samplers apart, the
    /// samplers shared by state; storage buffers for `StructuredBuffer` and
    /// `ByteAddressBuffer`; every attribute and varying at a fixed location;
    /// `invariant gl_Position`; and the fixes 3-wgpu-proof.md section 1.3
    /// found naga needs (a `return` on every path, an `out` argument through
    /// a plain variable, a 2D-array layer rounded, `_centroid` read as the
    /// qualifier it is, every entry input initialised). The binding
    /// convention is [`crate::core::shader_interface`].
    Wgpu450,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stage {
    Vertex,
    Pixel,
}

/// A shader input or output the caller must wire up, by semantic.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Interface {
    pub(crate) semantic: String,
    pub(crate) glsl: String,
    pub(crate) ty: Type,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct Translated {
    pub(crate) source: String,
    /// Uniforms the entry point reads: name, then type. Names are as the
    /// GLSL declares them, which is the HLSL name but for one GLSL reserves
    /// (`texture`), which gains a trailing `_`.
    pub(crate) uniforms: Vec<(String, Type)>,
    /// Textures the entry point reads, named as [`Translated::uniforms`] are.
    pub(crate) textures: Vec<(String, TextureKind)>,
    /// The vertex inputs the entry reads. The preview binds its attributes
    /// by the GLSL names the source declares, so only tests and the shader
    /// sweeps read this list.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) attributes: Vec<Interface>,
    /// What the stage binds and passes, under [`Backend::Wgpu450`]; `None`
    /// under [`Backend::Gl410`].
    // Read by the scenario preview's renderer (B-2) once it consumes translations.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) interface: Option<WgpuInterface>,
    /// Under [`Backend::Wgpu450`], the bindings the source declares, which
    /// [`link`] declares again in both stages of a pass.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) bindings: Option<WgpuBindings>,
}

/// The helpers GLSL lacks. Unused ones cost nothing.
const HELPERS: &str = "float hlsl_fmod(float a, float b) { return a - b * trunc(a / b); }
vec2 hlsl_fmod(vec2 a, vec2 b) { return a - b * trunc(a / b); }
vec3 hlsl_fmod(vec3 a, vec3 b) { return a - b * trunc(a / b); }
vec4 hlsl_fmod(vec4 a, vec4 b) { return a - b * trunc(a / b); }
float hlsl_f16tof32(uint h) {
    uint e = (h >> 10) & 31u;
    uint m = h & 1023u;
    float v = e == 0u ? float(m) * exp2(-24.0)
        : e == 31u ? uintBitsToFloat(m == 0u ? 0x7F800000u : 0x7FC00000u)
        : exp2(float(e) - 15.0) * (1.0 + float(m) / 1024.0);
    return (h & 0x8000u) != 0u ? -v : v;
}
vec2 hlsl_f16tof32(uvec2 h) { return vec2(hlsl_f16tof32(h.x), hlsl_f16tof32(h.y)); }
vec3 hlsl_f16tof32(uvec3 h) { return vec3(hlsl_f16tof32(h.x), hlsl_f16tof32(h.y), hlsl_f16tof32(h.z)); }
vec4 hlsl_f16tof32(uvec4 h) { return vec4(hlsl_f16tof32(h.xy), hlsl_f16tof32(h.zw)); }
";

/// What only the wgpu back end needs. naga's GLSL front end truncates a 2D
/// array's layer where OpenGL and Direct3D round it to the nearest
/// (3-wgpu-proof.md section 1.3, b4).
const WGPU_HELPERS: &str = "vec3 hlsl_layer(vec3 c) { return vec3(c.xy, max(floor(c.z + 0.5), 0.0)); }\n";

/// Helpers that `discard`, which only a pixel stage may.
const PIXEL_HELPERS: &str = "void hlsl_clip(float x) { if (x < 0.0) discard; }
void hlsl_clip(vec2 x) { if (any(lessThan(x, vec2(0.0)))) discard; }
void hlsl_clip(vec3 x) { if (any(lessThan(x, vec3(0.0)))) discard; }
void hlsl_clip(vec4 x) { if (any(lessThan(x, vec4(0.0)))) discard; }
";

/// HLSL names that GLSL reserves or defines as a built-in, which a struct
/// field, uniform or texture of that name would break or shadow.
const RESERVED_NAMES: [&str; 22] = [
    "input", "output", "sample", "texture", "filter", "common", "partition", "active", "smooth", "flat",
    "noise", "half", "fixed", "precision", "attribute", "varying", "buffer", "shared", "patch",
    "subroutine", "image", "resource",
];

#[derive(Debug, Clone)]
struct Code {
    text: String,
    ty: Type,
    /// An array of arrays, stored flat: the base and this value's offset.
    flat: Option<(String, String)>,
}

impl Code {
    fn new(text: impl Into<String>, ty: Type) -> Self {
        Self { text: text.into(), ty, flat: None }
    }
}

/// Whether nothing after `statement` in its block can run: a jump, or a
/// block holding one at its own level. An `if` or a loop does not count,
/// as naga's GLSL front end's culling does not count them.
fn terminates(statement: &Statement) -> bool {
    match statement {
        Statement::Return(_) | Statement::Discard | Statement::Break | Statement::Continue => true,
        Statement::Block(statements) => statements.iter().any(terminates),
        _ => false,
    }
}

fn is_numeric(ty: &Type) -> bool {
    matches!(ty, Type::Scalar(_) | Type::Vector(..) | Type::Matrix(..))
}

fn scalar_of(ty: &Type) -> Option<Scalar> {
    match ty {
        Type::Scalar(scalar) | Type::Vector(scalar, _) | Type::Matrix(scalar, ..) => Some(*scalar),
        _ => None,
    }
}

fn with_scalar(ty: &Type, scalar: Scalar) -> Type {
    match ty {
        Type::Scalar(_) => Type::Scalar(scalar),
        Type::Vector(_, size) => Type::Vector(scalar, *size),
        Type::Matrix(_, rows, columns) => Type::Matrix(scalar, *rows, *columns),
        other => other.clone(),
    }
}

fn wider(a: Scalar, b: Scalar) -> Scalar {
    let rank = |scalar| match scalar {
        Scalar::Bool => 0,
        Scalar::Int => 1,
        Scalar::Uint => 2,
        Scalar::Float => 3,
    };
    if rank(a) >= rank(b) { a } else { b }
}

/// The texture a sampler pair struct wraps. The kit's structs are named for it.
fn pair_kind(name: &str) -> Option<TextureKind> {
    if !name.contains("texture_sampler") {
        return None;
    }
    Some(if name.ends_with("_1d") {
        TextureKind::Line
    } else if name.ends_with("_cube") {
        TextureKind::Cube
    } else if name.ends_with("_3d") {
        TextureKind::Volume
    } else if name.ends_with("_array") {
        TextureKind::FlatArray
    } else {
        TextureKind::Flat
    })
}

fn sampler_type(kind: TextureKind) -> &'static str {
    match kind {
        TextureKind::Line => "sampler1D",
        TextureKind::Flat => "sampler2D",
        TextureKind::FlatArray => "sampler2DArray",
        TextureKind::Volume => "sampler3D",
        TextureKind::Cube => "samplerCube",
        TextureKind::Bytes => "usamplerBuffer",
    }
}

fn scalar_name(scalar: Scalar) -> &'static str {
    match scalar {
        Scalar::Bool => "bool",
        Scalar::Int => "int",
        Scalar::Uint => "uint",
        Scalar::Float => "float",
    }
}

fn vector_name(scalar: Scalar, size: usize) -> String {
    let prefix = match scalar {
        Scalar::Bool => "b",
        Scalar::Int => "i",
        Scalar::Uint => "u",
        Scalar::Float => "",
    };
    format!("{prefix}vec{size}")
}

/// A GLSL type, without any array suffix.
fn glsl_base(ty: &Type) -> String {
    match ty {
        Type::Void => "void".to_owned(),
        Type::Scalar(scalar) => scalar_name(*scalar).to_owned(),
        Type::Vector(scalar, size) => vector_name(*scalar, *size),
        // Each HLSL row is a column here.
        Type::Matrix(_, rows, columns) => format!("mat{rows}x{columns}"),
        Type::Array(element, _) => glsl_base(element),
        Type::Named(name) => match pair_kind(name) {
            Some(kind) => sampler_type(kind).to_owned(),
            None => format!("T_{name}"),
        },
        Type::Texture(kind) => sampler_type(*kind).to_owned(),
        Type::Structured(_) => "usamplerBuffer".to_owned(),
        Type::Sampler => "int".to_owned(),
    }
}

/// `[n]`, with nested arrays stored flat for want of arrays of arrays.
fn array_suffix(ty: &Type) -> String {
    match flat_length(ty) {
        Some(length) => format!("[{length}]"),
        None => String::new(),
    }
}

/// The item of a flat-stored nested array starting at `offset` in `base`.
/// An item that is itself an array reads as a constructor over all the leaves
/// it holds (GLSL 4.10 has no arrays of arrays, so every level is the same
/// flat run), remembering where it starts so it can be indexed further.
fn flat_item(base: &str, offset: String, item: &Type) -> Code {
    let Some(length) = flat_length(item) else {
        return Code::new(format!("{base}[{offset}]"), item.clone());
    };
    let mut leaf = item;
    while let Type::Array(inner, _) = leaf {
        leaf = inner;
    }
    let items: Vec<_> = (0..length).map(|at| format!("{base}[{offset} + {at}]")).collect();
    let mut code = Code::new(format!("{}[{length}]({})", glsl_base(leaf), items.join(", ")), item.clone());
    code.flat = Some((base.to_owned(), offset));
    code
}

fn flat_length(ty: &Type) -> Option<usize> {
    let Type::Array(element, length) = ty else {
        return None;
    };
    Some(length.unwrap_or(0) * flat_length(element).unwrap_or(1))
}

fn declaration(ty: &Type, name: &str) -> String {
    format!("{} {name}{}", glsl_base(ty), array_suffix(ty))
}

fn component_count(ty: &Type) -> usize {
    match ty {
        Type::Vector(_, size) => *size,
        Type::Matrix(_, rows, columns) => rows * columns,
        _ => 1,
    }
}

fn float_text(text: &str) -> String {
    if text.bytes().all(|byte| byte.is_ascii_digit()) { format!("{text}.0") } else { text.to_owned() }
}

fn number_code(text: &str) -> Code {
    let hexadecimal = text.starts_with("0x") || text.starts_with("0X");
    let is_float = !hexadecimal && text.contains(['.', 'e', 'E', 'f', 'F', 'h', 'H']);
    if is_float {
        return Code::new(text.trim_end_matches(['f', 'F', 'h', 'H', 'l', 'L']), Type::Scalar(Scalar::Float));
    }
    if text.ends_with(['u', 'U']) {
        let digits = text.trim_end_matches(['u', 'U']);
        return Code::new(format!("{digits}u"), Type::Scalar(Scalar::Uint));
    }
    Code::new(text.trim_end_matches(['l', 'L']), Type::Scalar(Scalar::Int))
}

struct Emitter<'a> {
    program: &'a Program,
    stage: Stage,
    /// Vertex input semantics fed as integers ([`TranslateOptions::integer_inputs`]).
    integer_inputs: &'a [&'a str],
    scopes: Vec<HashMap<Arc<str>, Code>>,
    functions: HashMap<usize, String>,
    function_text: Vec<String>,
    /// Functions being written, which HLSL forbids reaching again.
    open: HashSet<usize>,
    /// The `StructuredBuffer`s whose loader is written.
    loaders: HashSet<String>,
    structs: Vec<Arc<str>>,
    struct_text: Vec<String>,
    globals: HashMap<usize, Code>,
    /// Declarations and static initializers, by source position.
    global_lines: Vec<(usize, String)>,
    global_inits: Vec<(usize, String)>,
    uniforms: Vec<(String, Type)>,
    textures: Vec<(String, TextureKind)>,
    /// Written before and after the statement in hand.
    before: Vec<String>,
    after: Vec<String>,
    temporaries: usize,
    returns: Type,
    /// The function being written's dead locals ([`dead_locals`]), which
    /// a wgpu stage leaves out.
    dead: HashSet<Arc<str>>,
    backend: Backend,
    /// [`TranslateOptions::lod_bias`], for a wgpu pixel stage.
    lod_bias: bool,
    wgpu: WgpuState<'a>,
}

/// What a wgpu translation gathers on its way: the uniform block's members,
/// each texture's sampler, the storage buffers, the stage interface.
#[derive(Default)]
struct WgpuState<'a> {
    /// Block member declarations by source position, with the name the
    /// interface reports, the member's std140 shape and the uniform's type.
    block: Vec<(usize, BlockMember, Type)>,
    /// The `U_` structs written for uniform structs that need conversion.
    layout_structs: HashSet<Arc<str>>,
    /// Each texture value's sampler, by the texture's GLSL text: a global
    /// texture's `hlsl_s_<name>` (a macro naming its slot's sampler), a
    /// parameter's own sampler parameter.
    samplers_of: HashMap<String, String>,
    /// Each texture value's LOD bias ([`TranslateOptions::lod_bias`]), by
    /// the texture's GLSL text: a global's `<name>_lod_bias` block member, a
    /// parameter's own bias parameter.
    biases_of: HashMap<String, String>,
    /// Texture declarations in binding order.
    textures: Vec<(String, TextureKind)>,
    /// The texture values (by GLSL text) a sampling, load or size call
    /// reads, directly or through a parameter the callee reads.
    sampled: HashSet<String>,
    /// Per function (by index), whether each parameter is passed: a
    /// texture parameter its body never reads is dropped.
    kept: HashMap<usize, Vec<bool>>,
    /// [`TranslateOptions::sampler_states`].
    states: &'a [(&'a str, u32)],
    buffers: Vec<String>,
    attributes: Vec<Attribute>,
    varyings: Vec<Varying>,
}

/// What a translation takes beyond the program, entry and stage. The
/// default is a plain entry point: no arguments, every input a float.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct TranslateOptions<'a> {
    /// An effect pass's arguments to `entry`: its `uniform` parameters take
    /// them in order, as fxc binds them. With none they are left unset.
    pub(crate) arguments: &'a [Expression],
    /// Vertex input semantics (upper case, `POSITION1`) the caller's buffer
    /// holds as integers: an input HLSL types as an integer arrives as one,
    /// its bits intact, where every other arrives as a float. A packed
    /// `uint` past 24 bits is not a float.
    pub(crate) integer_inputs: &'a [&'a str],
    /// The GLSL to write.
    pub(crate) backend: Backend,
    /// Under [`Backend::Wgpu450`], a sampler state id for textures (by the
    /// name [`Translated::textures`] reports): textures of one id share a
    /// sampler slot, one left out has its own. More than
    /// [`shader_interface::MAX_SAMPLERS`] slots is an error.
    pub(crate) sampler_states: &'a [(&'a str, u32)],
    /// Under [`Backend::Wgpu450`], in a pixel stage: the samplers' LOD bias
    /// (Direct3D 11's `MipLODBias`, which wgpu samplers lack). Each texture
    /// gets a float block member `<name>_lod_bias`, carried with it into
    /// functions, and every implicit-LOD sample takes it: `Sample` and
    /// `tex2D` as a bias, `SampleBias` added to its own, `SampleGrad` as
    /// gradients scaled by `exp2(bias)` (the same level shift). A 1D
    /// texture, which WGSL cannot bias, takes none.
    pub(crate) lod_bias: bool,
}

/// `entry` of `program` as GLSL for `stage`, with `options`' arguments and
/// integer inputs.
pub(crate) fn translate(
    program: &Program,
    entry: &str,
    stage: Stage,
    options: &TranslateOptions<'_>,
) -> Result<Translated, String> {
    let TranslateOptions { arguments, backend, .. } = *options;
    let (mut emitter, index) = emitter_for(program, entry, stage, options)?;
    let name = emitter.function(index).map_err(|error| format!("{entry}: {error}"))?;
    let (attributes, main) = emitter.main_function(&program.functions[index], &name, arguments)?;
    emitter.global_lines.sort_by_key(|(at, _)| *at);
    emitter.global_inits.sort_by_key(|(at, _)| *at);
    let wgpu = backend == Backend::Wgpu450;
    let mut source = String::from(if wgpu { "#version 450 core\n" } else { "#version 410 core\n" });
    if wgpu && stage == Stage::Vertex {
        // Passes that test depth equal against another's need the same
        // positions bit for bit; one stage without it is worse than none
        // (3-wgpu-proof.md section 3i).
        source.push_str("invariant gl_Position;\n");
    }
    source.push_str(HELPERS);
    if wgpu {
        source.push_str(WGPU_HELPERS);
    }
    if stage == Stage::Pixel {
        source.push_str(PIXEL_HELPERS);
    }
    for text in &emitter.struct_text {
        source.push_str(text);
    }
    let (interface, bindings) = if wgpu {
        let (interface, bindings) = emitter.wgpu_declarations(&mut source)?;
        (Some(interface), Some(bindings))
    } else {
        (None, None)
    };
    for (_, line) in &emitter.global_lines {
        source.push_str(line);
    }
    for text in &emitter.function_text {
        source.push_str(text);
    }
    source.push_str("void hlsl_init_globals() {\n");
    for (_, line) in &emitter.global_inits {
        source.push_str(line);
    }
    source.push_str("}\n");
    source.push_str(&main);
    let interface = interface.map(|mut interface| {
        interface.attributes = std::mem::take(&mut emitter.wgpu.attributes);
        interface.varyings = std::mem::take(&mut emitter.wgpu.varyings);
        interface
    });
    Ok(Translated { source, uniforms: emitter.uniforms, textures: emitter.textures, attributes, interface, bindings })
}

/// What [`translate`] reflects of `entry` (its uniforms, textures and
/// vertex inputs, the same lists in the same order) without writing the
/// stage: no source, no interface and no bindings. The declarations are not
/// made, so a stage past the wgpu back end's sampler limit, or with a
/// texture it cannot bind, still reflects (GL removal P4: what a material
/// learns its values and textures from).
pub(crate) fn reflect(
    program: &Program,
    entry: &str,
    stage: Stage,
    options: &TranslateOptions<'_>,
) -> Result<Translated, String> {
    let (mut emitter, index) = emitter_for(program, entry, stage, options)?;
    let name = emitter.function(index).map_err(|error| format!("{entry}: {error}"))?;
    let (attributes, _) = emitter.main_function(&program.functions[index], &name, options.arguments)?;
    Ok(Translated { source: String::new(), uniforms: emitter.uniforms, textures: emitter.textures, attributes, interface: None, bindings: None })
}

/// The emitter [`translate`] and [`reflect`] run, and `entry`'s index.
fn emitter_for<'a>(
    program: &'a Program,
    entry: &str,
    stage: Stage,
    options: &TranslateOptions<'a>,
) -> Result<(Emitter<'a>, usize), String> {
    let TranslateOptions { integer_inputs, backend, sampler_states, lod_bias, .. } = *options;
    let index = program
        .functions
        .iter()
        .position(|function| &*function.name == entry)
        .ok_or_else(|| format!("no entry point {entry}"))?;
    let emitter = Emitter {
        program,
        stage,
        integer_inputs,
        scopes: Vec::new(),
        functions: HashMap::new(),
        function_text: Vec::new(),
        open: HashSet::new(),
        loaders: HashSet::new(),
        structs: Vec::new(),
        struct_text: Vec::new(),
        globals: HashMap::new(),
        global_lines: Vec::new(),
        global_inits: Vec::new(),
        uniforms: Vec::new(),
        textures: Vec::new(),
        before: Vec::new(),
        after: Vec::new(),
        temporaries: 0,
        returns: Type::Void,
        dead: HashSet::new(),
        backend,
        lod_bias: lod_bias && backend == Backend::Wgpu450 && stage == Stage::Pixel,
        wgpu: WgpuState { states: sampler_states, ..WgpuState::default() },
    };
    Ok((emitter, index))
}

/// A pass's two wgpu stages, each declaring the bindings of both, so the
/// two agree on every uniform, texture, sampler and buffer binding.
// The scenario preview's pass assembly (`next::games`) and the wgpu sweeps link pairs.
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct LinkedPass {
    pub(crate) vertex: String,
    pub(crate) pixel: String,
    /// The pass's interface: the union's bindings, the vertex stage's
    /// attributes and the pixel stage's varyings.
    pub(crate) interface: WgpuInterface,
}

/// `vertex` and `pixel`, both translated with [`Backend::Wgpu450`], as one
/// pass: each stage declares the union of both stages' bindings (the vertex
/// stage's first), so a uniform both read sits at one offset and a texture
/// both sample at one binding; `states` share sampler slots across the two
/// ([`TranslateOptions::sampler_states`]). The interface's attributes are
/// the vertex stage's and its varyings the pixel stage's inputs.
// The scenario preview's pass assembly (`next::games`) and the wgpu sweeps link pairs.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn link(vertex: &Translated, pixel: &Translated, states: &[(&str, u32)]) -> Result<LinkedPass, String> {
    let (Some(vertex_bindings), Some(pixel_bindings)) = (&vertex.bindings, &pixel.bindings) else {
        return Err("only wgpu stages link".to_owned());
    };
    let union = vertex_bindings.union(pixel_bindings)?;
    let mut sources = Vec::with_capacity(2);
    let mut interface = WgpuInterface::default();
    let widened_vertex = widen_vertex_outputs(vertex, pixel);
    let (fed_pixel, unwritten) = zero_unwritten_inputs(vertex, pixel);
    for stage_source in [&widened_vertex, &fed_pixel] {
        // Structs the stage defines outside its old bindings stay; the rest come with the new ones.
        let bare = replace_bindings(stage_source, "")?;
        let (text, declared) = union.declare(states, &bare)?;
        sources.push(replace_bindings(stage_source, &text)?);
        interface = declared;
    }
    interface.attributes = vertex.interface.as_ref().map(|interface| interface.attributes.clone()).unwrap_or_default();
    interface.varyings = pixel
        .interface
        .as_ref()
        .map(|interface| interface.varyings.iter().filter(|input| !unwritten.contains(&input.semantic)).cloned().collect())
        .unwrap_or_default();
    let pixel_source = sources.pop().unwrap_or_default();
    let vertex_source = sources.pop().unwrap_or_default();
    Ok(LinkedPass { vertex: vertex_source, pixel: pixel_source, interface })
}

/// A float vector's width, for [`widen_vertex_outputs`].
fn float_width(ty: ValueType) -> Option<usize> {
    match ty {
        ValueType::Float => Some(1),
        ValueType::Vec2 => Some(2),
        ValueType::Vec3 => Some(3),
        ValueType::Vec4 => Some(4),
        _ => None,
    }
}

/// The GLSL type of a float vector `width` wide.
fn float_glsl(width: usize) -> &'static str {
    ["float", "vec2", "vec3", "vec4"][width.clamp(1, 4) - 1]
}

/// The vertex stage's outputs a pixel stage reads wider (a float vector at
/// the same location and semantic): what the pass links them as.
pub(crate) fn widened_varyings(vertex: &WgpuInterface, pixel: &WgpuInterface) -> Vec<Varying> {
    vertex
        .varyings
        .iter()
        .map(|output| {
            let wider = pixel.varyings.iter().find(|input| input.location == output.location && input.semantic == output.semantic).filter(|input| {
                matches!((float_width(output.ty), float_width(input.ty)), (Some(written), Some(read)) if read > written)
            });
            match wider {
                Some(input) => Varying { ty: input.ty, ..output.clone() },
                None => output.clone(),
            }
        })
        .collect()
}

/// `vertex`'s source with each output its pixel stage reads wider declared
/// that wide, the components it never wrote 0. D3D links by register: a
/// pixel shader reading `float4 COLOR1` behind a vertex shader writing
/// `float3 COLOR1` gets the written components and undefined others (ODST's
/// `cortana_fx` `static_sh` does this, and reads only `.xyz`); wgpu refuses
/// the mismatch outright.
fn widen_vertex_outputs(vertex: &Translated, pixel: &Translated) -> String {
    let (Some(written), Some(read)) = (&vertex.interface, &pixel.interface) else { return vertex.source.clone() };
    let mut source = vertex.source.clone();
    for (output, widened) in written.varyings.iter().zip(widened_varyings(written, read)) {
        let (Some(from), Some(to)) = (float_width(output.ty), float_width(widened.ty)) else { continue };
        if to <= from {
            continue;
        }
        let name = varying_name(&output.semantic);
        let declared = format!("out {} {name};", float_glsl(from));
        source = source.replacen(&declared, &format!("out {} {name};", float_glsl(to)), 1);
        let write = format!("    {name} = ");
        if let Some(at) = source.find(&write) {
            let start = at + write.len();
            if let Some(end) = source[start..].find(";\n") {
                let value = source[start..start + end].to_owned();
                let padding = vec!["0.0"; to - from].join(", ");
                source.replace_range(start..start + end, &format!("{}({value}, {padding})", float_glsl(to)));
            }
        }
    }
    source
}

/// The pixel stage's inputs its vertex stage never writes (no output at
/// that location and semantic).
pub(crate) fn unwritten_inputs(vertex: &WgpuInterface, pixel: &WgpuInterface) -> Vec<String> {
    pixel
        .varyings
        .iter()
        .filter(|input| !vertex.varyings.iter().any(|output| output.location == input.location && output.semantic == input.semantic))
        .map(|input| input.semantic.clone())
        .collect()
}

/// `pixel`'s source with each input its vertex stage never writes made a
/// zero-valued global, and those inputs' semantics. D3D11 binds such a
/// pair and the read is undefined; drivers return 0 for an unwritten
/// register, and wgpu refuses the pair outright. Reach MCC does it:
/// `render_method_get_shared_vertex_shader` (reach_tag_test 0x1408170D0)
/// gives `custom`'s `single_pass_per_pixel` the shared vertex shader 17
/// (no COLOR0) whatever the blend mode, while
/// `render_method_submit_shaders_for_entry` (0x140819E50) binds the
/// template's pixel shader, which reads COLOR0 (register 7) in the additive
/// templates (`select_mesh_entry_point_for_pass` 0x14084C910 picks that
/// entry in the single-pass lighting pass).
fn zero_unwritten_inputs(vertex: &Translated, pixel: &Translated) -> (String, Vec<String>) {
    let (Some(written), Some(read)) = (&vertex.interface, &pixel.interface) else { return (pixel.source.clone(), Vec::new()) };
    let unwritten = unwritten_inputs(written, read);
    let mut source = pixel.source.clone();
    for semantic in &unwritten {
        let name = varying_name(semantic);
        let tail = format!(" {name};\n");
        let Some(end) = source.find(&tail) else { continue };
        let start = source[..end].rfind('\n').map_or(0, |at| at + 1);
        let line = &source[start..end];
        if !line.starts_with("layout(location") || !line.contains(" in ") {
            continue;
        }
        let ty = line.rsplit(' ').next().unwrap_or("vec4").to_owned();
        source.replace_range(start..end + tail.len(), &format!("{ty} {name} = {ty}(0);\n"));
    }
    (source, unwritten)
}

/// How many times `identifier` appears in `text` as a whole word.
fn identifier_count(text: &str, identifier: &str) -> usize {
    let word = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    text.match_indices(identifier)
        .filter(|(at, _)| {
            let before = text.as_bytes().get(at.wrapping_sub(1)).copied();
            let after = text.as_bytes().get(at + identifier.len()).copied();
            !before.is_some_and(word) && !after.is_some_and(word)
        })
        .count()
}

/// An upper-cased semantic in the one spelling the stages share. D3D reads
/// `TEXCOORD` and `TEXCOORD0` (and `COLOR`/`COLOR0`, ...) as one semantic,
/// so a vertex stage writing one spelling and a pixel stage reading the other
/// must still meet: an ordinary semantic always carries its index
/// (`TEXCOORD0`), the spelling the kits' shaders and the preview's own
/// stages use most. A system value goes the other way, its index 0 dropped
/// (`SV_Position0`, as Halo 4's particle interpolators spell it, is
/// `SV_POSITION`), since those name GL built-ins rather than attributes; a
/// target keeps its spelling, which [`target_index`] reads either way.
fn canonical_semantic(upper: &str) -> String {
    let indexed = upper.ends_with(|c: char| c.is_ascii_digit());
    if upper.starts_with("SV_") {
        match upper.strip_suffix('0') {
            Some(base) if !base.ends_with(|c: char| c.is_ascii_digit()) && base != "SV_TARGET" => base.to_owned(),
            _ => upper.to_owned(),
        }
    } else if indexed {
        upper.to_owned()
    } else {
        format!("{upper}0")
    }
}

/// `semantic` with `offset` added to its index (none reads as 0), keeping
/// a `_centroid` suffix: `TEXCOORD6` + 2 is `TEXCOORD8`.
fn semantic_at(semantic: &str, offset: usize) -> String {
    let split = semantic.len() - if semantic.to_ascii_lowercase().ends_with("_centroid") { "_centroid".len() } else { 0 };
    let (body, centroid) = semantic.split_at(split);
    let base = body.trim_end_matches(|c: char| c.is_ascii_digit());
    let index: usize = body[base.len()..].parse().unwrap_or(0);
    format!("{base}{}{centroid}", index + offset)
}

/// Semantics upper-cased: the kit spells them both ways.
fn varying_name(semantic: &str) -> String {
    format!("v_{}", semantic.to_ascii_uppercase())
}

/// A whole row of a nested array (`n[i]` of `float4 n[4][3]`) is read as a
/// constructor over the flat storage, which is no place to write to. Element
/// writes (`n[i][j]`) go to the storage itself and are fine.
fn refuse_row_write(target: &Code) -> Result<(), String> {
    if target.flat.is_some() && matches!(target.ty, Type::Array(..)) {
        return Err("assignment to a whole row of a nested array".to_owned());
    }
    Ok(())
}

/// An array-typed vertex input, interpolant or output (`float4 t[2] :
/// TEXCOORD0`). HLSL gives each element the next semantic index; the stage
/// interface here declares one value per semantic, so the array would lose
/// its suffix and be assigned to a single vector, which GLSL rejects. Refused
/// so the preview falls back rather than failing to compile.
fn refuse_array_interface(ty: &Type, semantic: &str) -> Result<(), String> {
    if matches!(ty, Type::Array(..)) {
        return Err(format!("array interface values are not supported ({semantic})"));
    }
    Ok(())
}

/// How many sizes `GetDimensions` writes for a texture of `kind`: a layered
/// texture's layer count is its last.
fn size_axes(kind: TextureKind) -> usize {
    match kind {
        TextureKind::Line | TextureKind::Bytes => 1,
        TextureKind::Flat | TextureKind::Cube => 2,
        TextureKind::FlatArray | TextureKind::Volume => 3,
    }
}

/// The integer texel offset a sample of `kind` takes, or `None` where GLSL
/// allows none (a cube).
fn texel_offset_type(kind: TextureKind) -> Option<Type> {
    match kind {
        TextureKind::Line => Some(Type::Scalar(Scalar::Int)),
        TextureKind::Flat | TextureKind::FlatArray => Some(Type::Vector(Scalar::Int, 2)),
        TextureKind::Volume => Some(Type::Vector(Scalar::Int, 3)),
        TextureKind::Cube | TextureKind::Bytes => None,
    }
}

/// The gradient `SampleGrad` takes for `kind`: one per texel dimension.
fn gradient_type(kind: TextureKind) -> Type {
    match kind {
        TextureKind::Line | TextureKind::Bytes => Type::Scalar(Scalar::Float),
        TextureKind::Flat | TextureKind::FlatArray => Type::Vector(Scalar::Float, 2),
        TextureKind::Volume | TextureKind::Cube => Type::Vector(Scalar::Float, 3),
    }
}

fn target_index(semantic: &str) -> Option<usize> {
    let upper = semantic.to_ascii_uppercase();
    let digits = upper.strip_prefix("SV_TARGET").or_else(|| upper.strip_prefix("COLOR"))?;
    if digits.is_empty() { Some(0) } else { digits.parse().ok() }
}

impl<'a> Emitter<'a> {
    fn resolved(&mut self, variable: &Variable) -> Result<Type, String> {
        let mut ty = variable.ty.clone();
        for dimension in variable.dimensions.iter().rev() {
            let length = dimension.as_ref().map(|dimension| self.constant(dimension)).transpose()?;
            let length = length
                .map(|length| usize::try_from(length).map_err(|_| format!("array length {length} is negative")))
                .transpose()?;
            ty = Type::Array(Box::new(ty), length);
        }
        Ok(ty)
    }

    /// An array length or other value known at compile time.
    fn constant(&mut self, expression: &Expression) -> Result<i64, String> {
        match expression {
            Expression::Number(text) => {
                number_value(text).ok_or_else(|| format!("{text} is not a whole number"))
            }
            Expression::Name(name) => {
                let global = self.program.globals.iter().rev().find(|global| global.name == *name);
                let init = global.and_then(|global| global.init.clone());
                let init = init.ok_or_else(|| format!("{name} is not constant"))?;
                self.constant(&init)
            }
            Expression::Cast(_, value) => self.constant(value),
            Expression::Unary(mark, value) if &**mark == "-" => {
                self.constant(value)?.checked_neg().ok_or_else(|| "a constant overflows".to_owned())
            }
            Expression::Binary(mark, left, right) => {
                let (left, right) = (self.constant(left)?, self.constant(right)?);
                // Kit source can hold any constant: an overflow is an error,
                // never a panic or a silently wrapped length.
                let overflow = || "a constant overflows".to_owned();
                match &**mark {
                    "+" => left.checked_add(right).ok_or_else(overflow),
                    "-" => left.checked_sub(right).ok_or_else(overflow),
                    "*" => left.checked_mul(right).ok_or_else(overflow),
                    "/" => left.checked_div(right).ok_or_else(|| "divides by zero".to_owned()),
                    "<<" => u32::try_from(right)
                        .ok()
                        .and_then(|shift| left.checked_shl(shift))
                        .ok_or_else(overflow),
                    _ => Err(format!("{mark} in a constant")),
                }
            }
            _ => Err("not a constant".to_owned()),
        }
    }

    /// fxc's `float4(a, b) = value`: each part takes its share of the
    /// value's components in order, as Reach's foliage writes.
    fn assign_parts(&mut self, ty: &Type, parts: &[Expression], value: &Expression) -> Result<Code, String> {
        let Type::Vector(scalar, size) = *ty else {
            return Err(format!("assignment to a constructed {ty:?}"));
        };
        let value = self.convert_init(value, ty)?;
        let temporary = self.temporary();
        self.before.push(format!("{};\n", declaration(ty, &temporary)));
        let mut writes = vec![format!("{temporary} = {}", value.text)];
        let mut at = 0;
        for part in parts {
            let part = self.expression(part)?;
            let width = match part.ty {
                Type::Scalar(_) => 1,
                Type::Vector(_, width) => width,
                ref other => return Err(format!("assignment to a constructed part of {other:?}")),
            };
            let share = Code::new(format!("{temporary}.{}", swizzle(at..at + width)?), match width {
                1 => Type::Scalar(scalar),
                width => Type::Vector(scalar, width),
            });
            at += width;
            let share = self.convert(share, &part.ty)?;
            writes.push(format!("{} = {}", part.text, share.text));
        }
        if at != size {
            return Err(format!("{at} components assigned to {size}"));
        }
        Ok(Code::new(format!("({})", writes.join(", ")), ty.clone()))
    }

    fn temporary(&mut self) -> String {
        self.temporaries += 1;
        format!("hlsl_t{}", self.temporaries)
    }

    fn use_struct(&mut self, name: &Arc<str>) -> Result<(), String> {
        if pair_kind(name).is_some() || self.structs.contains(name) {
            return Ok(());
        }
        let (_, fields) = self
            .program
            .structs
            .iter()
            .find(|(known, _)| known == name)
            .ok_or_else(|| format!("no struct {name}"))?;
        let mut text = format!("struct T_{name} {{\n");
        for field in fields {
            let ty = self.resolved(field)?;
            self.use_type(&ty)?;
            let _ = writeln!(text, "    {};", declaration(&ty, &field_name(&field.name)));
        }
        text.push_str("};\n");
        self.structs.push(name.clone());
        self.struct_text.push(text);
        Ok(())
    }

    fn use_type(&mut self, ty: &Type) -> Result<(), String> {
        match ty {
            Type::Named(name) => self.use_struct(name),
            Type::Array(element, _) => self.use_type(element),
            _ => Ok(()),
        }
    }

    fn struct_fields(&self, name: &str) -> Result<&'a [Variable], String> {
        let found = self.program.structs.iter().find(|(known, _)| &**known == name);
        found.map(|(_, fields)| fields.as_slice()).ok_or_else(|| format!("no struct {name}"))
    }

    fn lookup(&mut self, name: &Arc<str>) -> Result<Code, String> {
        for scope in self.scopes.iter().rev() {
            if let Some(code) = scope.get(name) {
                return Ok(code.clone());
            }
        }
        let index = self.program.globals.iter().rposition(|global| global.name == *name);
        let index = index.ok_or_else(|| format!("unknown name {name}"))?;
        self.global(index)
    }

    fn global(&mut self, index: usize) -> Result<Code, String> {
        if let Some(code) = self.globals.get(&index) {
            return Ok(code.clone());
        }
        let program = self.program;
        let variable = &program.globals[index];
        let ty = self.resolved(variable)?;
        self.use_type(&ty)?;
        let name = variable.name.to_string();
        // What a uniform or texture is declared as; a GLSL keyword or
        // built-in (`texture`, `sample`) would fail to compile or shadow it.
        let uniform = glsl_safe_name(&name);
        if let Type::Named(pair) = &ty
            && pair_kind(pair).is_some()
        {
            // `{ sampler, texture, .. }`: the texture stands for the pair.
            let Some(Expression::List(items)) = &variable.init else {
                return Err(format!("{name} pairs nothing"));
            };
            let texture = items.get(1).ok_or_else(|| format!("{name} has no texture"))?;
            let code = self.expression(texture)?;
            let code = Code::new(code.text, ty);
            self.globals.insert(index, code.clone());
            return Ok(code);
        }
        match &ty {
            Type::Sampler => {
                let code = Code::new(String::new(), Type::Sampler);
                self.globals.insert(index, code.clone());
                return Ok(code);
            }
            Type::Structured(_) | Type::Texture(TextureKind::Bytes) if self.backend == Backend::Wgpu450 => {
                if let Type::Structured(element) = &ty {
                    self.use_type(element)?;
                }
                self.wgpu.buffers.push(uniform.clone());
                self.textures.push((uniform.clone(), TextureKind::Bytes));
                let code = Code::new(uniform, ty.clone());
                self.globals.insert(index, code.clone());
                return Ok(code);
            }
            Type::Texture(kind) if self.backend == Backend::Wgpu450 => {
                // Declared with the block, by binding (`wgpu_declarations`).
                wgpu_texture_kind(*kind)?;
                self.wgpu.samplers_of.insert(uniform.clone(), format!("hlsl_s_{uniform}"));
                if self.lod_bias {
                    let bias = format!("{uniform}_lod_bias");
                    self.block_member(index, &bias, &Type::Scalar(Scalar::Float))?;
                    self.wgpu.biases_of.insert(uniform.clone(), bias);
                }
                self.wgpu.textures.push((uniform.clone(), *kind));
                self.textures.push((uniform.clone(), *kind));
                let code = Code::new(uniform, ty);
                self.globals.insert(index, code.clone());
                return Ok(code);
            }
            Type::Texture(kind) => {
                self.global_lines.push((index, format!("uniform {} {uniform};\n", sampler_type(*kind))));
                self.textures.push((uniform.clone(), *kind));
                let code = Code::new(uniform, ty);
                self.globals.insert(index, code.clone());
                return Ok(code);
            }
            // A buffer texture of 32-bit words, one to a texel, as a
            // `ByteAddressBuffer` is.
            Type::Structured(element) => {
                self.use_type(element)?;
                self.global_lines.push((index, format!("uniform usamplerBuffer {uniform};\n")));
                self.textures.push((uniform.clone(), TextureKind::Bytes));
                let code = Code::new(uniform, ty.clone());
                self.globals.insert(index, code.clone());
                return Ok(code);
            }
            _ => {}
        }
        if variable.init.is_none() && variable.is_static {
            // A private global the shader writes: zeroed at `main`, as HLSL
            // starts it. As a uniform, a write to it failed to compile.
            let glsl = format!("g_{name}");
            let code = Code::new(glsl.clone(), ty.clone());
            self.globals.insert(index, code.clone());
            self.global_lines.push((index, format!("{};\n", declaration(&ty, &glsl))));
            let zero = self.zero(&ty)?;
            self.global_inits.push((index, format!("    {glsl} = {zero};\n")));
            return Ok(code);
        }
        let Some(init) = &variable.init else {
            if self.backend == Backend::Wgpu450 {
                self.block_member(index, &uniform, &ty)?;
            } else {
                self.global_lines.push((index, format!("uniform {};\n", declaration(&ty, &uniform))));
            }
            self.uniforms.push((uniform.clone(), ty.clone()));
            let code = Code::new(uniform, ty);
            self.globals.insert(index, code.clone());
            return Ok(code);
        };
        let glsl = format!("g_{name}");
        let code = Code::new(glsl.clone(), ty.clone());
        self.globals.insert(index, code.clone());
        self.global_lines.push((index, format!("{};\n", declaration(&ty, &glsl))));
        // Initializers run in order at `main`, since a uniform can feed one.
        let saved = (std::mem::take(&mut self.before), std::mem::take(&mut self.after));
        let scopes = std::mem::take(&mut self.scopes);
        let value = self.convert_init(init, &ty);
        self.scopes = scopes;
        let value = value?;
        // A write-back of an `out` argument would have to follow the
        // assignment, and there is nowhere to put it in an initializer list;
        // it used to be dropped, leaving the variable unwritten.
        if !self.after.is_empty() {
            (self.before, self.after) = saved;
            return Err(format!(
                "the initializer of {name} passes an out argument of another shape, which is not supported"
            ));
        }
        let mut line = String::new();
        for hoisted in std::mem::take(&mut self.before) {
            line.push_str(&hoisted);
        }
        let _ = writeln!(line, "    {glsl} = {};", value.text);
        (self.before, self.after) = saved;
        self.global_inits.push((index, line));
        Ok(code)
    }

    /// A uniform as a member of the wgpu block. A shape the block cannot
    /// hold as is (a `bool`, an array of scalars or 2-vectors, a 2-row
    /// matrix, a struct holding one) is stored as `hlsl_u_<name>` in a shape
    /// it can, and copied into a private global of its own name and type
    /// when the globals start, so every read is the one OpenGL compiles.
    fn block_member(&mut self, index: usize, uniform: &str, ty: &Type) -> Result<(), String> {
        let shape = self.std140(ty)?;
        if !shape.converted {
            let line = format!("    {};\n", declaration(ty, uniform));
            self.wgpu.block.push((index, BlockMember { name: uniform.to_owned(), line, layout: shape.layout }, ty.clone()));
            return Ok(());
        }
        let member = format!("hlsl_u_{uniform}");
        let line = format!("    {} {member}{};\n", shape.base, shape.suffix);
        self.wgpu.block.push((index, BlockMember { name: uniform.to_owned(), line, layout: shape.layout }, ty.clone()));
        self.global_lines.push((index, format!("{};\n", declaration(ty, uniform))));
        let mut copy = String::new();
        self.copy_from_std140(ty, uniform, &member, &mut copy)?;
        self.global_inits.push((index, copy));
        Ok(())
    }

    /// How `ty` is stored in the wgpu block.
    fn std140(&mut self, ty: &Type) -> Result<Std140, String> {
        let plain = |layout, base: String| Ok(Std140 { layout, base, suffix: String::new(), converted: false });
        match ty {
            Type::Scalar(Scalar::Bool) => {
                Ok(Std140 { layout: Layout::Value(ValueType::UInt), base: "uint".to_owned(), suffix: String::new(), converted: true })
            }
            Type::Vector(Scalar::Bool, size) => Ok(Std140 {
                layout: Layout::Value(vector_value(Scalar::Uint, *size)?),
                base: vector_name(Scalar::Uint, *size),
                suffix: String::new(),
                converted: true,
            }),
            Type::Scalar(scalar) => plain(Layout::Value(vector_value(*scalar, 1)?), glsl_base(ty)),
            Type::Vector(scalar, size) => plain(Layout::Value(vector_value(*scalar, *size)?), glsl_base(ty)),
            Type::Matrix(_, rows, columns) => match (*rows, *columns) {
                (3, 3) => plain(Layout::Value(ValueType::Mat3), glsl_base(ty)),
                (4, 4) => plain(Layout::Value(ValueType::Mat4), glsl_base(ty)),
                (4, 3) => plain(Layout::Value(ValueType::Mat4x3), glsl_base(ty)),
                // Every other shape as its columns (HLSL's rows), each in a 4-vector.
                _ => Ok(Std140 {
                    layout: Layout::Widened(ValueType::Vec4, *rows as u32),
                    base: "vec4".to_owned(),
                    suffix: format!("[{rows}]"),
                    converted: true,
                }),
            },
            Type::Array(..) => {
                let length = flat_length(ty).filter(|length| *length > 0).ok_or("a uniform array without a length")?;
                let mut leaf = ty;
                while let Type::Array(inner, _) = leaf {
                    leaf = inner;
                }
                let count = u32::try_from(length).map_err(|_| "a uniform array too long")?;
                match leaf {
                    Type::Scalar(scalar) | Type::Vector(scalar, 1 | 2) => {
                        let stored = if *scalar == Scalar::Bool { Scalar::Uint } else { *scalar };
                        let size = component_count(leaf);
                        Ok(Std140 {
                            layout: Layout::Widened(vector_value(stored, size)?, count),
                            base: vector_name(stored, 4),
                            suffix: format!("[{length}]"),
                            converted: true,
                        })
                    }
                    _ => {
                        let element = self.std140(leaf)?;
                        if let (Type::Matrix(_, rows, _), false) = (leaf, element.suffix.is_empty()) {
                            // A matrix std140 cannot hold as is (`float3x2`)
                            // is its rows, each in a 4-vector: an array of
                            // them is every element's rows in turn, one
                            // `vec4` array (`copy_from_std140` rebuilds it).
                            let rows = u32::try_from(*rows).map_err(|_| "a matrix too tall")?;
                            return Ok(Std140 {
                                layout: Layout::Widened(ValueType::Vec4, count * rows),
                                base: "vec4".to_owned(),
                                suffix: format!("[{}]", length * rows as usize),
                                converted: true,
                            });
                        }
                        if !element.suffix.is_empty() {
                            return Err(format!("a uniform array of {leaf:?}, which wgpu stores as an array of its own"));
                        }
                        Ok(Std140 {
                            layout: Layout::Array(Box::new(element.layout), count),
                            base: element.base,
                            suffix: format!("[{length}]"),
                            converted: element.converted,
                        })
                    }
                }
            }
            Type::Named(name) if pair_kind(name).is_none() => {
                self.use_struct(name)?;
                let mut fields = Vec::new();
                let mut text = String::new();
                let mut converted = false;
                for field in self.struct_fields(name)? {
                    let field_type = self.resolved(field)?;
                    let shape = self.std140(&field_type)?;
                    let glsl = field_name(&field.name);
                    let _ = writeln!(text, "    {} {glsl}{};", shape.base, shape.suffix);
                    converted |= shape.converted;
                    fields.push((glsl, shape.layout));
                }
                if converted && self.wgpu.layout_structs.insert(name.clone()) {
                    self.struct_text.push(format!("struct U_{name} {{\n{text}}};\n"));
                }
                let base = if converted { format!("U_{name}") } else { format!("T_{name}") };
                Ok(Std140 { layout: Layout::Struct(fields), base, suffix: String::new(), converted })
            }
            other => Err(format!("a uniform of {other:?} has no place in a wgpu uniform block")),
        }
    }

    /// Statements copying `source`, stored as [`Self::std140`] stores `ty`,
    /// into `target` of type `ty`: leaf by leaf, since naga's GLSL front end
    /// refuses an array constructor inside a struct constructor.
    fn copy_from_std140(&mut self, ty: &Type, target: &str, source: &str, out: &mut String) -> Result<(), String> {
        match ty {
            Type::Scalar(Scalar::Bool) => {
                let _ = writeln!(out, "    {target} = ({source} != 0u);");
            }
            Type::Vector(Scalar::Bool, size) => {
                let _ = writeln!(out, "    {target} = notEqual({source}, uvec{size}(0u));");
            }
            Type::Scalar(_) | Type::Vector(..) => {
                let _ = writeln!(out, "    {target} = {source};");
            }
            Type::Matrix(_, rows, columns) => {
                if matches!((*rows, *columns), (3, 3) | (4, 4) | (4, 3)) {
                    let _ = writeln!(out, "    {target} = {source};");
                } else {
                    for at in 0..*rows {
                        let _ = writeln!(out, "    {target}[{at}] = {source}[{at}].{};", swizzle(0..*columns)?);
                    }
                }
            }
            Type::Array(..) => {
                let length = flat_length(ty).unwrap_or(0);
                let mut leaf = ty;
                while let Type::Array(inner, _) = leaf {
                    leaf = inner;
                }
                match leaf {
                    Type::Scalar(scalar) | Type::Vector(scalar, 1 | 2) => {
                        let size = component_count(leaf);
                        for at in 0..length {
                            let item = format!("{source}[{at}].{}", swizzle(0..size)?);
                            let value = match (scalar, size) {
                                (Scalar::Bool, 1) => format!("({item} != 0u)"),
                                (Scalar::Bool, _) => format!("notEqual({item}, uvec{size}(0u))"),
                                _ => item,
                            };
                            let _ = writeln!(out, "    {target}[{at}] = {value};");
                        }
                    }
                    Type::Matrix(_, rows, columns) if !matches!((*rows, *columns), (3, 3) | (4, 4) | (4, 3)) => {
                        // Stored row after row ([`Self::std140`]).
                        for at in 0..length {
                            for row in 0..*rows {
                                let _ = writeln!(out, "    {target}[{at}][{row}] = {source}[{}].{};", at * rows + row, swizzle(0..*columns)?);
                            }
                        }
                    }
                    _ => {
                        for at in 0..length {
                            self.copy_from_std140(leaf, &format!("{target}[{at}]"), &format!("{source}[{at}]"), out)?;
                        }
                    }
                }
            }
            Type::Named(name) => {
                if !self.wgpu.layout_structs.contains(name) {
                    let _ = writeln!(out, "    {target} = {source};");
                    return Ok(());
                }
                for field in self.struct_fields(name)? {
                    let field_type = self.resolved(field)?;
                    let glsl = field_name(&field.name);
                    self.copy_from_std140(&field_type, &format!("{target}.{glsl}"), &format!("{source}.{glsl}"), out)?;
                }
            }
            other => return Err(format!("a uniform of {other:?}")),
        }
        Ok(())
    }

    /// The wgpu block, textures, samplers and storage buffers, declared into
    /// `source` by the binding convention, and the interface they make.
    fn wgpu_declarations(&mut self, source: &mut String) -> Result<(WgpuInterface, WgpuBindings), String> {
        self.wgpu.block.sort_by_key(|(at, ..)| *at);
        let mut bindings = WgpuBindings::default();
        let block = std::mem::take(&mut self.wgpu.block);
        let mut names = Vec::new();
        for (_, member, ty) in &block {
            self.block_structs(ty, &mut names)?;
            bindings.block.push(member.clone());
        }
        for name in names {
            for glsl in [format!("T_{name}"), format!("U_{name}")] {
                let header = format!("struct {glsl} {{\n");
                if let Some(text) = self.struct_text.iter().find(|text| text.starts_with(&header)) {
                    bindings.structs.push((glsl, text.clone()));
                }
            }
        }
        // Only what something reads: fxc strips the rest (`function_text_of`).
        for (name, kind) in self.wgpu.textures.iter().filter(|(name, _)| self.wgpu.sampled.contains(name)) {
            bindings.textures.push((name.clone(), wgpu_texture_kind(*kind)?, texture_type(*kind)));
        }
        bindings.buffers.clone_from(&self.wgpu.buffers);
        let (text, interface) = bindings.declare(self.wgpu.states, source.as_str())?;
        source.push_str(&text);
        Ok((interface, bindings))
    }

    /// The structs a block member of type `ty` needs, dependencies first.
    fn block_structs(&mut self, ty: &Type, names: &mut Vec<Arc<str>>) -> Result<(), String> {
        match ty {
            Type::Array(element, _) => self.block_structs(element, names),
            Type::Named(name) if pair_kind(name).is_none() => {
                for field in self.struct_fields(name)? {
                    let field_type = self.resolved(field)?;
                    self.block_structs(&field_type, names)?;
                }
                if !names.contains(name) {
                    names.push(name.clone());
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// The texture `text` as a sampling call takes it: itself for OpenGL,
    /// paired with its sampler for wgpu.
    fn sampled(&self, text: &str, kind: TextureKind) -> Result<String, String> {
        if self.backend != Backend::Wgpu450 {
            return Ok(text.to_owned());
        }
        Ok(format!("{}({text}, {})", sampler_type(kind), self.sampler_of(text)?))
    }

    fn sampler_of(&self, texture: &str) -> Result<&str, String> {
        self.wgpu.samplers_of.get(texture).map(String::as_str).ok_or_else(|| format!("no sampler for the texture {texture}"))
    }

    /// The texture `texture`'s LOD bias under [`TranslateOptions::lod_bias`]
    /// (0 for one that carries none), else `None`.
    fn lod_bias_of(&self, texture: &str) -> Option<String> {
        self.lod_bias.then(|| self.wgpu.biases_of.get(texture).cloned().unwrap_or_else(|| "0.0".to_owned()))
    }

    /// [`Self::lod_bias_of`] for a sample of a `kind` texture: none for a 1D
    /// texture, which WGSL cannot sample with a bias.
    fn sample_bias_of(&self, texture: &str, kind: TextureKind) -> Option<String> {
        if kind == TextureKind::Line { None } else { self.lod_bias_of(texture) }
    }

    fn zero(&mut self, ty: &Type) -> Result<String, String> {
        Ok(match ty {
            Type::Scalar(Scalar::Bool) => "false".to_owned(),
            Type::Scalar(Scalar::Float) => "0.0".to_owned(),
            Type::Scalar(Scalar::Uint) => "0u".to_owned(),
            Type::Scalar(Scalar::Int) => "0".to_owned(),
            Type::Vector(..) => format!("{}(0)", glsl_base(ty)),
            Type::Matrix(..) => format!("{}(0.0)", glsl_base(ty)),
            Type::Array(element, _) => {
                let length = flat_length(ty).unwrap_or(0);
                let mut leaf: &Type = element;
                while let Type::Array(inner, _) = leaf {
                    leaf = inner;
                }
                let zero = self.zero(leaf)?;
                format!("{}[{length}]({})", glsl_base(ty), vec![zero; length].join(", "))
            }
            Type::Named(name) => {
                self.use_struct(name)?;
                let program = self.program;
                let (_, fields) = program.structs.iter().find(|(known, _)| known == name).ok_or("no struct")?;
                let mut parts = Vec::new();
                for field in fields {
                    let ty = self.resolved(field)?;
                    parts.push(self.zero(&ty)?);
                }
                format!("T_{name}({})", parts.join(", "))
            }
            other => return Err(format!("no zero for {other:?}")),
        })
    }

    /// Scalars of a nested initializer, flattened.
    fn flatten(&mut self, items: &[Expression], output: &mut Vec<Code>) -> Result<(), String> {
        for item in items {
            match item {
                Expression::List(inner) => self.flatten(inner, output)?,
                other => output.push(self.expression(other)?),
            }
        }
        Ok(())
    }

    fn convert_init(&mut self, init: &Expression, ty: &Type) -> Result<Code, String> {
        let Expression::List(items) = init else {
            let value = self.expression(init)?;
            return self.convert(value, ty);
        };
        match ty {
            // A nested array is stored flat, so its initializer is one run of
            // leaves whatever its braces: `{{a, b}, {c, d}}` for `float2 g[2][2]`
            // is `vec2[4](a, b, c, d)`, matching the declaration `vec2 g[4]`.
            Type::Array(element, length) if matches!(**element, Type::Array(..)) => {
                let mut leaf: &Type = element;
                while let Type::Array(inner, _) = leaf {
                    leaf = inner;
                }
                let mut flat = Vec::new();
                self.flatten(items, &mut flat)?;
                let mut leaves = Vec::new();
                if flat.iter().all(|code| code.ty == *leaf) {
                    leaves.extend(flat.into_iter().map(|code| code.text));
                } else if flat.iter().all(|code| matches!(code.ty, Type::Scalar(_))) {
                    for chunk in flat.chunks(component_count(leaf).max(1)) {
                        let inner: Vec<_> = chunk.iter().map(|code| code.text.clone()).collect();
                        leaves.push(format!("{}({})", glsl_base(leaf), inner.join(", ")));
                    }
                } else {
                    return Err("a nested array initializer mixing shapes".to_owned());
                }
                let per_item = flat_length(element).unwrap_or(1).max(1);
                let outer = length.unwrap_or(leaves.len().div_ceil(per_item));
                Ok(Code::new(
                    format!("{}[{}]({})", glsl_base(leaf), leaves.len(), leaves.join(", ")),
                    Type::Array(element.clone(), Some(outer)),
                ))
            }
            Type::Array(element, length) => {
                let length = length.unwrap_or(items.len());
                let mut parts = Vec::with_capacity(length);
                if items.len() == length {
                    for item in items {
                        parts.push(self.convert_init(item, element)?.text);
                    }
                } else {
                    let mut flat = Vec::new();
                    self.flatten(items, &mut flat)?;
                    let each = component_count(element).max(1);
                    for chunk in flat.chunks(each) {
                        let inner: Vec<_> = chunk.iter().map(|code| code.text.clone()).collect();
                        parts.push(format!("{}({})", glsl_base(element), inner.join(", ")));
                    }
                }
                Ok(Code::new(
                    format!("{}[{}]({})", glsl_base(element), parts.len(), parts.join(", ")),
                    Type::Array(element.clone(), Some(parts.len())),
                ))
            }
            Type::Named(name) => {
                self.use_struct(name)?;
                let program = self.program;
                let (_, fields) = program.structs.iter().find(|(known, _)| known == name).ok_or("no struct")?;
                if items.len() != fields.len() {
                    // HLSL reads the list as one run of scalars across the
                    // members: `{0.5, 0.25, 1}` for `{ float2 uv; float w; }`
                    // is `uv = (0.5, 0.25)`, `w = 1`.
                    let mut flat = Vec::new();
                    self.flatten(items, &mut flat)?;
                    let mut scalars = Vec::with_capacity(flat.len());
                    for code in flat {
                        self.split_into_scalars(code, &mut scalars)?;
                    }
                    let mut scalars = scalars.into_iter();
                    let text = self.init_from_scalars(ty, &mut scalars)?;
                    if scalars.next().is_some() {
                        return Err(format!("too many values to initialize {name}"));
                    }
                    return Ok(Code::new(text, ty.clone()));
                }
                let mut parts = Vec::new();
                for (field, item) in fields.iter().zip(items) {
                    let ty = self.resolved(field)?;
                    parts.push(self.convert_init(item, &ty)?.text);
                }
                Ok(Code::new(format!("T_{name}({})", parts.join(", ")), ty.clone()))
            }
            Type::Vector(..) | Type::Matrix(..) => {
                let mut flat = Vec::new();
                self.flatten(items, &mut flat)?;
                let parts: Vec<_> = flat.iter().map(|code| code.text.clone()).collect();
                Ok(Code::new(format!("{}({})", glsl_base(ty), parts.join(", ")), ty.clone()))
            }
            Type::Scalar(_) => {
                let first = items.first().ok_or("an empty initializer")?;
                let value = self.expression(first)?;
                self.convert(value, ty)
            }
            other => Err(format!("cannot initialize {other:?} from a list")),
        }
    }

    /// `code`'s scalars, in order: itself, or a vector's components.
    fn split_into_scalars(&mut self, code: Code, output: &mut Vec<Code>) -> Result<(), String> {
        match &code.ty {
            Type::Scalar(_) => output.push(code),
            Type::Vector(scalar, size) => {
                for axis in 0..*size {
                    output.push(Code::new(format!("({}).{}", code.text, swizzle(axis..axis + 1)?), Type::Scalar(*scalar)));
                }
            }
            other => return Err(format!("a {other:?} in a flattened initializer")),
        }
        Ok(())
    }

    /// The next of `scalars`, as a `scalar`.
    fn next_scalar(&mut self, scalar: Scalar, scalars: &mut impl Iterator<Item = Code>) -> Result<String, String> {
        let value = scalars.next().ok_or("too few values in an initializer")?;
        Ok(self.convert(value, &Type::Scalar(scalar))?.text)
    }

    /// The GLSL value of `ty` built from the next scalars of `scalars`, as
    /// HLSL fills a flattened initializer list member by member.
    /// `value`'s scalars in HLSL's flattened order, each as its own `Code`
    /// (for a cast between structs; matrices are refused, none occur).
    fn flattened_scalars(&mut self, value: &Code) -> Result<Vec<Code>, String> {
        let at = |text: String, ty: Type| Code::new(text, ty);
        match &value.ty {
            Type::Scalar(_) => Ok(vec![value.clone()]),
            Type::Vector(scalar, size) => {
                Ok((0..*size).map(|i| at(format!("{}.{}", value.text, ["x", "y", "z", "w"][i]), Type::Scalar(*scalar))).collect())
            }
            Type::Array(element, Some(length)) => {
                let mut out = Vec::new();
                for i in 0..*length {
                    out.extend(self.flattened_scalars(&at(format!("{}[{i}]", value.text), (**element).clone()))?);
                }
                Ok(out)
            }
            Type::Named(name) => {
                self.use_struct(name)?;
                let mut out = Vec::new();
                for field in self.struct_fields(name)? {
                    let ty = self.resolved(field)?;
                    out.extend(self.flattened_scalars(&at(format!("{}.{}", value.text, field.name), ty))?);
                }
                Ok(out)
            }
            other => Err(format!("cannot flatten {other:?} for a struct cast")),
        }
    }

    fn init_from_scalars(&mut self, ty: &Type, scalars: &mut impl Iterator<Item = Code>) -> Result<String, String> {
        match ty {
            Type::Scalar(scalar) => self.next_scalar(*scalar, scalars),
            Type::Vector(scalar, _) | Type::Matrix(scalar, ..) => {
                let mut parts = Vec::with_capacity(component_count(ty));
                for _ in 0..component_count(ty) {
                    parts.push(self.next_scalar(*scalar, scalars)?);
                }
                Ok(format!("{}({})", glsl_base(ty), parts.join(", ")))
            }
            Type::Named(name) => {
                self.use_struct(name)?;
                let fields = self.struct_fields(name)?;
                let mut parts = Vec::with_capacity(fields.len());
                for field in fields {
                    let field_type = self.resolved(field)?;
                    parts.push(self.init_from_scalars(&field_type, scalars)?);
                }
                Ok(format!("T_{name}({})", parts.join(", ")))
            }
            Type::Array(element, Some(length)) if !matches!(**element, Type::Array(..)) => {
                let mut parts = Vec::with_capacity(*length);
                for _ in 0..*length {
                    parts.push(self.init_from_scalars(element, scalars)?);
                }
                Ok(format!("{}[{length}]({})", glsl_base(element), parts.join(", ")))
            }
            other => Err(format!("cannot fill {other:?} from a flattened initializer")),
        }
    }

    fn convert(&mut self, value: Code, to: &Type) -> Result<Code, String> {
        if value.ty == *to {
            return Ok(value);
        }
        let done = |text: String| Ok(Code::new(text, to.clone()));
        match (&value.ty, to) {
            (Type::Scalar(from), Type::Scalar(scalar)) => match (from, scalar) {
                // A leading zero makes an integer literal octal, which a
                // float literal would read as decimal.
                (Scalar::Int, Scalar::Float) => done(if value.text.parse::<i64>().is_ok()
                    && !(value.text.len() > 1 && value.text.starts_with('0'))
                {
                    float_text(&value.text)
                } else {
                    format!("float({})", value.text)
                }),
                _ => done(format!("{}({})", scalar_name(*scalar), value.text)),
            },
            (Type::Scalar(_), Type::Vector(scalar, _)) => {
                let single = self.convert(value, &Type::Scalar(*scalar))?;
                done(format!("{}({})", glsl_base(to), single.text))
            }
            (Type::Scalar(_), Type::Matrix(scalar, rows, columns)) => {
                let single = self.convert(value, &Type::Scalar(*scalar))?;
                let parts = vec![single.text; rows * columns];
                done(format!("{}({})", glsl_base(to), parts.join(", ")))
            }
            (Type::Vector(from, _), Type::Scalar(scalar)) => {
                let first = format!("{}.x", value.text);
                self.convert(Code::new(first, Type::Scalar(*from)), &Type::Scalar(*scalar))
            }
            (Type::Vector(from, size), Type::Vector(scalar, wanted)) => {
                let shape = if wanted < size {
                    format!("{}.{}", value.text, swizzle(0..*wanted)?)
                } else if wanted == size {
                    value.text.clone()
                } else {
                    let extra = vec!["0"; wanted - size].join(", ");
                    return done(format!("{}({}, {extra})", glsl_base(to), value.text));
                };
                if from == scalar {
                    return done(shape);
                }
                done(format!("{}({shape})", glsl_base(to)))
            }
            (Type::Matrix(..), Type::Matrix(..)) => done(format!("{}({})", glsl_base(to), value.text)),
            (Type::Matrix(scalar, 1, columns), Type::Vector(..)) => {
                // The row has the matrix's own width and scalar, so a
                // narrower row still widens to the wanted vector.
                let row = Code::new(format!("{}[0]", value.text), Type::Vector(*scalar, *columns));
                self.convert(row, to)
            }
            // HLSL's `(S)x` fills every member with x; only zero is
            // spelled here, so any other value is refused, not zeroed.
            (Type::Scalar(_), Type::Named(_) | Type::Array(..)) => {
                let literal = value.text.trim_end_matches(['u', 'U', 'f', 'F', 'h', 'H', 'l', 'L']);
                if literal.parse::<f64>().ok() != Some(0.0) {
                    return Err(format!("filling {to:?} with {} is not supported", value.text));
                }
                let zero = self.zero(to)?;
                done(zero)
            }
            (Type::Array(from, Some(_)), Type::Array(element, None)) if from == element => {
                Ok(Code::new(value.text, value.ty))
            }
            (Type::Named(from), Type::Texture(kind)) if pair_kind(from) == Some(*kind) => {
                done(value.text)
            }
            (Type::Texture(kind), Type::Named(name)) if pair_kind(name) == Some(*kind) => {
                done(value.text)
            }
            // HLSL's `(S)t` between structs: t's scalars in order fill S
            // member by member (Reach's `(s_atmosphere_constants)k_vs_LUT_constants`).
            // Neither side may be a texture-sampler pair.
            (Type::Named(from), Type::Named(target)) if pair_kind(from).is_none() && pair_kind(target).is_none() => {
                let from = from.clone();
                let mut scalars = self.flattened_scalars(&value)?.into_iter();
                let text = self.init_from_scalars(to, &mut scalars)?;
                if scalars.next().is_some() {
                    return Err(format!("casting {from:?} to {to:?}: the source has more scalars"));
                }
                done(text)
            }
            (from, _) => Err(format!("cannot convert {from:?} to {to:?}: {}", value.text)),
        }
    }

    /// How far a value is from a parameter's type; lower binds first.
    fn conversion_cost(&self, from: &Type, to: &Type) -> Option<u32> {
        if from == to {
            return Some(0);
        }
        match (from, to) {
            (Type::Array(a, _), Type::Array(b, None)) if a == b => Some(0),
            (Type::Array(a, x), Type::Array(b, y)) if a == b && x == y => Some(0),
            (Type::Named(name), Type::Texture(kind)) | (Type::Texture(kind), Type::Named(name)) => {
                (pair_kind(name) == Some(*kind)).then_some(1)
            }
            (Type::Named(a), Type::Named(b)) => {
                (pair_kind(a).is_some() && pair_kind(a) == pair_kind(b)).then_some(1)
            }
            (Type::Scalar(a), Type::Scalar(b)) => Some(if a == b { 0 } else { 1 }),
            (Type::Vector(a, x), Type::Vector(b, y)) if x == y => Some(if a == b { 0 } else { 1 }),
            (Type::Vector(_, x), Type::Vector(_, y)) if y < x => Some(3),
            (Type::Vector(..), Type::Scalar(_)) => Some(4),
            (Type::Scalar(_), Type::Vector(..)) => Some(2),
            (Type::Scalar(_), Type::Matrix(..)) => Some(5),
            (Type::Matrix(_, a, b), Type::Matrix(_, x, y)) if x <= a && y <= b => Some(2),
            _ => None,
        }
    }

    /// The overload arguments of these types call, by the lowest total cost.
    fn overload(&mut self, name: &str, arguments: &[Type]) -> Result<Option<usize>, String> {
        let mut best: Option<(u32, usize)> = None;
        let mut named = false;
        for (index, function) in self.program.functions.iter().enumerate() {
            if &*function.name != name {
                continue;
            }
            named = true;
            let required =
                function.parameters.iter().filter(|parameter| parameter.variable.init.is_none()).count();
            if arguments.len() < required || arguments.len() > function.parameters.len() {
                continue;
            }
            let mut total = 0;
            let mut fits = true;
            for (argument, parameter) in arguments.iter().zip(&function.parameters) {
                let ty = self.resolved(&parameter.variable)?;
                match self.conversion_cost(argument, &ty) {
                    Some(cost) => total += cost,
                    None => fits = false,
                }
            }
            if fits && best.is_none_or(|(cost, _)| total < cost) {
                best = Some((total, index));
            }
        }
        if named && best.is_none() {
            return Err(format!("no overload of {name} takes {arguments:?}"));
        }
        Ok(best.map(|(_, index)| index))
    }

    fn function(&mut self, index: usize) -> Result<String, String> {
        if let Some(name) = self.functions.get(&index) {
            return Ok(name.clone());
        }
        if !self.open.insert(index) {
            return Err("recursion".to_owned());
        }
        let program = self.program;
        let function: &Function = &program.functions[index];
        let name = format!("f{index}_{}", function.name);
        // A function is written whole between another's statements.
        let saved_scopes = std::mem::take(&mut self.scopes);
        let saved_before = std::mem::take(&mut self.before);
        let saved_after = std::mem::take(&mut self.after);
        let saved_returns = std::mem::replace(&mut self.returns, function.returns.clone());
        let dead = if self.backend == Backend::Wgpu450 && !shader_interface::f17_off("dead") { dead_locals(program, function) } else { HashSet::new() };
        let saved_dead = std::mem::replace(&mut self.dead, dead);
        let written = self.function_text_of(function, &name, index);
        self.dead = saved_dead;
        self.scopes = saved_scopes;
        self.before = saved_before;
        self.after = saved_after;
        self.returns = saved_returns;
        self.open.remove(&index);
        let text = written.map_err(|error| format!("{}: {error}", function.name))?;
        self.function_text.push(text);
        self.functions.insert(index, name.clone());
        Ok(name)
    }

    /// `function` written as `name`. Under wgpu a texture parameter its
    /// body never reads is left out, as fxc strips a resource nothing
    /// samples (the shipped Halo 3 pixel shaders bind at most 14 samplers,
    /// 3-wgpu-proof.md section 3f): Halo 3's terrain passes every material's
    /// `detail_bump` to `calc_bumpmap`, which reads it only while fewer than
    /// four materials are active (`terrain_new_fx`, `DETAIL_BUMP_ENABLED`).
    fn function_text_of(&mut self, function: &Function, name: &str, index: usize) -> Result<String, String> {
        self.use_type(&function.returns)?;
        let mut scope = HashMap::new();
        // Each parameter's declaration, and for a wgpu texture its name.
        let mut parameters: Vec<(String, Option<String>)> = Vec::new();
        let mut positions = Vec::new();
        for parameter in &function.parameters {
            let ty = self.resolved(&parameter.variable)?;
            self.use_type(&ty)?;
            if ty == Type::Sampler {
                scope.insert(parameter.variable.name.clone(), Code::new("", Type::Sampler));
                positions.push(None);
                continue;
            }
            let glsl = format!("l_{}", parameter.variable.name);
            if self.backend == Backend::Wgpu450 {
                // A wgpu texture travels as two values, and a storage buffer
                // cannot be a parameter at all.
                match &ty {
                    Type::Structured(_) | Type::Texture(TextureKind::Bytes) => {
                        return Err(format!("the buffer parameter {} has no wgpu form", parameter.variable.name));
                    }
                    _ => {}
                }
                if let Ok(kind) = texture_kind(&ty) {
                    let sampler = format!("{glsl}_s");
                    positions.push(Some(parameters.len()));
                    let mut declared = format!("in {} {glsl}, in sampler {sampler}", texture_type(kind));
                    if self.lod_bias {
                        let bias = format!("{glsl}_lb");
                        let _ = write!(declared, ", in float {bias}");
                        self.wgpu.biases_of.insert(glsl.clone(), bias);
                    }
                    parameters.push((declared, Some(glsl.clone())));
                    self.wgpu.samplers_of.insert(glsl.clone(), sampler);
                    scope.insert(parameter.variable.name.clone(), Code::new(glsl, ty));
                    continue;
                }
            }
            let direction = match parameter.direction {
                Direction::In => "in",
                Direction::Out => "out",
                Direction::InOut => "inout",
            };
            positions.push(Some(parameters.len()));
            parameters.push((format!("{direction} {}", declaration(&ty, &glsl)), None));
            scope.insert(parameter.variable.name.clone(), Code::new(glsl, ty));
        }
        self.scopes.push(scope);
        let mut body = String::new();
        self.statements(&function.body, &mut body)?;
        // naga refuses a function that can reach its end without a value
        // (3-wgpu-proof.md section 1.3: 23 gen3 stages).
        if self.backend == Backend::Wgpu450
            && function.returns != Type::Void
            && !function.body.iter().any(terminates)
        {
            let returns = function.returns.clone();
            match self.zero(&returns) {
                Ok(zero) => { let _ = writeln!(body, "return {zero};"); }
                Err(_) => { let _ = writeln!(body, "{} hlsl_ret; return hlsl_ret;", glsl_base(&returns)); }
            }
        }
        self.scopes.pop();
        let kept: Vec<bool> = parameters
            .iter()
            .map(|(_, texture)| texture.as_ref().is_none_or(|texture| self.wgpu.sampled.contains(texture)))
            .collect();
        let declared: Vec<&str> =
            parameters.iter().zip(&kept).filter(|(_, kept)| **kept).map(|((text, _), _)| text.as_str()).collect();
        let by_parameter = positions.iter().map(|position| position.is_none_or(|at| kept[at])).collect();
        self.wgpu.kept.insert(index, by_parameter);
        Ok(format!("{} {name}({}) {{\n{body}}}\n", glsl_base(&function.returns), declared.join(", ")))
    }

    fn statements(&mut self, statements: &[Statement], text: &mut String) -> Result<(), String> {
        for statement in statements {
            self.statement(statement, text)?;
            // naga's GLSL front end culls what follows a `return`, `discard`,
            // `break` or `continue` in a block (and a block ending one), but
            // the expressions it built for that code stay behind, unvisited,
            // and its validator refuses them. fxc drops unreachable code, so
            // wgpu stops writing here too: Halo 4's `srf_ward` defines
            // `DISABLE_SHARPEN_FALLOFF`, which puts a `return` before
            // `LinearSHClampedCosineConvolution`'s `if` (`lighting/sh.fxh`).
            // The OpenGL text is unchanged.
            if self.backend == Backend::Wgpu450 && terminates(statement) {
                break;
            }
        }
        Ok(())
    }

    fn flushed(&mut self, line: &str, text: &mut String) {
        for hoisted in std::mem::take(&mut self.before) {
            text.push_str(&hoisted);
        }
        text.push_str(line);
        for hoisted in std::mem::take(&mut self.after) {
            text.push_str(&hoisted);
        }
    }

    fn scoped_statement(&mut self, statement: &Statement, text: &mut String) -> Result<(), String> {
        self.scopes.push(HashMap::new());
        text.push_str("{\n");
        let result = match statement {
            Statement::Block(statements) => self.statements(statements, text),
            other => self.statement(other, text),
        };
        text.push_str("}\n");
        self.scopes.pop();
        result
    }

    fn statement(&mut self, statement: &Statement, text: &mut String) -> Result<(), String> {
        match statement {
            Statement::Declare(variables) => {
                for variable in variables {
                    // fxc drops a local nothing reads, and with it what only
                    // its value sampled (blend.fx's `opacity_texture`, read
                    // when no `alpha_blend_source` branch uses it).
                    if self.dead.contains(&variable.name) {
                        continue;
                    }
                    let mut ty = self.resolved(variable)?;
                    self.use_type(&ty)?;
                    let glsl = format!("l_{}", variable.name);
                    if let Type::Named(pair) = &ty
                        && pair_kind(pair).is_some()
                    {
                        let init = variable.init.as_ref().ok_or("a pair needs a value")?;
                        let init = match init {
                            Expression::List(items) => items.get(1).ok_or("a pair has no texture")?,
                            other => other,
                        };
                        let value = self.expression(init)?;
                        self.declare(&variable.name, Code::new(value.text, ty));
                        continue;
                    }
                    let value = match &variable.init {
                        Some(init) => Some(self.convert_init(init, &ty)?),
                        None => None,
                    };
                    if let (Type::Array(_, None), Some(value)) = (&ty, &value) {
                        ty = value.ty.clone();
                    }
                    let line = match value {
                        Some(value) => format!("{} = {};\n", declaration(&ty, &glsl), value.text),
                        None => format!("{};\n", declaration(&ty, &glsl)),
                    };
                    self.flushed(&line, text);
                    self.declare(&variable.name, Code::new(glsl, ty));
                }
            }
            Statement::Expression(expression) => {
                let value = self.expression(expression)?;
                if !value.text.is_empty() {
                    self.flushed(&format!("{};\n", value.text), text);
                }
            }
            Statement::Block(_) => self.scoped_statement(statement, text)?,
            Statement::If(condition, then, otherwise) => {
                let condition = self.truth(condition)?;
                let condition = self.settled(condition, text);
                let _ = writeln!(text, "if ({condition})");
                self.scoped_statement(then, text)?;
                if let Some(otherwise) = otherwise {
                    text.push_str("else\n");
                    self.scoped_statement(otherwise, text)?;
                }
            }
            Statement::For(init, condition, step, body) => {
                self.scopes.push(HashMap::new());
                text.push_str("{\n");
                if let Some(init) = init {
                    self.statement(init, text)?;
                }
                let condition = match condition {
                    Some(condition) => Some(self.truth(condition)?),
                    None => None,
                };
                let condition_hoists = self.take_hoists();
                let step = match step {
                    Some(step) => self.expression(step)?.text,
                    None => String::new(),
                };
                let step_hoists = self.take_hoists();
                if condition_hoists.0.is_empty()
                    && condition_hoists.1.is_empty()
                    && step_hoists.0.is_empty()
                    && step_hoists.1.is_empty()
                {
                    // The test in parentheses: naga's GLSL front end reads a
                    // test that opens with a type (`bool(l_n)`) as a
                    // declaration and refuses it (Halo 4's
                    // `forge_lightmap_postprocess`).
                    let condition = condition.as_ref().map_or(String::new(), |condition| format!("({})", condition.text));
                    let _ = writeln!(text, "for (; {condition}; {step})");
                } else {
                    // A hoist in the header would run once, before the loop,
                    // and a write-back after it would become the loop's body.
                    // The step goes at the top, skipped on the first pass, so
                    // `continue` still reaches it; the test follows it.
                    let first = self.temporary();
                    let _ = writeln!(text, "for (bool {first} = true; ; {first} = false) {{");
                    if !step.is_empty() {
                        let _ = writeln!(text, "if (!{first}) {{");
                        (self.before, self.after) = step_hoists;
                        self.flushed(&format!("{step};\n"), text);
                        text.push_str("}\n");
                    }
                    if let Some(condition) = condition {
                        (self.before, self.after) = condition_hoists;
                        let condition = self.settled(condition, text);
                        let _ = writeln!(text, "if (!({condition})) break;");
                    }
                    self.scoped_statement(body, text)?;
                    text.push_str("}\n");
                    text.push_str("}\n");
                    self.scopes.pop();
                    return Ok(());
                }
                self.scoped_statement(body, text)?;
                text.push_str("}\n");
                self.scopes.pop();
            }
            Statement::While(condition, body) => {
                let condition = self.truth(condition)?;
                if self.before.is_empty() && self.after.is_empty() {
                    let _ = writeln!(text, "while ({})", condition.text);
                    self.scoped_statement(body, text)?;
                } else {
                    // The test's hoists run on every pass, not once before
                    // the loop, and its write-back cannot become the body.
                    text.push_str("for (;;) {\n");
                    let condition = self.settled(condition, text);
                    let _ = writeln!(text, "if (!({condition})) break;");
                    self.scoped_statement(body, text)?;
                    text.push_str("}\n");
                }
            }
            Statement::DoWhile(body, condition) => {
                let mut body_text = String::new();
                self.scoped_statement(body, &mut body_text)?;
                let condition = self.truth(condition)?;
                if self.before.is_empty() && self.after.is_empty() {
                    text.push_str("do\n");
                    text.push_str(&body_text);
                    let _ = writeln!(text, "while ({});", condition.text);
                } else {
                    // Nothing may stand between a `do` body and its `while`.
                    // The test runs at the top of every pass after the first,
                    // which is also where `continue` lands.
                    let first = self.temporary();
                    let _ = writeln!(text, "for (bool {first} = true; ; {first} = false) {{");
                    let _ = writeln!(text, "if (!{first}) {{");
                    let condition = self.settled(condition, text);
                    let _ = writeln!(text, "if (!({condition})) break;");
                    text.push_str("}\n");
                    text.push_str(&body_text);
                    text.push_str("}\n");
                }
            }
            Statement::Switch(value, cases) => {
                let value = self.expression(value)?;
                let value = self.convert(value, &Type::Scalar(Scalar::Int))?;
                let value = self.settled(value, text);
                let _ = writeln!(text, "switch ({value}) {{");
                self.scopes.push(HashMap::new());
                for (label, statements) in cases {
                    match label {
                        Some(label) => {
                            let label = self.expression(label)?;
                            let _ = writeln!(text, "case {}:", label.text);
                        }
                        None => text.push_str("default:\n"),
                    }
                    self.statements(statements, text)?;
                }
                self.scopes.pop();
                text.push_str("}\n");
            }
            Statement::Return(value) => {
                let line = match value {
                    Some(value) => {
                        let returns = self.returns.clone();
                        let value = self.convert_init(value, &returns)?;
                        // A hoisted write has to land before leaving.
                        if self.after.is_empty() {
                            format!("return {};\n", value.text)
                        } else {
                            let name = self.temporary();
                            let hold = format!("{} = {};\n", declaration(&returns, &name), value.text);
                            self.flushed(&hold, text);
                            format!("return {name};\n")
                        }
                    }
                    None => "return;\n".to_owned(),
                };
                self.flushed(&line, text);
            }
            Statement::Discard => text.push_str("discard;\n"),
            Statement::Break => text.push_str("break;\n"),
            Statement::Continue => text.push_str("continue;\n"),
        }
        Ok(())
    }

    /// `value`, with every hoist it made written to `text` now: when there
    /// are any, the value is held in a temporary of its own type between its
    /// `before` and `after` hoists, and the temporary's name is returned.
    ///
    /// A control line (`if (...)`, `switch (...)`) cannot carry hoists:
    /// written after it, a write-back became the `if`'s body and the real one
    /// ran every time, or landed before the first `case`.
    fn settled(&mut self, value: Code, text: &mut String) -> String {
        if self.before.is_empty() && self.after.is_empty() {
            return value.text;
        }
        let name = self.temporary();
        self.flushed(&format!("{} = {};\n", declaration(&value.ty, &name), value.text), text);
        name
    }

    /// The hoists made so far, taken out to be written somewhere else.
    fn take_hoists(&mut self) -> (Vec<String>, Vec<String>) {
        (std::mem::take(&mut self.before), std::mem::take(&mut self.after))
    }

    fn declare(&mut self, name: &Arc<str>, code: Code) {
        self.scopes.last_mut().expect("statements run in a scope").insert(name.clone(), code);
    }

    fn truth(&mut self, expression: &Expression) -> Result<Code, String> {
        let value = self.expression(expression)?;
        self.truth_of(value)
    }

    fn truth_of(&mut self, value: Code) -> Result<Code, String> {
        match &value.ty {
            Type::Vector(scalar, size) if *scalar != Scalar::Bool => {
                let zero = self.zero(&value.ty)?;
                let text = format!("notEqual({}, {zero})", value.text);
                Ok(Code::new(text, Type::Vector(Scalar::Bool, *size)))
            }
            Type::Vector(..) => Ok(value),
            _ => self.convert(value, &Type::Scalar(Scalar::Bool)),
        }
    }

    /// Shapes HLSL's rules give two operands, and the numeric type they share.
    fn common(&mut self, left: &Code, right: &Code) -> Result<(Code, Code, Type), String> {
        let scalar = wider(
            scalar_of(&left.ty).ok_or_else(|| format!("{:?} is not numeric", left.ty))?,
            scalar_of(&right.ty).ok_or_else(|| format!("{:?} is not numeric", right.ty))?,
        );
        let shape = match (&left.ty, &right.ty) {
            (Type::Vector(_, a), Type::Vector(_, b)) => Type::Vector(scalar, *a.min(b)),
            (Type::Matrix(_, a, b), Type::Matrix(_, c, d)) => Type::Matrix(scalar, *a.min(c), *b.min(d)),
            (Type::Scalar(_), other) | (other, Type::Scalar(_)) => with_scalar(other, scalar),
            (Type::Matrix(..), other) | (other, Type::Matrix(..)) => with_scalar(other, scalar),
            _ => Type::Scalar(scalar),
        };
        let keep = |code: &Code, this: &mut Self, shape: &Type| -> Result<Code, String> {
            // GLSL takes a lone scalar beside a vector, so only its kind moves.
            if matches!(code.ty, Type::Scalar(_)) {
                this.convert(code.clone(), &Type::Scalar(scalar))
            } else {
                this.convert(code.clone(), shape)
            }
        };
        let left = keep(left, self, &shape)?;
        let right = keep(right, self, &shape)?;
        Ok((left, right, shape))
    }

    fn binary(&mut self, mark: &str, left: Code, right: Code) -> Result<Code, String> {
        if matches!(mark, "&&" | "||") {
            let (left, right) = (self.truth_of(left)?, self.truth_of(right)?);
            // Either side may be the vector; the scalar side splats, and two
            // vectors meet at the narrower width, as in arithmetic.
            let size = match (&left.ty, &right.ty) {
                (Type::Vector(_, a), Type::Vector(_, b)) => Some((*a).min(*b)),
                (Type::Vector(_, size), _) | (_, Type::Vector(_, size)) => Some(*size),
                _ => None,
            };
            if let Some(size) = size {
                let left = self.convert(left, &Type::Vector(Scalar::Bool, size))?;
                let right = self.convert(right, &Type::Vector(Scalar::Bool, size))?;
                let glsl = if mark == "&&" { "min" } else { "max" };
                let text = format!(
                    "bvec{size}({glsl}(ivec{size}({}), ivec{size}({})))",
                    left.text, right.text
                );
                return Ok(Code::new(text, Type::Vector(Scalar::Bool, size)));
            }
            return Ok(Code::new(
                format!("({} {mark} {})", left.text, right.text),
                Type::Scalar(Scalar::Bool),
            ));
        }
        let (mut left, mut right, shape) = self.common(&left, &right)?;
        if matches!(mark, "==" | "!=" | "<" | ">" | "<=" | ">=") {
            if let Type::Vector(_, size) = shape {
                left = self.convert(left, &shape)?;
                right = self.convert(right, &shape)?;
                let glsl = match mark {
                    "==" => "equal",
                    "!=" => "notEqual",
                    "<" => "lessThan",
                    ">" => "greaterThan",
                    "<=" => "lessThanEqual",
                    _ => "greaterThanEqual",
                };
                return Ok(Code::new(
                    format!("{glsl}({}, {})", left.text, right.text),
                    Type::Vector(Scalar::Bool, size),
                ));
            }
            return Ok(Code::new(
                format!("({} {mark} {})", left.text, right.text),
                Type::Scalar(Scalar::Bool),
            ));
        }
        if scalar_of(&shape) == Some(Scalar::Bool) {
            let ints = with_scalar(&shape, Scalar::Int);
            left = self.convert(left, &ints)?;
            right = self.convert(right, &ints)?;
            return self.binary(mark, left, right);
        }
        if mark == "%" && scalar_of(&shape) == Some(Scalar::Float) {
            left = self.convert(left, &shape)?;
            right = self.convert(right, &shape)?;
            return Ok(Code::new(format!("hlsl_fmod({}, {})", left.text, right.text), shape));
        }
        if matches!(shape, Type::Matrix(..)) && mark == "*" {
            left = self.convert(left, &shape)?;
            right = self.convert(right, &shape)?;
            return Ok(Code::new(format!("matrixCompMult({}, {})", left.text, right.text), shape));
        }
        Ok(Code::new(format!("({} {mark} {})", left.text, right.text), shape))
    }

    fn expression(&mut self, expression: &Expression) -> Result<Code, String> {
        match expression {
            Expression::Number(text) => Ok(number_code(text)),
            Expression::Name(name) => match &**name {
                "true" | "false" => Ok(Code::new(name.to_string(), Type::Scalar(Scalar::Bool))),
                _ => self.lookup(name),
            },
            Expression::Unary(mark, value) => {
                let value = self.expression(value)?;
                match &**mark {
                    "!" => {
                        let value = self.truth_of(value)?;
                        let text = match value.ty {
                            Type::Vector(..) => format!("not({})", value.text),
                            _ => format!("(!{})", value.text),
                        };
                        Ok(Code::new(text, value.ty))
                    }
                    _ => Ok(Code::new(format!("({mark}{})", value.text), value.ty)),
                }
            }
            Expression::Postfix(mark, value) => {
                let value = self.expression(value)?;
                Ok(Code::new(format!("({}{mark})", value.text), value.ty))
            }
            Expression::Binary(mark, left, right) => {
                let (left, right) = (self.expression(left)?, self.expression(right)?);
                self.binary(mark, left, right)
            }
            Expression::Assign(mark, target, value)
                if let (Expression::Construct(ty, parts), "=") = (&**target, &**mark) =>
            {
                self.assign_parts(ty, parts, value)
            }
            Expression::Assign(mark, target, value) => {
                // A compound assignment writes the target's text on both sides
                // of `=`, so a side effect in it would run twice.
                if &**mark != "=" && self.has_side_effect(target) {
                    return Err(format!("side effect in an assigned value ({mark})"));
                }
                let target = self.expression(target)?;
                refuse_row_write(&target)?;
                let mut value = self.convert_init(value, &target.ty)?;
                if &**mark != "=" {
                    let operation = mark.trim_end_matches('=');
                    value = self.binary(operation, target.clone(), value)?;
                    value = self.convert(value, &target.ty)?;
                }
                Ok(Code::new(format!("({} = {})", target.text, value.text), target.ty))
            }
            Expression::Ternary(condition, first, second) => {
                let condition = self.expression(condition)?;
                let condition = self.truth_of(condition)?;
                let (first, second) = (self.expression(first)?, self.expression(second)?);
                let (first, second, shape) = if is_numeric(&first.ty) && is_numeric(&second.ty) {
                    let (first, second, shape) = self.common(&first, &second)?;
                    (self.convert(first, &shape)?, self.convert(second, &shape)?, shape)
                } else {
                    let shape = first.ty.clone();
                    (first, second, shape)
                };
                if let Type::Vector(_, size) = condition.ty {
                    let wide = match &shape {
                        Type::Scalar(scalar) => Type::Vector(*scalar, size),
                        other => other.clone(),
                    };
                    let first = self.convert(first, &wide)?;
                    let second = self.convert(second, &wide)?;
                    // `mix` selects by a `bvec` only for floats before GLSL
                    // 4.50; other shapes pick each component themselves.
                    if scalar_of(&wide) != Some(Scalar::Float) {
                        let parts: Vec<String> = ["x", "y", "z", "w"][..size]
                            .iter()
                            .map(|c| format!("(({}).{c} ? ({}).{c} : ({}).{c})", condition.text, first.text, second.text))
                            .collect();
                        let text = format!("{}({})", glsl_base(&wide), parts.join(", "));
                        return Ok(Code::new(text, wide));
                    }
                    let text = format!("mix({}, {}, {})", second.text, first.text, condition.text);
                    return Ok(Code::new(text, wide));
                }
                Ok(Code::new(format!("({} ? {} : {})", condition.text, first.text, second.text), shape))
            }
            Expression::Comma(first, second) => {
                let (first, second) = (self.expression(first)?, self.expression(second)?);
                Ok(Code::new(format!("({}, {})", first.text, second.text), second.ty))
            }
            Expression::Cast(ty, value) => {
                self.use_type(ty)?;
                let value = self.expression(value)?;
                self.convert(value, ty)
            }
            Expression::Construct(ty, arguments) => self.construct(ty, arguments),
            Expression::Call(name, arguments) => self.call(name, arguments),
            Expression::Method(object, name, arguments) => {
                let object = self.expression(object)?;
                self.method(object, name, arguments)
            }
            Expression::Member(object, name) => {
                let object = self.expression(object)?;
                self.member(object, name)
            }
            Expression::Index(object, index) => {
                let object = self.expression(object)?;
                let index = self.expression(index)?;
                let index = self.convert(index, &Type::Scalar(Scalar::Int))?;
                self.index(&object, &index)
            }
            Expression::List(_) => Err("a list outside an initializer".to_owned()),
        }
    }

    fn construct(&mut self, ty: &Type, arguments: &[Expression]) -> Result<Code, String> {
        let mut parts = Vec::with_capacity(arguments.len());
        for argument in arguments {
            parts.push(self.expression(argument)?);
        }
        if let [only] = parts.as_slice()
            && matches!(only.ty, Type::Scalar(_))
            && !matches!(ty, Type::Matrix(..))
        {
            return self.convert(only.clone(), ty);
        }
        // GLSL rejects a mix only in matrices, and a bool among floats.
        let kind = scalar_of(ty).ok_or("a constructor of a non-numeric")?;
        let mut texts = Vec::with_capacity(parts.len());
        for part in parts {
            let wanted = with_scalar(&part.ty, kind);
            texts.push(self.convert(part, &wanted)?.text);
        }
        Ok(Code::new(format!("{}({})", glsl_base(ty), texts.join(", ")), ty.clone()))
    }

    fn member(&mut self, object: Code, name: &str) -> Result<Code, String> {
        if let Type::Named(pair) = &object.ty
            && let Some(kind) = pair_kind(pair)
        {
            return match name {
                "t" => Ok(Code::new(object.text, Type::Texture(kind))),
                "s" => Ok(Code::new("", Type::Sampler)),
                _ => Ok(Code::new("false", Type::Scalar(Scalar::Bool))),
            };
        }
        if let Type::Named(structure) = &object.ty {
            let structure = structure.clone();
            let field = self
                .struct_fields(&structure)?
                .iter()
                .find(|field| &*field.name == name)
                .ok_or_else(|| format!("{structure} has no {name}"))?;
            let ty = self.resolved(field)?;
            return Ok(Code::new(format!("{}.{}", object.text, field_name(name)), ty));
        }
        if let Type::Matrix(scalar, ..) = object.ty
            && let Some(rest) = name.strip_prefix('_')
        {
            let digits: Vec<usize> = rest
                .trim_start_matches('m')
                .bytes()
                .filter(u8::is_ascii_digit)
                .map(|digit| (digit - b'0') as usize)
                .collect();
            let base = usize::from(!rest.starts_with('m'));
            // Pairs of digits, one-based for `_11` and zero-based for `_m00`;
            // a lone digit or a `_00` is malformed source, not a panic.
            if digits.is_empty() || !digits.len().is_multiple_of(2) || digits.len() > 8 {
                return Err(format!("matrix swizzle .{name}"));
            }
            let parts = digits
                .as_chunks::<2>().0.iter()
                .map(|pair| {
                    let row = pair[0].checked_sub(base);
                    let column = pair[1].checked_sub(base);
                    match (row, column) {
                        (Some(row), Some(column)) => Ok(format!("{}[{row}][{column}]", object.text)),
                        _ => Err(format!("matrix swizzle .{name}")),
                    }
                })
                .collect::<Result<Vec<_>, String>>()?;
            return Ok(match parts.len() {
                1 => Code::new(parts[0].clone(), Type::Scalar(scalar)),
                size => Code::new(format!("{}({})", vector_name(scalar, size), parts.join(", ")), Type::Vector(scalar, size)),
            });
        }
        let scalar = scalar_of(&object.ty).ok_or_else(|| format!("{:?} has no .{name}", object.ty))?;
        let size = name.len();
        if !(1..=4).contains(&size) || !name.bytes().all(|byte| b"xyzwrgba".contains(&byte)) {
            return Err(format!("bad swizzle .{name}"));
        }
        if matches!(object.ty, Type::Scalar(_)) {
            let ty = if size == 1 { Type::Scalar(scalar) } else { Type::Vector(scalar, size) };
            return self.convert(object, &ty);
        }
        let ty = if size == 1 { Type::Scalar(scalar) } else { Type::Vector(scalar, size) };
        Ok(Code::new(format!("{}.{name}", object.text), ty))
    }

    fn index(&mut self, object: &Code, index: &Code) -> Result<Code, String> {
        if let Some((base, offset)) = &object.flat {
            let Type::Array(element, _) = &object.ty else {
                return Err("flat value is not an array".to_owned());
            };
            // One step of a nested array advances by everything an item holds.
            let at = match flat_length(element) {
                Some(stride) => format!("{offset} + ({}) * {stride}", index.text),
                None => format!("{offset} + {}", index.text),
            };
            return Ok(flat_item(base, at, element));
        }
        match &object.ty {
            Type::Array(element, _) => {
                if let Some(stride) = flat_length(element) {
                    let offset = format!("({}) * {stride}", index.text);
                    return Ok(flat_item(&object.text, offset, element));
                }
                Ok(Code::new(format!("{}[{}]", object.text, index.text), (**element).clone()))
            }
            Type::Vector(scalar, _) => {
                Ok(Code::new(format!("{}[{}]", object.text, index.text), Type::Scalar(*scalar)))
            }
            Type::Matrix(scalar, _, columns) => {
                Ok(Code::new(format!("{}[{}]", object.text, index.text), Type::Vector(*scalar, *columns)))
            }
            Type::Structured(element) if self.backend == Backend::Wgpu450 => {
                let loader = self.storage_loader(element, &object.text)?;
                Ok(Code::new(format!("{loader}({})", index.text), (**element).clone()))
            }
            Type::Structured(element) => {
                let loader = self.structured_loader(element)?;
                Ok(Code::new(format!("{loader}({}, {})", object.text, index.text), (**element).clone()))
            }
            other => Err(format!("cannot index {other:?}")),
        }
    }

    /// Whether evaluating `expression` changes something: an increment or
    /// decrement, an assignment, or a call to one of the program's own
    /// functions (intrinsics have no side effects). Such an expression cannot
    /// be written twice where HLSL evaluates it once.
    fn has_side_effect(&self, expression: &Expression) -> bool {
        match expression {
            Expression::Number(_) | Expression::Name(_) => false,
            Expression::Unary(mark, inner) => matches!(&**mark, "++" | "--") || self.has_side_effect(inner),
            Expression::Postfix(..) | Expression::Assign(..) => true,
            Expression::Call(name, arguments) => {
                self.program.functions.iter().any(|function| *function.name == **name)
                    || arguments.iter().any(|argument| self.has_side_effect(argument))
            }
            Expression::Binary(_, left, right) | Expression::Comma(left, right) | Expression::Index(left, right) => {
                self.has_side_effect(left) || self.has_side_effect(right)
            }
            Expression::Ternary(condition, first, second) => {
                self.has_side_effect(condition) || self.has_side_effect(first) || self.has_side_effect(second)
            }
            Expression::Cast(_, inner) | Expression::Member(inner, _) => self.has_side_effect(inner),
            Expression::Construct(_, parts) | Expression::List(parts) => {
                parts.iter().any(|part| self.has_side_effect(part))
            }
            Expression::Method(object, _, arguments) => {
                self.has_side_effect(object) || arguments.iter().any(|argument| self.has_side_effect(argument))
            }
        }
    }

    fn call(&mut self, name: &str, arguments: &[Expression]) -> Result<Code, String> {
        let mut values = Vec::with_capacity(arguments.len());
        for argument in arguments {
            values.push(self.expression(argument)?);
        }
        let types: Vec<_> = values.iter().map(|value| value.ty.clone()).collect();
        let Some(index) = self.overload(name, &types)? else {
            return self.intrinsic(name, values);
        };
        let symbol = self.function(index)?;
        let program = self.program;
        let function = &program.functions[index];
        let mut passed = Vec::with_capacity(function.parameters.len());
        for (at, parameter) in function.parameters.iter().enumerate() {
            let ty = self.resolved(&parameter.variable)?;
            let Some(value) = values.get(at).cloned() else {
                let init = parameter.variable.init.as_ref().ok_or("missing argument")?;
                let value = self.convert_init(init, &ty)?;
                passed.push(value.text);
                continue;
            };
            if ty == Type::Sampler {
                continue;
            }
            let wgpu = self.backend == Backend::Wgpu450;
            if wgpu && parameter.direction == Direction::In && texture_kind(&ty).is_ok() {
                // A texture the callee never reads is not passed (`function_text_of`).
                if !self.wgpu.kept.get(&index).and_then(|kept| kept.get(at)).copied().unwrap_or(true) {
                    continue;
                }
                let texture = self.convert(value, &ty)?.text;
                let sampler = self.sampler_of(&texture)?.to_owned();
                self.wgpu.sampled.insert(texture.clone());
                match self.lod_bias_of(&texture) {
                    Some(bias) => passed.push(format!("{texture}, {sampler}, {bias}")),
                    None => passed.push(format!("{texture}, {sampler}")),
                }
            } else if parameter.direction == Direction::In {
                passed.push(self.convert(value, &ty)?.text);
            } else if refuse_row_write(&value).is_err() {
                return Err("a whole row of a nested array passed as an out argument".to_owned());
            } else if value.ty == ty && (!wgpu || is_plain_variable(&value.text)) {
                passed.push(value.text);
            } else {
                // `out` through a different shape needs somewhere to land, and
                // the argument is then written twice: read into the temporary
                // and written back from it. HLSL evaluates it once.
                if arguments.get(at).is_some_and(|argument| self.has_side_effect(argument)) {
                    return Err(format!("side effect in an {} argument", if parameter.direction == Direction::InOut { "inout" } else { "out" }));
                }
                let temporary = self.temporary();
                let mut line = format!("{};\n", declaration(&ty, &temporary));
                if parameter.direction == Direction::InOut {
                    let held = self.convert(value.clone(), &ty)?;
                    let _ = writeln!(line, "{temporary} = {};", held.text);
                }
                self.before.push(line);
                let back = self.convert(Code::new(temporary.clone(), ty.clone()), &value.ty)?;
                self.after.push(format!("{} = {};\n", value.text, back.text));
                passed.push(temporary);
            }
        }
        Ok(Code::new(format!("{symbol}({})", passed.join(", ")), function.returns.clone()))
    }

    /// Every argument in the widest shape all share, as floats unless given.
    fn unified(&mut self, values: Vec<Code>, scalar: Option<Scalar>) -> Result<(Vec<String>, Type), String> {
        let mut size = None;
        let mut kind = scalar;
        for value in &values {
            if let Type::Vector(_, length) = value.ty {
                size = Some(size.map_or(length, |size: usize| size.min(length)));
            }
            let element = scalar_of(&value.ty).ok_or_else(|| format!("{:?} is not numeric", value.ty))?;
            if scalar.is_none() {
                kind = Some(kind.map_or(element, |kind| wider(kind, element)));
            }
        }
        let kind = kind.ok_or("an intrinsic takes arguments")?;
        let kind = if kind == Scalar::Bool { Scalar::Int } else { kind };
        let ty = match (size, values.iter().find(|value| matches!(value.ty, Type::Matrix(..)))) {
            (_, Some(matrix)) => with_scalar(&matrix.ty, kind),
            (Some(size), None) => Type::Vector(kind, size),
            (None, None) => Type::Scalar(kind),
        };
        let mut texts = Vec::with_capacity(values.len());
        for value in values {
            texts.push(self.convert(value, &ty)?.text);
        }
        Ok((texts, ty))
    }

    fn intrinsic(&mut self, name: &str, mut values: Vec<Code>) -> Result<Code, String> {
        // Every arm below reads its arguments by position; checked once here,
        // `saturate()` or `lerp(a, t)` in kit source is an error, not a panic.
        if let Some(wanted) = intrinsic_arity(name)
            && values.len() != wanted
        {
            return Err(format!("{name} takes {wanted} argument(s), given {}", values.len()));
        }
        let float = Some(Scalar::Float);
        let single = Type::Scalar(Scalar::Float);
        let bool_type = Type::Scalar(Scalar::Bool);
        let renamed = match name {
            "frac" => Some("fract"),
            "ddx" | "ddx_fine" | "ddx_coarse" => Some("dFdx"),
            "ddy" | "ddy_fine" | "ddy_coarse" => Some("dFdy"),
            "abs" | "sign" | "sin" | "cos" | "tan" | "asin" | "acos" | "atan" | "sinh" | "cosh" | "tanh"
            | "exp" | "exp2" | "log" | "log2" | "sqrt" | "floor" | "ceil" | "trunc" | "fwidth"
            | "radians" | "degrees" | "normalize" => Some(name),
            // HLSL rounds a half to the even neighbour; GLSL's `round` leaves
            // that direction to the driver, `roundEven` does not.
            "round" => Some("roundEven"),
            _ => None,
        };
        if let Some(glsl) = renamed {
            let keeps_kind = matches!(name, "abs" | "sign");
            let (texts, ty) = self.unified(values, if keeps_kind { None } else { float })?;
            return Ok(Code::new(format!("{glsl}({})", texts[0]), ty));
        }
        match name {
            // The low half of each word, as a half float. GL 4.1 has no
            // `unpackHalf2x16`.
            "f16tof32" => {
                let (texts, ty) = self.unified(values, Some(Scalar::Uint))?;
                let ty = with_scalar(&ty, Scalar::Float);
                Ok(Code::new(format!("hlsl_f16tof32({})", texts[0]), ty))
            }
            "saturate" => {
                let (texts, ty) = self.unified(values, float)?;
                Ok(Code::new(format!("clamp({}, 0.0, 1.0)", texts[0]), ty))
            }
            "lerp" => {
                // A vector weight widens scalar ends to its shape, as HLSL
                // promotes all three; a scalar weight stays scalar, which
                // GLSL's `mix` takes against vector ends.
                if matches!(values[2].ty, Type::Scalar(_)) {
                    let t = values.pop().ok_or("lerp takes three")?;
                    let (texts, ty) = self.unified(values, float)?;
                    let t = self.convert(t, &single)?;
                    return Ok(Code::new(format!("mix({}, {}, {})", texts[0], texts[1], t.text), ty));
                }
                let (texts, ty) = self.unified(values, float)?;
                Ok(Code::new(format!("mix({}, {}, {})", texts[0], texts[1], texts[2]), ty))
            }
            // HLSL's `ldexp` takes a float exponent and returns x * 2^e;
            // GLSL's wants an integer one, so the product is spelled out.
            "ldexp" => {
                let (texts, ty) = self.unified(values, float)?;
                Ok(Code::new(format!("({} * exp2({}))", texts[0], texts[1]), ty))
            }
            "min" | "max" | "clamp" | "step" | "smoothstep" | "pow" | "atan2" | "fmod" | "reflect"
            | "distance" => {
                let integers = matches!(name, "min" | "max" | "clamp");
                let (texts, ty) = self.unified(values, if integers { None } else { float })?;
                let glsl = match name {
                    "atan2" => "atan",
                    "fmod" => "hlsl_fmod",
                    other => other,
                };
                let ty = if name == "distance" { single } else { ty };
                Ok(Code::new(format!("{glsl}({})", texts.join(", ")), ty))
            }
            "dot" => {
                let (texts, ty) = self.unified(values, None)?;
                let result = Type::Scalar(scalar_of(&ty).unwrap_or(Scalar::Float));
                if matches!(ty, Type::Scalar(_)) {
                    return Ok(Code::new(format!("({} * {})", texts[0], texts[1]), result));
                }
                if result != single {
                    let wide = with_scalar(&ty, Scalar::Float);
                    let (a, b) = (
                        format!("{}({})", glsl_base(&wide), texts[0]),
                        format!("{}({})", glsl_base(&wide), texts[1]),
                    );
                    return Ok(Code::new(format!("dot({a}, {b})"), single));
                }
                Ok(Code::new(format!("dot({}, {})", texts[0], texts[1]), result))
            }
            "cross" => {
                let vector = Type::Vector(Scalar::Float, 3);
                let right = values.pop().ok_or("cross takes two")?;
                let left = values.pop().ok_or("cross takes two")?;
                let (left, right) = (self.convert(left, &vector)?, self.convert(right, &vector)?);
                Ok(Code::new(format!("cross({}, {})", left.text, right.text), vector))
            }
            "length" => {
                let (texts, ty) = self.unified(values, float)?;
                let text = match ty {
                    Type::Scalar(_) => format!("abs({})", texts[0]),
                    _ => format!("length({})", texts[0]),
                };
                Ok(Code::new(text, single))
            }
            "rcp" => {
                let (texts, ty) = self.unified(values, float)?;
                Ok(Code::new(format!("(1.0 / {})", texts[0]), ty))
            }
            "rsqrt" => {
                let (texts, ty) = self.unified(values, float)?;
                Ok(Code::new(format!("(1.0 / sqrt({}))", texts[0]), ty))
            }
            "log10" => {
                let (texts, ty) = self.unified(values, float)?;
                Ok(Code::new(format!("(log({}) / 2.302585093)", texts[0]), ty))
            }
            "mad" => {
                let (texts, ty) = self.unified(values, float)?;
                Ok(Code::new(format!("({} * {} + {})", texts[0], texts[1], texts[2]), ty))
            }
            "mul" => self.multiply(values),
            "transpose" => {
                let value = values.pop().ok_or("transpose takes one")?;
                let Type::Matrix(scalar, rows, columns) = value.ty else {
                    return Err("transpose of a non-matrix".to_owned());
                };
                Ok(Code::new(format!("transpose({})", value.text), Type::Matrix(scalar, columns, rows)))
            }
            "determinant" => {
                let value = values.pop().ok_or("determinant takes one")?;
                Ok(Code::new(format!("determinant({})", value.text), single))
            }
            "all" | "any" => {
                let value = values.pop().ok_or("all takes one")?;
                let value = self.truth_of(value)?;
                Ok(match value.ty {
                    Type::Vector(..) => Code::new(format!("{name}({})", value.text), bool_type),
                    _ => value,
                })
            }
            "isnan" | "isinf" => {
                let (texts, ty) = self.unified(values, float)?;
                let ty = with_scalar(&ty, Scalar::Bool);
                Ok(Code::new(format!("{name}({})", texts[0]), ty))
            }
            "clip" => {
                let (texts, _) = self.unified(values, float)?;
                Ok(Code::new(format!("hlsl_clip({})", texts[0]), Type::Void))
            }
            "sincos" => {
                let [angle, sine, cosine]: [Code; 3] =
                    values.try_into().map_err(|_| "sincos takes three")?;
                let ty = sine.ty.clone();
                let angle = self.convert(angle, &ty)?;
                Ok(Code::new(
                    format!(
                        "(({} = sin({})), ({} = cos({})))",
                        sine.text, angle.text, cosine.text, angle.text
                    ),
                    Type::Void,
                ))
            }
            "modf" => {
                let [value, out]: [Code; 2] = values.try_into().map_err(|_| "takes two")?;
                let ty = value.ty.clone();
                if self.backend == Backend::Wgpu450 {
                    // naga's GLSL front end has no `modf`: HLSL's integer part
                    // is `trunc`, its fraction the rest (same sign as the
                    // value). The value lands in a temporary, evaluated once.
                    let temporary = self.temporary();
                    self.before.push(format!("{} = {};\n", declaration(&ty, &temporary), value.text));
                    // An `out int` takes the whole part converted to its type.
                    let whole = self.convert(Code::new(format!("trunc({temporary})"), ty.clone()), &out.ty)?;
                    let text = format!("(({} = {}), ({temporary} - trunc({temporary})))", out.text, whole.text);
                    return Ok(Code::new(text, ty));
                }
                let text = format!("{name}({}, {})", value.text, out.text);
                Ok(Code::new(text, ty))
            }
            "frexp" => {
                // GLSL's exponent is an `out` integer of the value's shape,
                // where HLSL's is a float: it lands in a temporary and is
                // written back converted, as `call` does for shape-changing
                // outs.
                // The argument is written once, after the call, so it is
                // still evaluated once.
                let [value, out]: [Code; 2] = values.try_into().map_err(|_| "frexp takes two")?;
                let ty = with_scalar(&value.ty, Scalar::Float);
                let value = self.convert(value, &ty)?;
                let exponent_type = with_scalar(&ty, Scalar::Int);
                let temporary = self.temporary();
                self.before.push(format!("{};\n", declaration(&exponent_type, &temporary)));
                let back = self.convert(Code::new(temporary.clone(), exponent_type), &out.ty)?;
                self.after.push(format!("{} = {};\n", out.text, back.text));
                Ok(Code::new(format!("frexp({}, {temporary})", value.text), ty))
            }
            "asfloat" => {
                let value = values.pop().ok_or("asfloat takes one")?;
                let ty = with_scalar(&value.ty, Scalar::Float);
                Ok(Code::new(
                    match scalar_of(&value.ty) {
                        Some(Scalar::Uint) => format!("uintBitsToFloat({})", value.text),
                        Some(Scalar::Int) => format!("intBitsToFloat({})", value.text),
                        _ => value.text,
                    },
                    ty,
                ))
            }
            "asuint" | "asint" => {
                let value = values.pop().ok_or("takes one")?;
                let unsigned = name == "asuint";
                let scalar = if unsigned { Scalar::Uint } else { Scalar::Int };
                let ty = with_scalar(&value.ty, scalar);
                // Only a float needs its bits reinterpreted; the other
                // integer kind keeps its bits through a plain constructor.
                match scalar_of(&value.ty) {
                    Some(from) if from == scalar => Ok(Code::new(value.text, ty)),
                    Some(Scalar::Int | Scalar::Uint) => {
                        Ok(Code::new(format!("{}({})", glsl_base(&ty), value.text), ty))
                    }
                    _ => {
                        let value = self.convert(value, &with_scalar(&ty, Scalar::Float))?;
                        let glsl = if unsigned { "floatBitsToUint" } else { "floatBitsToInt" };
                        Ok(Code::new(format!("{glsl}({})", value.text), ty))
                    }
                }
            }
            "tex2D" | "tex3D" | "texCUBE" => {
                let (texture, coordinate) = two(values)?;
                let kind = texture_kind(&texture.ty)?;
                let coordinate = self.coordinate(coordinate, kind)?;
                if self.backend == Backend::Wgpu450 {
                    self.wgpu.sampled.insert(texture.text.clone());
                }
                let bias = self.sample_bias_of(&texture.text, kind);
                let texture = self.sampled(&texture.text, kind)?;
                Ok(Code::new(match bias {
                    Some(bias) => format!("texture({texture}, {}, {bias})", coordinate.text),
                    None => format!("texture({texture}, {})", coordinate.text),
                }, vec4()))
            }
            other => Err(format!("unknown function {other}")),
        }
    }

    fn multiply(&mut self, mut values: Vec<Code>) -> Result<Code, String> {
        let right = values.pop().ok_or("mul takes two")?;
        let left = values.pop().ok_or("mul takes two")?;
        match (&left.ty, &right.ty) {
            (Type::Scalar(_), _) | (_, Type::Scalar(_)) => self.binary("*", left, right),
            (Type::Matrix(scalar, rows, columns), Type::Vector(..)) => {
                let (scalar, rows, columns) = (*scalar, *rows, *columns);
                let right = self.convert(right, &Type::Vector(scalar, columns))?;
                let text = format!("({} * {})", right.text, left.text);
                Ok(Code::new(text, Type::Vector(scalar, rows)))
            }
            (Type::Vector(..), Type::Matrix(scalar, rows, columns)) => {
                let (scalar, rows, columns) = (*scalar, *rows, *columns);
                let left = self.convert(left, &Type::Vector(scalar, rows))?;
                let text = format!("({} * {})", right.text, left.text);
                Ok(Code::new(text, Type::Vector(scalar, columns)))
            }
            (Type::Matrix(scalar, rows, _), Type::Matrix(_, _, columns)) => {
                let ty = Type::Matrix(*scalar, *rows, *columns);
                Ok(Code::new(format!("({} * {})", right.text, left.text), ty))
            }
            (Type::Vector(..), Type::Vector(..)) => self.intrinsic("dot", vec![left, right]),
            (a, b) => Err(format!("mul of {a:?} and {b:?}")),
        }
    }

    /// The function that reads element `i` of a `StructuredBuffer` of
    /// `element`: its fields' words in order, packed as D3D packs a structured
    /// buffer (4-byte aligned, no padding to 16).
    ///
    /// The buffer is the loader's parameter and the loader is named for the
    /// element type, not the buffer: a buffer reached through a function's
    /// parameter is not in scope in a global function, and two parameters
    /// sharing a name could hold different element types.
    /// The wgpu form of [`Self::structured_loader`]: a storage buffer cannot
    /// be a parameter, so the loader reads one buffer and is named for it.
    fn storage_loader(&mut self, element: &Type, buffer: &str) -> Result<String, String> {
        let base = glsl_base(element);
        let name = format!("hlsl_load_{base}_{buffer}");
        if self.loaders.contains(&name) {
            return Ok(name);
        }
        let mut body = String::new();
        let mut word = 0usize;
        self.load_fields(buffer, element, "r", &mut word, &mut body)?;
        let text = format!("{base} {name}(int i) {{\n    {base} r;\n    int w = i * {word};\n{body}    return r;\n}}\n");
        self.function_text.push(text);
        self.loaders.insert(name.clone());
        Ok(name)
    }

    fn structured_loader(&mut self, element: &Type) -> Result<String, String> {
        let base = glsl_base(element);
        let name = format!("hlsl_load_{base}");
        if self.loaders.contains(&name) {
            return Ok(name);
        }
        let mut body = String::new();
        let mut word = 0usize;
        self.load_fields("hlsl_buffer", element, "r", &mut word, &mut body)?;
        let text = format!(
            "{base} {name}(usamplerBuffer hlsl_buffer, int i) {{\n    {base} r;\n    int w = i * {word};\n{body}    return r;\n}}\n"
        );
        self.function_text.push(text);
        self.loaders.insert(name.clone());
        Ok(name)
    }

    fn load_fields(&mut self, buffer: &str, ty: &Type, place: &str, word: &mut usize, body: &mut String) -> Result<(), String> {
        let wgpu = self.backend == Backend::Wgpu450;
        let fetch = |at: usize| if wgpu { format!("{buffer}[w + {at}]") } else { format!("texelFetch({buffer}, w + {at}).r") };
        match ty {
            Type::Named(name) => {
                for field in self.struct_fields(name)? {
                    let field_ty = self.resolved(field)?;
                    let place = format!("{place}.{}", field_name(&field.name));
                    self.load_fields(buffer, &field_ty, &place, word, body)?;
                }
                Ok(())
            }
            Type::Scalar(scalar) | Type::Vector(scalar, _) => {
                let count = component_count(ty);
                let words: Vec<String> = (*word..*word + count).map(fetch).collect();
                *word += count;
                let raw = if count == 1 { words[0].clone() } else { format!("uvec{count}({})", words.join(", ")) };
                let value = match scalar {
                    Scalar::Float => format!("uintBitsToFloat({raw})"),
                    Scalar::Uint => raw,
                    Scalar::Int | Scalar::Bool => format!("{}({raw})", glsl_base(ty)),
                };
                let _ = writeln!(body, "    {place} = {value};");
                Ok(())
            }
            other => Err(format!("a structured buffer of {other:?}")),
        }
    }

    /// A `ByteAddressBuffer`'s `Load` to `Load4`: that many words from a byte
    /// address, which the buffer texture holds a word to a texel.
    fn load_words(&mut self, buffer: &str, name: &str, values: Vec<Code>) -> Result<Code, String> {
        let count = match name {
            "Load" => 1,
            "Load2" => 2,
            "Load3" => 3,
            "Load4" => 4,
            other => return Err(format!("{other} of a ByteAddressBuffer")),
        };
        let [address] = <[Code; 1]>::try_from(values).map_err(|_| format!("{name} takes one address"))?;
        let address = self.convert(address, &Type::Scalar(Scalar::Int))?;
        let wgpu = self.backend == Backend::Wgpu450;
        let word = |index: usize| {
            if wgpu {
                format!("{buffer}[({}) / 4 + {index}]", address.text)
            } else {
                format!("texelFetch({buffer}, ({}) / 4 + {index}).r", address.text)
            }
        };
        if count == 1 {
            return Ok(Code::new(word(0), Type::Scalar(Scalar::Uint)));
        }
        let words: Vec<String> = (0..count).map(word).collect();
        Ok(Code::new(format!("uvec{count}({})", words.join(", ")), Type::Vector(Scalar::Uint, count)))
    }

    fn coordinate(&mut self, value: Code, kind: TextureKind) -> Result<Code, String> {
        match kind {
            TextureKind::Line => self.convert(value, &Type::Scalar(Scalar::Float)),
            TextureKind::Flat => self.convert(value, &Type::Vector(Scalar::Float, 2)),
            TextureKind::FlatArray if self.backend == Backend::Wgpu450 => {
                let value = self.convert(value, &Type::Vector(Scalar::Float, 3))?;
                Ok(Code::new(format!("hlsl_layer({})", value.text), value.ty))
            }
            _ => self.convert(value, &Type::Vector(Scalar::Float, 3)),
        }
    }

    fn method(&mut self, object: Code, name: &str, arguments: &[Expression]) -> Result<Code, String> {
        let kind = texture_kind(&object.ty)?;
        let mut values = Vec::with_capacity(arguments.len());
        for argument in arguments {
            values.push(self.expression(argument)?);
        }
        // The sampler object says nothing to GLSL: state lives on the texture.
        if matches!(values.first(), Some(Code { ty: Type::Sampler, .. })) {
            values.remove(0);
        }
        let texture = object.text;
        if kind == TextureKind::Bytes {
            return self.load_words(&texture, name, values);
        }
        if self.backend == Backend::Wgpu450 {
            self.wgpu.sampled.insert(texture.clone());
        }
        let mut parts = values.into_iter();
        let mut next = |what: &str| parts.next().ok_or_else(|| format!("{name} needs {what}"));
        match name {
            "Sample" | "SampleBias" | "SampleLevel" | "SampleGrad" => {
                let coordinate = next("a coordinate")?;
                let coordinate = self.coordinate(coordinate, kind)?;
                let mut rest: Vec<Code> = parts.collect();
                let count = match name {
                    "Sample" => 0,
                    "SampleGrad" => 2,
                    _ => 1,
                };
                let offset = (rest.len() > count).then(|| rest.remove(count));
                let offset = offset
                    .map(|offset| {
                        let wanted = texel_offset_type(kind).ok_or_else(|| format!("{name} with an offset on a {kind:?} texture"))?;
                        self.convert(offset, &wanted)
                    })
                    .transpose()?;
                let mut inputs = vec![self.sampled(&texture, kind)?, coordinate.text];
                for extra in rest {
                    // A gradient spans the texel space, not the coordinate: a
                    // layered texture's layer takes none.
                    let wanted = if name == "SampleGrad" { gradient_type(kind) } else { Type::Scalar(Scalar::Float) };
                    inputs.push(self.convert(extra, &wanted)?.text);
                }
                // The sampler's LOD bias ([`TranslateOptions::lod_bias`]).
                let mut biased = name == "SampleBias";
                if let Some(bias) = self.sample_bias_of(&texture, kind) {
                    match name {
                        "Sample" => {
                            inputs.push(bias);
                            biased = true;
                        }
                        "SampleBias" => {
                            if let Some(own) = inputs.last_mut() {
                                *own = format!("({own} + {bias})");
                            }
                        }
                        "SampleGrad" => {
                            for gradient in inputs.iter_mut().skip(2) {
                                *gradient = format!("({gradient} * exp2({bias}))");
                            }
                        }
                        _ => {}
                    }
                }
                let base = match name {
                    "SampleLevel" => "textureLod",
                    "SampleGrad" => "textureGrad",
                    _ => "texture",
                };
                let text = match offset {
                    Some(offset) => {
                        // GLSL puts a bias after the offset.
                        let bias = biased.then(|| inputs.pop()).flatten();
                        inputs.push(offset.text);
                        inputs.extend(bias);
                        format!("{base}Offset({})", inputs.join(", "))
                    }
                    None => format!("{base}({})", inputs.join(", ")),
                };
                Ok(Code::new(text, vec4()))
            }
            "Load" => {
                let location = next("a location")?;
                let offset = parts.next();
                let (position, level) = match kind {
                    TextureKind::Line => (1, 1),
                    TextureKind::Flat => (2, 2),
                    _ => (3, 3),
                };
                let whole = Type::Vector(Scalar::Int, position + 1);
                let location = self.convert(location, &whole)?;
                let swizzle = swizzle(0..position)?;
                let offset_type = if position == 1 { Type::Scalar(Scalar::Int) } else { Type::Vector(Scalar::Int, position) };
                let (held, lod) = (location.text, self::swizzle(level..level + 1)?);
                let mut text = format!("{held}.{swizzle}");
                if let Some(offset) = offset {
                    let offset = self.convert(offset, &offset_type)?;
                    text = format!("({text} + {})", offset.text);
                }
                Ok(Code::new(format!("texelFetch({texture}, {text}, {held}.{lod})"), vec4()))
            }
            "SampleCmp" | "SampleCmpLevelZero" => {
                let coordinate = next("a coordinate")?;
                let compare = next("a reference")?;
                let coordinate = self.coordinate(coordinate, kind)?;
                let compare = self.convert(compare, &Type::Scalar(Scalar::Float))?;
                let sampled = self.sampled(&texture, kind)?;
                let text = format!(
                    "(({} <= texture({sampled}, {}).r) ? 1.0 : 0.0)",
                    compare.text, coordinate.text
                );
                Ok(Code::new(text, Type::Scalar(Scalar::Float)))
            }
            "Gather" | "GatherRed" | "GatherGreen" | "GatherBlue" | "GatherAlpha" => {
                let coordinate = next("a coordinate")?;
                let coordinate = self.coordinate(coordinate, kind)?;
                let component = match name {
                    "GatherGreen" => 1,
                    "GatherBlue" => 2,
                    "GatherAlpha" => 3,
                    _ => 0,
                };
                let offset = parts.next().map(|offset| self.convert(offset, &Type::Vector(Scalar::Int, 2))).transpose()?;
                if self.backend == Backend::Wgpu450 {
                    let size = self.temporary();
                    let corner = self.temporary();
                    self.before.push(format!("ivec2 {size} = textureSize({texture}, 0);\n"));
                    let shift = offset.as_ref().map_or(String::new(), |offset| format!(" + {}", offset.text));
                    self.before.push(format!("ivec2 {corner} = ivec2(floor({}.xy * vec2({size}) - 0.5)){shift};\n", coordinate.text));
                    let at = |dx: i32, dy: i32| format!("texelFetch({texture}, clamp({corner} + ivec2({dx}, {dy}), ivec2(0), {size} - 1), 0)[{component}]");
                    return Ok(Code::new(format!("vec4({}, {}, {}, {})", at(0, 1), at(1, 1), at(1, 0), at(0, 0)), vec4()));
                }
                let sampled = self.sampled(&texture, kind)?;
                let text = match offset {
                    Some(offset) => format!("textureGatherOffset({sampled}, {}, {}, {component})", coordinate.text, offset.text),
                    None => format!("textureGather({sampled}, {}, {component})", coordinate.text),
                };
                Ok(Code::new(text, vec4()))
            }
            "GetDimensions" => {
                let rest: Vec<Code> = parts.collect();
                // `(width[, height[, depth or elements]])`, or the same sizes
                // between a mip and a level count, as many as the kind has.
                let axes = size_axes(kind);
                // HLSL's mip is a uint; `textureSize` takes an int and GLSL
                // converts neither way on its own.
                let (level, sizes, levels) = if rest.len() == axes + 2 {
                    let level = self.convert(rest[0].clone(), &Type::Scalar(Scalar::Int))?.text;
                    (level, &rest[1..=axes], rest.get(axes + 1))
                } else if rest.len() == axes {
                    ("0".to_owned(), &rest[..], None)
                } else {
                    return Err(format!(
                        "GetDimensions of a {kind:?} texture takes {axes} sizes, or a mip, {axes} sizes and a level count"
                    ));
                };
                let component = |axis: usize| if axes == 1 { String::new() } else { format!(".{}", &"xyz"[axis..=axis]) };
                let mut writes = Vec::new();
                for (axis, size) in sizes.iter().enumerate() {
                    let read = Code::new(
                        format!("textureSize({texture}, {level}){}", component(axis)),
                        Type::Scalar(Scalar::Int),
                    );
                    let read = self.convert(read, &size.ty)?;
                    writes.push(format!("({} = {})", size.text, read.text));
                }
                if let Some(levels) = levels {
                    // GLSL 4.10 has no `textureQueryLevels`. The count is the
                    // full chain below the base size (a layered texture's
                    // layers aside), which is what a texture whose mips were
                    // generated holds; leaving it unwritten left garbage.
                    let extent = match kind {
                        TextureKind::Line => format!("textureSize({texture}, 0)"),
                        TextureKind::Volume => {
                            format!("max(max(textureSize({texture}, 0).x, textureSize({texture}, 0).y), textureSize({texture}, 0).z)")
                        }
                        _ => format!("max(textureSize({texture}, 0).x, textureSize({texture}, 0).y)"),
                    };
                    let count = Code::new(format!("(1 + int(floor(log2(float({extent})))))"), Type::Scalar(Scalar::Int));
                    let count = self.convert(count, &levels.ty)?;
                    writes.push(format!("({} = {})", levels.text, count.text));
                }
                Ok(Code::new(format!("({})", writes.join(", ")), Type::Void))
            }
            other => Err(format!("unknown texture method {other}")),
        }
    }

    /// A declared semantic in its canonical spelling, and whether it
    /// carried `_centroid`, which only the wgpu back end reads apart (the
    /// OpenGL dump must stay as it is, so OpenGL keeps the suffix in the
    /// name).
    fn semantic_of(&self, semantic: &str) -> (String, bool) {
        let upper = semantic.to_ascii_uppercase();
        if self.backend != Backend::Wgpu450 {
            return (canonical_semantic(&upper), false);
        }
        let (base, centroid) = split_centroid(&upper);
        (canonical_semantic(base), centroid)
    }

    /// A varying's fixed location, recorded in the interface once.
    fn varying(&mut self, semantic: &str, ty: &Type, qualifier: &str) -> Result<u32, String> {
        let location = varying_location(semantic).ok_or_else(|| format!("no wgpu varying location for {semantic}"))?;
        if !self.wgpu.varyings.iter().any(|known| known.semantic == semantic) {
            let interpolation = match qualifier.trim() {
                "flat" => shader_interface::Interpolation::Flat,
                "noperspective" => shader_interface::Interpolation::NoPerspective,
                "centroid" => shader_interface::Interpolation::Centroid,
                _ => shader_interface::Interpolation::Smooth,
            };
            self.wgpu.varyings.push(Varying { semantic: semantic.to_owned(), location, ty: interface_value(ty)?, interpolation });
        }
        Ok(location)
    }

    /// The semantic a member of a struct value takes from the value's own
    /// (`s_vmf_sample_data vmf : TEXCOORD6`, Halo 4's per-vertex lighting
    /// interpolator): HLSL numbers the members that declare none from it,
    /// each taking as many indices as it has values (`float4
    /// coefficients[4]` is `TEXCOORD6`..`TEXCOORD9`). `offset` counts the
    /// indices taken so far. Without it the members wire to nothing and the
    /// pixel stage reads zeros (F18: every per-vertex lit surface black).
    /// The wgpu back end only; the OpenGL dump keeps its output.
    fn inherited_semantic(&mut self, slot: Slot<'_>, field: &Variable, ty: &Type, offset: &mut usize) -> Result<Option<String>, String> {
        let Some(semantic) = slot.semantic.filter(|_| self.backend == Backend::Wgpu450 && field.semantic.is_none()) else {
            return Ok(None);
        };
        let numbered = semantic_at(semantic, *offset);
        *offset += self.semantic_slots(ty)?;
        Ok(Some(numbered))
    }

    /// An array with a semantic, wgpu only: each element takes the next
    /// semantic index (`float4 t[2] : TEXCOORD0` is `TEXCOORD0`,
    /// `TEXCOORD1`), as HLSL numbers it. Its element type and length.
    fn numbered_array<'t>(&self, ty: &'t Type, semantic: &str) -> Option<(&'t Type, usize)> {
        let upper = semantic.to_ascii_uppercase();
        match ty {
            Type::Array(element, Some(length)) if self.backend == Backend::Wgpu450 && !upper.starts_with("SV_") => Some((&**element, *length)),
            _ => None,
        }
    }

    /// How many semantic indices a value of `ty` takes: one a scalar or
    /// vector, its elements' an array, its members' a struct.
    fn semantic_slots(&mut self, ty: &Type) -> Result<usize, String> {
        Ok(match ty {
            Type::Named(name) => {
                let mut total = 0;
                for field in self.struct_fields(name)? {
                    let ty = self.resolved(field)?;
                    total += self.semantic_slots(&ty)?;
                }
                total
            }
            Type::Array(element, Some(length)) => length * self.semantic_slots(element)?,
            Type::Array(_, None) => return Err("an unsized array has no semantic indices".to_owned()),
            _ => 1,
        })
    }

    fn main_function(
        &mut self,
        function: &Function,
        symbol: &str,
        arguments: &[Expression],
    ) -> Result<(Vec<Interface>, String), String> {
        let mut header = String::new();
        let mut body = String::from("    hlsl_init_globals();\n");
        let mut attributes = Vec::new();
        let mut call = Vec::new();
        let mut after = String::new();
        let binds = !arguments.is_empty();
        let mut arguments = arguments.iter();
        // The entry as written, to tell which of its inputs it reads.
        let entry_text = self
            .function_text
            .iter()
            .find(|text| text.contains(&format!(" {symbol}(")))
            .cloned()
            .unwrap_or_default();
        for (at, parameter) in function.parameters.iter().enumerate() {
            let ty = self.resolved(&parameter.variable)?;
            let local = format!("hlsl_p{at}");
            // An input the entry never assigns reads as zero on wgpu, as
            // naga starts locals; said here rather than left to naga
            // (3-wgpu-proof.md section 1.3, b5: 138 Halo 4 stages).
            let zero = if self.backend == Backend::Wgpu450 && !(binds && parameter.uniform) {
                self.zero(&ty).ok()
            } else {
                None
            };
            match zero {
                Some(zero) => { let _ = writeln!(body, "    {} = {zero};", declaration(&ty, &local)); }
                None => { let _ = writeln!(body, "    {};", declaration(&ty, &local)); }
            }
            call.push(local.clone());
            if binds && parameter.uniform {
                let argument = arguments.next().ok_or_else(|| format!("{symbol}: no argument for {}", parameter.variable.name))?;
                let value = self.convert_init(argument, &ty)?;
                let _ = writeln!(body, "    {local} = {};", value.text);
                continue;
            }
            if parameter.direction != Direction::In {
                self.wire_output(&ty, Slot::of(&parameter.variable), &local, &mut header, &mut after)?;
            }
            // A vertex input the entry never reads is no attribute: Halo 2's
            // asm-converted shaders declare every input of the vertex they
            // were written for, past the 16 a stage can have.
            let unread = self.stage == Stage::Vertex
                && parameter.direction == Direction::In
                && identifier_count(&entry_text, &format!("l_{}", parameter.variable.name)) <= 1;
            if parameter.direction != Direction::Out && !unread {
                self.wire_input(
                    &ty,
                    Slot::of(&parameter.variable),
                    &local,
                    &mut header,
                    &mut body,
                    &mut attributes,
                )?;
            }
        }
        if arguments.next().is_some() {
            return Err(format!("{symbol}: more arguments than uniform parameters"));
        }
        let call = format!("{symbol}({})", call.join(", "));
        if function.returns == Type::Void {
            let _ = writeln!(body, "    {call};");
        } else {
            let _ = writeln!(body, "    {} = {call};", declaration(&function.returns, "hlsl_result"));
            let slot = Slot { semantic: function.semantic.as_deref(), interpolation: None };
            self.wire_output(&function.returns, slot, "hlsl_result", &mut header, &mut after)?;
        }
        body.push_str(&after);
        Ok((attributes, format!("{header}void main() {{\n{body}}}\n")))
    }

    fn wire_input(
        &mut self,
        ty: &Type,
        slot: Slot<'_>,
        target: &str,
        header: &mut String,
        body: &mut String,
        attributes: &mut Vec<Interface>,
    ) -> Result<(), String> {
        if let Type::Named(name) = ty {
            let fields = self.struct_fields(name)?;
            let mut offset = 0;
            for field in fields {
                let ty = self.resolved(field)?;
                let place = format!("{target}.{}", field_name(&field.name));
                let inherited = self.inherited_semantic(slot, field, &ty, &mut offset)?;
                let field_slot = inherited.as_deref().map_or_else(|| Slot::of(field), |semantic| Slot { semantic: Some(semantic), interpolation: field.interpolation.or(slot.interpolation) });
                self.wire_input(&ty, field_slot, &place, header, body, attributes)?;
            }
            return Ok(());
        }
        let Some(semantic) = slot.semantic else {
            return Ok(());
        };
        if let Some((element, length)) = self.numbered_array(ty, semantic) {
            let step = self.semantic_slots(element)?;
            for k in 0..length {
                let numbered = semantic_at(semantic, k * step);
                self.wire_input(element, Slot { semantic: Some(&numbered), interpolation: slot.interpolation }, &format!("{target}[{k}]"), header, body, attributes)?;
            }
            return Ok(());
        }
        refuse_array_interface(ty, semantic)?;
        let wgpu = self.backend == Backend::Wgpu450;
        let (upper, centroid) = self.semantic_of(semantic);
        if wgpu && self.stage == Stage::Pixel && upper.starts_with("SV_CLIPDISTANCE") {
            return Ok(());
        }
        let source = match (self.stage, upper.as_str()) {
            // D3D's position carries clip-space w, where GL's carries 1/w;
            // D3D9's VPOS is the pixel's corner, GL's the pixel's center.
            (Stage::Pixel, "SV_POSITION") => "vec4(gl_FragCoord.xyz, 1.0 / gl_FragCoord.w)".to_owned(),
            (Stage::Pixel, "VPOS0") => "floor(gl_FragCoord.xy)".to_owned(),
            (Stage::Pixel, "SV_ISFRONTFACE") => "gl_FrontFacing".to_owned(),
            // D3D9's VFACE is a sign: negative for a back face.
            (Stage::Pixel, "VFACE0") => "(gl_FrontFacing ? 1.0 : -1.0)".to_owned(),
            (Stage::Pixel, "SV_CLIPDISTANCE") => return Ok(()),
            // Vulkan's spelling, which naga reads; both indices are `uint`.
            (Stage::Vertex, "SV_VERTEXID") if wgpu => "int(gl_VertexIndex)".to_owned(),
            (Stage::Vertex, "SV_INSTANCEID") if wgpu => "int(gl_InstanceIndex)".to_owned(),
            (Stage::Vertex, "SV_VERTEXID") => "gl_VertexID".to_owned(),
            (Stage::Vertex, "SV_INSTANCEID") => "gl_InstanceID".to_owned(),
            (Stage::Vertex, _) => {
                // The preview's vertices are all floats, whatever HLSL calls
                // them, but for the integers a caller says it feeds.
                let glsl = format!("a_{upper}");
                let integer = matches!(scalar_of(ty), Some(Scalar::Int | Scalar::Uint))
                    && self
                        .integer_inputs
                        .iter()
                        .any(|name| canonical_semantic(&name.to_ascii_uppercase()) == upper);
                let attribute = if integer { ty.clone() } else { with_scalar(ty, Scalar::Float) };
                if wgpu {
                    let location =
                        attribute_location(&upper).ok_or_else(|| format!("no wgpu attribute location for {upper}"))?;
                    // A location two semantics share (`SHARED_ATTRIBUTES`) is
                    // never declared twice in one stage.
                    if let Some(other) = self.wgpu.attributes.iter().find(|other| other.location == location && other.semantic != upper) {
                        return Err(format!("{upper} and {} share wgpu attribute location {location}", other.semantic));
                    }
                    let _ = writeln!(header, "layout(location = {location}) in {} {glsl};", glsl_base(&attribute));
                    self.wgpu.attributes.push(Attribute { semantic: upper.clone(), location, ty: interface_value(&attribute)? });
                } else {
                    let _ = writeln!(header, "in {} {glsl};", glsl_base(&attribute));
                }
                attributes.push(Interface { semantic: upper.clone(), glsl: glsl.clone(), ty: attribute });
                if integer || attribute_is_float(ty) { glsl } else { format!("{}({glsl})", glsl_base(ty)) }
            }
            (Stage::Pixel, _) => {
                let glsl = varying_name(&upper);
                let interpolation = if centroid { Some(Interpolation::Centroid) } else { slot.interpolation };
                let qualifier = interpolation_qualifier(ty, interpolation);
                let line = if wgpu {
                    let location = self.varying(&upper, ty, qualifier)?;
                    format!("layout(location = {location}) {qualifier}in {} {glsl};\n", glsl_base(ty))
                } else {
                    format!("{qualifier}in {} {glsl};\n", glsl_base(ty))
                };
                if !header.contains(&line) {
                    header.push_str(&line);
                }
                glsl
            }
        };
        let source_type = match upper.as_str() {
            "SV_POSITION" => Type::Vector(Scalar::Float, 4),
            "VPOS0" => Type::Vector(Scalar::Float, 2),
            "SV_ISFRONTFACE" => Type::Scalar(Scalar::Bool),
            "VFACE0" => Type::Scalar(Scalar::Float),
            "SV_VERTEXID" | "SV_INSTANCEID" => Type::Scalar(Scalar::Int),
            _ => ty.clone(),
        };
        let value = self.convert(Code::new(source, source_type), ty)?;
        let _ = writeln!(body, "    {target} = {};", value.text);
        Ok(())
    }

    fn wire_output(
        &mut self,
        ty: &Type,
        slot: Slot<'_>,
        source: &str,
        header: &mut String,
        after: &mut String,
    ) -> Result<(), String> {
        if let Type::Named(name) = ty {
            let fields = self.struct_fields(name)?;
            let mut offset = 0;
            for field in fields {
                let ty = self.resolved(field)?;
                let place = format!("{source}.{}", field_name(&field.name));
                let inherited = self.inherited_semantic(slot, field, &ty, &mut offset)?;
                let field_slot = inherited.as_deref().map_or_else(|| Slot::of(field), |semantic| Slot { semantic: Some(semantic), interpolation: field.interpolation.or(slot.interpolation) });
                self.wire_output(&ty, field_slot, &place, header, after)?;
            }
            return Ok(());
        }
        let Some(semantic) = slot.semantic else {
            return Ok(());
        };
        if let Some((element, length)) = self.numbered_array(ty, semantic) {
            let step = self.semantic_slots(element)?;
            for k in 0..length {
                let numbered = semantic_at(semantic, k * step);
                self.wire_output(element, Slot { semantic: Some(&numbered), interpolation: slot.interpolation }, &format!("{source}[{k}]"), header, after)?;
            }
            return Ok(());
        }
        refuse_array_interface(ty, semantic)?;
        let wgpu = self.backend == Backend::Wgpu450;
        let (upper, centroid) = self.semantic_of(semantic);
        if wgpu && upper.starts_with("SV_CLIPDISTANCE") {
            return Ok(());
        }
        match (self.stage, upper.as_str()) {
            (Stage::Vertex, "SV_POSITION" | "POSITION0") => {
                let _ = writeln!(after, "    gl_Position = {source};");
            }
            (_, "SV_CLIPDISTANCE") => {}
            (Stage::Pixel, "SV_DEPTH" | "DEPTH0") => {
                let _ = writeln!(after, "    gl_FragDepth = {source};");
            }
            (Stage::Vertex, _) => {
                let glsl = varying_name(&upper);
                let interpolation = if centroid { Some(Interpolation::Centroid) } else { slot.interpolation };
                let qualifier = interpolation_qualifier(ty, interpolation);
                if wgpu {
                    let location = self.varying(&upper, ty, qualifier)?;
                    let _ = writeln!(header, "layout(location = {location}) {qualifier}out {} {glsl};", glsl_base(ty));
                } else {
                    let _ = writeln!(header, "{qualifier}out {} {glsl};", glsl_base(ty));
                }
                let _ = writeln!(after, "    {glsl} = {source};");
            }
            (Stage::Pixel, _) => {
                let index = target_index(&upper).ok_or_else(|| format!("output {semantic}"))?;
                let _ = writeln!(header, "layout(location = {index}) out vec4 o_target{index};");
                let wide = Type::Vector(Scalar::Float, 4);
                let value = match ty {
                    Type::Vector(_, 4) => Code::new(source, ty.clone()),
                    Type::Scalar(_) => Code::new(format!("vec4({source}, 0.0, 0.0, 0.0)"), wide.clone()),
                    Type::Vector(_, size) => {
                        let padding = vec!["0.0"; 4usize.checked_sub(*size).ok_or("output wider than four")?].join(", ");
                        Code::new(format!("vec4({source}, {padding})"), wide.clone())
                    }
                    other => return Err(format!("output of {other:?}")),
                };
                let value = self.convert(value, &wide)?;
                let _ = writeln!(after, "    o_target{index} = {};", value.text);
            }
        }
        Ok(())
    }
}

/// A uniform's storage in the wgpu block ([`Emitter::std140`]).
struct Std140 {
    layout: Layout,
    /// The GLSL type the block declares, and its array suffix.
    base: String,
    suffix: String,
    /// Whether that differs from the uniform's own type.
    converted: bool,
}

/// The interface's type of a scalar or vector of `size` components.
fn vector_value(scalar: Scalar, size: usize) -> Result<ValueType, String> {
    Ok(match (scalar, size) {
        (Scalar::Float, 1) => ValueType::Float,
        (Scalar::Float, 2) => ValueType::Vec2,
        (Scalar::Float, 3) => ValueType::Vec3,
        (Scalar::Float, 4) => ValueType::Vec4,
        (Scalar::Int, 1) => ValueType::Int,
        (Scalar::Int, 2) => ValueType::IVec2,
        (Scalar::Int, 3) => ValueType::IVec3,
        (Scalar::Int, 4) => ValueType::IVec4,
        (Scalar::Uint, 1) => ValueType::UInt,
        (Scalar::Uint, 2) => ValueType::UVec2,
        (Scalar::Uint, 3) => ValueType::UVec3,
        (Scalar::Uint, 4) => ValueType::UVec4,
        (scalar, size) => return Err(format!("no interface type for {scalar:?} x{size}")),
    })
}

/// The interface's type of a stage input or output.
fn interface_value(ty: &Type) -> Result<ValueType, String> {
    match ty {
        Type::Scalar(scalar) => vector_value(*scalar, 1),
        Type::Vector(scalar, size) => vector_value(*scalar, *size),
        other => Err(format!("a stage interface value of {other:?}")),
    }
}

/// A texture's kind in the wgpu interface. wgpu's interface has no 1D
/// texture, and a buffer is a storage binding, not a texture.
fn wgpu_texture_kind(kind: TextureKind) -> Result<shader_interface::TextureKind, String> {
    Ok(match kind {
        TextureKind::Flat => shader_interface::TextureKind::D2,
        TextureKind::FlatArray => shader_interface::TextureKind::D2Array,
        TextureKind::Volume => shader_interface::TextureKind::D3,
        TextureKind::Cube => shader_interface::TextureKind::Cube,
        TextureKind::Line => return Err("a 1D texture has no wgpu binding kind".to_owned()),
        TextureKind::Bytes => return Err("a buffer is no texture".to_owned()),
    })
}

/// The separate texture type a wgpu stage declares for `kind`.
fn texture_type(kind: TextureKind) -> &'static str {
    match kind {
        TextureKind::Line => "texture1D",
        TextureKind::Flat => "texture2D",
        TextureKind::FlatArray => "texture2DArray",
        TextureKind::Volume => "texture3D",
        TextureKind::Cube => "textureCube",
        TextureKind::Bytes => "utexture2D",
    }
}

/// An upper-cased semantic and whether it carried Direct3D's `_centroid`
/// suffix, which is the interpolation qualifier and not part of the name
/// (3-wgpu-proof.md section 1.3, b1): `TEXCOORD4_CENTROID` is `TEXCOORD4`,
/// centroid.
fn split_centroid(upper: &str) -> (&str, bool) {
    match upper.strip_suffix("_CENTROID") {
        Some(base) => (base, true),
        None => (upper, false),
    }
}

/// Whether `text` is a plain variable: what naga's SPIR-V writer needs an
/// `out` argument to be.
fn is_plain_variable(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

/// A stage interface value's semantic and interpolation, as its declaration
/// wrote them.
#[derive(Clone, Copy)]
struct Slot<'a> {
    semantic: Option<&'a str>,
    interpolation: Option<Interpolation>,
}

impl<'a> Slot<'a> {
    fn of(variable: &'a Variable) -> Self {
        Self { semantic: variable.semantic.as_deref(), interpolation: variable.interpolation }
    }
}

/// The GLSL qualifier a varying of `ty` takes. An integer one must be `flat`
/// whatever HLSL said; a float one follows its interpolation modifier, so a
/// `nointerpolation` value keeps its provoking vertex's value on both stages.
fn interpolation_qualifier(ty: &Type, interpolation: Option<Interpolation>) -> &'static str {
    if !matches!(scalar_of(ty), Some(Scalar::Float)) {
        return "flat ";
    }
    match interpolation {
        Some(Interpolation::Flat) => "flat ",
        Some(Interpolation::NoPerspective) => "noperspective ",
        Some(Interpolation::Centroid) => "centroid ",
        None => "",
    }
}

fn attribute_is_float(ty: &Type) -> bool {
    scalar_of(ty) == Some(Scalar::Float)
}

fn vec4() -> Type {
    Type::Vector(Scalar::Float, 4)
}

fn two(values: Vec<Code>) -> Result<(Code, Code), String> {
    let mut values = values.into_iter();
    match (values.next(), values.next()) {
        (Some(first), Some(second)) => Ok((first, second)),
        _ => Err("expected two arguments".to_owned()),
    }
}

fn texture_kind(ty: &Type) -> Result<TextureKind, String> {
    match ty {
        Type::Texture(kind) => Ok(*kind),
        Type::Named(name) => pair_kind(name).ok_or_else(|| format!("{name} is not a texture")),
        other => Err(format!("{other:?} is not a texture")),
    }
}

/// `name` as GLSL can declare it: a reserved word gets a trailing `_`.
fn glsl_safe_name(name: &str) -> String {
    if RESERVED_NAMES.contains(&name) { format!("{name}_") } else { name.to_owned() }
}

fn field_name(name: &str) -> String {
    glsl_safe_name(name)
}

/// The components `range` names, as a swizzle: `0..3` is `xyz`. A range past
/// four components is malformed source, reported rather than sliced.
fn swizzle(range: std::ops::Range<usize>) -> Result<&'static str, String> {
    let text = format!("components {}..{}", range.start, range.end);
    "xyzw".get(range).ok_or(text)
}

/// How many arguments an intrinsic with a fixed count takes; `None` for
/// those checked where they are handled.
fn intrinsic_arity(name: &str) -> Option<usize> {
    Some(match name {
        "frac" | "ddx" | "ddx_fine" | "ddx_coarse" | "ddy" | "ddy_fine" | "ddy_coarse" | "abs" | "sign"
        | "sin" | "cos" | "tan" | "asin" | "acos" | "atan" | "sinh" | "cosh" | "tanh" | "exp" | "exp2"
        | "log" | "log2" | "sqrt" | "floor" | "ceil" | "round" | "trunc" | "fwidth" | "radians"
        | "degrees" | "normalize" | "f16tof32" | "saturate" | "length" | "rcp" | "rsqrt" | "log10"
        | "transpose" | "determinant" | "all" | "any" | "isnan" | "isinf" | "clip" => 1,
        "min" | "max" | "step" | "pow" | "atan2" | "fmod" | "reflect" | "ldexp" | "distance" | "dot"
        | "cross" | "mul" => 2,
        "lerp" | "mad" | "clamp" | "smoothstep" | "sincos" => 3,
        _ => return None,
    })
}

/// The locals of `function` that nothing reads and whose initializers have
/// no effect, as fxc's dead code removal leaves them out: a texture sampled
/// only into such a local is then no binding of the stage (the game's
/// templates list only what the compiled code samples). A local is dead
/// when it is declared once in the function, no expression outside the
/// dead locals' own initializers names it, and its initializer assigns
/// nothing and calls no function with an `out` or `inout` parameter (nor a
/// method or intrinsic that writes: `GetDimensions`, `Interlocked*`).
fn dead_locals(program: &Program, function: &Function) -> HashSet<Arc<str>> {
    struct Local {
        name: Arc<str>,
        pure: bool,
    }
    fn pure(program: &Program, expression: &Expression) -> bool {
        let mut ok = true;
        visit_expression(expression, &mut |e| match e {
            Expression::Assign(..) => ok = false,
            Expression::Unary(op, _) | Expression::Postfix(op, _) if &**op == "++" || &**op == "--" => ok = false,
            Expression::Call(name, _) => {
                let writes = program.functions.iter().filter(|f| f.name == *name).any(|f| !function_is_pure(program, f, 8));
                if writes || name.starts_with("Interlocked") || &**name == "clip" || &**name == "abort" || &**name == "printf" || &**name == "errorf" {
                    ok = false;
                }
            }
            Expression::Method(_, name, _) if &**name == "GetDimensions" || name.starts_with("Interlocked") => ok = false,
            _ => {}
        });
        ok
    }
    fn locals(statements: &[Statement], out: &mut Vec<Local>, program: &Program) {
        for statement in statements {
            match statement {
                Statement::Declare(variables) => {
                    for variable in variables {
                        let init = variable.init.as_ref();
                        let pure = init.is_none_or(|init| pure(program, init)) && variable.dimensions.iter().flatten().all(|d| pure(program, d));
                        out.push(Local { name: variable.name.clone(), pure });
                    }
                }
                Statement::Block(inner) => locals(inner, out, program),
                Statement::If(_, then, otherwise) => {
                    locals(std::slice::from_ref(then), out, program);
                    if let Some(otherwise) = otherwise {
                        locals(std::slice::from_ref(otherwise), out, program);
                    }
                }
                Statement::For(init, _, _, body) => {
                    if let Some(init) = init {
                        locals(std::slice::from_ref(init), out, program);
                    }
                    locals(std::slice::from_ref(body), out, program);
                }
                Statement::While(_, body) | Statement::DoWhile(body, _) => locals(std::slice::from_ref(body), out, program),
                Statement::Switch(_, cases) => {
                    for (_, body) in cases {
                        locals(body, out, program);
                    }
                }
                _ => {}
            }
        }
    }
    let mut all = Vec::new();
    locals(&function.body, &mut all, program);
    let mut declared: HashMap<Arc<str>, usize> = HashMap::new();
    for local in &all {
        *declared.entry(local.name.clone()).or_default() += 1;
    }
    let candidates: Vec<&Local> = all.iter().filter(|l| l.pure && declared[&l.name] == 1 && !function.parameters.iter().any(|p| p.variable.name == l.name)).collect();
    let mut dead: HashSet<Arc<str>> = HashSet::new();
    loop {
        // Every name read, outside the dead locals' initializers.
        let mut read: HashSet<Arc<str>> = HashSet::new();
        let mut note = |e: &Expression| {
            if let Expression::Name(name) = e {
                read.insert(name.clone());
            }
        };
        visit_statements(&function.body, &mut |variable: &Variable| !dead.contains(&variable.name), &mut note);
        let before = dead.len();
        for local in &candidates {
            if !read.contains(&local.name) {
                dead.insert(local.name.clone());
            }
        }
        if dead.len() == before {
            return dead;
        }
    }
}

/// Whether calling `function` has no effect beyond its value: every
/// parameter `in`, no `discard`, no write to a global (a `static` one a
/// function may set), and the same of what it calls, `depth` calls deep
/// (deeper counts as having one).
fn function_is_pure(program: &Program, function: &Function, depth: usize) -> bool {
    if depth == 0 || function.parameters.iter().any(|p| p.direction != Direction::In) {
        return false;
    }
    fn root(expression: &Expression) -> Option<&Arc<str>> {
        match expression {
            Expression::Name(name) => Some(name),
            Expression::Member(inner, _) | Expression::Index(inner, _) => root(inner),
            _ => None,
        }
    }
    let global = |name: &Arc<str>| program.globals.iter().any(|g| g.name == *name);
    let mut ok = true;
    let mut note = |e: &Expression| match e {
        Expression::Assign(_, target, _) if root(target).is_none_or(global) => ok = false,
        Expression::Unary(op, target) | Expression::Postfix(op, target) if (&**op == "++" || &**op == "--") && root(target).is_none_or(global) => ok = false,
        Expression::Call(name, _) => {
            if name.starts_with("Interlocked")
                || &**name == "clip"
                || &**name == "abort"
                || &**name == "printf"
                || &**name == "errorf"
                || program.functions.iter().filter(|f| f.name == *name).any(|f| !function_is_pure(program, f, depth - 1))
            {
                ok = false;
            }
        }
        Expression::Method(_, name, _) if &**name == "GetDimensions" || name.starts_with("Interlocked") => ok = false,
        _ => {}
    };
    visit_statements(&function.body, &mut |_: &Variable| true, &mut note);
    ok && !contains_discard(&function.body)
}

/// Whether a `discard` is anywhere in `statements`.
fn contains_discard(statements: &[Statement]) -> bool {
    statements.iter().any(|statement| match statement {
        Statement::Discard => true,
        Statement::Block(inner) => contains_discard(inner),
        Statement::If(_, then, otherwise) => contains_discard(std::slice::from_ref(then)) || otherwise.as_deref().is_some_and(|o| contains_discard(std::slice::from_ref(o))),
        Statement::For(_, _, _, body) | Statement::While(_, body) | Statement::DoWhile(body, _) => contains_discard(std::slice::from_ref(body)),
        Statement::Switch(_, cases) => cases.iter().any(|(_, body)| contains_discard(body)),
        _ => false,
    })
}

/// Each expression of `statements`, a declaration's initializer and array
/// lengths only where `keep` says.
fn visit_statements(statements: &[Statement], keep: &mut dyn FnMut(&Variable) -> bool, visit: &mut dyn FnMut(&Expression)) {
    for statement in statements {
        visit_statement(statement, keep, visit);
    }
}

fn visit_statement(statement: &Statement, keep: &mut dyn FnMut(&Variable) -> bool, visit: &mut dyn FnMut(&Expression)) {
    match statement {
        Statement::Declare(variables) => {
            for variable in variables {
                if keep(variable) {
                    for e in variable.init.iter().chain(variable.dimensions.iter().flatten()) {
                        visit_expression(e, visit);
                    }
                }
            }
        }
        Statement::Expression(e) => visit_expression(e, visit),
        Statement::Block(inner) => visit_statements(inner, keep, visit),
        Statement::If(condition, then, otherwise) => {
            visit_expression(condition, visit);
            visit_statement(then, keep, visit);
            if let Some(otherwise) = otherwise {
                visit_statement(otherwise, keep, visit);
            }
        }
        Statement::For(init, condition, step, body) => {
            if let Some(init) = init {
                visit_statement(init, keep, visit);
            }
            for e in condition.iter().chain(step.iter()) {
                visit_expression(e, visit);
            }
            visit_statement(body, keep, visit);
        }
        Statement::While(condition, body) | Statement::DoWhile(body, condition) => {
            visit_expression(condition, visit);
            visit_statement(body, keep, visit);
        }
        Statement::Switch(value, cases) => {
            visit_expression(value, visit);
            for (label, body) in cases {
                if let Some(label) = label {
                    visit_expression(label, visit);
                }
                visit_statements(body, keep, visit);
            }
        }
        Statement::Return(Some(e)) => visit_expression(e, visit),
        Statement::Return(None) | Statement::Discard | Statement::Break | Statement::Continue => {}
    }
}

/// `expression` and every expression inside it.
fn visit_expression(expression: &Expression, visit: &mut dyn FnMut(&Expression)) {
    visit(expression);
    match expression {
        Expression::Number(_) | Expression::Name(_) => {}
        Expression::Unary(_, a) | Expression::Postfix(_, a) | Expression::Cast(_, a) | Expression::Member(a, _) => visit_expression(a, visit),
        Expression::Binary(_, a, b) | Expression::Assign(_, a, b) | Expression::Comma(a, b) | Expression::Index(a, b) => {
            visit_expression(a, visit);
            visit_expression(b, visit);
        }
        Expression::Ternary(a, b, c) => {
            visit_expression(a, visit);
            visit_expression(b, visit);
            visit_expression(c, visit);
        }
        Expression::Call(_, items) | Expression::Construct(_, items) | Expression::List(items) => {
            for item in items {
                visit_expression(item, visit);
            }
        }
        Expression::Method(object, _, items) => {
            visit_expression(object, visit);
            for item in items {
                visit_expression(item, visit);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::parse::parse;
    use super::super::pre::Preprocessor;
    use super::*;

    fn glsl(source: &str, entry: &str, stage: Stage) -> Translated {
        let mut include = |_: &str, _: &str| None;
        let tokens = Preprocessor::new(&[], &mut include).run(source).unwrap();
        translate(&parse(&tokens).unwrap(), entry, stage, &TranslateOptions::default()).unwrap()
    }

    fn pixel(body: &str) -> String {
        let source = format!("float4 m[2]; float4x3 t;\n{body}\n");
        glsl(&source, "main_ps", Stage::Pixel).source
    }

    /// An assigned value with a side effect is refused where it would be
    /// written twice: a compound assignment, and an `inout` argument of
    /// another shape (read into a temporary and written back). Plain
    /// assignment and side-effect-free indices still translate.
    /// A semantic's index moves by the offset (none reads as 0), keeping a
    /// `_centroid` suffix; offset 0 is the semantic as written, an index of
    /// two digits carries.
    #[test]
    fn semantic_at_moves_the_index() {
        assert_eq!(semantic_at("TEXCOORD6", 3), "TEXCOORD9");
        assert_eq!(semantic_at("TEXCOORD", 2), "TEXCOORD2");
        assert_eq!(semantic_at("texcoord4_centroid", 1), "texcoord5_centroid");
        assert_eq!(semantic_at("TEXCOORD9", 1), "TEXCOORD10");
        assert_eq!(semantic_at("COLOR1", 0), "COLOR1");
    }

    #[test]
    fn a_side_effect_in_a_twice_written_value_is_refused() {
        let attempt = |body: &str| {
            let source = format!("static float4 m[2];\n{body}\n");
            let mut include = |_: &str, _: &str| None;
            let tokens = Preprocessor::new(&[], &mut include).run(&source).unwrap();
            translate(&parse(&tokens).unwrap(), "main_ps", Stage::Pixel, &TranslateOptions::default()).map(|done| done.source)
        };
        let error = attempt(
            "float4 main_ps(float4 a : TEXCOORD0) : SV_Target { int i = 0; m[i++] += a; return m[0]; }",
        )
        .unwrap_err();
        assert!(error.contains("side effect"), "{error}");
        let error = attempt(
            "void f(inout float3 x) { x += 1; }\n\
             float4 main_ps(float4 a : TEXCOORD0) : SV_Target { int i = 0; f(m[i++]); return m[0]; }",
        )
        .unwrap_err();
        assert!(error.contains("side effect"), "{error}");
        attempt("float4 main_ps(float4 a : TEXCOORD0) : SV_Target { int i = 1; m[i] += a; m[i++] = a; return m[0]; }")
            .expect("a compound assignment through a plain index, and a plain assignment, translate");
    }

    /// An array interpolant would be declared as one vector and assigned an
    /// array, which GLSL rejects; it is refused instead, on either stage.
    #[test]
    fn an_array_interface_value_is_refused() {
        let attempt = |source: &str, entry: &str, stage: Stage| {
            let mut include = |_: &str, _: &str| None;
            let tokens = Preprocessor::new(&[], &mut include).run(source).unwrap();
            translate(&parse(&tokens).unwrap(), entry, stage, &TranslateOptions::default())
        };
        let vertex = "struct O { float4 p : SV_Position; float4 t[2] : TEXCOORD0; };\n\
            O main_vs(float4 p : POSITION) { O o; o.p = p; o.t[0] = p; o.t[1] = p; return o; }\n";
        let error = attempt(vertex, "main_vs", Stage::Vertex).map(|done| done.source).unwrap_err();
        assert!(error.contains("array interface"), "{error}");
        let pixel = "struct I { float4 t[2] : TEXCOORD0; };\n\
            float4 main_ps(I i) : SV_Target { return i.t[0] + i.t[1]; }\n";
        let error = attempt(pixel, "main_ps", Stage::Pixel).map(|done| done.source).unwrap_err();
        assert!(error.contains("array interface"), "{error}");
    }

    #[test]
    fn a_uniform_or_texture_named_like_a_glsl_keyword_is_renamed_everywhere() {
        let translated = glsl(
            "Texture2D texture; SamplerState s; float4 sample; float4 main(float2 u : TEXCOORD0) : SV_Target { return texture.Sample(s, u) * sample; }\n",
            "main",
            Stage::Pixel,
        );
        let source = &translated.source;
        assert!(source.contains("uniform sampler2D texture_;"), "{source}");
        assert!(source.contains("uniform vec4 sample_;"), "{source}");
        assert!(!source.contains(" texture;") && !source.contains("(texture,"), "{source}");
        assert_eq!(translated.textures[0].0, "texture_");
        assert_eq!(translated.uniforms[0].0, "sample_");
    }

    #[test]
    fn a_line_texture_samples_and_loads_by_one_coordinate() {
        let translated = glsl(
            "Texture1D t; SamplerState s; float4 main(float u : TEXCOORD0) : SV_Target { return t.Sample(s, u) + t.Load(int2(3, 0)); }\n",
            "main",
            Stage::Pixel,
        );
        assert!(translated.source.contains("uniform sampler1D t;"), "{}", translated.source);
        assert!(translated.source.contains("texture(t, "), "{}", translated.source);
        assert!(translated.source.contains("texelFetch(t, "), "{}", translated.source);
        assert!(!translated.source.contains("vec2(u"), "a line reads one coordinate: {}", translated.source);
    }

    /// Malformed kit source is an error, not a panic: missing intrinsic
    /// arguments, too many components assigned through a constructor, a bad
    /// matrix swizzle and an oversized template vector all used to panic.
    #[test]
    fn malformed_shader_source_is_refused_rather_than_panicking() {
        fn attempt(source: &str) -> Result<Translated, String> {
            let mut include = |_: &str, _: &str| None;
            let tokens = Preprocessor::new(&[], &mut include).run(source)?;
            translate(&parse(&tokens)?, "main_ps", Stage::Pixel, &TranslateOptions::default())
        }
        let shaders = [
            "float4 main_ps(float4 a : TEXCOORD0) : SV_Target { return saturate(); }",
            "float4 main_ps(float4 a : TEXCOORD0) : SV_Target { return abs(); }",
            "float4 main_ps(float4 a : TEXCOORD0) : SV_Target { return lerp(a, 0.5); }",
            "float4 main_ps(float4 a : TEXCOORD0) : SV_Target { return mad(a, a); }",
            "float4 main_ps(float4 a : TEXCOORD0) : SV_Target { float3 b; float3 c; float4(b, c) = a; return a; }",
            "float4x4 m; float4 main_ps(float4 a : TEXCOORD0) : SV_Target { return m._m0; }",
            "float4x4 m; float4 main_ps(float4 a : TEXCOORD0) : SV_Target { return m._00; }",
            "vector<float, 7> v; float4 main_ps(float4 a : TEXCOORD0) : SV_Target { return a; }",
        ];
        for source in shaders {
            assert!(attempt(source).is_err(), "{source}");
        }
    }

    /// `static float4 g;` is a private global that starts at zero. It was
    /// emitted as a uniform, so a shader writing it failed to compile.
    #[test]
    fn a_static_global_without_an_initializer_is_private_and_zeroed() {
        let source = pixel("static float4 g; float4 main_ps(float4 a : TEXCOORD0) : SV_Target { g = a; return g; }");
        assert!(!source.contains("uniform vec4 g"), "{source}");
        assert!(source.contains("vec4 g_g;"), "{source}");
        assert!(source.contains("g_g = vec4(0);"), "{source}");
    }

    /// An `out` argument of another shape is written back after the call.
    /// In a condition that write-back used to be emitted straight after the
    /// control line, where it became the `if`'s body (the real body then ran
    /// every time) or the loop's.
    #[test]
    fn a_write_back_in_a_condition_lands_before_the_branch() {
        let call = "bool f(out float3 v) { v = 1; return true; }";
        let source = pixel(&format!(
            "{call} float4 main_ps(float4 a : TEXCOORD0) : SV_Target {{ float4 b = 0; if (f(b)) {{ b = 2; }} return b; }}"
        ));
        let write_back = source.find("l_b = vec4(hlsl_t").unwrap_or_else(|| panic!("a write-back: {source}"));
        let branch = source.find("if (hlsl_t").unwrap_or_else(|| panic!("the branch: {source}"));
        assert!(write_back < branch, "{source}");

        let source = pixel(&format!(
            "{call} float4 main_ps(float4 a : TEXCOORD0) : SV_Target {{ float4 b = 0; while (f(b)) {{ b.x -= 1; }} return b; }}"
        ));
        assert!(!source.contains("while ("), "{source}");
        let write_back = source.find("l_b = vec4(hlsl_t").unwrap_or_else(|| panic!("a write-back: {source}"));
        let test = source.find("break;").expect("the test");
        assert!(source.find("for (;;)").is_some_and(|top| top < write_back && write_back < test), "{source}");

        let source = pixel(&format!(
            "{call} float4 main_ps(float4 a : TEXCOORD0) : SV_Target {{ float4 b = 0; int i = 0; do {{ i++; }} while (f(b)); return b; }}"
        ));
        assert!(!source.contains("do\n"), "nothing may sit between `do` and `while`: {source}");
    }

    /// An initializer cannot hold a write-back; it is refused rather than
    /// dropped.
    #[test]
    fn a_write_back_in_a_global_initializer_is_refused() {
        let source = "bool f(out float3 v) { v = 1; return true; } static float4 b; static bool g = f(b);\n\
                      float4 main_ps(float4 a : TEXCOORD0) : SV_Target { return g ? a : 0; }\n";
        let attempt = |source: &str| {
            let mut include = |_: &str, _: &str| None;
            let tokens = Preprocessor::new(&[], &mut include).run(source).unwrap();
            translate(&parse(&tokens).unwrap(), "main_ps", Stage::Pixel, &TranslateOptions::default())
        };
        assert!(attempt(source).is_err());
        // The same initializer with an argument of the parameter's own shape
        // needs no write-back, and translates.
        let same_shape = source.replace("static float4 b;", "static float3 b;");
        assert!(attempt(&same_shape).is_ok(), "{:?}", attempt(&same_shape).err());
    }

    #[test]
    fn a_wider_value_truncates_on_assignment() {
        let source = pixel("float4 main_ps(float4 a : TEXCOORD0) : SV_Target { float3 b = a; return b.xyzz; }");
        assert!(source.contains("vec3 l_b = l_a.xyz;"), "{source}");
    }

    /// An effect pass's `f(true, 2)` reaches `f`'s `uniform` parameters in
    /// order, around the varyings; too few or too many arguments fail.
    #[test]
    fn a_pass_binds_its_arguments_to_the_uniform_parameters() {
        let source = "float4 main_ps(in float4 p : SV_Position, uniform bool lit, uniform float scale) : SV_Target { return lit ? p * scale : 0; }\n\
                      technique11 t { pass p { SetPixelShader(CompileShader(ps_5_0, main_ps(true, 2))); } }\n";
        let mut include = |_: &str, _: &str| None;
        let tokens = Preprocessor::new(&[], &mut include).run(source).unwrap();
        let program = parse(&tokens).unwrap();
        let arguments = &program.pass_function("t", "p", "ps").unwrap().arguments;
        let text = translate(&program, "main_ps", Stage::Pixel, &TranslateOptions { arguments, ..TranslateOptions::default() }).unwrap().source;
        assert!(text.contains("hlsl_p0 = vec4(gl_FragCoord.xyz, 1.0 / gl_FragCoord.w);"), "{text}");
        assert!(text.contains("hlsl_p1 = true;"), "{text}");
        assert!(text.contains("hlsl_p2 = 2.0;"), "{text}");
        assert!(translate(&program, "main_ps", Stage::Pixel, &TranslateOptions { arguments: &arguments[..1], ..TranslateOptions::default() }).is_err());
        let extra = [arguments.clone(), arguments[..1].to_vec()].concat();
        assert!(translate(&program, "main_ps", Stage::Pixel, &TranslateOptions { arguments: &extra, ..TranslateOptions::default() }).is_err());
        let unbound = translate(&program, "main_ps", Stage::Pixel, &TranslateOptions::default()).unwrap().source;
        assert!(!unbound.contains("hlsl_p1 = true;"), "no arguments leaves them unset: {unbound}");
    }

    /// `SV_Position0` is `SV_Position`, out of a vertex stage and into a
    /// pixel one; `SV_Target0` stays a target, and an ordinary `TEXCOORD0`
    /// a varying.
    #[test]
    fn an_indexed_position_semantic_is_the_position() {
        assert_eq!(canonical_semantic("SV_POSITION0"), "SV_POSITION");
        assert_eq!(canonical_semantic("SV_TARGET0"), "SV_TARGET0");
        assert_eq!(canonical_semantic("TEXCOORD0"), "TEXCOORD0");
        let source = "struct o { float4 p : SV_Position0; float4 t : TEXCOORD0; };\nvoid main_vs(uint id : SV_VertexID, out o r) { r.p = float4(id, 0, 0, 1); r.t = 0; }\n";
        let text = glsl(source, "main_vs", Stage::Vertex).source;
        assert!(text.contains("gl_Position = hlsl_p1.p;"), "{text}");
        assert!(text.contains("v_TEXCOORD0 = hlsl_p1.t;"), "{text}");
    }

    /// D3D reads `TEXCOORD` and `TEXCOORD0` as one semantic, so a vertex
    /// stage writing one spelling feeds a pixel stage reading the other, and
    /// a bare vertex input is the attribute its indexed spelling names.
    #[test]
    fn a_bare_semantic_and_its_index_zero_spelling_are_one_varying() {
        assert_eq!(canonical_semantic("TEXCOORD"), "TEXCOORD0");
        assert_eq!(canonical_semantic("TEXCOORD1"), "TEXCOORD1");
        assert_eq!(canonical_semantic("TEXCOORD10"), "TEXCOORD10");
        let vertex = glsl(
            "struct o { float4 p : SV_Position; float2 t : TEXCOORD; };\nvoid main_vs(float3 p : POSITION, float3 n : NORMAL0, out o r) { r.p = float4(p + n, 1); r.t = 0; }\n",
            "main_vs",
            Stage::Vertex,
        );
        let pixel = glsl("float4 main_ps(float2 t : TEXCOORD0) : SV_Target { return t.xyxy; }\n", "main_ps", Stage::Pixel);
        assert!(vertex.source.contains("out vec2 v_TEXCOORD0;"), "{}", vertex.source);
        assert!(pixel.source.contains("in vec2 v_TEXCOORD0;"), "{}", pixel.source);
        let inputs: Vec<&str> = vertex.attributes.iter().map(|attribute| attribute.glsl.as_str()).collect();
        assert_eq!(inputs, ["a_POSITION0", "a_NORMAL0"]);
        // A caller naming an input in either spelling feeds the same one.
        let mut include = |_: &str, _: &str| None;
        let tokens = Preprocessor::new(&[], &mut include)
            .run("float4 main_vs(uint p : POSITION) : SV_Position { return float4(p, 0, 0, 1); }\n")
            .unwrap();
        let fed = translate(&parse(&tokens).unwrap(), "main_vs", Stage::Vertex, &TranslateOptions { integer_inputs: &["POSITION0"], ..TranslateOptions::default() }).unwrap();
        assert!(fed.source.contains("in uint a_POSITION0;"), "{}", fed.source);
    }

    #[test]
    fn a_scalar_splats_on_assignment() {
        let source = pixel("float4 main_ps() : SV_Target { float3 b = 1; return b.xyzz; }");
        assert!(source.contains("vec3 l_b = vec3(1.0);"), "{source}");
    }

    #[test]
    fn mixed_shapes_truncate_in_arithmetic() {
        let source = pixel("float4 main_ps(float4 a : TEXCOORD0, float2 b : TEXCOORD1) : SV_Target { float2 c = a + b; return c.xyxy; }");
        assert!(source.contains("(l_a.xy + l_b)"), "{source}");
    }

    #[test]
    fn a_row_major_mul_swaps_for_glsl() {
        let source = pixel("float4 main_ps(float3 a : TEXCOORD0) : SV_Target { float3 b = mul(t, a); return b.xyzz; }");
        assert!(source.contains("(l_a * t)"), "{source}");
        assert!(source.contains("uniform mat4x3 t;"), "{source}");
    }

    #[test]
    fn overloads_bind_to_the_closest_parameter_type() {
        let source = pixel("float f(float2 a) { return 1; } float f(float3 a) { return 2; } float4 main_ps(float3 a : TEXCOORD0) : SV_Target { return f(a); }");
        assert!(source.contains("float f1_f(in vec3 l_a)"), "{source}");
        assert!(!source.contains("f0_f"), "the unused overload is not written: {source}");
    }

    #[test]
    fn a_sampler_pair_collapses_to_its_texture() {
        let source = "struct texture_sampler_2d { sampler s; texture2D t; };\nsampler a; texture2D b;\nstatic const texture_sampler_2d pair = { a, b };\nfloat4 sample2D(in texture_sampler_2d s, in float2 uv) { return s.t.Sample(s.s, uv); }\nfloat4 main_ps(float2 uv : TEXCOORD0) : SV_Target { return sample2D(pair, uv); }\n";
        let translated = glsl(source, "main_ps", Stage::Pixel);
        assert!(translated.source.contains("texture(l_s, l_uv)"), "{}", translated.source);
        assert_eq!(translated.textures, [("b".to_owned(), TextureKind::Flat)]);
    }

    /// A buffer passed to a function is read through that function's own
    /// parameter, and two buffers of one element type share one loader.
    #[test]
    fn a_structured_buffer_parameter_is_passed_to_its_loader() {
        let source = "struct s { float4 pos; };\nStructuredBuffer<s> b;\nStructuredBuffer<s> c;\n\
                      float4 at(StructuredBuffer<s> l, int i) { return l[i].pos; }\n\
                      float4 main_vs(uint id : SV_VertexID) : SV_Position { return at(b, id) + c[id].pos; }\n";
        let text = glsl(source, "main_vs", Stage::Vertex).source;
        assert!(text.contains("hlsl_load_T_s(l_l, "), "the parameter is passed in: {text}");
        assert!(text.contains("hlsl_load_T_s(c, "), "{text}");
        assert_eq!(text.matches("T_s hlsl_load_T_s(").count(), 1, "one loader per element type: {text}");
    }

    /// A `StructuredBuffer<T>[i]` reads `T`'s fields from `i` times its
    /// size in words, each word a texel; a field of a type it cannot hold
    /// fails.
    #[test]
    fn a_structured_buffer_loads_its_struct_by_index() {
        let source = "struct s { float4 pos; uint2 vel; int k; };\nStructuredBuffer<s> b : register(t16);\n\
                      float4 main_vs(uint id : SV_VertexID) : SV_Position { s v = b[id / 4]; return v.pos + float4(v.vel, v.k, 0); }\n";
        let translated = glsl(source, "main_vs", Stage::Vertex);
        let text = &translated.source;
        assert!(text.contains("uniform usamplerBuffer b;"), "{text}");
        assert!(text.contains("int w = i * 7;"), "seven words to an element: {text}");
        assert!(text.contains("r.pos = uintBitsToFloat(uvec4(texelFetch(hlsl_buffer, w + 0).r, texelFetch(hlsl_buffer, w + 1).r, texelFetch(hlsl_buffer, w + 2).r, texelFetch(hlsl_buffer, w + 3).r));"), "{text}");
        assert!(text.contains("r.vel = uvec2(texelFetch(hlsl_buffer, w + 4).r, texelFetch(hlsl_buffer, w + 5).r);"), "{text}");
        assert!(text.contains("r.k = int(texelFetch(hlsl_buffer, w + 6).r);"), "{text}");
        assert!(text.contains("T_s hlsl_load_T_s(usamplerBuffer hlsl_buffer, int i)"), "{text}");
        assert!(text.contains("hlsl_load_T_s(b, "), "the global buffer is passed in: {text}");
        assert_eq!(translated.textures, [("b".to_owned(), TextureKind::Bytes)]);
        let mut include = |_: &str, _: &str| None;
        let matrix = "struct m { float4x4 x; };\nStructuredBuffer<m> b;\nfloat4 main_vs(uint id : SV_VertexID) : SV_Position { return b[id].x[0]; }\n";
        let tokens = Preprocessor::new(&[], &mut include).run(matrix).unwrap();
        assert!(translate(&parse(&tokens).unwrap(), "main_vs", Stage::Vertex, &TranslateOptions::default()).is_err(), "a matrix field is not read");
    }

    #[test]
    fn a_byte_address_buffer_loads_words_from_a_byte_address() {
        let source = "ByteAddressBuffer b : register(t17);\nfloat4 main_ps(uint a : TEXCOORD0) : SV_Target { uint2 w = b.Load2(a * 4); uint x = b.Load(8); return float4(w, x, 0); }\n";
        let translated = glsl(source, "main_ps", Stage::Pixel);
        let text = &translated.source;
        assert!(text.contains("uniform usamplerBuffer b;"), "{text}");
        assert!(text.contains("texelFetch(b, (int((l_a * uint(4)))) / 4 + 0).r, texelFetch(b, (int((l_a * uint(4)))) / 4 + 1).r"), "{text}");
        assert!(text.contains("texelFetch(b, (8) / 4 + 0).r"), "{text}");
        assert_eq!(translated.textures, [("b".to_owned(), TextureKind::Bytes)]);
    }

    #[test]
    fn assigning_to_a_constructor_shares_the_value_among_its_parts() {
        let source = pixel("float4 main_ps(float4 v : TEXCOORD0) : SV_Target { float3 a; float b; float4(a, b) = v + 1; return float4(a, b); }");
        assert!(source.contains("(hlsl_t1 = (l_v + 1.0), l_a = hlsl_t1.xyz, l_b = hlsl_t1.w)"), "{source}");
    }

    #[test]
    fn statics_fed_by_uniforms_initialize_at_main() {
        let source = pixel("float u; static float s = u * 2; float4 main_ps() : SV_Target { return s; }");
        assert!(source.contains("g_s = (u * 2.0);"), "{source}");
        assert!(source.contains("hlsl_init_globals();"), "{source}");
    }

    #[test]
    fn unreached_code_never_has_to_translate() {
        let translated = glsl(
            "float nope() { return unknown_thing(1); }\nfloat4 main_ps() : SV_Target { return 1; }\n",
            "main_ps",
            Stage::Pixel,
        );
        assert!(!translated.source.contains("nope"));
    }

    /// Three levels flatten as two do: a row steps over everything it holds,
    /// and an initializer is one run of leaves matching the flat declaration.
    #[test]
    fn a_three_level_array_is_indexed_and_initialized_flat() {
        let source = "float4 a[2][3][4];\nfloat4 main_vs(float4 p : POSITION) : SV_Position { return a[1][2][3]; }\n";
        let text = glsl(source, "main_vs", Stage::Vertex).source;
        assert!(text.contains("uniform vec4 a[24];"), "{text}");
        assert!(text.contains("a[(1) * 12 + (2) * 4 + 3]"), "the element read: {text}");

        let source = "float4 main_vs(float4 p : POSITION) : SV_Position { float2 g[2][2] = {{p.xy, p.zw}, {p.xy, p.zw}}; return float4(g[1][0], 0, 1); }\n";
        let text = glsl(source, "main_vs", Stage::Vertex).source;
        assert!(text.contains("vec2 l_g[4]"), "{text}");
        assert!(!text.contains("vec2[2](vec2[2]"), "no array of arrays: {text}");
        assert!(text.contains("vec2[4]("), "one run of leaves: {text}");
    }

    #[test]
    fn nested_arrays_are_stored_flat() {
        let source = "float4 n[4][3];\nfloat4 main_vs(float4 p : POSITION) : SV_Position { float4 r[3] = n[1]; return n[2][1]; }\n";
        let text = glsl(source, "main_vs", Stage::Vertex).source;
        assert!(text.contains("uniform vec4 n[12];"), "{text}");
        assert!(text.contains("vec4[3](n[(1) * 3 + 0], n[(1) * 3 + 1], n[(1) * 3 + 2])"), "the row copy: {text}");
        assert!(text.contains("n[(2) * 3 + 1]"), "the element read: {text}");
    }

    /// A whole row of a flattened nested array cannot be written: the write
    /// is refused, rather than assigning to the constructor that reads it.
    /// Writing one element still translates.
    #[test]
    fn writing_a_whole_row_of_a_nested_array_is_refused() {
        let attempt = |body: &str| {
            let source = format!("static float4 n[4][3];\nvoid f(out float4 r[3]) {{ r[0] = 0; r[1] = 0; r[2] = 0; }}\n{body}\n");
            let mut include = |_: &str, _: &str| None;
            let tokens = Preprocessor::new(&[], &mut include).run(&source).unwrap();
            translate(&parse(&tokens).unwrap(), "main_vs", Stage::Vertex, &TranslateOptions::default()).map(|done| done.source)
        };
        let error = attempt(
            "float4 main_vs(float4 p : POSITION) : SV_Position { float4 row[3] = { p, p, p }; n[1] = row; return n[1][0]; }",
        )
        .unwrap_err();
        assert!(error.contains("whole row"), "{error}");
        let error = attempt("float4 main_vs(float4 p : POSITION) : SV_Position { f(n[1]); return n[1][0]; }").unwrap_err();
        assert!(error.contains("whole row"), "{error}");
        let text = attempt("float4 main_vs(float4 p : POSITION) : SV_Position { n[1][2] = p; return n[1][2]; }")
            .expect("an element write translates");
        assert!(text.contains("n[(1) * 3 + 2] = "), "{text}");
    }

    #[test]
    fn a_nointerpolation_varying_is_flat_on_both_stages() {
        let vertex = glsl(
            "struct o { float4 p : SV_Position; nointerpolation float4 a : TEXCOORD0; noperspective float2 b : TEXCOORD1; };\no main_vs(float4 p : POSITION) { o r; r.p = p; r.a = p; r.b = p.xy; return r; }\n",
            "main_vs",
            Stage::Vertex,
        );
        assert!(vertex.source.contains("flat out vec4 v_TEXCOORD0;"), "{}", vertex.source);
        assert!(vertex.source.contains("noperspective out vec2 v_TEXCOORD1;"), "{}", vertex.source);
        let pixel = glsl(
            "float4 main_ps(nointerpolation float4 a : TEXCOORD0, float4 c : TEXCOORD2) : SV_Target { return a + c; }\n",
            "main_ps",
            Stage::Pixel,
        );
        assert!(pixel.source.contains("flat in vec4 v_TEXCOORD0;"), "{}", pixel.source);
        assert!(pixel.source.contains("\nin vec4 v_TEXCOORD2;"), "{}", pixel.source);
    }

    #[test]
    fn an_entry_wires_its_semantics() {
        let source = "struct v { float4 p : SV_Position; float2 uv : TEXCOORD0; };\nstruct a { float3 p : POSITION; };\nv main_vs(in a i) { v o; o.p = float4(i.p, 1); o.uv = 0; return o; }\n";
        let translated = glsl(source, "main_vs", Stage::Vertex);
        assert_eq!(translated.attributes[0].semantic, "POSITION0");
        assert!(translated.source.contains("gl_Position = hlsl_result.p;"), "{}", translated.source);
        assert!(translated.source.contains("out vec2 v_TEXCOORD0;"), "{}", translated.source);
    }

    /// An input the entry never reads is no attribute; one it reads is, even
    /// one whose name another's begins with.
    #[test]
    fn a_vertex_input_the_entry_never_reads_is_no_attribute() {
        let source = "float4 main_vs(float4 position : POSITION0, float4 position_unused : TEXCOORD5, float4 color : COLOR0) : SV_Position { return position; }\n";
        let translated = glsl(source, "main_vs", Stage::Vertex);
        assert!(translated.source.contains("in vec4 a_POSITION0;"), "{}", translated.source);
        assert!(!translated.source.contains("a_TEXCOORD5") && !translated.source.contains("a_COLOR0"), "{}", translated.source);
        assert_eq!(identifier_count("l_a l_ab (l_a)", "l_a"), 2);
    }

    /// An integer input arrives as a float, converted, unless the caller
    /// feeds it as an integer: Reach's packed decorator position needs all
    /// 32 of its bits.
    #[test]
    fn an_integer_input_is_an_integer_only_where_the_caller_feeds_one() {
        let source = "float4 main_vs(uint packed : POSITION1, uint4 aux : COLOR2) : SV_Position { return float4(packed & 2047, aux.x, 0, 1); }\n";
        let mut include = |_: &str, _: &str| None;
        let tokens = Preprocessor::new(&[], &mut include).run(source).unwrap();
        let program = parse(&tokens).unwrap();
        let fed = translate(&program, "main_vs", Stage::Vertex, &TranslateOptions { integer_inputs: &["POSITION1"], ..TranslateOptions::default() }).unwrap();
        assert!(fed.source.contains("in uint a_POSITION1;"), "{}", fed.source);
        assert!(fed.source.contains("in vec4 a_COLOR2;"), "only what the caller names: {}", fed.source);
        let plain = translate(&program, "main_vs", Stage::Vertex, &TranslateOptions::default()).unwrap();
        assert!(plain.source.contains("in float a_POSITION1;"), "{}", plain.source);
    }

    #[test]
    fn writing_out_through_another_shape_goes_by_way_of_a_copy() {
        let source = pixel("void f(out float3 a) { a = 1; } float4 main_ps() : SV_Target { float4 b = 0; f(b); return b; }");
        let at = |text: &str| source.find(text).unwrap_or_else(|| panic!("no {text} in {source}"));
        let (declared, called, written) = (at("vec3 hlsl_t1;"), at("(hlsl_t1)"), at("l_b = vec4(hlsl_t1, 0);"));
        assert!(declared < called && called < written, "declared, called, then written back: {source}");
    }

    fn attempt(source: &str) -> Result<Translated, String> {
        let mut include = |_: &str, _: &str| None;
        let tokens = Preprocessor::new(&[], &mut include).run(source)?;
        translate(&parse(&tokens)?, "main_ps", Stage::Pixel, &TranslateOptions::default())
    }

    #[test]
    fn a_one_row_matrix_widens_its_row_to_a_wider_vector() {
        let source = pixel("float1x3 r; float4 main_ps() : SV_Target { float4 v = r; return v; }");
        assert!(source.contains("vec4(r[0], 0)"), "{source}");
    }

    #[test]
    fn an_integer_vector_ternary_picks_each_component_without_mix() {
        let source = pixel(
            "float4 main_ps(int4 a : TEXCOORD0, int4 b : TEXCOORD1, float4 c : TEXCOORD2) : SV_Target { int4 r = (c > 0) ? a : b; return r; }",
        );
        assert!(source.contains("ivec4(("), "{source}");
        assert!(!source.contains("mix(l_b, l_a"), "{source}");
    }

    #[test]
    fn a_struct_filled_from_a_nonzero_scalar_is_refused_rather_than_zeroed() {
        let shader = |value: &str| {
            format!(
                "struct S {{ float a; float b; }};\nfloat4 main_ps() : SV_Target {{ S s = (S){value}; return s.a; }}\n"
            )
        };
        assert!(attempt(&shader("0")).is_ok());
        assert!(attempt(&shader("1")).is_err());
    }

    #[test]
    fn vface_is_negative_for_a_back_face() {
        let source = pixel("float4 main_ps(float f : VFACE) : SV_Target { return f; }");
        assert!(source.contains("(gl_FrontFacing ? 1.0 : -1.0)"), "{source}");
    }

    #[test]
    fn vpos_is_the_pixels_corner() {
        let source = pixel("float4 main_ps(float2 p : VPOS) : SV_Target { return p.xyxy; }");
        assert!(source.contains("floor(gl_FragCoord.xy)"), "{source}");
    }

    #[test]
    fn round_rounds_halves_to_even() {
        let source = pixel("float4 main_ps(float4 a : TEXCOORD0) : SV_Target { return round(a); }");
        assert!(source.contains("roundEven(l_a)"), "{source}");
    }

    #[test]
    fn a_vector_weight_widens_scalar_lerp_ends() {
        let source = pixel("float4 main_ps(float4 a : TEXCOORD0) : SV_Target { return lerp(0, 1, a); }");
        assert!(source.contains("mix(vec4(0.0), vec4(1.0), l_a)"), "{source}");
    }

    #[test]
    fn ldexp_scales_by_a_power_of_two_without_an_integer_exponent() {
        let source = pixel("float4 main_ps(float4 a : TEXCOORD0) : SV_Target { return ldexp(a, 2); }");
        assert!(source.contains("(l_a * exp2(vec4(2.0)))"), "{source}");
    }

    #[test]
    fn asuint_of_an_integer_keeps_its_bits_without_a_float_reinterpretation() {
        let source = pixel("float4 main_ps(int4 i : TEXCOORD0) : SV_Target { uint4 u = asuint(i); return u; }");
        assert!(source.contains("uvec4(l_i)"), "{source}");
        assert!(!source.contains("floatBitsToUint(l_i)"), "{source}");
    }

    #[test]
    fn a_scalar_and_a_vector_combine_logically_as_vectors() {
        let source = pixel(
            "float4 main_ps(float4 a : TEXCOORD0, float b : TEXCOORD1) : SV_Target { bool4 c = (b > 0) && (a > 0); return c; }",
        );
        assert!(source.contains("bvec4(min(ivec4(bvec4("), "{source}");
    }

    #[test]
    fn a_struct_initializer_list_is_read_as_one_run_of_scalars() {
        let source = pixel(
            "struct S { float2 uv; float w; };\nfloat4 main_ps() : SV_Target { S s = {0.5, 0.25, 1}; return s.uv.xyxy * s.w; }",
        );
        assert!(source.contains("T_S(vec2(0.5, 0.25), 1.0)"), "{source}");
        let mut include = |_: &str, _: &str| None;
        for short_or_long in [
            "struct S { float2 uv; float w; };\nfloat4 main_ps() : SV_Target { S s = {0.5, 0.25, 1, 2}; return s.w; }\n",
            "struct S { float2 uv; float w; float z; };\nfloat4 main_ps() : SV_Target { S s = {0.5, 0.25}; return s.w; }\n",
        ] {
            let tokens = Preprocessor::new(&[], &mut include).run(short_or_long).unwrap();
            assert!(translate(&parse(&tokens).unwrap(), "main_ps", Stage::Pixel, &TranslateOptions::default()).is_err(), "{short_or_long}");
        }
    }

    #[test]
    fn frexp_writes_its_exponent_through_an_integer_temporary() {
        let source = pixel("float4 main_ps(float2 v : TEXCOORD0) : SV_Target { float2 e; float2 m = frexp(v, e); return m.xyxy + e.xyxy; }");
        assert!(source.contains("ivec2 hlsl_t"), "{source}");
        assert!(source.contains("frexp(l_v, hlsl_t"), "{source}");
        assert!(source.contains("l_e = vec2(hlsl_t"), "{source}");
    }

    #[test]
    fn get_dimensions_hands_texture_size_an_integer_mip() {
        let source = pixel(
            "Texture2D t; float4 main_ps() : SV_Target { uint w; uint h; uint l; t.GetDimensions(1u, w, h, l); return w; }",
        );
        assert!(source.contains("textureSize(t, int(1u))"), "{source}");
    }

    #[test]
    fn texture_methods_take_the_argument_shapes_their_kind_has() {
        let levels = pixel(
            "Texture2D q; float4 main_ps() : SV_Target { uint w; uint h; uint l; q.GetDimensions(0u, w, h, l); return l; }",
        );
        assert!(levels.contains("l_l = "), "the level count is written: {levels}");
        assert!(levels.contains("floor(log2(float(max(textureSize(q, 0).x, textureSize(q, 0).y))))"), "{levels}");
        let line = pixel("Texture1D q; float4 main_ps() : SV_Target { uint w; uint l; q.GetDimensions(0u, w, l); return w; }");
        assert!(line.contains("textureSize(q, int(0u))") && !line.contains("textureSize(q, int(0u)).x"), "{line}");
        assert!(line.contains("l_l = "), "the 1D form writes its level count, not its mip: {line}");
        let volume = pixel(
            "Texture3D q; SamplerState s; float4 main_ps(float3 u : TEXCOORD0) : SV_Target { return q.Sample(s, u, int3(1, 0, 0)); }",
        );
        assert!(volume.contains("textureOffset(") && !volume.contains("ivec2"), "{volume}");
        let layered = pixel(
            "Texture2DArray q; SamplerState s; float4 main_ps(float3 u : TEXCOORD0) : SV_Target { return q.SampleGrad(s, u, u.xy, u.xy); }",
        );
        assert!(!layered.contains("vec3(l_u.xy"), "a layered texture's gradient is two-wide: {layered}");
        let mut include = |_: &str, _: &str| None;
        let tokens = Preprocessor::new(&[], &mut include)
            .run("TextureCube q; SamplerState s; float4 main_ps(float3 u : TEXCOORD0) : SV_Target { return q.Sample(s, u, int2(1, 0)); }\n")
            .unwrap();
        assert!(translate(&parse(&tokens).unwrap(), "main_ps", Stage::Pixel, &TranslateOptions::default()).is_err(), "a cube takes no offset");
    }

    #[test]
    fn a_negative_or_overflowing_array_length_is_refused_rather_than_wrapped() {
        assert!(attempt("float4 n[-1];\nfloat4 main_ps() : SV_Target { return n[0]; }\n").is_err());
        assert!(
            attempt("float4 n[9223372036854775807 * 2];\nfloat4 main_ps() : SV_Target { return n[0]; }\n").is_err()
        );
        assert!(attempt("float4 n[1 << 99];\nfloat4 main_ps() : SV_Target { return n[0]; }\n").is_err());
    }

    #[test]
    fn an_octal_integer_literal_keeps_its_value_as_a_float() {
        let source = pixel("float4 main_ps() : SV_Target { float f = 010; return f; }");
        assert!(source.contains("float(010)"), "{source}");
    }
}
