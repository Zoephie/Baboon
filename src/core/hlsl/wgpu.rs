//! What the wgpu back end of the emitters shares: the std140 layout of a
//! pass's uniform block, the semantic → location tables both stages read, and
//! the assignment of textures to shared sampler slots
//! (docs/scenario-preview-build.md section 3; the binding convention itself is
//! [`crate::core::shader_interface`]).
//!
//! naga 30's Metal writer lays a std140 array of scalars or 2-vectors out at
//! the element's own size (std140's stride is 16) and every member after it
//! at the wrong offset, silently (3-wgpu-proof.md section 8, finding 1). So no
//! such array reaches a uniform block: [`Layout::Widened`] puts each element
//! in a 16-byte slot of a 4-vector array, which every writer agrees on.

use std::collections::HashMap;

use std::fmt::Write as _;

use crate::core::shader_interface::{
    self, MAX_SAMPLERS, SamplerBinding, StorageBinding, TextureBinding, TextureKind, UniformBlock, UniformMember,
    ValueType, WgpuInterface,
};

/// A uniform's shape in the block, after the wgpu back end's rewrites: no
/// `bool` (a `uint` stands for it) and no array of scalars or 2-vectors.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum Layout {
    Value(ValueType),
    /// An array of scalars or 2-vectors, each element in the first
    /// components of a 4-vector: declared as a `vec4` / `ivec4` / `uvec4`
    /// array and read through `.x` or `.xy`. Its members report the element
    /// type with a 16-byte stride.
    Widened(ValueType, u32),
    /// An array of anything else: 3- or 4-vectors, matrices, structs, arrays.
    Array(Box<Layout>, u32),
    /// Named fields, in order.
    Struct(Vec<(String, Layout)>),
}

fn round_up(value: u32, to: u32) -> u32 {
    value.div_ceil(to) * to
}

/// std140's base alignment and size of a value.
fn value_shape(ty: ValueType) -> (u32, u32) {
    match ty {
        ValueType::Float | ValueType::Int | ValueType::UInt => (4, 4),
        ValueType::Vec2 | ValueType::IVec2 | ValueType::UVec2 => (8, 8),
        ValueType::Vec3 | ValueType::IVec3 | ValueType::UVec3 => (16, 12),
        ValueType::Vec4 | ValueType::IVec4 | ValueType::UVec4 => (16, 16),
        // Columns of 3-vectors, each padded to 16 bytes: GLSL `mat3`.
        ValueType::Mat3 => (16, 48),
        ValueType::Mat4 => (16, 64),
        // GLSL `mat4x3`: four columns of 3-vectors.
        ValueType::Mat4x3 => (16, 64),
    }
}

impl Layout {
    /// std140's base alignment and size.
    pub(crate) fn shape(&self) -> (u32, u32) {
        match self {
            Self::Value(ty) => value_shape(*ty),
            Self::Widened(_, count) => (16, 16 * count),
            Self::Array(element, count) => {
                let (align, size) = element.shape();
                let align = round_up(align, 16);
                (align, round_up(size, align) * count)
            }
            Self::Struct(fields) => {
                let mut end = 0;
                let mut align = 16;
                for (_, field) in fields {
                    let (field_align, size) = field.shape();
                    end = round_up(end, field_align) + size;
                    align = align.max(field_align);
                }
                (align, round_up(end, align))
            }
        }
    }

    /// The members this one is, flattened from `offset`: a struct's fields
    /// as `name.field`, an array of structs or arrays element by element as
    /// `name[i]`.
    fn flatten(&self, name: &str, offset: u32, members: &mut Vec<UniformMember>) {
        match self {
            Self::Value(ty) => members.push(UniformMember { name: name.to_owned(), ty: *ty, offset, stride: 0, count: 1 }),
            Self::Widened(ty, count) => {
                members.push(UniformMember { name: name.to_owned(), ty: *ty, offset, stride: 16, count: *count });
            }
            Self::Array(element, count) => {
                let (align, size) = element.shape();
                let stride = round_up(size, round_up(align, 16));
                match **element {
                    Self::Value(ty) => {
                        members.push(UniformMember { name: name.to_owned(), ty, offset, stride, count: *count });
                    }
                    _ => {
                        for at in 0..*count {
                            element.flatten(&format!("{name}[{at}]"), offset + at * stride, members);
                        }
                    }
                }
            }
            Self::Struct(fields) => {
                let mut end = 0;
                for (field_name, field) in fields {
                    let (align, size) = field.shape();
                    let at = round_up(end, align);
                    field.flatten(&format!("{name}.{field_name}"), offset + at, members);
                    end = at + size;
                }
            }
        }
    }
}

/// The std140 block holding `members` in order: each one's offset, and the
/// block's size rounded to 16 bytes.
pub(crate) fn uniform_block(members: &[(String, Layout)]) -> UniformBlock {
    let mut flat = Vec::new();
    let mut end = 0;
    for (name, layout) in members {
        let (align, size) = layout.shape();
        let at = round_up(end, align);
        layout.flatten(name, at, &mut flat);
        end = at + size;
    }
    UniformBlock { size: round_up(end, 16), members: flat }
}

/// The line that opens a stage's bindings in its source, and the one that
/// closes them: what [`link`](super::emit::link) writes again for a pair.
pub(crate) const BINDINGS_BEGIN: &str = "// wgpu bindings\n";
pub(crate) const BINDINGS_END: &str = "// end of wgpu bindings\n";

/// One member of a stage's uniform block, enough to declare it again in
/// the other stage of a pass.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct BlockMember {
    /// The uniform's name, as the interface reports it.
    pub(crate) name: String,
    /// Its declaration inside the block (`    vec4 hlsl_u_x[5];\n`).
    pub(crate) line: String,
    pub(crate) layout: Layout,
}

/// What a wgpu stage binds, as declarations: both stages of a pass must
/// agree on every binding, so a pass declares the union of its two stages'
/// in each ([`link`](super::emit::link)). A stage alone declares its own.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct WgpuBindings {
    /// The struct definitions the block's members need (`T_` and `U_`), by
    /// name, dependencies first.
    pub(crate) structs: Vec<(String, String)>,
    pub(crate) block: Vec<BlockMember>,
    /// Textures in binding order: name, kind, the GLSL texture type.
    #[serde(with = "crate::core::hlsl::serde_binding_textures")]
    pub(crate) textures: Vec<(String, TextureKind, &'static str)>,
    /// Storage buffers in binding order.
    pub(crate) buffers: Vec<String>,
}

impl WgpuBindings {
    /// Both stages' bindings, `self`'s first: a member, texture or buffer
    /// both declare must be declared alike.
    // Read by `emit::link`: the scenario preview's pass assembly and the wgpu sweeps.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn union(&self, other: &Self) -> Result<Self, String> {
        let mut union = self.clone();
        for (name, text) in &other.structs {
            match union.structs.iter().find(|(known, _)| known == name) {
                Some((_, known)) if known != text => return Err(format!("the struct {name} differs between the stages")),
                Some(_) => {}
                None => union.structs.push((name.clone(), text.clone())),
            }
        }
        for member in &other.block {
            match union.block.iter().find(|known| known.name == member.name) {
                Some(known) if known != member => {
                    return Err(format!("the uniform {} differs between the stages", member.name));
                }
                Some(_) => {}
                None => union.block.push(member.clone()),
            }
        }
        for texture in &other.textures {
            match union.textures.iter().find(|known| known.0 == texture.0) {
                Some(known) if known != texture => return Err(format!("the texture {} differs between the stages", texture.0)),
                Some(_) => {}
                None => union.textures.push(texture.clone()),
            }
        }
        for buffer in &other.buffers {
            if !union.buffers.contains(buffer) {
                union.buffers.push(buffer.clone());
            }
        }
        Ok(union)
    }

    /// The declarations, between [`BINDINGS_BEGIN`] and [`BINDINGS_END`],
    /// by the binding convention, and the interface they make (without
    /// attributes and varyings). `states` share sampler slots
    /// ([`SamplerSlots`]); each texture's sampler is the macro
    /// `hlsl_s_<texture>`, which the stage's sampling calls name. Structs
    /// `source` already defines are not written again.
    pub(crate) fn declare(&self, states: &[(&str, u32)], source: &str) -> Result<(String, WgpuInterface), String> {
        let mut text = String::from(BINDINGS_BEGIN);
        let mut interface = WgpuInterface::default();
        for (name, definition) in &self.structs {
            if !source.contains(&format!("struct {name} {{")) {
                text.push_str(definition);
            }
        }
        if !self.block.is_empty() {
            let _ = writeln!(text, "layout(std140, set = {}, binding = 0) uniform hlsl_Params {{", shader_interface::UNIFORM_GROUP);
            let mut members = Vec::with_capacity(self.block.len());
            for member in &self.block {
                text.push_str(&member.line);
                members.push((member.name.clone(), member.layout.clone()));
            }
            text.push_str("};\n");
            interface.block = Some(uniform_block(&members));
        }
        let group = shader_interface::TEXTURE_GROUP;
        let mut slots = SamplerSlots::new(states);
        for (index, (name, kind, glsl)) in self.textures.iter().enumerate() {
            let binding = shader_interface::texture_binding(index as u32);
            let slot = slots.slot(name);
            let _ = writeln!(text, "layout(set = {group}, binding = {binding}) uniform {glsl} {name};");
            let _ = writeln!(text, "#define hlsl_s_{name} hlsl_sampler{slot}");
            interface.textures.push(TextureBinding { name: name.clone(), kind: *kind, binding, sampler_slot: slot });
        }
        slots.check(self.textures.len())?;
        for slot in 0..slots.count() {
            let binding = shader_interface::sampler_binding(slot);
            let _ = writeln!(text, "layout(set = {group}, binding = {binding}) uniform sampler hlsl_sampler{slot};");
            interface.samplers.push(SamplerBinding { slot, binding });
        }
        for (binding, name) in self.buffers.iter().enumerate() {
            let binding = binding as u32;
            let _ = writeln!(
                text,
                "layout(std430, set = {}, binding = {binding}) readonly buffer hlsl_buffer_{name} {{ uint {name}[]; }};",
                shader_interface::STORAGE_GROUP
            );
            interface.buffers.push(StorageBinding { name: name.clone(), binding });
        }
        text.push_str(BINDINGS_END);
        Ok((text, interface))
    }
}

/// `source` with its bindings (between [`BINDINGS_BEGIN`] and
/// [`BINDINGS_END`]) replaced by `bindings`.
// Read by `emit::link`.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn replace_bindings(source: &str, bindings: &str) -> Result<String, String> {
    let begin = source.find(BINDINGS_BEGIN).ok_or("a wgpu stage without its bindings")?;
    let end = source[begin..].find(BINDINGS_END).ok_or("a wgpu stage whose bindings do not close")? + begin + BINDINGS_END.len();
    Ok(format!("{}{bindings}{}", &source[..begin], &source[end..]))
}

/// Vertex attributes by semantic (canonical, upper case: `TEXCOORD0`): one
/// fixed location each, so a vertex type's buffer layout serves every stage
/// that reads it. The commonest come first. 30 locations: DX12's
/// `max_vertex_attributes` (Metal gives 31); a stage reading one past 15
/// needs the device's limit raised above WebGPU's default 16. Every entry is
/// a vertex input some translated stage declares (Halo 3, ODST and Reach kit
/// sources: the water shading vertex's `POSITION1`–`7` and `NORMAL1`–`4`,
/// `static_prt_quadratic_vs`'s `BLENDWEIGHT1`–`3`), so none can go; the
/// 31st semantic shares a slot instead ([`SHARED_ATTRIBUTES`]).
/// `BLENDINDICES1`, which once held a slot, no Halo 3, ODST or Reach kit
/// source reads.
const ATTRIBUTES: [&str; 30] = [
    "POSITION0", "NORMAL0", "TEXCOORD0", "TANGENT0", "BINORMAL0", "BLENDINDICES0", "BLENDWEIGHT0", "COLOR0",
    "TEXCOORD1", "TEXCOORD2", "TEXCOORD3", "TEXCOORD4", "TEXCOORD5", "TEXCOORD6", "TEXCOORD7", "BLENDWEIGHT1",
    "POSITION1", "POSITION2", "POSITION3", "POSITION4", "POSITION5", "POSITION6", "POSITION7", "NORMAL1",
    "NORMAL2", "NORMAL3", "NORMAL4", "BLENDWEIGHT2", "BLENDWEIGHT3", "COLOR1",
];

/// Semantics placed at another's location: (semantic, the one whose slot it
/// takes). A pair may share only while no stage declares both and no layout
/// feeds both. `COLOR2` is the Reach and Halo 4 decorators' instance
/// `auxilary_info` (Reach `decorators.hlsl`'s `s_decorator_instance_input`,
/// the one kit vertex input with that semantic; the decorator layout feeds
/// it); `BLENDWEIGHT3` is read only by the PRT quadratic entries
/// (`static_prt_quadratic_vs`: Halo 3 and ODST `entry_points.fx`,
/// `terrain_new.fx`, Reach `foliage.hlsl`), which declare no `COLOR2`, and
/// no layout feeds it (PRT streams are not uploaded: a PRT instance draws
/// `static_sh`). Halo 3's other `COLOR2` input (the contrail's
/// `next_col_sample`) sits in the `pc` DX9 branch beside a `COLOR3` that
/// has no location either.
const SHARED_ATTRIBUTES: [(&str, &str); 1] = [("COLOR2", "BLENDWEIGHT3")];

/// Varyings by semantic: the vertex stage's output and the pixel stage's
/// input meet at one location though each is translated alone. The first 16
/// (what the translated Halo 3, ODST, Reach and Halo 4 stages and the Halo CE
/// and Halo 2 pixel stages use) fit WebGPU's default
/// `max_inter_stage_shader_variables`; the rest need it raised (Metal on
/// Apple GPUs gives 31).
const VARYINGS: [&str; 24] = [
    "TEXCOORD0", "TEXCOORD1", "TEXCOORD2", "TEXCOORD3", "TEXCOORD4", "TEXCOORD5", "TEXCOORD6", "TEXCOORD7",
    "TEXCOORD8", "TEXCOORD9", "TEXCOORD10", "TEXCOORD11", "COLOR0", "COLOR1", "NORMAL0", "FOG0",
    "TEXCOORD12", "TEXCOORD13", "TEXCOORD14", "TEXCOORD15", "TANGENT0", "BINORMAL0", "COLOR2", "COLOR3",
];

/// The fixed location of a vertex input, by canonical semantic.
/// A semantic of [`SHARED_ATTRIBUTES`] has its partner's location.
pub(crate) fn attribute_location(semantic: &str) -> Option<u32> {
    let semantic = SHARED_ATTRIBUTES.iter().find(|(shared, _)| *shared == semantic).map_or(semantic, |(_, partner)| *partner);
    ATTRIBUTES.iter().position(|known| *known == semantic).map(|at| at as u32)
}

/// The fixed location of a varying, by canonical semantic.
pub(crate) fn varying_location(semantic: &str) -> Option<u32> {
    VARYINGS.iter().position(|known| *known == semantic).map(|at| at as u32)
}

/// Sampler slots handed out texture by texture, in the textures' order:
/// textures the states give one id share a slot, any other has its own.
#[derive(Debug, Default)]
pub(crate) struct SamplerSlots<'a> {
    states: &'a [(&'a str, u32)],
    /// Each slot's key: a state id, or the texture that owns it.
    keys: Vec<SlotKey>,
}

#[derive(Debug, PartialEq, Eq)]
enum SlotKey {
    State(u32),
    Own(String),
}

impl<'a> SamplerSlots<'a> {
    pub(crate) fn new(states: &'a [(&'a str, u32)]) -> Self {
        Self { states, keys: Vec::new() }
    }

    /// `texture`'s slot.
    pub(crate) fn slot(&mut self, texture: &str) -> u32 {
        let key = match self.states.iter().find(|(name, _)| *name == texture) {
            Some((_, state)) => SlotKey::State(*state),
            None => SlotKey::Own(texture.to_owned()),
        };
        match self.keys.iter().position(|known| *known == key) {
            Some(at) => at as u32,
            None => {
                self.keys.push(key);
                self.keys.len() as u32 - 1
            }
        }
    }

    pub(crate) fn count(&self) -> u32 {
        self.keys.len() as u32
    }

    /// An error when more slots were handed out than a stage may bind.
    pub(crate) fn check(&self, textures: usize) -> Result<(), String> {
        if self.count() > MAX_SAMPLERS {
            return Err(format!(
                "{} sampler states among {textures} textures; a stage binds at most {MAX_SAMPLERS} samplers",
                self.count()
            ));
        }
        Ok(())
    }
}

/// Each texture's sampler slot ([`SamplerSlots`]). More than
/// [`MAX_SAMPLERS`](crate::core::shader_interface::MAX_SAMPLERS) slots is an
/// error: Metal binds at most 16 samplers a stage.
// For the renderer's material binding (B-2, Phase 2).
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn assign_sampler_slots(textures: &[String], states: &[(&str, u32)]) -> Result<Vec<u32>, String> {
    let mut slots = SamplerSlots::new(states);
    let assigned = textures.iter().map(|texture| slots.slot(texture)).collect();
    slots.check(textures.len())?;
    Ok(assigned)
}

/// State ids for [`assign_sampler_slots`] from each texture's sampler
/// state: equal states share an id. If that leaves more than
/// [`MAX_SAMPLERS`](crate::core::shader_interface::MAX_SAMPLERS) ids, states
/// are grouped by `coarser` instead (say, ignoring anisotropy), which is
/// what Phase 0 found Halo 3 and ODST need for 10 and 27 materials
/// (7-phase0-measurements.md, "Samplers on Metal"); the caller binds each
/// group with one of its members' states.
// For the renderer's material binding (B-2, Phase 2).
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn group_sampler_states<K: Eq + std::hash::Hash + Clone>(
    textures: &[(&str, K)],
    coarser: impl Fn(&K) -> K,
) -> Vec<(String, u32)> {
    let group = |key_of: &dyn Fn(&K) -> K| {
        let mut ids: HashMap<K, u32> = HashMap::new();
        let grouped: Vec<(String, u32)> = textures
            .iter()
            .map(|(name, state)| {
                let next = ids.len() as u32;
                ((*name).to_owned(), *ids.entry(key_of(state)).or_insert(next))
            })
            .collect();
        (grouped, ids.len() as u32)
    };
    let (exact, count) = group(&|state: &K| state.clone());
    if count <= MAX_SAMPLERS {
        return exact;
    }
    group(&coarser).0
}


/// The separate GLSL texture type a wgpu stage declares for a binding of
/// `kind`: the emitter's `texture_type` for the source kind each binding
/// kind comes from (a 1D texture and a buffer have no binding kind).
pub(crate) fn glsl_texture_type(kind: TextureKind) -> &'static str {
    match kind {
        TextureKind::D2 => "texture2D",
        TextureKind::D2Array => "texture2DArray",
        TextureKind::D3 => "texture3D",
        TextureKind::Cube => "textureCube",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// std140 by hand: a float after a vec3 packs into its last four bytes;
    /// an array of floats takes 16 bytes an element; a struct rounds to 16;
    /// a mat4x3 is four padded columns.
    #[test]
    fn a_wgpu_uniform_block_follows_std140() {
        let members = vec![
            ("a".to_owned(), Layout::Value(ValueType::Vec3)),
            ("b".to_owned(), Layout::Value(ValueType::Float)),
            ("c".to_owned(), Layout::Widened(ValueType::Float, 5)),
            ("d".to_owned(), Layout::Value(ValueType::Vec2)),
            (
                "s".to_owned(),
                Layout::Array(
                    Box::new(Layout::Struct(vec![
                        ("x".to_owned(), Layout::Value(ValueType::Float)),
                        ("y".to_owned(), Layout::Widened(ValueType::Vec2, 2)),
                    ])),
                    2,
                ),
            ),
            ("m".to_owned(), Layout::Value(ValueType::Mat4x3)),
            ("v".to_owned(), Layout::Array(Box::new(Layout::Value(ValueType::Vec4)), 3)),
        ];
        let block = uniform_block(&members);
        let at = |name: &str| block.members.iter().find(|member| member.name == name).unwrap().clone();
        assert_eq!(at("a").offset, 0);
        assert_eq!(at("b").offset, 12);
        assert_eq!((at("c").offset, at("c").stride, at("c").count, at("c").ty), (16, 16, 5, ValueType::Float));
        assert_eq!(at("d").offset, 96);
        // The struct aligns to 16: x at 112, y at 128 (two 16-byte slots), 48 bytes an element.
        assert_eq!(at("s[0].x").offset, 112);
        assert_eq!((at("s[0].y").offset, at("s[0].y").stride), (128, 16));
        assert_eq!(at("s[1].x").offset, 160);
        assert_eq!(at("m").offset, 208);
        assert_eq!((at("v").offset, at("v").stride, at("v").count), (272, 16, 3));
        assert_eq!(block.size, 320);
    }

    /// Shared states share a slot, others get their own, and a 17th slot is
    /// refused; grouping by a coarser key brings 17 states under 16.
    #[test]
    fn wgpu_sampler_slots_are_shared_by_state_and_capped_at_16() {
        let textures: Vec<String> = (0..18).map(|at| format!("t{at}")).collect();
        let names: Vec<&str> = textures.iter().map(String::as_str).collect();
        let slots = assign_sampler_slots(&textures, &[("t0", 7), ("t3", 7), ("t5", 9)]).unwrap_err();
        assert!(slots.contains("17 sampler states"), "{slots}");
        let states: Vec<(&str, u32)> = names.iter().map(|name| (*name, 1)).collect();
        assert_eq!(assign_sampler_slots(&textures, &states).unwrap(), vec![0; 18]);
        let few = assign_sampler_slots(&textures[..4], &[("t1", 3), ("t3", 3)]).unwrap();
        assert_eq!(few, [0, 1, 2, 1]);
        // 17 distinct states (an anisotropy each on one filter pair) group into 2.
        let states: Vec<(&str, (u8, u8))> = names[..17].iter().enumerate().map(|(at, name)| (*name, ((at % 2) as u8, at as u8))).collect();
        let grouped = group_sampler_states(&states, |&(filter, _)| (filter, 0));
        let textures: Vec<String> = grouped.iter().map(|(name, _)| name.clone()).collect();
        let ids: Vec<(&str, u32)> = grouped.iter().map(|(name, id)| (name.as_str(), *id)).collect();
        assert_eq!(assign_sampler_slots(&textures, &ids).unwrap().iter().max(), Some(&1));
        let exact = group_sampler_states(&states[..16], |&(filter, _)| (filter, 0));
        assert_eq!(exact.iter().map(|(_, id)| *id).max(), Some(15));
    }

    #[test]
    fn wgpu_locations_are_fixed_by_semantic() {
        assert_eq!(attribute_location("POSITION0"), Some(0));
        assert_eq!(attribute_location("COLOR1"), Some(29));
        // COLOR2 shares BLENDWEIGHT3's slot; every location fits DX12's 30.
        assert_eq!(attribute_location("BLENDWEIGHT3"), Some(28));
        assert_eq!(attribute_location("COLOR2"), Some(28));
        assert_eq!(attribute_location("COLOR3"), None);
        let every: Vec<u32> = ATTRIBUTES.iter().chain(SHARED_ATTRIBUTES.iter().map(|(shared, _)| shared)).filter_map(|semantic| attribute_location(semantic)).collect();
        assert_eq!(every.len(), 31, "every semantic has a location");
        assert!(every.iter().all(|&location| location < 30), "{every:?}");
        // Distinct but for the shared pairs, whose partners are in the table.
        let mut distinct = every;
        distinct.sort_unstable();
        distinct.dedup();
        assert_eq!(distinct.len(), ATTRIBUTES.len());
        for (shared, partner) in SHARED_ATTRIBUTES {
            assert!(!ATTRIBUTES.contains(&shared) && ATTRIBUTES.contains(&partner), "{shared} {partner}");
        }
        assert_eq!(attribute_location("BLENDINDICES1"), None);
        assert_eq!(attribute_location("PSIZE0"), None);
        assert_eq!(varying_location("TEXCOORD0"), Some(0));
        assert_eq!(varying_location("FOG0"), Some(15));
        assert_eq!(varying_location("SV_POSITION"), None);
    }
}
