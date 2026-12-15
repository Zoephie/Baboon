//! Reflection: the `RDEF` chunk (resource bindings and constant buffers with
//! each variable's name, offset, size and element count) and the `ISGN` /
//! `OSGN` signatures (each register's semantic).
//!
//! Constants are bound by name and offset, not by register (research 6
//! section 4, step 3): [`ConstantBuffer::pack`] lays values out where this
//! blob's own reflection puts them, so a rebuild that moves a variable still
//! gets the right value.

use super::Error;
use super::container::u32_at;

fn u16_at(bytes: &[u8], offset: usize) -> Option<u16> {
    let pair = bytes.get(offset..offset.checked_add(2)?)?;
    Some(u16::from_le_bytes([pair[0], pair[1]]))
}

fn word(bytes: &[u8], offset: usize, what: &str) -> Result<u32, Error> {
    u32_at(bytes, offset).ok_or_else(|| Error::new(format!("{what} past the end of its chunk (offset {offset})")))
}

fn half(bytes: &[u8], offset: usize, what: &str) -> Result<u16, Error> {
    u16_at(bytes, offset).ok_or_else(|| Error::new(format!("{what} past the end of its chunk (offset {offset})")))
}

fn c_string(bytes: &[u8], offset: usize) -> Result<String, Error> {
    let tail = bytes.get(offset..).ok_or_else(|| Error::new(format!("string offset {offset} past the end")))?;
    let end = tail.iter().position(|&b| b == 0).unwrap_or(tail.len());
    Ok(String::from_utf8_lossy(&tail[..end]).into_owned())
}

/// What a resource binding binds (`D3D_SHADER_INPUT_TYPE`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BindingKind {
    ConstantBuffer,
    TextureBuffer,
    Texture,
    Sampler,
    Other(u32),
}

impl BindingKind {
    fn from_raw(raw: u32) -> Self {
        match raw {
            0 => BindingKind::ConstantBuffer,
            1 => BindingKind::TextureBuffer,
            2 => BindingKind::Texture,
            3 => BindingKind::Sampler,
            other => BindingKind::Other(other),
        }
    }
}

/// One resource binding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    pub name: String,
    pub kind: BindingKind,
    /// `D3D_SRV_DIMENSION` for textures (4 is a 2D texture).
    pub dimension: u32,
    pub slot: u32,
    pub count: u32,
}

/// One variable of a constant buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Variable {
    pub name: String,
    /// Byte offset in the buffer.
    pub offset: u32,
    /// Bytes the variable spans (an array's last element is not padded).
    pub size: u32,
    /// Array length, 0 when not an array.
    pub elements: u16,
    /// `D3D_SHADER_VARIABLE_CLASS`: 0 scalar, 1 vector, 2/3 matrix.
    pub class: u16,
    pub rows: u16,
    pub columns: u16,
    /// Whether the compiled code reads it (`D3D_SVF_USED`).
    pub used: bool,
}

/// One constant buffer (`$Globals` in all of Halo 2's).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConstantBuffer {
    pub name: String,
    /// Bytes, a multiple of 16.
    pub size: u32,
    pub variables: Vec<Variable>,
}

impl ConstantBuffer {
    /// The variable called `name`.
    pub fn variable(&self, name: &str) -> Option<&Variable> {
        self.variables.iter().find(|variable| variable.name == name)
    }

    /// A buffer of `len` bytes (at least [`Self::size`]) with each named
    /// value written where this buffer's reflection puts it.
    ///
    /// Each value is a variable's floats in order: `columns` per element,
    /// array elements on 16-byte rows as HLSL packs them. Fewer floats than
    /// the variable holds leave the rest zero; more, an unknown name, or a
    /// matrix is an error, so a renamed or resized variable fails loudly.
    pub fn pack(&self, len: usize, values: &[(&str, &[f32])]) -> Result<Vec<u8>, Error> {
        let mut bytes = vec![0u8; len.max(self.size as usize)];
        for (name, floats) in values {
            let variable = self
                .variable(name)
                .ok_or_else(|| Error::new(format!("constant `{name}` is not in `{}`", self.name)))?;
            if variable.class > 1 || variable.rows > 1 {
                return Err(Error::new(format!("constant `{name}` is a matrix; pack it as rows")));
            }
            let columns = usize::from(variable.columns.max(1));
            let elements = usize::from(variable.elements.max(1));
            if floats.len() > columns * elements {
                return Err(Error::new(format!(
                    "constant `{name}` holds {} floats, given {}",
                    columns * elements,
                    floats.len()
                )));
            }
            for (index, value) in floats.iter().enumerate() {
                let at = variable.offset as usize + 16 * (index / columns) + 4 * (index % columns);
                let slot = bytes
                    .get_mut(at..at + 4)
                    .ok_or_else(|| Error::new(format!("constant `{name}` lies past the buffer")))?;
                slot.copy_from_slice(&value.to_le_bytes());
            }
        }
        Ok(bytes)
    }

    /// The structural identity of the buffer: each variable's name, element
    /// count and offset (`filter_kernel[4]@0`), joined by commas.
    pub fn signature(&self) -> String {
        let parts: Vec<String> = self
            .variables
            .iter()
            .map(|variable| format!("{}[{}]@{}", variable.name, variable.elements, variable.offset))
            .collect();
        parts.join(",")
    }
}

/// The `RDEF` chunk.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reflection {
    /// `ps_5_0`, `vs_5_0`.
    pub target: String,
    pub creator: String,
    pub bindings: Vec<Binding>,
    pub constant_buffers: Vec<ConstantBuffer>,
}

impl Reflection {
    /// The constant buffer bound at `cb<slot>`, found by its binding's name.
    pub fn constant_buffer_at(&self, slot: u32) -> Option<&ConstantBuffer> {
        let binding = self
            .bindings
            .iter()
            .find(|binding| binding.kind == BindingKind::ConstantBuffer && binding.slot == slot)?;
        self.constant_buffers.iter().find(|buffer| buffer.name == binding.name)
    }

    /// Every constant buffer's [`ConstantBuffer::signature`], joined by `;`.
    pub fn constants_signature(&self) -> String {
        let parts: Vec<String> = self.constant_buffers.iter().map(ConstantBuffer::signature).collect();
        parts.join(";")
    }
}

/// Parse an `RDEF` chunk.
pub fn parse_rdef(d: &[u8]) -> Result<Reflection, Error> {
    let cb_count = word(d, 0, "constant buffer count")? as usize;
    let cb_offset = word(d, 4, "constant buffer table")? as usize;
    let res_count = word(d, 8, "binding count")? as usize;
    let res_offset = word(d, 12, "binding table")? as usize;
    let minor = *d.get(16).ok_or_else(|| Error::new("RDEF version past the end"))?;
    let major = *d.get(17).ok_or_else(|| Error::new("RDEF version past the end"))?;
    let program_type = half(d, 18, "program type")?;
    let creator = c_string(d, word(d, 24, "creator")? as usize)?;
    let stage = match program_type {
        0xFFFF => "ps",
        0xFFFE => "vs",
        0x4753 => "gs",
        0x4853 => "hs",
        0x4453 => "ds",
        0x4353 => "cs",
        _ => "unknown",
    };
    let count_fits = |count: usize, stride: usize| count.checked_mul(stride).is_some_and(|bytes| bytes <= d.len());
    if !count_fits(res_count, 32) || !count_fits(cb_count, 24) {
        return Err(Error::new("RDEF table counts do not fit the chunk"));
    }
    let mut bindings = Vec::with_capacity(res_count);
    for index in 0..res_count {
        let o = res_offset + 32 * index;
        bindings.push(Binding {
            name: c_string(d, word(d, o, "binding name")? as usize)?,
            kind: BindingKind::from_raw(word(d, o + 4, "binding kind")?),
            dimension: word(d, o + 12, "binding dimension")?,
            slot: word(d, o + 20, "binding slot")?,
            count: word(d, o + 24, "binding count")?,
        });
    }
    // Shader model 5's variable records add four words for texture and
    // sampler ranges.
    let variable_stride = if major >= 5 { 40 } else { 24 };
    let mut constant_buffers = Vec::with_capacity(cb_count);
    for index in 0..cb_count {
        let o = cb_offset + 24 * index;
        let var_count = word(d, o + 4, "variable count")? as usize;
        let var_offset = word(d, o + 8, "variable table")? as usize;
        if !count_fits(var_count, variable_stride) {
            return Err(Error::new("RDEF variable count does not fit the chunk"));
        }
        let mut variables = Vec::with_capacity(var_count);
        for v in 0..var_count {
            let v = var_offset + variable_stride * v;
            let type_offset = word(d, v + 16, "variable type")? as usize;
            variables.push(Variable {
                name: c_string(d, word(d, v, "variable name")? as usize)?,
                offset: word(d, v + 4, "variable offset")?,
                size: word(d, v + 8, "variable size")?,
                used: word(d, v + 12, "variable flags")? & 2 != 0,
                class: half(d, type_offset, "type class")?,
                rows: half(d, type_offset + 4, "type rows")?,
                columns: half(d, type_offset + 6, "type columns")?,
                elements: half(d, type_offset + 8, "type elements")?,
            });
        }
        constant_buffers.push(ConstantBuffer {
            name: c_string(d, word(d, o, "constant buffer name")? as usize)?,
            size: word(d, o + 12, "constant buffer size")?,
            variables,
        });
    }
    Ok(Reflection { target: format!("{stage}_{major}_{minor}"), creator, bindings, constant_buffers })
}

/// One register of an input or output signature.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignatureElement {
    pub semantic: String,
    pub index: u32,
    /// `D3D_NAME`: 0 none, 1 position, 64 target.
    pub system_value: u32,
    /// `D3D_REGISTER_COMPONENT_TYPE`: 1 uint, 2 sint, 3 float.
    pub component_type: u32,
    pub register: u32,
    pub mask: u8,
}

/// Parse an `ISGN` or `OSGN` chunk.
pub fn parse_signature(d: &[u8]) -> Result<Vec<SignatureElement>, Error> {
    let count = word(d, 0, "signature count")? as usize;
    if count.checked_mul(24).is_none_or(|bytes| bytes > d.len()) {
        return Err(Error::new("signature count does not fit the chunk"));
    }
    let mut out = Vec::with_capacity(count);
    for index in 0..count {
        let o = 8 + 24 * index;
        out.push(SignatureElement {
            semantic: c_string(d, word(d, o, "semantic name")? as usize)?,
            index: word(d, o + 4, "semantic index")?,
            system_value: word(d, o + 8, "system value")?,
            component_type: word(d, o + 12, "component type")?,
            register: word(d, o + 16, "register")?,
            mask: *d.get(o + 20).ok_or_else(|| Error::new("signature mask past the end"))?,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn buffer() -> ConstantBuffer {
        let variable = |name: &str, offset, size, elements, columns| Variable {
            name: name.to_owned(),
            offset,
            size,
            elements,
            class: 1,
            rows: 1,
            columns,
            used: true,
        };
        ConstantBuffer {
            name: "$Globals".to_owned(),
            size: 96,
            variables: vec![
                variable("filter_kernel", 0, 64, 4, 4),
                variable("tex_size", 64, 8, 0, 2),
                variable("weights", 80, 8, 2, 1),
            ],
        }
    }

    #[test]
    fn constants_pack_by_name_at_their_reflected_offsets() {
        let cb = buffer();
        let bytes = cb.pack(0, &[("tex_size", &[2.0, 3.0]), ("filter_kernel", &[1.0, 0.0, 0.0, 0.5, 9.0])]).unwrap();
        assert_eq!(bytes.len(), 96);
        let float = |at: usize| f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        assert_eq!((float(0), float(12), float(16)), (1.0, 0.5, 9.0));
        assert_eq!((float(64), float(68)), (2.0, 3.0));
        // A scalar array puts each element on its own 16-byte row.
        let bytes = cb.pack(128, &[("weights", &[4.0, 5.0])]).unwrap();
        assert_eq!(bytes.len(), 128);
        assert_eq!(f32::from_le_bytes(bytes[80..84].try_into().unwrap()), 4.0);
        assert_eq!(f32::from_le_bytes(bytes[96..100].try_into().unwrap()), 5.0);

        // Must fail: a name the blob does not have, or too many floats.
        assert!(cb.pack(0, &[("gamma_bright", &[1.0])]).is_err());
        assert!(cb.pack(0, &[("tex_size", &[1.0, 2.0, 3.0])]).is_err());
        assert_eq!(cb.signature(), "filter_kernel[4]@0,tex_size[0]@64,weights[2]@80");
    }

    #[test]
    fn short_chunks_are_errors_not_panics() {
        assert!(parse_rdef(&[0u8; 8]).is_err());
        assert!(parse_signature(&[5, 0, 0, 0, 8, 0, 0, 0]).is_err());
        assert_eq!(parse_signature(&[0, 0, 0, 0, 8, 0, 0, 0]).unwrap(), Vec::new());
    }
}
