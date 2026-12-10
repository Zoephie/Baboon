//! Tests only: a reference interpreter for decoded pixel programs, and the
//! seeded inputs the comparisons draw (a port of the study's
//! h2-dxbc/proof/py/interp.py and of the prototype's input generator).
//!
//! It runs a program per pixel on the CPU with every result rounded to
//! float32, sampling 8×8 RGBA8 textures with clamp-to-edge nearest or
//! bilinear filtering. It shares the decoder with the WGSL emitter but none
//! of the emitter's code; the decoder itself is checked against the study's
//! independent listings (`tests::decoded_programs_match_the_study_s_listings`).

use std::collections::BTreeMap;

use super::Shader;
use super::bytecode::{Index, Modifier, Op, Opcode, Operand, RegisterFile};
use super::wgsl::Translation;

/// The render target's size.
pub const W: u32 = 32;
pub const H: u32 = 32;
/// Each texture's size.
pub const TEX: u32 = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    Nearest,
    Linear,
}

/// One run's inputs: constants (raw bits by buffer slot), textures (RGBA8
/// by slot), and three `vec4` rows per varying location: the varying at
/// pixel centre (u, v) is `row0 + row1·u + row2·v`.
#[derive(Debug, Clone)]
pub struct Run {
    pub cbs: BTreeMap<u32, Vec<u32>>,
    pub textures: BTreeMap<u32, Vec<u8>>,
    pub coeff: Vec<f32>,
    pub filter: Filter,
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 16) as u32
    }

    fn unit(&mut self) -> f32 {
        (self.next() & 0xFF_FFFF) as f32 / 16_777_216.0
    }

    fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.unit()
    }
}

/// Rows of coefficients: enough for every location up to `TEXCOORD7`.
pub const COEFF_ROWS: usize = 48;

impl Run {
    /// Seeded inputs for `t`: constants uniform in [-1, 1.5] (or `constants`
    /// for buffer 0, zero-padded), texture bytes 1..=255, varyings with
    /// offsets in [-0.3, 1.3] and slopes in [-1, 1] (UVs run about -1.3 to
    /// 2.3, so clamping is exercised).
    pub fn random(t: &Translation, seed: u64, constants: Option<&[f32]>, filter: Filter) -> Run {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let mut cbs = BTreeMap::new();
        for cb in &t.constant_buffers {
            let len = cb.rows as usize * 4;
            let words: Vec<u32> = match constants.filter(|_| cb.slot == 0) {
                Some(values) => {
                    let mut words: Vec<u32> = values.iter().map(|f| f.to_bits()).collect();
                    words.resize(len, 0);
                    words
                }
                None => (0..len).map(|_| rng.range(-1.0, 1.5).to_bits()).collect(),
            };
            cbs.insert(cb.slot, words);
        }
        let mut textures = BTreeMap::new();
        for texture in &t.textures {
            let bytes: Vec<u8> = (0..TEX * TEX * 4).map(|_| 1 + (rng.next() % 255) as u8).collect();
            textures.insert(texture.slot, bytes);
        }
        let mut coeff = vec![0f32; COEFF_ROWS * 4];
        for varying in &t.varyings {
            for row in 0..3 {
                for lane in 0..4 {
                    let at = ((varying.location as usize * 3 + row) * 4) + lane;
                    coeff[at] = if row == 0 { rng.range(-0.3, 1.3) } else { rng.range(-1.0, 1.0) };
                }
            }
        }
        Run { cbs, textures, coeff, filter }
    }

    /// The same run with another filter.
    pub fn with_filter(&self, filter: Filter) -> Run {
        Run { filter, ..self.clone() }
    }

    /// Pixel centre `(px, py)` in [0, 1].
    pub fn uv(px: u32, py: u32) -> (f32, f32) {
        ((px as f32 + 0.5) / W as f32, (py as f32 + 0.5) / H as f32)
    }

    /// The varying at `location`, in double precision.
    pub fn varying(&self, location: u32, u: f64, v: f64) -> [f64; 4] {
        let k = |row: usize, lane: usize| f64::from(self.coeff[(location as usize * 3 + row) * 4 + lane]);
        std::array::from_fn(|lane| k(0, lane) + k(1, lane) * u + k(2, lane) * v)
    }

    /// Row `row` of constant buffer 0 as floats.
    pub fn cb_row(&self, row: usize) -> [f64; 4] {
        let words = &self.cbs[&0];
        std::array::from_fn(|lane| f64::from(f32::from_bits(words[row * 4 + lane])))
    }

    fn texel(&self, slot: u32, x: i64, y: i64) -> [f64; 4] {
        let size = i64::from(TEX);
        let x = x.clamp(0, size - 1) as usize;
        let y = y.clamp(0, size - 1) as usize;
        let at = (y * TEX as usize + x) * 4;
        let bytes = &self.textures[&slot];
        std::array::from_fn(|lane| f64::from(bytes[at + lane]) / 255.0)
    }

    /// Texture `slot` sampled at (u, v), clamped to the edge.
    pub fn sample(&self, slot: u32, u: f64, v: f64) -> [f64; 4] {
        let size = f64::from(TEX);
        match self.filter {
            Filter::Nearest => self.texel(slot, (u * size).floor() as i64, (v * size).floor() as i64),
            Filter::Linear => {
                let (x, y) = (u * size - 0.5, v * size - 0.5);
                let (x0, y0) = (x.floor(), y.floor());
                let (fx, fy) = (x - x0, y - y0);
                let (x0, y0) = (x0 as i64, y0 as i64);
                let a = self.texel(slot, x0, y0);
                let b = self.texel(slot, x0 + 1, y0);
                let c = self.texel(slot, x0, y0 + 1);
                let d = self.texel(slot, x0 + 1, y0 + 1);
                std::array::from_fn(|k| (a[k] * (1.0 - fx) + b[k] * fx) * (1.0 - fy) + (c[k] * (1.0 - fx) + d[k] * fx) * fy)
            }
        }
    }
}

/// Registers as raw lanes.
#[derive(Default)]
struct Registers {
    temps: BTreeMap<u32, [u32; 4]>,
    inputs: BTreeMap<u32, [u32; 4]>,
    outputs: BTreeMap<u32, [u32; 4]>,
}

fn register_of(op: &Operand) -> u32 {
    match op.indices.first() {
        Some(Index::Immediate(index)) => *index,
        _ => panic!("indexed register"),
    }
}

fn read_raw(op: &Operand, regs: &Registers, run: &Run) -> [u32; 4] {
    let base = match op.file {
        RegisterFile::Immediate => op.immediate,
        RegisterFile::Temp => regs.temps.get(&register_of(op)).copied().unwrap_or_default(),
        RegisterFile::Input => regs.inputs.get(&register_of(op)).copied().unwrap_or_default(),
        RegisterFile::Output => regs.outputs.get(&register_of(op)).copied().unwrap_or_default(),
        RegisterFile::ConstantBuffer => {
            let slot = register_of(op);
            let row = match &op.indices[1] {
                Index::Immediate(row) => i64::from(*row),
                Index::Relative { base, register } => {
                    i64::from(*base) + i64::from(read_raw(register, regs, run)[0] as i32)
                }
            };
            let words = &run.cbs[&slot];
            usize::try_from(row)
                .ok()
                .and_then(|row| words.get(row * 4..row * 4 + 4))
                .map_or([0; 4], |lanes| [lanes[0], lanes[1], lanes[2], lanes[3]])
        }
        other => panic!("source file {other:?}"),
    };
    op.swizzle.map(|lane| base[usize::from(lane)])
}

fn read_f(op: &Operand, regs: &Registers, run: &Run) -> [f32; 4] {
    let mut v = read_raw(op, regs, run).map(f32::from_bits);
    if matches!(op.modifier, Modifier::Abs | Modifier::AbsNeg) {
        v = v.map(f32::abs);
    }
    if matches!(op.modifier, Modifier::Neg | Modifier::AbsNeg) {
        v = v.map(|x| -x);
    }
    v
}

fn read_i(op: &Operand, regs: &Registers, run: &Run) -> [i32; 4] {
    let mut v = read_raw(op, regs, run).map(|x| x as i32);
    if matches!(op.modifier, Modifier::Abs | Modifier::AbsNeg) {
        v = v.map(i32::wrapping_abs);
    }
    if matches!(op.modifier, Modifier::Neg | Modifier::AbsNeg) {
        v = v.map(i32::wrapping_neg);
    }
    v
}

fn write(dst: &Operand, value: [u32; 4], regs: &mut Registers) {
    let target = match dst.file {
        RegisterFile::Null => return,
        RegisterFile::Temp => regs.temps.entry(register_of(dst)).or_default(),
        RegisterFile::Output => regs.outputs.entry(register_of(dst)).or_default(),
        other => panic!("destination file {other:?}"),
    };
    for (lane, slot) in target.iter_mut().enumerate() {
        if (dst.mask >> lane) & 1 != 0 {
            *slot = value[lane];
        }
    }
}

fn write_f(dst: &Operand, value: [f32; 4], saturate: bool, regs: &mut Registers) {
    let value = if saturate { value.map(|x| if x.is_nan() { 0.0 } else { x.clamp(0.0, 1.0) }) } else { value };
    write(dst, value.map(f32::to_bits), regs);
}

fn zip<T: Copy, U>(a: [T; 4], b: [T; 4], f: impl Fn(T, T) -> U) -> [U; 4] {
    std::array::from_fn(|k| f(a[k], b[k]))
}

/// Where each structured op jumps: an `if` to its `else` (or `endif`), an
/// `else` to its `endif`, an `endloop` back to its `loop`, a `breakc` past
/// its `endloop`.
fn jumps(ops: &[&Op]) -> Vec<usize> {
    let mut jump = vec![usize::MAX; ops.len()];
    let mut stack: Vec<(usize, Option<usize>, Vec<usize>)> = Vec::new();
    for (pc, op) in ops.iter().enumerate() {
        match op.opcode {
            Opcode::Loop | Opcode::If => stack.push((pc, None, Vec::new())),
            Opcode::Else => stack.last_mut().expect("else inside if").1 = Some(pc),
            Opcode::BreakC => {
                let loop_entry = stack.iter_mut().rev().find(|(start, _, _)| ops[*start].opcode == Opcode::Loop);
                loop_entry.expect("breakc inside loop").2.push(pc);
            }
            Opcode::EndIf => {
                let (start, other, _) = stack.pop().expect("endif closes an if");
                match other {
                    Some(else_pc) => {
                        jump[start] = else_pc;
                        jump[else_pc] = pc;
                    }
                    None => jump[start] = pc,
                }
            }
            Opcode::EndLoop => {
                let (start, _, breaks) = stack.pop().expect("endloop closes a loop");
                jump[pc] = start;
                for at in breaks {
                    jump[at] = pc;
                }
            }
            _ => {}
        }
    }
    jump
}

/// Run `shader`'s program at every pixel of `run`; the first output per
/// pixel, row by row.
pub fn render(shader: &Shader, t: &Translation, run: &Run) -> Vec<[f32; 4]> {
    let ops: Vec<&Op> = shader.program.ops().collect();
    let jump = jumps(&ops);
    let output = t.color_outputs.first().copied().unwrap_or(0);
    let mut pixels = Vec::with_capacity((W * H) as usize);
    for py in 0..H {
        for px in 0..W {
            let (u, v) = Run::uv(px, py);
            let mut regs = Registers::default();
            for varying in &t.varyings {
                let value = run.varying(varying.location, f64::from(u), f64::from(v));
                regs.inputs.insert(varying.register, value.map(|x| (x as f32).to_bits()));
            }
            run_pixel(&ops, &jump, &mut regs, run);
            let out = regs.outputs.get(&output).copied().unwrap_or_default();
            pixels.push(out.map(f32::from_bits));
        }
    }
    pixels
}

fn run_pixel(ops: &[&Op], jump: &[usize], regs: &mut Registers, run: &Run) {
    let mut pc = 0;
    let mut steps = 0u32;
    while pc < ops.len() {
        steps += 1;
        assert!(steps < 100_000, "runaway loop");
        let op = ops[pc];
        let o = &op.operands;
        let sat = op.saturate;
        match op.opcode {
            Opcode::Mov => {
                if sat || o[1].modifier != Modifier::None {
                    let value = read_f(&o[1], regs, run);
                    write_f(&o[0], value, sat, regs);
                } else {
                    let value = read_raw(&o[1], regs, run);
                    write(&o[0], value, regs);
                }
            }
            Opcode::Add | Opcode::Mul | Opcode::Div | Opcode::Max => {
                let (a, b) = (read_f(&o[1], regs, run), read_f(&o[2], regs, run));
                let value = match op.opcode {
                    Opcode::Add => zip(a, b, |x, y| x + y),
                    Opcode::Mul => zip(a, b, |x, y| x * y),
                    Opcode::Div => zip(a, b, |x, y| x / y),
                    // D3D's max returns the other operand when one is NaN, as Rust's does.
                    _ => zip(a, b, f32::max),
                };
                write_f(&o[0], value, sat, regs);
            }
            Opcode::Mad => {
                let (a, b, c) = (read_f(&o[1], regs, run), read_f(&o[2], regs, run), read_f(&o[3], regs, run));
                let value: [f32; 4] = std::array::from_fn(|k| (f64::from(a[k]) * f64::from(b[k]) + f64::from(c[k])) as f32);
                write_f(&o[0], value, sat, regs);
            }
            Opcode::Dp2 | Opcode::Dp3 | Opcode::Dp4 => {
                let n = match op.opcode {
                    Opcode::Dp2 => 2,
                    Opcode::Dp3 => 3,
                    _ => 4,
                };
                let (a, b) = (read_f(&o[1], regs, run), read_f(&o[2], regs, run));
                let sum = a.iter().zip(&b).take(n).skip(1).fold(a[0] * b[0], |sum, (x, y)| sum + x * y);
                write_f(&o[0], [sum; 4], sat, regs);
            }
            Opcode::Frc => {
                let value = read_f(&o[1], regs, run).map(|x| x - x.floor());
                write_f(&o[0], value, sat, regs);
            }
            Opcode::RoundNi => {
                let value = read_f(&o[1], regs, run).map(f32::floor);
                write_f(&o[0], value, sat, regs);
            }
            Opcode::Exp => {
                let value = read_f(&o[1], regs, run).map(f32::exp2);
                write_f(&o[0], value, sat, regs);
            }
            Opcode::Log => {
                let value = read_f(&o[1], regs, run).map(f32::log2);
                write_f(&o[0], value, sat, regs);
            }
            Opcode::Lt => {
                let value = zip(read_f(&o[1], regs, run), read_f(&o[2], regs, run), |x, y| if x < y { u32::MAX } else { 0 });
                write(&o[0], value, regs);
            }
            Opcode::IGe => {
                let value = zip(read_i(&o[1], regs, run), read_i(&o[2], regs, run), |x, y| if x >= y { u32::MAX } else { 0 });
                write(&o[0], value, regs);
            }
            Opcode::IAdd => {
                let value = zip(read_i(&o[1], regs, run), read_i(&o[2], regs, run), |x, y| x.wrapping_add(y) as u32);
                write(&o[0], value, regs);
            }
            Opcode::MovC => {
                let condition = read_raw(&o[1], regs, run);
                let (a, b) = (read_raw(&o[2], regs, run), read_raw(&o[3], regs, run));
                let value: [u32; 4] = std::array::from_fn(|k| if condition[k] != 0 { a[k] } else { b[k] });
                if sat {
                    write_f(&o[0], value.map(f32::from_bits), true, regs);
                } else {
                    write(&o[0], value, regs);
                }
            }
            Opcode::Sample => {
                let address = read_f(&o[1], regs, run);
                let texel = run.sample(register_of(&o[2]), f64::from(address[0]), f64::from(address[1]));
                let value = o[2].swizzle.map(|lane| texel[usize::from(lane)] as f32);
                write_f(&o[0], value, sat, regs);
            }
            Opcode::Loop | Opcode::EndIf => {}
            Opcode::EndLoop => pc = jump[pc],
            Opcode::BreakC | Opcode::If => {
                let lane = read_raw(&o[0], regs, run)[0];
                let taken = (lane != 0) == op.test_nonzero;
                // A taken `breakc` leaves its loop; an `if` not taken goes to
                // its `else` (landing past it, so the else's own jump is
                // skipped) or its `endif`.
                let leaves = if op.opcode == Opcode::BreakC { taken } else { !taken };
                if leaves {
                    pc = jump[pc];
                }
            }
            Opcode::Else => pc = jump[pc],
            Opcode::Ret => return,
        }
        pc += 1;
    }
}

/// The worst error of `got` against `want` over the first `channels`
/// lanes, relative to `max(1, |want|)`, and how many pixels exceed `tol`.
/// A NaN or infinity on one side only counts as over.
pub fn compare(want: &[[f64; 4]], got: &[[f32; 4]], channels: &[usize], tol: f64) -> (f64, usize) {
    let mut worst = 0f64;
    let mut over = 0;
    for (w, g) in want.iter().zip(got) {
        let mut bad = false;
        for &k in channels {
            let (w, g) = (w[k], f64::from(g[k]));
            if !(w.is_finite() && g.is_finite()) {
                bad |= w.is_finite() != g.is_finite() || w.is_nan() != g.is_nan();
                continue;
            }
            let error = (w - g).abs() / w.abs().max(1.0);
            worst = worst.max(error);
            bad |= error > tol;
        }
        over += usize::from(bad);
    }
    (worst, over)
}
