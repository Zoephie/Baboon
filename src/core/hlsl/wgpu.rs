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

use crate::core::shader_interface::{MAX_SAMPLERS, UniformBlock, UniformMember, ValueType};

/// A uniform's shape in the block, after the wgpu back end's rewrites: no
/// `bool` (a `uint` stands for it) and no array of scalars or 2-vectors.
#[derive(Debug, Clone, PartialEq, Eq)]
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

/// Vertex attributes by semantic (canonical, upper case: `TEXCOORD0`): one
/// fixed location each, so a vertex type's buffer layout serves every stage
/// that reads it. The commonest come first. 31 entries: Metal's
/// `max_vertex_attributes`; a stage reading one past 15 needs the device's
/// limit raised above WebGPU's default 16.
const ATTRIBUTES: [&str; 31] = [
    "POSITION0", "NORMAL0", "TEXCOORD0", "TANGENT0", "BINORMAL0", "BLENDINDICES0", "BLENDWEIGHT0", "COLOR0",
    "TEXCOORD1", "TEXCOORD2", "TEXCOORD3", "TEXCOORD4", "TEXCOORD5", "TEXCOORD6", "TEXCOORD7", "BLENDWEIGHT1",
    "POSITION1", "POSITION2", "POSITION3", "POSITION4", "POSITION5", "POSITION6", "POSITION7", "NORMAL1",
    "NORMAL2", "NORMAL3", "NORMAL4", "BLENDWEIGHT2", "BLENDWEIGHT3", "COLOR1", "BLENDINDICES1",
];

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
pub(crate) fn attribute_location(semantic: &str) -> Option<u32> {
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
        assert_eq!(attribute_location("BLENDINDICES1"), Some(30));
        assert_eq!(attribute_location("PSIZE0"), None);
        assert_eq!(varying_location("TEXCOORD0"), Some(0));
        assert_eq!(varying_location("FOG0"), Some(15));
        assert_eq!(varying_location("SV_POSITION"), None);
    }
}
