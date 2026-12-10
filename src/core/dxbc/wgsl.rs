//! Shader model 4/5 → WGSL text.
//!
//! Registers stay raw 32-bit lanes (`vec4<u32>`), as DXBC keeps them
//! untyped: each op views its sources as the type the op defines (a float
//! add, an integer compare) and writes its result back as bits, so an integer
//! loop counter and floats can share a register exactly. A write mask becomes
//! one lane assignment per written lane (WGSL cannot assign `v.xy`).
//!
//! Linking follows D3D's, by semantic: `COLOR n` is location 1 + n and
//! `TEXCOORD n` location 3 + n ([`varying_location`]), so a vertex stage
//! written for these pixel shaders uses the same map. Resources go where
//! [`Bindings`] puts them.
//!
//! Not emulated (research 6 section 6, item 6): D3D's saturate of NaN to 0,
//! its `min`/`max` NaN rule and denormal flushing. None of the 51 blobs
//! produces a NaN on finite inputs.

use std::fmt::Write;

use super::bytecode::{Declaration, Index, Interpolation, Modifier, Op, Opcode, Operand, RegisterFile, Stage};
use super::{Error, Shader};

/// Where a translated shader's resources bind: all in one group, a
/// constant buffer `cb n` at `constant_buffer_base + n`, a texture `t n` at
/// `texture_base + n` and a sampler `s n` at `sampler_base + n`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bindings {
    pub group: u32,
    pub constant_buffer_base: u32,
    pub texture_base: u32,
    pub sampler_base: u32,
}

impl Default for Bindings {
    /// Group 0; constant buffers from 0, textures from 16, samplers from 32
    /// (D3D11 has 14 constant buffer and 16 sampler slots a stage).
    fn default() -> Self {
        Self { group: 0, constant_buffer_base: 0, texture_base: 16, sampler_base: 32 }
    }
}

impl Bindings {
    pub fn constant_buffer(&self, slot: u32) -> u32 {
        self.constant_buffer_base + slot
    }

    pub fn texture(&self, slot: u32) -> u32 {
        self.texture_base + slot
    }

    pub fn sampler(&self, slot: u32) -> u32 {
        self.sampler_base + slot
    }
}

/// The location of a varying by semantic: `COLOR0/1` → 1/2,
/// `TEXCOORD0..15` → 3..18.
pub fn varying_location(semantic: &str, index: u32) -> Option<u32> {
    if semantic.eq_ignore_ascii_case("COLOR") && index < 2 {
        Some(1 + index)
    } else if semantic.eq_ignore_ascii_case("TEXCOORD") && index < 16 {
        Some(3 + index)
    } else {
        None
    }
}

/// A constant buffer the shader declares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConstantBufferUse {
    pub slot: u32,
    /// 16-byte rows; the bound buffer must hold at least `16 * rows` bytes.
    pub rows: u32,
    pub binding: u32,
}

/// A texture or sampler the shader declares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResourceUse {
    pub slot: u32,
    pub binding: u32,
}

/// A pixel input or vertex output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Varying {
    pub location: u32,
    pub register: u32,
    pub interpolation: Interpolation,
    pub semantic: String,
    pub index: u32,
}

/// A translated shader and what binding it needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Translation {
    pub wgsl: String,
    pub stage: Stage,
    /// `ps_main` or `vs_main`.
    pub entry: &'static str,
    pub constant_buffers: Vec<ConstantBufferUse>,
    pub textures: Vec<ResourceUse>,
    pub samplers: Vec<ResourceUse>,
    /// Pixel inputs, or vertex outputs other than the position.
    pub varyings: Vec<Varying>,
    /// Vertex inputs: each at location = its register, `vec4<f32>`.
    pub vertex_inputs: Vec<u32>,
    /// Pixel outputs: the colour target index of each.
    pub color_outputs: Vec<u32>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Ty {
    F,
    I,
    U,
}

const LANES: [char; 4] = ['x', 'y', 'z', 'w'];

fn swizzle_text(swizzle: [u8; 4]) -> String {
    swizzle.iter().map(|&lane| LANES[usize::from(lane & 3)]).collect()
}

struct Emitter {
    out: String,
    indent: usize,
}

impl Emitter {
    fn line(&mut self, text: &str) {
        for _ in 0..self.indent {
            self.out.push_str("    ");
        }
        self.out.push_str(text);
        self.out.push('\n');
    }

    /// A source register's lanes as a swizzled `vec4<u32>` expression.
    fn raw(&self, op: &Operand) -> Result<String, Error> {
        let swizzle = swizzle_text(op.swizzle);
        Ok(match op.file {
            RegisterFile::Temp => format!("r{}.{swizzle}", register(op)?),
            RegisterFile::Input => format!("v{}.{swizzle}", register(op)?),
            RegisterFile::Output => format!("o{}.{swizzle}", register(op)?),
            RegisterFile::Immediate => {
                let lanes: Vec<String> = op
                    .swizzle
                    .iter()
                    .map(|&lane| format!("{:#010x}u", op.immediate[usize::from(lane & 3)]))
                    .collect();
                format!("vec4<u32>({})", lanes.join(", "))
            }
            RegisterFile::ConstantBuffer => {
                let slot = match op.indices.first() {
                    Some(Index::Immediate(slot)) => *slot,
                    _ => return Err(Error::new("a constant buffer chosen at run time")),
                };
                let row = match op.indices.get(1) {
                    Some(Index::Immediate(row)) => row.to_string(),
                    Some(Index::Relative { base, register }) => {
                        // The row is `base` plus one lane read as a signed integer.
                        let lane = self.raw(register)?;
                        format!("u32(i32({base}) + bitcast<i32>(({lane}).x))")
                    }
                    None => return Err(Error::new("a constant buffer operand without a row")),
                };
                format!("cb{slot}.v[{row}].{swizzle}")
            }
            other => return Err(Error::new(format!("source register file {other:?}"))),
        })
    }

    /// A source viewed as `ty`, with its modifier applied in that type.
    fn src(&self, op: &Operand, ty: Ty) -> Result<String, Error> {
        let raw = self.raw(op)?;
        let typed = match ty {
            Ty::U => raw,
            Ty::F => format!("bitcast<vec4<f32>>({raw})"),
            Ty::I => format!("bitcast<vec4<i32>>({raw})"),
        };
        Ok(match (op.modifier, ty) {
            (Modifier::None, _) => typed,
            (_, Ty::U) => return Err(Error::new("a modifier on an untyped source")),
            (Modifier::Neg, _) => format!("(-{typed})"),
            (Modifier::Abs, _) => format!("abs({typed})"),
            (Modifier::AbsNeg, _) => format!("(-abs({typed}))"),
        })
    }

    /// The first lane of a condition operand, tested for non-zero bits.
    fn condition(&self, op: &Operand, nonzero: bool) -> Result<String, Error> {
        let lane = format!("({}).x", self.raw(op)?);
        Ok(if nonzero { format!("{lane} != 0u") } else { format!("{lane} == 0u") })
    }

    /// Write `value`, a `ty` vec4 expression, to the destination's lanes.
    fn store(&mut self, dst: &Operand, value: &str, ty: Ty, saturate: bool) -> Result<(), Error> {
        if dst.file == RegisterFile::Null {
            return Ok(());
        }
        let name = match dst.file {
            RegisterFile::Temp => format!("r{}", register(dst)?),
            RegisterFile::Output => format!("o{}", register(dst)?),
            other => return Err(Error::new(format!("destination register file {other:?}"))),
        };
        let value = match (saturate, ty) {
            (false, _) => value.to_owned(),
            (true, Ty::F) => format!("clamp({value}, vec4<f32>(0.0), vec4<f32>(1.0))"),
            (true, _) => return Err(Error::new("saturate on an integer result")),
        };
        let bits = match ty {
            Ty::U => value,
            Ty::F | Ty::I => format!("bitcast<vec4<u32>>({value})"),
        };
        self.line(&format!("t = {bits};"));
        for (k, lane) in LANES.iter().enumerate() {
            if (dst.mask >> k) & 1 != 0 {
                self.line(&format!("{name}.{lane} = t.{lane};"));
            }
        }
        Ok(())
    }
}

fn register(op: &Operand) -> Result<u32, Error> {
    op.register().ok_or_else(|| Error::new("an indexed register"))
}

fn compare(a: &str, b: &str, op: &str) -> String {
    format!("select(vec4<u32>(0u), vec4<u32>(0xffffffffu), {a} {op} {b})")
}

fn interpolation_attribute(interpolation: Interpolation) -> &'static str {
    match interpolation {
        Interpolation::Constant => "@interpolate(flat)",
        Interpolation::Linear => "@interpolate(perspective, center)",
        Interpolation::LinearCentroid => "@interpolate(perspective, centroid)",
        Interpolation::LinearSample => "@interpolate(perspective, sample)",
        Interpolation::LinearNoPerspective => "@interpolate(linear, center)",
        Interpolation::LinearNoPerspectiveCentroid => "@interpolate(linear, centroid)",
        Interpolation::LinearNoPerspectiveSample => "@interpolate(linear, sample)",
    }
}

/// Translate `shader` to one WGSL module with a single entry point.
pub fn translate(shader: &Shader, bindings: &Bindings) -> Result<Translation, Error> {
    let program = &shader.program;
    let pixel = program.stage == Stage::Pixel;
    let mut temps = 0;
    let mut constant_buffers = Vec::new();
    let mut textures = Vec::new();
    let mut samplers = Vec::new();
    let mut pixel_inputs = Vec::new();
    let mut vertex_inputs = Vec::new();
    let mut outputs: Vec<(u32, Option<u32>)> = Vec::new();
    for declaration in program.declarations() {
        match declaration {
            Declaration::Temps(count) => temps = *count,
            Declaration::ConstantBuffer { slot, rows, .. } => {
                if *rows == 0 || *rows > 4096 {
                    return Err(Error::new(format!("constant buffer cb{slot} of {rows} rows")));
                }
                constant_buffers.push(ConstantBufferUse { slot: *slot, rows: *rows, binding: bindings.constant_buffer(*slot) });
            }
            Declaration::Resource { slot, dimension, return_type } => {
                if *dimension != 3 {
                    return Err(Error::new(format!("resource t{slot} of dimension {dimension} (only 2D textures)")));
                }
                if *return_type != 0x5555 {
                    return Err(Error::new(format!("resource t{slot} returns {return_type:#x} (only float)")));
                }
                textures.push(ResourceUse { slot: *slot, binding: bindings.texture(*slot) });
            }
            Declaration::Sampler { slot, mode } => {
                if *mode != 0 {
                    return Err(Error::new(format!("sampler s{slot} in mode {mode} (only default)")));
                }
                samplers.push(ResourceUse { slot: *slot, binding: bindings.sampler(*slot) });
            }
            Declaration::InputPs { register, interpolation, .. } => pixel_inputs.push((*register, *interpolation)),
            Declaration::Input { register, .. } => vertex_inputs.push(*register),
            Declaration::Output { register, system_value, .. } => outputs.push((*register, *system_value)),
            Declaration::GlobalFlags(_) => {}
        }
    }
    if pixel && !vertex_inputs.is_empty() {
        return Err(Error::new("a pixel shader with vertex inputs"));
    }
    if !pixel && !pixel_inputs.is_empty() {
        return Err(Error::new("a vertex shader with pixel inputs"));
    }

    let mut e = Emitter { out: String::new(), indent: 0 };
    let group = bindings.group;
    for cb in &constant_buffers {
        let _ = writeln!(e.out, "struct Cb{} {{ v: array<vec4<u32>, {}> }}", cb.slot, cb.rows);
        let _ = writeln!(e.out, "@group({group}) @binding({}) var<uniform> cb{}: Cb{};", cb.binding, cb.slot, cb.slot);
    }
    for texture in &textures {
        let _ = writeln!(e.out, "@group({group}) @binding({}) var t{}: texture_2d<f32>;", texture.binding, texture.slot);
    }
    for sampler in &samplers {
        let _ = writeln!(e.out, "@group({group}) @binding({}) var s{}: sampler;", sampler.binding, sampler.slot);
    }

    let signature = |elements: &[super::SignatureElement], register: u32, what: &str| {
        elements
            .iter()
            .find(|element| element.register == register)
            .cloned()
            .ok_or_else(|| Error::new(format!("{what} register {register} is not in the signature")))
    };
    let mut varyings = Vec::new();
    let mut color_outputs = Vec::new();
    let mut output_struct = String::from("struct Out {\n");
    e.out.push_str("struct In {\n");
    if pixel {
        let mut has_position = false;
        for (register, interpolation) in &pixel_inputs {
            let element = signature(&shader.inputs, *register, "input")?;
            if element.system_value == 1 {
                let _ = writeln!(e.out, "    @builtin(position) v{register}: vec4<f32>,");
                has_position = true;
                continue;
            }
            if element.system_value != 0 {
                return Err(Error::new(format!("pixel input {} (system value {})", element.semantic, element.system_value)));
            }
            let location = varying_location(&element.semantic, element.index)
                .ok_or_else(|| Error::new(format!("pixel input semantic {}{}", element.semantic, element.index)))?;
            let _ = writeln!(
                e.out,
                "    @location({location}) {} v{register}: vec4<f32>,",
                interpolation_attribute(*interpolation)
            );
            varyings.push(Varying {
                location,
                register: *register,
                interpolation: *interpolation,
                semantic: element.semantic,
                index: element.index,
            });
        }
        if !has_position {
            // An entry point must take something; the position is always there.
            e.out.push_str("    @builtin(position) position: vec4<f32>,\n");
        }
        for (register, system_value) in &outputs {
            if system_value.is_some() {
                return Err(Error::new("a pixel output with a system value (depth, coverage)"));
            }
            let element = signature(&shader.outputs, *register, "output")?;
            if !element.semantic.eq_ignore_ascii_case("SV_Target") {
                return Err(Error::new(format!("pixel output {}", element.semantic)));
            }
            let _ = writeln!(output_struct, "    @location({}) o{register}: vec4<f32>,", element.index);
            color_outputs.push(element.index);
        }
    } else {
        for register in &vertex_inputs {
            let _ = writeln!(e.out, "    @location({register}) v{register}: vec4<f32>,");
        }
        if vertex_inputs.is_empty() {
            e.out.push_str("    @builtin(vertex_index) vertex_index: u32,\n");
        }
        for (register, system_value) in &outputs {
            let element = signature(&shader.outputs, *register, "output")?;
            match system_value {
                Some(1) => {
                    let _ = writeln!(output_struct, "    @builtin(position) o{register}: vec4<f32>,");
                }
                Some(other) => return Err(Error::new(format!("vertex output system value {other}"))),
                None => {
                    let location = varying_location(&element.semantic, element.index)
                        .ok_or_else(|| Error::new(format!("vertex output semantic {}{}", element.semantic, element.index)))?;
                    let _ = writeln!(output_struct, "    @location({location}) o{register}: vec4<f32>,");
                    varyings.push(Varying {
                        location,
                        register: *register,
                        interpolation: Interpolation::Linear,
                        semantic: element.semantic,
                        index: element.index,
                    });
                }
            }
        }
    }
    if outputs.is_empty() {
        return Err(Error::new("a shader with no outputs"));
    }
    e.out.push_str("}\n");
    output_struct.push_str("}\n");
    e.out.push_str(&output_struct);

    let (stage, entry) = if pixel { ("@fragment", "ps_main") } else { ("@vertex", "vs_main") };
    let _ = writeln!(e.out, "{stage}\nfn {entry}(input: In) -> Out {{");
    e.indent = 1;
    let input_registers: Vec<u32> =
        if pixel { pixel_inputs.iter().map(|(register, _)| *register).collect() } else { vertex_inputs.clone() };
    for register in &input_registers {
        e.line(&format!("let v{register} = bitcast<vec4<u32>>(input.v{register});"));
    }
    for index in 0..temps {
        e.line(&format!("var r{index} = vec4<u32>(0u);"));
    }
    for (register, _) in &outputs {
        e.line(&format!("var o{register} = vec4<u32>(0u);"));
    }
    e.line("var t = vec4<u32>(0u);");
    let returned: Vec<String> = outputs.iter().map(|(register, _)| format!("bitcast<vec4<f32>>(o{register})")).collect();
    let ret = format!("return Out({});", returned.join(", "));

    let mut depth = 0usize;
    let mut ended = false;
    for op in program.ops() {
        emit_op(&mut e, op, pixel, &ret, &mut depth)?;
        if op.opcode == Opcode::Ret && depth == 0 {
            ended = true;
            break;
        }
    }
    if depth != 0 {
        return Err(Error::new("unbalanced loop or if"));
    }
    if !ended {
        e.line(&ret);
    }
    e.indent = 0;
    e.line("}");

    Ok(Translation {
        wgsl: e.out,
        stage: program.stage,
        entry,
        constant_buffers,
        textures,
        samplers,
        varyings,
        vertex_inputs,
        color_outputs,
    })
}

fn emit_op(e: &mut Emitter, op: &Op, pixel: bool, ret: &str, depth: &mut usize) -> Result<(), Error> {
    let o = &op.operands;
    let sat = op.saturate;
    let binary = |e: &Emitter, ty: Ty, symbol: &str| -> Result<String, Error> {
        Ok(format!("({} {symbol} {})", e.src(&o[1], ty)?, e.src(&o[2], ty)?))
    };
    let unary = |e: &Emitter, function: &str| -> Result<String, Error> { Ok(format!("{function}({})", e.src(&o[1], Ty::F)?)) };
    let close = |e: &mut Emitter, depth: &mut usize| -> Result<(), Error> {
        *depth = depth.checked_sub(1).ok_or_else(|| Error::new("endif or endloop without its opener"))?;
        e.indent -= 1;
        e.line("}");
        Ok(())
    };
    match op.opcode {
        Opcode::Mov => {
            // Without a modifier or saturate a move copies bits.
            let ty = if sat || o[1].modifier != Modifier::None { Ty::F } else { Ty::U };
            let value = e.src(&o[1], ty)?;
            e.store(&o[0], &value, ty, sat)?;
        }
        Opcode::MovC => {
            let ty = if sat { Ty::F } else { Ty::U };
            let value = format!("select({}, {}, ({}) != vec4<u32>(0u))", e.src(&o[3], ty)?, e.src(&o[2], ty)?, e.raw(&o[1])?);
            e.store(&o[0], &value, ty, sat)?;
        }
        Opcode::Add => {
            let value = binary(&*e, Ty::F, "+")?;
            e.store(&o[0], &value, Ty::F, sat)?;
        }
        Opcode::Mul => {
            let value = binary(&*e, Ty::F, "*")?;
            e.store(&o[0], &value, Ty::F, sat)?;
        }
        Opcode::Div => {
            let value = binary(&*e, Ty::F, "/")?;
            e.store(&o[0], &value, Ty::F, sat)?;
        }
        Opcode::Mad => {
            let value = format!("({} * {} + {})", e.src(&o[1], Ty::F)?, e.src(&o[2], Ty::F)?, e.src(&o[3], Ty::F)?);
            e.store(&o[0], &value, Ty::F, sat)?;
        }
        Opcode::Max => {
            let value = format!("max({}, {})", e.src(&o[1], Ty::F)?, e.src(&o[2], Ty::F)?);
            e.store(&o[0], &value, Ty::F, sat)?;
        }
        Opcode::Dp2 | Opcode::Dp3 | Opcode::Dp4 => {
            let lanes = match op.opcode {
                Opcode::Dp2 => "xy",
                Opcode::Dp3 => "xyz",
                _ => "xyzw",
            };
            let value = format!("vec4<f32>(dot({}.{lanes}, {}.{lanes}))", e.src(&o[1], Ty::F)?, e.src(&o[2], Ty::F)?);
            e.store(&o[0], &value, Ty::F, sat)?;
        }
        Opcode::Frc => {
            let value = unary(&*e, "fract")?;
            e.store(&o[0], &value, Ty::F, sat)?;
        }
        Opcode::RoundNi => {
            let value = unary(&*e, "floor")?;
            e.store(&o[0], &value, Ty::F, sat)?;
        }
        Opcode::Exp => {
            let value = unary(&*e, "exp2")?;
            e.store(&o[0], &value, Ty::F, sat)?;
        }
        Opcode::Log => {
            let value = unary(&*e, "log2")?;
            e.store(&o[0], &value, Ty::F, sat)?;
        }
        Opcode::Lt => {
            let value = compare(&e.src(&o[1], Ty::F)?, &e.src(&o[2], Ty::F)?, "<");
            e.store(&o[0], &value, Ty::U, false)?;
        }
        Opcode::IGe => {
            let value = compare(&e.src(&o[1], Ty::I)?, &e.src(&o[2], Ty::I)?, ">=");
            e.store(&o[0], &value, Ty::U, false)?;
        }
        Opcode::IAdd => {
            let value = binary(&*e, Ty::I, "+")?;
            e.store(&o[0], &value, Ty::I, false)?;
        }
        Opcode::Sample => {
            if !pixel {
                return Err(Error::new("an implicit-LOD sample outside a pixel shader"));
            }
            if o[2].file != RegisterFile::Resource || o[3].file != RegisterFile::Sampler {
                return Err(Error::new("a sample without a texture and a sampler"));
            }
            let address = e.src(&o[1], Ty::F)?;
            let texture = register(&o[2])?;
            let sampler = register(&o[3])?;
            let value = format!(
                "(textureSample(t{texture}, s{sampler}, ({address}).xy)).{}",
                swizzle_text(o[2].swizzle)
            );
            e.store(&o[0], &value, Ty::F, sat)?;
        }
        Opcode::Loop => {
            e.line("loop {");
            e.indent += 1;
            *depth += 1;
        }
        Opcode::BreakC => {
            let condition = e.condition(&o[0], op.test_nonzero)?;
            e.line(&format!("if ({condition}) {{ break; }}"));
        }
        Opcode::If => {
            let condition = e.condition(&o[0], op.test_nonzero)?;
            e.line(&format!("if ({condition}) {{"));
            e.indent += 1;
            *depth += 1;
        }
        Opcode::Else => {
            if *depth == 0 {
                return Err(Error::new("else without if"));
            }
            e.indent -= 1;
            e.line("} else {");
            e.indent += 1;
        }
        Opcode::EndIf | Opcode::EndLoop => close(e, depth)?,
        Opcode::Ret => e.line(ret),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn varyings_link_by_semantic() {
        assert_eq!(varying_location("COLOR", 0), Some(1));
        assert_eq!(varying_location("color", 1), Some(2));
        assert_eq!(varying_location("TEXCOORD", 0), Some(3));
        assert_eq!(varying_location("TEXCOORD", 7), Some(10));
        assert_eq!(varying_location("COLOR", 2), None);
        assert_eq!(varying_location("SV_POSITION", 0), None);
        let custom = Bindings { group: 2, constant_buffer_base: 4, texture_base: 8, sampler_base: 12 };
        assert_eq!((custom.constant_buffer(0), custom.texture(3), custom.sampler(1)), (4, 11, 13));
    }
}
