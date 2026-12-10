//! The `SHEX` / `SHDR` chunk: shader model 4/5 tokens decoded to
//! instructions.
//!
//! Only what Halo 2 MCC's 51 blobs use is accepted (research 6 section 2):
//! the 25 opcodes of [`Opcode`], 8 kinds of declaration, temps, inputs,
//! outputs, immediates, constant buffers (with a relative row), 2D float
//! textures and default samplers, and the abs/neg source modifiers. Every
//! other opcode, operand type, index form or extended token is refused by
//! number, so a build that adds one fails loudly and the caller falls back to
//! its hand-written stand-in instead of drawing something else.

use super::Error;

/// The opcodes accepted, with their `D3D10_SB_OPCODE_TYPE` numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Opcode {
    Add,
    BreakC,
    Div,
    Dp2,
    Dp3,
    Dp4,
    Else,
    EndIf,
    EndLoop,
    Exp,
    Frc,
    IAdd,
    If,
    IGe,
    Log,
    Loop,
    Lt,
    Mad,
    Max,
    Mov,
    MovC,
    Mul,
    Ret,
    RoundNi,
    Sample,
}

impl Opcode {
    /// Every accepted opcode.
    pub const ALL: [Opcode; 25] = [
        Opcode::Add,
        Opcode::BreakC,
        Opcode::Div,
        Opcode::Dp2,
        Opcode::Dp3,
        Opcode::Dp4,
        Opcode::Else,
        Opcode::EndIf,
        Opcode::EndLoop,
        Opcode::Exp,
        Opcode::Frc,
        Opcode::IAdd,
        Opcode::If,
        Opcode::IGe,
        Opcode::Log,
        Opcode::Loop,
        Opcode::Lt,
        Opcode::Mad,
        Opcode::Max,
        Opcode::Mov,
        Opcode::MovC,
        Opcode::Mul,
        Opcode::Ret,
        Opcode::RoundNi,
        Opcode::Sample,
    ];

    /// The token's opcode number.
    pub fn raw(self) -> u32 {
        match self {
            Opcode::Add => 0,
            Opcode::BreakC => 3,
            Opcode::Div => 14,
            Opcode::Dp2 => 15,
            Opcode::Dp3 => 16,
            Opcode::Dp4 => 17,
            Opcode::Else => 18,
            Opcode::EndIf => 21,
            Opcode::EndLoop => 22,
            Opcode::Exp => 25,
            Opcode::Frc => 26,
            Opcode::IAdd => 30,
            Opcode::If => 31,
            Opcode::IGe => 33,
            Opcode::Log => 47,
            Opcode::Loop => 48,
            Opcode::Lt => 49,
            Opcode::Mad => 50,
            Opcode::Max => 52,
            Opcode::Mov => 54,
            Opcode::MovC => 55,
            Opcode::Mul => 56,
            Opcode::Ret => 62,
            Opcode::RoundNi => 65,
            Opcode::Sample => 69,
        }
    }

    fn from_raw(raw: u32) -> Option<Self> {
        Self::ALL.into_iter().find(|opcode| opcode.raw() == raw)
    }

    /// The disassembler's name, without the `_nz`/`_z` or `_sat` suffix.
    pub fn mnemonic(self) -> &'static str {
        match self {
            Opcode::Add => "add",
            Opcode::BreakC => "breakc",
            Opcode::Div => "div",
            Opcode::Dp2 => "dp2",
            Opcode::Dp3 => "dp3",
            Opcode::Dp4 => "dp4",
            Opcode::Else => "else",
            Opcode::EndIf => "endif",
            Opcode::EndLoop => "endloop",
            Opcode::Exp => "exp",
            Opcode::Frc => "frc",
            Opcode::IAdd => "iadd",
            Opcode::If => "if",
            Opcode::IGe => "ige",
            Opcode::Log => "log",
            Opcode::Loop => "loop",
            Opcode::Lt => "lt",
            Opcode::Mad => "mad",
            Opcode::Max => "max",
            Opcode::Mov => "mov",
            Opcode::MovC => "movc",
            Opcode::Mul => "mul",
            Opcode::Ret => "ret",
            Opcode::RoundNi => "round_ni",
            Opcode::Sample => "sample",
        }
    }

    /// Whether the opcode tests its first operand (`_nz` / `_z`).
    pub fn is_conditional(self) -> bool {
        matches!(self, Opcode::BreakC | Opcode::If)
    }
}

/// An operand's register file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegisterFile {
    Temp,
    Input,
    Output,
    Immediate,
    Sampler,
    Resource,
    ConstantBuffer,
    Null,
}

/// A source modifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Modifier {
    None,
    Neg,
    Abs,
    AbsNeg,
}

/// A register index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Index {
    Immediate(u32),
    /// `base + register.component`, the component read as a signed integer.
    Relative { base: u32, register: Box<Operand> },
}

/// One operand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Operand {
    pub file: RegisterFile,
    /// Destination write mask, bits xyzw.
    pub mask: u8,
    /// Source component selector: four indices into xyzw.
    pub swizzle: [u8; 4],
    pub modifier: Modifier,
    pub indices: Vec<Index>,
    /// Immediate lanes as raw bits (a scalar immediate repeated four times).
    pub immediate: [u32; 4],
}

impl Operand {
    /// The first index when it is an immediate (a register number).
    pub fn register(&self) -> Option<u32> {
        match self.indices.first() {
            Some(Index::Immediate(index)) => Some(*index),
            _ => None,
        }
    }
}

/// A pixel input's interpolation mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Interpolation {
    Constant,
    Linear,
    LinearCentroid,
    LinearNoPerspective,
    LinearNoPerspectiveCentroid,
    LinearSample,
    LinearNoPerspectiveSample,
}

/// A declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Declaration {
    GlobalFlags(u32),
    ConstantBuffer { slot: u32, rows: u32, dynamic: bool },
    Sampler { slot: u32, mode: u32 },
    /// `dimension` is `D3D10_SB_RESOURCE_DIMENSION` (3 is a 2D texture);
    /// `return_type` packs four 4-bit types (0x5555 is float).
    Resource { slot: u32, dimension: u32, return_type: u32 },
    InputPs { register: u32, mask: u8, interpolation: Interpolation },
    Input { register: u32, mask: u8 },
    /// `system_value` is set for `dcl_output_siv` (1 is the position).
    Output { register: u32, mask: u8, system_value: Option<u32> },
    Temps(u32),
}

/// An executable instruction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Op {
    pub opcode: Opcode,
    pub saturate: bool,
    /// For [`Opcode::is_conditional`]: `_nz` (true) or `_z`.
    pub test_nonzero: bool,
    /// Destinations first, as in the token stream.
    pub operands: Vec<Operand>,
}

impl Op {
    /// The disassembler's full name (`breakc_nz`, `mad_sat`).
    pub fn mnemonic(&self) -> String {
        let mut name = self.opcode.mnemonic().to_owned();
        if self.opcode.is_conditional() {
            name.push_str(if self.test_nonzero { "_nz" } else { "_z" });
        }
        if self.saturate {
            name.push_str("_sat");
        }
        name
    }
}

/// One decoded token group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Instruction {
    Declaration(Declaration),
    Op(Op),
}

/// The program's stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Pixel,
    Vertex,
}

/// A decoded program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    pub stage: Stage,
    pub major: u32,
    pub minor: u32,
    pub instructions: Vec<Instruction>,
}

impl Program {
    /// The declarations, in order.
    pub fn declarations(&self) -> impl Iterator<Item = &Declaration> {
        self.instructions.iter().filter_map(|instruction| match instruction {
            Instruction::Declaration(declaration) => Some(declaration),
            Instruction::Op(_) => None,
        })
    }

    /// The executable instructions, in order.
    pub fn ops(&self) -> impl Iterator<Item = &Op> {
        self.instructions.iter().filter_map(|instruction| match instruction {
            Instruction::Op(op) => Some(op),
            Instruction::Declaration(_) => None,
        })
    }
}

struct Reader<'a> {
    words: &'a [u32],
    at: usize,
}

impl Reader<'_> {
    fn next(&mut self) -> Result<u32, Error> {
        let word = *self.words.get(self.at).ok_or_else(|| Error::new("token past the end of the program"))?;
        self.at += 1;
        Ok(word)
    }
}

fn decode_operand(r: &mut Reader) -> Result<Operand, Error> {
    let token = r.next()?;
    let components = token & 3;
    let selection = (token >> 2) & 3;
    let file_raw = (token >> 12) & 0xFF;
    let index_dimension = (token >> 20) & 3;
    let representation = [(token >> 22) & 7, (token >> 25) & 7, (token >> 28) & 7];
    let mut modifier = Modifier::None;
    if token >> 31 != 0 {
        let extended = r.next()?;
        if extended & 0x3F != 1 {
            return Err(Error::new(format!("extended operand type {}", extended & 0x3F)));
        }
        modifier = match (extended >> 6) & 0xFF {
            0 => Modifier::None,
            1 => Modifier::Neg,
            2 => Modifier::Abs,
            3 => Modifier::AbsNeg,
            other => return Err(Error::new(format!("operand modifier {other}"))),
        };
        if (extended >> 14) & 0x7 != 0 {
            return Err(Error::new("min-precision operand"));
        }
        if extended >> 31 != 0 {
            return Err(Error::new("chained extended operand"));
        }
    }
    let file = match file_raw {
        0 => RegisterFile::Temp,
        1 => RegisterFile::Input,
        2 => RegisterFile::Output,
        4 => RegisterFile::Immediate,
        6 => RegisterFile::Sampler,
        7 => RegisterFile::Resource,
        8 => RegisterFile::ConstantBuffer,
        13 => RegisterFile::Null,
        other => return Err(Error::new(format!("operand type {other}"))),
    };
    let mut mask = 0xF;
    let mut swizzle = [0, 1, 2, 3];
    match components {
        0 => {}
        1 => {
            mask = 1;
            swizzle = [0; 4];
        }
        2 => match selection {
            0 => mask = ((token >> 4) & 0xF) as u8,
            1 => {
                for (k, lane) in swizzle.iter_mut().enumerate() {
                    *lane = ((token >> (4 + 2 * k)) & 3) as u8;
                }
            }
            2 => swizzle = [((token >> 4) & 3) as u8; 4],
            _ => return Err(Error::new("component selection mode 3")),
        },
        _ => return Err(Error::new("operand with N components")),
    }
    let mut immediate = [0u32; 4];
    if file == RegisterFile::Immediate {
        match components {
            1 => immediate = [r.next()?; 4],
            2 => {
                for lane in &mut immediate {
                    *lane = r.next()?;
                }
            }
            _ => return Err(Error::new("immediate without components")),
        }
    }
    let mut indices = Vec::with_capacity(index_dimension as usize);
    for representation in representation.iter().take(index_dimension as usize) {
        indices.push(match representation {
            0 => Index::Immediate(r.next()?),
            2 => Index::Relative { base: 0, register: Box::new(decode_operand(r)?) },
            3 => {
                let base = r.next()?;
                Index::Relative { base, register: Box::new(decode_operand(r)?) }
            }
            other => return Err(Error::new(format!("index representation {other}"))),
        });
    }
    Ok(Operand { file, mask, swizzle, modifier, indices, immediate })
}

fn interpolation(raw: u32) -> Result<Interpolation, Error> {
    Ok(match raw {
        1 => Interpolation::Constant,
        2 => Interpolation::Linear,
        3 => Interpolation::LinearCentroid,
        4 => Interpolation::LinearNoPerspective,
        5 => Interpolation::LinearNoPerspectiveCentroid,
        6 => Interpolation::LinearSample,
        7 => Interpolation::LinearNoPerspectiveSample,
        other => return Err(Error::new(format!("interpolation mode {other}"))),
    })
}

fn declared_register(op: &Operand) -> Result<u32, Error> {
    op.register().ok_or_else(|| Error::new("declaration without an immediate register index"))
}

/// Decode a `SHEX` / `SHDR` chunk.
pub fn parse_program(chunk: &[u8]) -> Result<Program, Error> {
    let words: Vec<u32> = chunk
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| u32::from_le_bytes(*b))
        .collect();
    let (&version, &length) = match words.as_slice() {
        [version, length, ..] => (version, length),
        _ => return Err(Error::new("program shorter than its version and length")),
    };
    let length = length as usize;
    if length < 2 || length > words.len() {
        return Err(Error::new(format!("program length {length} does not fit its {} words", words.len())));
    }
    let stage = match version >> 16 {
        0 => Stage::Pixel,
        1 => Stage::Vertex,
        other => return Err(Error::new(format!("program type {other} (only pixel and vertex)"))),
    };
    let mut r = Reader { words: &words[..length], at: 2 };
    let mut instructions = Vec::new();
    while r.at < r.words.len() {
        let start = r.at;
        let token = r.next()?;
        let raw = token & 0x7FF;
        if raw == 53 {
            return Err(Error::new("custom data (an immediate constant buffer) is not supported"));
        }
        let length = ((token >> 24) & 0x7F) as usize;
        if length == 0 {
            return Err(Error::new(format!("zero-length instruction, opcode {raw}")));
        }
        let end = start + length;
        if end > r.words.len() {
            return Err(Error::new(format!("instruction at token {start} runs past the program")));
        }
        let mut extended = token >> 31 != 0;
        while extended {
            let x = r.next()?;
            extended = x >> 31 != 0;
            match x & 0x3F {
                // Sample offsets: none of the blobs uses one.
                1 if (x >> 9) & 0xFFF != 0 => return Err(Error::new("sample offsets are not supported")),
                1 => {}
                // Resource dimension and return type, repeated from the declarations.
                2 | 3 => {}
                other => return Err(Error::new(format!("extended opcode token type {other}"))),
            }
        }
        let controls = token >> 11;
        let instruction = match raw {
            106 => Instruction::Declaration(Declaration::GlobalFlags(controls & 0x1FFF)),
            89 => {
                let op = decode_operand(&mut r)?;
                let rows = match op.indices.get(1) {
                    Some(Index::Immediate(rows)) => *rows,
                    _ => return Err(Error::new("constant buffer declaration without a size")),
                };
                Instruction::Declaration(Declaration::ConstantBuffer {
                    slot: declared_register(&op)?,
                    rows,
                    dynamic: controls & 1 != 0,
                })
            }
            90 => {
                let op = decode_operand(&mut r)?;
                Instruction::Declaration(Declaration::Sampler { slot: declared_register(&op)?, mode: controls & 0xF })
            }
            88 => {
                let op = decode_operand(&mut r)?;
                let return_type = r.next()?;
                Instruction::Declaration(Declaration::Resource {
                    slot: declared_register(&op)?,
                    dimension: controls & 0x1F,
                    return_type,
                })
            }
            98 => {
                let op = decode_operand(&mut r)?;
                Instruction::Declaration(Declaration::InputPs {
                    register: declared_register(&op)?,
                    mask: op.mask,
                    interpolation: interpolation(controls & 0xF)?,
                })
            }
            95 => {
                let op = decode_operand(&mut r)?;
                Instruction::Declaration(Declaration::Input { register: declared_register(&op)?, mask: op.mask })
            }
            101 | 103 => {
                let op = decode_operand(&mut r)?;
                let system_value = if raw == 103 { Some(r.next()?) } else { None };
                Instruction::Declaration(Declaration::Output { register: declared_register(&op)?, mask: op.mask, system_value })
            }
            104 => Instruction::Declaration(Declaration::Temps(r.next()?)),
            _ => {
                let opcode = Opcode::from_raw(raw).ok_or_else(|| Error::new(format!("opcode {raw} is not supported")))?;
                let mut operands = Vec::new();
                while r.at < end {
                    operands.push(decode_operand(&mut r)?);
                }
                Instruction::Op(Op {
                    opcode,
                    saturate: (controls >> 2) & 1 != 0,
                    test_nonzero: (controls >> 7) & 1 != 0,
                    operands,
                })
            }
        };
        if r.at != end {
            return Err(Error::new(format!("instruction at token {start} (opcode {raw}) is not {length} tokens long")));
        }
        if let Instruction::Op(op) = &instruction {
            check_operand_count(op)?;
        }
        instructions.push(instruction);
    }
    Ok(Program { stage, major: (version >> 4) & 0xF, minor: version & 0xF, instructions })
}

/// Each opcode's operand count, so a malformed instruction is refused here
/// rather than indexed out of bounds by a consumer.
fn check_operand_count(op: &Op) -> Result<(), Error> {
    use Opcode::*;
    let wanted = match op.opcode {
        Loop | EndLoop | Else | EndIf | Ret => 0,
        BreakC | If => 1,
        Mov | Frc | RoundNi | Exp | Log => 2,
        Add | Mul | Div | Max | Dp2 | Dp3 | Dp4 | Lt | IAdd | IGe => 3,
        Mad | MovC | Sample => 4,
    };
    if op.operands.len() != wanted {
        return Err(Error::new(format!(
            "{} with {} operands (expected {wanted})",
            op.mnemonic(),
            op.operands.len()
        )));
    }
    Ok(())
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// Tokens for an operand: a temp register `r<index>` with a mask (a
    /// destination) or an identity swizzle (a source).
    pub(in super::super) fn temp(index: u32, destination: bool) -> [u32; 2] {
        let selection = if destination { 0xF << 4 } else { (1 << 2) | (0b1110_0100 << 4) };
        [2 | selection | (1 << 20), index]
    }

    /// An opcode token of `length` words.
    pub(in super::super) fn opcode(raw: u32, length: u32) -> u32 {
        raw | (length << 24)
    }

    /// A pixel program around `body`, with its length word filled in.
    pub(in super::super) fn program(body: &[u32]) -> Vec<u8> {
        let mut words = vec![0x50, (body.len() + 2) as u32];
        words.extend_from_slice(body);
        words.iter().flat_map(|w| w.to_le_bytes()).collect()
    }

    #[test]
    fn an_accepted_instruction_decodes_and_an_unknown_one_is_refused_by_number() {
        let [d0, d1] = temp(0, true);
        let [s0, s1] = temp(1, false);
        let mov = program(&[opcode(54, 5), d0, d1, s0, s1, opcode(62, 1)]);
        let decoded = parse_program(&mov).unwrap();
        assert_eq!(decoded.stage, Stage::Pixel);
        let ops: Vec<_> = decoded.ops().map(Op::mnemonic).collect();
        assert_eq!(ops, ["mov", "ret"]);
        let first = decoded.ops().next().unwrap();
        assert_eq!(first.operands[0].mask, 0xF);
        assert_eq!(first.operands[1].swizzle, [0, 1, 2, 3]);

        // `min` (51) is real SM4 but none of Halo 2's blobs uses it.
        let min = program(&[opcode(51, 7), d0, d1, s0, s1, s0, s1]);
        assert_eq!(parse_program(&min).unwrap_err().to_string(), "opcode 51 is not supported");
        // A length word that disagrees with the operands.
        let short = program(&[opcode(54, 4), d0, d1, s0, s1]);
        assert!(parse_program(&short).is_err());
        // A `mov` with one operand too few.
        let one = program(&[opcode(54, 3), d0, d1]);
        assert!(parse_program(&one).unwrap_err().to_string().contains("expected 2"));
        // A geometry program.
        let mut geometry = mov;
        geometry[2] = 2;
        assert!(parse_program(&geometry).unwrap_err().to_string().contains("program type 2"));
        assert!(parse_program(&[0x50, 0, 0, 0]).is_err());
        assert_eq!(Opcode::ALL.len(), 25);
        assert!(Opcode::ALL.iter().all(|&op| Opcode::from_raw(op.raw()) == Some(op)));
    }
}
