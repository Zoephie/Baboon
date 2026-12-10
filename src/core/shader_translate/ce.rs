//! Halo CE pixel shaders as GLSL, for the model preview.
//!
//! MCC's kit ships the game's shaders as HLSL under `shaders/fx`, beside the
//! `tags` folder. They are read from the user's kit and translated when
//! needed, so no shader source lives in this repo. Where Halo 2's files are
//! one generated `main`, these hold ordinary functions a technique calls with
//! compile-time arguments, so the caller names that call and the defines.

use std::collections::{HashMap, HashSet};

use super::{
    HELPERS, SamplerBinding, SamplerKind, Target, convert_assignments, float_literal, promoting_helpers,
    strip_block_comments, translate_statement, wgpu_pixel_stage, word_end,
};
use std::fmt::Write as _;

/// `Texture0`, or any other name ending in its register.
const MAX_TEXTURES: u32 = 8;
/// Constants bound to a register land here, so an index may be computed.
pub(crate) const REGISTER_ARRAY: &str = "ce_registers";
const REGISTER_COUNT: usize = 32;
/// HLSL's `dot` of a `float4` and a `float3` drops the fourth component.
const DOT_TRUNCATING: &str = "float hlsl_dot(vec4 a, vec3 b) { return dot(a.xyz, b); }\n";
/// Names GLSL keeps for itself that the kit's files use.
const RENAMED: [(&str, &str); 2] = [("main", "pixel_main"), ("input", "ps_input")];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TranslatedFxShader {
    /// Everything but the entry point, which `TranslatedFxShader::entry` adds.
    glsl: String,
    input: String,
    /// `cbuffer` members in order: each is the uniform `c{index}`.
    pub(crate) constants: Vec<String>,
    pub(crate) samplers: Vec<SamplerBinding>,
    /// What the stage binds and reads, for [`Target::Wgpu450`]. The entry
    /// point [`TranslatedFxShader::entry`] adds declares nothing more.
    pub(crate) interface: Option<crate::core::shader_interface::WgpuInterface>,
}

/// Each input's semantic, as the CE vertex stages write them.
const WGPU_VARYINGS: [(&str, &str); 7] = [
    ("v_color0", "COLOR0"), ("v_color1", "COLOR1"), ("v_tc0", "TEXCOORD0"), ("v_tc1", "TEXCOORD1"),
    ("v_tc2", "TEXCOORD2"), ("v_tc3", "TEXCOORD3"), ("v_tc4", "TEXCOORD4"),
];

impl TranslatedFxShader {
    /// The whole fragment shader, returning `call`.
    pub(crate) fn entry(&self, call: &str) -> String {
        self.entry_tested(call, None)
    }

    /// `entry`, with the render state's alpha test the kit's file leaves out.
    pub(crate) fn entry_tested(&self, call: &str, alpha_reference: Option<f32>) -> String {
        let test = alpha_reference
            .map(|reference| format!("    clip(out_color.a - {});\n", float_literal(reference)))
            .unwrap_or_default();
        format!(
            "{}void main() {{\n    PS_INPUT i = {};\n    out_color = {call};\n{test}}}\n",
            self.glsl, self.input
        )
    }

    /// The whole fragment shader for a file whose entry writes its colour
    /// through an `out` parameter (`eff_common.h`'s `void main(PS_INPUT i,
    /// out float4 oColor : SV_TARGET)`): `call` writes `fx_out`, as
    /// `pixel_main(i, fx_out)`.
    #[cfg_attr(not(feature = "wgpu-preview"), allow(dead_code))]
    pub(crate) fn entry_writing(&self, call: &str) -> String {
        format!(
            "{}void main() {{\n    PS_INPUT i = {};\n    vec4 fx_out = vec4(0.0);\n    {call};\n    out_color = fx_out;\n}}\n",
            self.glsl, self.input
        )
    }

    /// The uniform register of a `cbuffer` member.
    pub(crate) fn register(&self, name: &str) -> Option<u32> {
        self.constants.iter().position(|constant| constant == name).map(|at| at as u32)
    }
}

/// A file's text as the preprocessor reads it: comments gone and continued
/// lines joined.
fn prepare(text: &str) -> String {
    let text = strip_block_comments(&text.replace("\r\n", "\n")).replace("\\\n", " ");
    let mut out = String::with_capacity(text.len());
    for line in text.lines() {
        out.push_str(line.split("//").next().unwrap_or(""));
        out.push('\n');
    }
    out
}

#[derive(Debug, Clone)]
struct Macro {
    parameters: Option<Vec<String>>,
    body: String,
}

/// Split at commas outside any brackets.
fn split_arguments(text: &str) -> Vec<String> {
    let (mut parts, mut depth, mut start) = (Vec::new(), 0usize, 0);
    for (at, byte) in text.bytes().enumerate() {
        match byte {
            b'(' | b'[' => depth += 1,
            b')' | b']' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => {
                parts.push(text[start..at].trim().to_owned());
                start = at + 1;
            }
            _ => {}
        }
    }
    parts.push(text[start..].trim().to_owned());
    parts
}

/// The end of the bracket opening at `open`, which must be an opening
/// bracket: from anywhere else the first closer would take the depth below
/// zero.
fn closing(bytes: &[u8], open: usize) -> Option<usize> {
    if !matches!(bytes.get(open), Some(b'(' | b'[')) {
        return None;
    }
    let mut depth = 0usize;
    for (at, byte) in bytes.iter().enumerate().skip(open) {
        match byte {
            b'(' | b'[' => depth += 1,
            b')' | b']' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(at);
                }
            }
            _ => {}
        }
    }
    None
}

/// Copy the character starting at byte `at` of `text` to `out` and return
/// the byte after it. Whole characters, so a non-ASCII byte in kit source is
/// neither sliced through nor turned into a different character.
fn copy_char(out: &mut String, text: &str, at: usize) -> usize {
    let len = text[at..].chars().next().map_or(1, char::len_utf8);
    out.push_str(&text[at..at + len]);
    at + len
}

fn substitute(body: &str, parameters: &[String], arguments: &[String]) -> String {
    let bytes = body.as_bytes();
    let mut out = String::with_capacity(body.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at].is_ascii_alphabetic() || bytes[at] == b'_' {
            let end = word_end(bytes, at);
            let word = &body[at..end];
            let swizzle = at > 0 && bytes[at - 1] == b'.';
            match parameters.iter().position(|name| name == word).filter(|_| !swizzle) {
                Some(index) => out.push_str(arguments.get(index).map_or("", String::as_str)),
                None => out.push_str(word),
            }
            at = end;
        } else if bytes[at].is_ascii_digit() {
            let end = word_end(bytes, at);
            out.push_str(&body[at..end]);
            at = end;
        } else {
            at = copy_char(&mut out, body, at);
        }
    }
    out
}

fn expand_macros(text: &str, macros: &HashMap<String, Macro>) -> Result<String, String> {
    expand_macros_within(text, macros, &mut Vec::new())
}

/// `expand_macros`, leaving alone the macros whose bodies are being
/// expanded, as C does: `#define X X+1` expands once rather than forever.
fn expand_macros_within(
    text: &str,
    macros: &HashMap<String, Macro>,
    expanding: &mut Vec<String>,
) -> Result<String, String> {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    while at < bytes.len() {
        if !(bytes[at].is_ascii_alphabetic() || bytes[at] == b'_') {
            if bytes[at].is_ascii_digit() {
                let end = word_end(bytes, at);
                out.push_str(&text[at..end]);
                at = end;
            } else {
                at = copy_char(&mut out, text, at);
            }
            continue;
        }
        let end = word_end(bytes, at);
        let word = &text[at..end];
        let swizzle = at > 0 && bytes[at - 1] == b'.';
        let active = expanding.iter().any(|name| name == word);
        let Some(found) = macros.get(word).filter(|_| !swizzle && !active) else {
            out.push_str(word);
            at = end;
            continue;
        };
        let Some(parameters) = &found.parameters else {
            expanding.push(word.to_owned());
            let body = expand_macros_within(&found.body, macros, expanding);
            expanding.pop();
            out.push_str(&body?);
            at = end;
            continue;
        };
        let open = end + text[end..].len() - text[end..].trim_start().len();
        if bytes.get(open) != Some(&b'(') {
            out.push_str(word);
            at = end;
            continue;
        }
        let close = closing(bytes, open).ok_or_else(|| format!("Unclosed call of {word}"))?;
        // An argument can itself expand to the whole list.
        let inner = expand_macros_within(&text[open + 1..close], macros, expanding)?;
        let body = substitute(&found.body, parameters, &split_arguments(&inner));
        expanding.push(word.to_owned());
        let body = expand_macros_within(&body, macros, expanding);
        expanding.pop();
        out.push_str(&body?);
        at = close + 1;
    }
    Ok(out)
}

/// Follow the conditionals and macros, leaving plain code.
/// A preprocessor run: the macros so far, the open conditionals, and the
/// files already included where they were live.
struct FxPreprocessor<'a, R: Fn(&str) -> Result<String, String>> {
    macros: HashMap<String, Macro>,
    /// (branch is live, some branch of this #if has already been taken)
    stack: Vec<(bool, bool)>,
    out: String,
    seen: HashSet<String>,
    read: &'a R,
}

impl<R: Fn(&str) -> Result<String, String>> FxPreprocessor<'_, R> {
    fn lines(&mut self, text: &str) -> Result<(), String> {
        for line in text.lines() {
            let trimmed = line.trim();
            let live = self.stack.iter().all(|(live, _)| *live);
            // Whether the region around the innermost `#if` is live, whichever
            // of its branches is.
            let enclosing = self.stack.iter().rev().skip(1).all(|(live, _)| *live);
            // Read where it stands and only when live: a file included in a
            // branch the defines rule out is never read (it may not exist),
            // and does not count as included for a live include further down.
            if let Some(target) = trimmed.strip_prefix("#include") {
                let file = target.trim().trim_matches('"').to_owned();
                if live && self.seen.insert(file.clone()) {
                    let text = prepare(&(self.read)(&file)?);
                    self.lines(&text)?;
                }
                continue;
            }
            let mut words = trimmed.split_whitespace();
            let directive = words.next().unwrap_or("");
            if let Some(rest) = directive.strip_prefix('#') {
                let name = words.next().unwrap_or("");
                match rest {
                    "ifdef" => {
                        let on = self.macros.contains_key(name);
                        self.stack.push((on, on));
                    }
                    "ifndef" => {
                        let on = !self.macros.contains_key(name);
                        self.stack.push((on, on));
                    }
                    "if" => {
                        // Read only where it decides something: a dead region's
                        // conditions never pick a branch.
                        let on = if live { condition(&self.macros, trimmed["#if".len()..].trim(), trimmed)? } else { false };
                        self.stack.push((on, on));
                    }
                    "elif" => {
                        let on = if enclosing { condition(&self.macros, trimmed["#elif".len()..].trim(), trimmed)? } else { false };
                        let (live, taken) = self.stack.last_mut().ok_or("#elif with no #if")?;
                        *live = !*taken && on;
                        *taken |= *live;
                    }
                    "else" => {
                        let (live, taken) = self.stack.last_mut().ok_or("#else with no #if")?;
                        *live = !*taken;
                        *taken = true;
                    }
                    "endif" => {
                        self.stack.pop().ok_or("#endif with no #if")?;
                    }
                    "define" if live => {
                        let rest = trimmed["#define".len()..].trim_start();
                        let bytes = rest.as_bytes();
                        let end = word_end(bytes, 0);
                        let (parameters, body) = if bytes.get(end) == Some(&b'(') {
                            let close = closing(bytes, end).ok_or("Unclosed #define")?;
                            (Some(split_arguments(&rest[end + 1..close])), &rest[close + 1..])
                        } else {
                            (None, &rest[end..])
                        };
                        let body = body.trim().to_owned();
                        self.macros.insert(rest[..end].to_owned(), Macro { parameters, body });
                    }
                    "define" => {}
                    // Refused in any branch of a live `#if`, so a directive this
                    // code can't read never decides which branch survives.
                    _ if enclosing => {
                        return Err(format!("Unsupported directive: {trimmed}"));
                    }
                    _ => {}
                }
            } else if live {
                self.out.push_str(&expand_macros(line, &self.macros)?);
                self.out.push('\n');
            }
        }
        Ok(())
    }
}

/// `source` under `defines`, with no file to include from.
#[cfg(test)]
fn preprocess(source: &str, defines: &[(&str, &str)]) -> Result<String, String> {
    preprocess_with(source, "", defines, &|file: &str| Err(format!("no {file}")))
}

/// `source`, the text of the file named `file`, under `defines`, its
/// `#include`s fetched by `read` where they are live, each once.
fn preprocess_with(
    source: &str,
    file: &str,
    defines: &[(&str, &str)],
    read: &impl Fn(&str) -> Result<String, String>,
) -> Result<String, String> {
    let mut pre = FxPreprocessor {
        macros: defines
            .iter()
            .map(|(name, value)| ((*name).to_owned(), Macro { parameters: None, body: (*value).to_owned() }))
            .collect(),
        stack: Vec::new(),
        out: String::with_capacity(source.len()),
        seen: HashSet::from([file.to_owned()]),
        read,
    };
    pre.lines(source)?;
    if pre.stack.is_empty() { Ok(pre.out) } else { Err("Unfinished #if.".to_owned()) }
}

/// An `#if`/`#elif` condition: `||`, `&&`, `!`, parentheses, `defined(NAME)`
/// or `defined NAME`, `NAME == value` / `!=` (compared as text, as the kit's
/// files compare), and a bare name or number (true when it reads as a
/// non-zero integer). A name left out reads 0.
fn condition(macros: &HashMap<String, Macro>, text: &str, line: &str) -> Result<bool, String> {
    let tokens = condition_tokens(text).ok_or_else(|| format!("Unsupported condition: {line}"))?;
    let mut parser = ConditionParser { macros, tokens: &tokens, at: 0 };
    let value = parser.or().ok_or_else(|| format!("Unsupported condition: {line}"))?;
    if parser.at == tokens.len() { Ok(value) } else { Err(format!("Unsupported condition: {line}")) }
}

fn condition_tokens(text: &str) -> Option<Vec<String>> {
    let bytes = text.as_bytes();
    let mut tokens = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let byte = bytes[at];
        if byte.is_ascii_whitespace() {
            at += 1;
        } else if byte.is_ascii_alphanumeric() || byte == b'_' {
            let end = word_end(bytes, at);
            tokens.push(text[at..end].to_owned());
            at = end;
        } else {
            let two = text.get(at..at + 2).unwrap_or("");
            if matches!(two, "||" | "&&" | "==" | "!=") {
                tokens.push(two.to_owned());
                at += 2;
            } else if matches!(byte, b'!' | b'(' | b')') {
                tokens.push((byte as char).to_string());
                at += 1;
            } else {
                return None;
            }
        }
    }
    Some(tokens)
}

struct ConditionParser<'a> {
    macros: &'a HashMap<String, Macro>,
    tokens: &'a [String],
    at: usize,
}

impl<'a> ConditionParser<'a> {
    fn peek(&self) -> Option<&'a str> {
        self.tokens.get(self.at).map(String::as_str)
    }

    fn next(&mut self) -> Option<&'a str> {
        let token = self.tokens.get(self.at).map(String::as_str);
        self.at += 1;
        token
    }

    fn or(&mut self) -> Option<bool> {
        let mut value = self.and()?;
        while self.peek() == Some("||") {
            self.at += 1;
            value |= self.and()?;
        }
        Some(value)
    }

    fn and(&mut self) -> Option<bool> {
        let mut value = self.unary()?;
        while self.peek() == Some("&&") {
            self.at += 1;
            value &= self.unary()?;
        }
        Some(value)
    }

    fn unary(&mut self) -> Option<bool> {
        if self.peek() == Some("!") {
            self.at += 1;
            return Some(!self.unary()?);
        }
        self.primary()
    }

    fn value_of(&self, word: &str) -> String {
        self.macros.get(word).map_or_else(|| if word.chars().all(|c| c.is_ascii_digit()) { word.to_owned() } else { "0".to_owned() }, |found| found.body.trim().to_owned())
    }

    fn primary(&mut self) -> Option<bool> {
        match self.next()? {
            "(" => {
                let value = self.or()?;
                (self.next()? == ")").then_some(value)
            }
            "defined" => {
                let parenthesised = self.peek() == Some("(");
                if parenthesised {
                    self.at += 1;
                }
                let name = self.next()?.to_owned();
                if parenthesised && self.next()? != ")" {
                    return None;
                }
                Some(self.macros.contains_key(&name))
            }
            word if word.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') => {
                let word = word.to_owned();
                let value = self.value_of(&word);
                match self.peek() {
                    Some("==") | Some("!=") => {
                        let equal = self.next()? == "==";
                        let other = self.next()?.to_owned();
                        let other = if self.macros.contains_key(&other) { self.value_of(&other) } else { other };
                        Some((value == other) == equal)
                    }
                    _ => Some(value.parse::<i64>().is_ok_and(|number| number != 0)),
                }
            }
            _ => None,
        }
    }
}

/// A body as one statement or brace each. Brackets hold their semicolons.
fn split_statements(body: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut depth = 0usize;
    for character in body.chars() {
        match character {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.saturating_sub(1),
            _ => {}
        }
        if depth == 0 && matches!(character, '{' | '}') {
            if !current.trim().is_empty() {
                parts.push(current.trim().to_owned());
            }
            current.clear();
            parts.push(character.to_string());
            continue;
        }
        current.push(if character == '\n' { ' ' } else { character });
        if depth == 0 && character == ';' {
            parts.push(current.trim().to_owned());
            current.clear();
        }
    }
    if !current.trim().is_empty() {
        parts.push(current.trim().to_owned());
    }
    parts.retain(|part| part != ";");
    parts
}

/// `if(1 == 2)`: what a macro's selection comes to once its numbers are in.
fn literal_condition(condition: &str) -> Option<bool> {
    let (left, right) = condition.split_once("==")?;
    let number = |text: &str| text.trim().parse::<i32>().ok();
    Some(number(left)? == number(right)?)
}

/// A leading `if (...)`, `else if (...)` or `else`, and what follows it.
fn statement_head(statement: &str) -> Option<(&str, &str)> {
    let rest = statement.strip_prefix("else").map_or(statement, str::trim_start);
    if let Some(after) = rest.strip_prefix("if") {
        let after = after.trim_start();
        if after.starts_with('(') {
            let open = statement.len() - after.len();
            let close = closing(statement.as_bytes(), open)?;
            return Some((&statement[..=close], &statement[close + 1..]));
        }
    }
    statement.strip_prefix("else").filter(|after| after.is_empty() || after.starts_with(' '))
        .map(|after| ("else", after))
}

/// A constant bound to a register in its declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
struct RegisterConstant {
    name: String,
    base: u32,
    array: bool,
    boolean: bool,
    /// A single `float`/`half` in one register: read as its `.x`.
    scalar: bool,
}

fn rewrite_registers(code: &str, constants: &[RegisterConstant]) -> String {
    let bytes = code.as_bytes();
    let mut out = String::with_capacity(code.len());
    let mut at = 0;
    while at < bytes.len() {
        if !(bytes[at].is_ascii_alphabetic() || bytes[at] == b'_') {
            if bytes[at].is_ascii_digit() {
                let end = word_end(bytes, at);
                out.push_str(&code[at..end]);
                at = end;
            } else {
                at = copy_char(&mut out, code, at);
            }
            continue;
        }
        let end = word_end(bytes, at);
        let word = &code[at..end];
        let constant = constants.iter().find(|constant| constant.name == word);
        let Some(constant) = constant.filter(|_| at == 0 || bytes[at - 1] != b'.') else {
            out.push_str(word);
            at = end;
            continue;
        };
        let base = constant.base;
        if !constant.array {
            let swizzle = if constant.scalar && bytes.get(end) != Some(&b'.') { ".x" } else { "" };
            let _ = write!(out, "{REGISTER_ARRAY}[{base}]{swizzle}");
            at = end;
            continue;
        }
        let Some(close) = closing(bytes, end) else {
            out.push_str(word);
            at = end;
            continue;
        };
        let inner = rewrite_registers(&code[end + 1..close], constants);
        let register = format!("{REGISTER_ARRAY}[int({base} + ({inner}))]");
        at = close + 1;
        if constant.boolean {
            // The component read after the `]`, if any: `flags[0].y`. The
            // `]` may be the last byte (`table[flags[0]]` recursing).
            let component = if bytes.get(at) == Some(&b'.') { word_end(bytes, at + 1) } else { at };
            let _ = write!(out, "({register}{} != 0.0)", &code[at..component]);
            at = component;
        } else {
            out.push_str(&register);
        }
    }
    out
}

/// `finalAlpha.xxxx`: a scalar's swizzle is newer than these shaders' GLSL.
/// Whole names only, so the scalar `base` leaves `rebase.xxxx` alone.
fn splat_scalars(code: &str, widths: &HashMap<String, usize>) -> String {
    let bytes = code.as_bytes();
    let mut out = String::with_capacity(code.len());
    let mut at = 0;
    while at < bytes.len() {
        if !(bytes[at].is_ascii_alphanumeric() || bytes[at] == b'_') {
            at = copy_char(&mut out, code, at);
            continue;
        }
        let end = word_end(bytes, at);
        let word = &code[at..end];
        let member = at > 0 && bytes[at - 1] == b'.';
        let scalar = !member && widths.get(word) == Some(&1);
        let swizzle = code[end..].strip_prefix(".xxxx").filter(|after| {
            !after.bytes().next().is_some_and(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        });
        if scalar && swizzle.is_some() {
            let _ = write!(out, "vec4({word})");
            at = end + ".xxxx".len();
        } else {
            out.push_str(word);
            at = end;
        }
    }
    out
}

/// Calls whose result keeps their arguments' width, component by component:
/// a cut to three wide passes through them to their arguments.
const COMPONENT_WISE: [&str; 7] = ["saturate", "abs", "frac", "lerp", "min", "max", "clamp"];

/// The `float4` words of `value` a cut to three wide can reach, each as
/// `(end, depth)`: outside every other call (whose parameter decides), `depth`
/// the brackets and [`COMPONENT_WISE`] calls around it; and whether the value
/// reads something three wide where the cut reaches (a three-letter swizzle or
/// a `float3` local).
fn reachable_float4s(value: &str, widths: &HashMap<String, usize>) -> (Vec<(usize, usize)>, bool) {
    let bytes = value.as_bytes();
    let mut words = Vec::new();
    let mut three = false;
    // Per open bracket, whether the cut passes through it; and, for the word
    // just read, whether a `(` after it opens a call that passes it.
    let mut open: Vec<bool> = Vec::new();
    let mut call: Option<bool> = None;
    let mut at = 0;
    while at < bytes.len() {
        let byte = bytes[at];
        if byte.is_ascii_alphabetic() || byte == b'_' {
            let end = word_end(bytes, at);
            let word = &value[at..end];
            let member = at > 0 && bytes[at - 1] == b'.';
            if open.iter().all(|&through| through) {
                if member {
                    three |= word.len() == 3 && word.bytes().all(|b| b"rgbaxyzw".contains(&b));
                } else if !matches!(bytes.get(end), Some(b'.' | b'(' | b'[')) {
                    three |= widths.get(word) == Some(&3);
                    if widths.get(word) == Some(&4) {
                        words.push((end, open.len()));
                    }
                }
            }
            call = Some(!member && COMPONENT_WISE.contains(&word));
            at = end;
            continue;
        }
        if byte.is_ascii_digit() {
            at = word_end(bytes, at);
            call = None;
            continue;
        }
        match byte {
            b'(' => open.push(call.unwrap_or(true)),
            b')' => {
                open.pop();
            }
            _ => {}
        }
        if !byte.is_ascii_whitespace() {
            call = None;
        }
        at += 1;
    }
    (words, three)
}

/// In `x.rgb = ...`, HLSL cuts a `float4` down to fit the `float3`s beside it.
/// At the top level every `float4` is cut. Inside brackets and
/// [`COMPONENT_WISE`] calls one is cut when the value also reads something
/// three wide there (`saturate((t1.rgb) * (t2))`, `env_diffuse_lights.psh`);
/// otherwise the bracket stays four wide and the assignment's `to3` cuts the
/// result (`saturate(t0 * c0)` keeps working: `c0` is a uniform no width
/// names). Inside any other call the parameter decides, so those are left
/// alone.
fn truncate_to_rgb(code: &str, widths: &HashMap<String, usize>) -> String {
    let Some((target, value)) = code.split_once('=') else {
        return code.to_owned();
    };
    if !target.trim_end().ends_with(".rgb") || value.starts_with('=') {
        return code.to_owned();
    }
    let (words, three) = reachable_float4s(value, widths);
    let mut out = String::with_capacity(value.len() + 4 * words.len());
    let mut last = 0;
    for (end, depth) in words {
        if depth == 0 || three {
            out.push_str(&value[last..end]);
            out.push_str(".rgb");
            last = end;
        }
    }
    out.push_str(&value[last..]);
    format!("{target}={out}")
}

/// `body` with every local it declares under a `cbuffer` uniform's name
/// (`c0` … `c{count − 1}`, which members' `#define`s expand to) renamed to
/// `{name}_local`, uses included: otherwise the local shadows the uniform
/// and a member's `#define` reads the local (`env_reflection_lm_mask.psh`:
/// member `c1` is uniform `c0`, and the body declares `half4 c0`).
fn rename_shadowing_locals(body: &str, count: usize) -> String {
    let declared: Vec<String> = (0..count)
        .map(|register| format!("c{register}"))
        .filter(|name| declares(body, name))
        .collect();
    if declared.is_empty() {
        return body.to_owned();
    }
    let bytes = body.as_bytes();
    let mut out = String::with_capacity(body.len() + 16);
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at].is_ascii_alphabetic() || bytes[at] == b'_' {
            let end = word_end(bytes, at);
            let word = &body[at..end];
            let member = at > 0 && bytes[at - 1] == b'.';
            out.push_str(word);
            if !member && declared.iter().any(|name| name == word) {
                out.push_str("_local");
            }
            at = end;
        } else if bytes[at].is_ascii_digit() {
            let end = word_end(bytes, at);
            out.push_str(&body[at..end]);
            at = end;
        } else {
            at = copy_char(&mut out, body, at);
        }
    }
    out
}

/// Whether `body` declares a local named `name` (`half4 c0 = …`, `float c0;`).
fn declares(body: &str, name: &str) -> bool {
    body.lines().any(|line| {
        let mut words = line.trim().split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).filter(|w| !w.is_empty());
        matches!(
            (words.next(), words.next()),
            (Some(kind), Some(found)) if found == name
                && ["half", "float", "int", "bool"].iter().any(|base| kind.strip_prefix(base).is_some_and(|rest| rest.is_empty() || matches!(rest, "2" | "3" | "4")))
        )
    })
}

/// A signature without its parameters' semantics (`out float4 oColor :
/// SV_TARGET` → `out float4 oColor`); its return semantic is already cut.
fn strip_parameter_semantics(signature: &str) -> String {
    let (Some(open), Some(close)) = (signature.find('('), signature.rfind(')')) else {
        return signature.to_owned();
    };
    if close < open {
        return signature.to_owned();
    }
    let parameters: Vec<&str> = signature[open + 1..close]
        .split(',')
        .map(|parameter| parameter.split(':').next().unwrap_or("").trim())
        .collect();
    format!("{}({}){}", &signature[..open], parameters.join(", "), &signature[close + 1..])
}

fn renamed(code: &str) -> String {
    let bytes = code.as_bytes();
    let mut out = String::with_capacity(code.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at].is_ascii_alphabetic() || bytes[at] == b'_' {
            let end = word_end(bytes, at);
            let word = &code[at..end];
            let name = RENAMED.iter().find(|(from, _)| *from == word);
            out.push_str(name.map_or(word, |(_, to)| to));
            at = end;
        } else if bytes[at].is_ascii_digit() {
            let end = word_end(bytes, at);
            out.push_str(&code[at..end]);
            at = end;
        } else {
            at = copy_char(&mut out, code, at);
        }
    }
    out
}

/// What a semantic reads in the fragment shader.
fn semantic_value(semantic: &str) -> Option<String> {
    if semantic == "SV_POSITION" {
        return Some("gl_FragCoord".to_owned());
    }
    if let Some(index) = semantic.strip_prefix("COLOR") {
        return Some(format!("v_color{index}"));
    }
    semantic.strip_prefix("TEXCOORD").map(|index| format!("v_tc{index}"))
}

fn register_of(declaration: &str, prefix: char) -> Option<u32> {
    declaration.split("register(").nth(1)?.strip_prefix(prefix)?.split(')').next()?.parse().ok()
}

/// One statement of a function body, without any `if` before it.
fn translate_body_line(
    code: &str,
    constants: &[RegisterConstant],
    widths: &mut HashMap<String, usize>,
) -> String {
    let mut code = rewrite_registers(&renamed(code), constants);
    // A texture can be read through another's sampler state.
    for slot in 0..MAX_TEXTURES {
        let call = format!("Texture{slot}.Sample(");
        while let Some(start) = code.find(&call) {
            let arguments = start + call.len();
            let comma = code[arguments..].find(',').map_or(arguments, |at| arguments + at);
            code.replace_range(start..comma, &format!("texture(s{slot}"));
        }
    }
    let code = truncate_to_rgb(&splat_scalars(&code, widths), widths);
    convert_assignments(&translate_statement(&code, None), widths)
}

/// A body's statements as GLSL, dropping what a literal condition rules out.
fn translate_body(
    body: &str,
    constants: &[RegisterConstant],
    widths: &mut HashMap<String, usize>,
    out: &mut String,
) {
    translate_parts(split_statements(body), constants, widths, out);
}

/// Where the clause body starting at `parts[at]` ends (exclusive): a brace
/// group through its matching `}`, otherwise the one statement.
fn clause_end(parts: &[String], at: usize) -> usize {
    if parts.get(at).map(String::as_str) != Some("{") {
        return (at + 1).min(parts.len());
    }
    let mut depth = 0usize;
    for (index, part) in parts.iter().enumerate().skip(at) {
        match part.as_str() {
            "{" => depth += 1,
            "}" => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return index + 1;
                }
            }
            _ => {}
        }
    }
    parts.len()
}

/// The literal value of an `if (...)` head, when its condition is one.
fn literal_if(head: &str) -> Option<bool> {
    let condition = head.strip_prefix("if")?.trim().strip_prefix('(')?.strip_suffix(')')?;
    literal_condition(condition)
}

/// [`translate_body`] over statements already split. A clause whose literal
/// condition is false loses its body, braced or not, and a following `else`
/// takes over; one whose condition is true keeps its body and drops every
/// `else` after it, so no dangling `else` reaches the GLSL.
fn translate_parts(
    mut parts: Vec<String>,
    constants: &[RegisterConstant],
    widths: &mut HashMap<String, usize>,
    out: &mut String,
) {
    let mut at = 0;
    while at < parts.len() {
        let statement = parts[at].clone();
        let Some((head, rest)) = statement_head(&statement) else {
            out.push_str(&translate_body_line(&statement, constants, widths));
            out.push('\n');
            at += 1;
            continue;
        };
        let rest = rest.trim();
        if let Some(value) = literal_if(head) {
            let mut next = if rest.is_empty() { clause_end(&parts, at + 1) } else { at + 1 };
            if value {
                emit_clause(&parts[at + 1..next], rest, constants, widths, out);
            }
            let mut rerun = None;
            while let Some(following) = parts.get(next) {
                let Some((else_head, else_rest)) = statement_head(following) else {
                    break;
                };
                if !else_head.starts_with("else") {
                    break;
                }
                let else_rest = else_rest.trim();
                let end = if else_rest.is_empty() { clause_end(&parts, next + 1) } else { next + 1 };
                if value {
                    // Already taken: every later clause is dead.
                    next = end;
                    continue;
                }
                if else_head == "else" {
                    emit_clause(&parts[next + 1..end], else_rest, constants, widths, out);
                    next = end;
                } else {
                    // `else if (...)` after a false clause is a plain `if`.
                    rerun = Some(following.trim_start_matches("else").trim_start().to_owned());
                }
                break;
            }
            if let Some(as_if) = rerun {
                parts[next] = as_if;
            }
            at = next;
            continue;
        }
        let condition = rewrite_registers(&renamed(head), constants);
        out.push_str(&translate_statement(&condition, None));
        out.push(' ');
        if !rest.is_empty() {
            out.push_str(&translate_body_line(rest, constants, widths));
        }
        out.push('\n');
        at += 1;
    }
}

/// A kept clause's body: the statement on its own line (`inline`), or the
/// parts after its head, a brace group or one statement.
fn emit_clause(
    parts: &[String],
    inline: &str,
    constants: &[RegisterConstant],
    widths: &mut HashMap<String, usize>,
    out: &mut String,
) {
    if inline.is_empty() {
        translate_parts(parts.to_vec(), constants, widths, out);
    } else {
        out.push_str(&translate_body_line(inline, constants, widths));
        out.push('\n');
    }
}

/// Translate `file` and what it includes under `defines`, as the game's
/// compile does. `read` fetches a file by name.
pub(crate) fn translate_fx(
    file: &str,
    version_declaration: &str,
    defines: &[(&str, &str)],
    read: impl Fn(&str) -> Result<String, String>,
) -> Result<TranslatedFxShader, String> {
    translate_fx_for(Target::Gl330, file, version_declaration, defines, read)
}

/// [`translate_fx`] for `target`. `version_declaration` is OpenGL's; wgpu's
/// stage is `#version 450`.
pub(crate) fn translate_fx_for(
    target: Target,
    file: &str,
    version_declaration: &str,
    defines: &[(&str, &str)],
    read: impl Fn(&str) -> Result<String, String>,
) -> Result<TranslatedFxShader, String> {
    translate_fx_selecting(target, file, None, version_declaration, defines, read)
}

/// [`translate_fx_for`] keeping only entry `entry` of a file holding several
/// (`main_T0_P0`, `main_T0_P1`: the game binds one per technique and pass):
/// the file's other entries (`main`, `main_*`) are left out, so a texture
/// register two declarations share (`env_spec_light_*.psh`: `Texture1_CUBE`
/// and `Texture1_3D` at `t1`) binds the one the kept code samples. The
/// caller calls `entry(…)` by the entry's own name.
#[cfg_attr(not(feature = "wgpu-preview"), allow(dead_code))]
pub(crate) fn translate_fx_entry_for(
    target: Target,
    file: &str,
    entry: &str,
    version_declaration: &str,
    defines: &[(&str, &str)],
    read: impl Fn(&str) -> Result<String, String>,
) -> Result<TranslatedFxShader, String> {
    translate_fx_selecting(target, file, Some(entry), version_declaration, defines, read)
}

/// A `Texture2D`/`TextureCube`/`Texture3D` declaration, and where its
/// uniform goes among the others (its place in the file, so a file whose
/// registers are all distinct translates as it always did).
struct DeclaredTexture {
    name: String,
    slot: u32,
    kind: SamplerKind,
    glsl_type: &'static str,
    /// Byte offset in the uniform declarations at the declaration.
    at: usize,
    used: bool,
}

/// `body` with each declared texture's `Name.Sample(` as
/// `Texture{slot}.Sample(` (the form the statement translation turns into
/// `texture(s{slot}`), marking the textures it samples.
fn name_texture_samples(body: &str, textures: &mut [DeclaredTexture]) -> String {
    let calls = |text: &str, call: &str| -> Vec<usize> {
        text.match_indices(call)
            .map(|(at, _)| at)
            .filter(|&at| at == 0 || !(text.as_bytes()[at - 1].is_ascii_alphanumeric() || text.as_bytes()[at - 1] == b'_'))
            .collect()
    };
    for texture in textures.iter_mut() {
        texture.used |= !calls(body, &format!("{}.Sample(", texture.name)).is_empty();
    }
    let mut out = body.to_owned();
    for texture in textures.iter() {
        let (call, plain) = (format!("{}.Sample(", texture.name), format!("Texture{}.Sample(", texture.slot));
        if call == plain {
            continue;
        }
        for at in calls(&out, &call).into_iter().rev() {
            out.replace_range(at..at + call.len(), &plain);
        }
    }
    out
}

/// [`translate_fx_for`], keeping every function (`entry` `None`) or only
/// entry `entry` of the file's `main`/`main_*` (with every helper).
fn translate_fx_selecting(
    target: Target,
    file: &str,
    entry: Option<&str>,
    version_declaration: &str,
    defines: &[(&str, &str)],
    read: impl Fn(&str) -> Result<String, String>,
) -> Result<TranslatedFxShader, String> {
    // wgpu's text is rewritten from OpenGL's (`wgpu_pixel_stage`).
    let version_declaration = if target == Target::Wgpu450 { "#version 330\n" } else { version_declaration };
    let source = prepare(&read(file)?);
    let source = preprocess_with(&source, file, defines, &read)?;

    let mut samplers = Vec::new();
    let mut constants = Vec::new();
    let mut uniforms = String::new();
    let mut code = String::new();
    let mut input = None;
    let mut registers: Vec<RegisterConstant> = Vec::new();
    let mut textures: Vec<DeclaredTexture> = Vec::new();
    let mut lines = source.lines().map(str::trim).filter(|line| !line.is_empty());
    while let Some(line) = lines.next() {
        if line.starts_with("SamplerState ") || line == ";" || line == "};" {
            continue;
        }
        if let Some(base) = register_of(line, 'c') {
            let declaration = line.split(':').next().unwrap_or("");
            let mut words = declaration.split_whitespace();
            let (kind, name) = (words.next().unwrap_or(""), words.next().unwrap_or(""));
            let (name, array) = name.split_once('[').map_or((name, false), |(name, _)| (name, true));
            let boolean = kind.starts_with("bool");
            // The registers are one fixed array, which a larger base would
            // index past and the GLSL would fail to compile.
            if base as usize >= REGISTER_COUNT {
                return Err(format!("Register c{base} of {name} is past the {REGISTER_COUNT} the preview binds"));
            }
            let scalar = !array && matches!(kind, "float" | "half");
            registers.push(RegisterConstant { name: name.to_owned(), base, array, boolean, scalar });
            continue;
        }
        let texture = [
            ("Texture2D ", SamplerKind::Texture2D, "sampler2D"),
            ("TextureCube ", SamplerKind::Cube, "samplerCube"),
            ("Texture3D ", SamplerKind::Volume, "sampler3D"),
        ]
        .into_iter()
        .find_map(|(prefix, kind, name)| Some((line.strip_prefix(prefix)?, kind, name)));
        if let Some((rest, kind, glsl_type)) = texture {
            let slot = register_of(rest, 't').ok_or_else(|| format!("Unreadable texture: {line}"))?;
            let name = rest.split(|c: char| c == ':' || c.is_whitespace()).next().unwrap_or("").to_owned();
            // Its uniform is written once the kept code says which of a
            // shared register's declarations it samples.
            textures.push(DeclaredTexture { name, slot, kind, glsl_type, at: uniforms.len(), used: false });
            continue;
        }
        if let Some(rest) = line.strip_prefix("static const int ") {
            let _ = writeln!(code, "const int {rest}");
            continue;
        }
        if line.starts_with("cbuffer ") {
            for member in lines.by_ref().take_while(|member| !member.starts_with('}')) {
                let mut words = member.trim_end_matches(';').split_whitespace();
                let (Some(kind), Some(name)) = (words.next(), words.next()) else {
                    continue;
                };
                let register = constants.len();
                let swizzle = if matches!(kind, "float" | "half") { ".x" } else { "" };
                let _ = write!(uniforms, "uniform vec4 c{register};\n#define {name} c{register}{swizzle}\n");
                constants.push(name.to_owned());
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("struct ") {
            let name = rest.split_whitespace().next().unwrap_or("");
            let mut fields = String::new();
            let mut values = Vec::new();
            for field in lines.by_ref().take_while(|field| !field.starts_with('}')) {
                let Some((declaration, semantic)) = field.trim_end_matches(';').split_once(':') else {
                    continue;
                };
                let member = declaration.split_whitespace().last().unwrap_or("");
                let _ = writeln!(fields, "    vec4 {member};");
                values.push(
                    semantic_value(semantic.trim())
                        .ok_or_else(|| format!("Unknown semantic: {semantic}"))?,
                );
            }
            let _ = write!(code, "struct {name} {{\n{fields}}};\n");
            input = Some(format!("{name}({})", values.join(", ")));
            continue;
        }
        // A function: its signature runs to its opening brace.
        let mut signature = line.to_owned();
        while !signature.contains(')') {
            let next = lines.next().ok_or_else(|| format!("Unfinished function: {line}"))?;
            signature.push(' ');
            signature.push_str(next);
        }
        let close = signature.rfind(')').unwrap_or(signature.len() - 1);
        signature.truncate(close + 1);
        let signature = strip_parameter_semantics(&signature);
        if lines.next() != Some("{") {
            return Err(format!("Unsupported declaration: {line}"));
        }
        let function = signature.split('(').next().unwrap_or("").split_whitespace().last().unwrap_or("");
        let other_entry =
            entry.is_some_and(|wanted| function != wanted && (function == "main" || function.starts_with("main_")));
        // Calls pass their numbers as floats, and anything compares to one.
        let signature = signature.replace("uniform const int", "float").replace("const int", "float");
        let header = translate_statement(&renamed(&signature.replace("uniform const", "const")), None);
        let mut body = String::new();
        let mut depth = 1usize;
        for statement in lines.by_ref() {
            depth += statement.matches('{').count();
            depth -= statement.matches('}').count().min(depth);
            if depth == 0 {
                break;
            }
            body.push_str(statement);
            body.push('\n');
        }
        if other_entry {
            continue;
        }
        let body = name_texture_samples(&rename_shadowing_locals(&body, constants.len()), &mut textures);
        code.push_str(&header);
        code.push_str(" {\n");
        translate_body(&body, &registers, &mut HashMap::new(), &mut code);
        code.push_str("}\n");
    }

    // One binding per register: a register two declarations share binds the
    // one the kept code samples (the first when it samples neither). Each
    // kept uniform goes where its declaration stood.
    let mut bound: Vec<usize> = Vec::new();
    for (index, texture) in textures.iter().enumerate() {
        match bound.iter().position(|&kept| textures[kept].slot == texture.slot) {
            None => bound.push(index),
            Some(at) if texture.used => {
                let kept = &textures[bound[at]];
                if kept.used {
                    return Err(format!(
                        "{file}: t{} holds {} and {}, and the code samples both",
                        texture.slot, kept.name, texture.name
                    ));
                }
                bound[at] = index;
            }
            Some(_) => {}
        }
    }
    bound.sort_unstable();
    for &index in &bound {
        let texture = &textures[index];
        samplers.push(SamplerBinding { slot: texture.slot, kind: texture.kind });
    }
    for &index in bound.iter().rev() {
        let texture = &textures[index];
        uniforms.insert_str(texture.at, &format!("uniform {} s{};\n", texture.glsl_type, texture.slot));
    }

    let mut glsl = version_declaration.to_owned();
    for varying in ["color0", "color1", "tc0", "tc1", "tc2", "tc3", "tc4"] {
        let _ = writeln!(glsl, "in vec4 v_{varying};");
    }
    glsl.push_str("out vec4 out_color;\n");
    if !registers.is_empty() {
        let _ = writeln!(glsl, "uniform vec4 {REGISTER_ARRAY}[{REGISTER_COUNT}];");
    }
    glsl.push_str(&uniforms);
    glsl.push_str(HELPERS);
    glsl.push_str(&promoting_helpers());
    glsl.push_str(DOT_TRUNCATING);
    glsl.push_str(&code);
    let input = input.ok_or("The shader declares no input.")?;
    if target == Target::Wgpu450 {
        let (glsl, interface) = wgpu_pixel_stage(&glsl, &WGPU_VARYINGS)?;
        return Ok(TranslatedFxShader { glsl, input, constants, samplers, interface: Some(interface) });
    }
    Ok(TranslatedFxShader { glsl, input, constants, samplers, interface: None })
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = "#include \"inner.h\"\n\
        SamplerState TexSampler0 : register(s0);\n\
        Texture2D Texture0 : register(t0);\n\
        TextureCube Texture3 : register(t3);\n\
        struct PS_INPUT {\n   float4 Pos : SV_POSITION;\n   float4 D0 : COLOR0;\n   \
        float4 T0 : TEXCOORD0;\n};\n\
        cbuffer _cb0 {\n   half4 c_tint;\n   float c_alpha_ref;\n}\n\
        static const int mode_add = 1; // a comment\n\
        half4 Shade(\n\tPS_INPUT i,\n\tuniform const int nMode)\n{\n\
        half3 scale;\n\
        if(nMode==mode_add)\n{\nscale = 0.5;\n}\n\
        half4 base = Texture0.Sample(TexSampler0, i.T0.xy);\n\
        return half4(lerp(1, base.rgb, scale.x), inner(base.a));\n}\n";

    fn read(name: &str) -> Result<String, String> {
        match name {
            "main.h" => Ok(FIXTURE.to_owned()),
            "inner.h" => Ok("half inner(half value)\n{\nreturn value * 2;\n}\n".to_owned()),
            other => Err(format!("no {other}")),
        }
    }

    #[test]
    fn translation_keeps_the_function_and_numbers_the_constants() {
        let shader = translate_fx("main.h", "#version 330\n", &[], read).unwrap();
        assert_eq!(shader.constants, ["c_tint", "c_alpha_ref"]);
        assert_eq!(shader.register("c_alpha_ref"), Some(1));
        assert_eq!(shader.samplers.len(), 2);
        let glsl = shader.entry("Shade(i, mode_add)");
        assert!(glsl.contains("#define c_alpha_ref c1.x"));
        assert!(glsl.contains("const int mode_add = 1;"));
        assert!(glsl.contains("scale= to3(0.5);"), "{glsl}");
        assert!(glsl.contains("texture(s0, i.T0.xy)"), "{glsl}");
        assert!(glsl.contains("PS_INPUT i = PS_INPUT(gl_FragCoord, v_color0, v_tc0);"));
        assert!(glsl.contains("float inner(float value) {"));
        assert!(glsl.contains("float nMode"));
    }

    /// A `void main` that writes its colour through an `out` parameter
    /// with a semantic (`eff_common.h`): the semantic goes, the parameter
    /// stays, and the entry calls it into a local it then outputs; a
    /// parameter without one is left as it was.
    #[test]
    fn a_void_main_writing_through_an_out_parameter_translates() {
        let read = |name: &str| match name {
            "eff.psh" => Ok("#define BLEND 1\n\
                SamplerState TexS0 : register(s0);\n\
                Texture2D Texture0 : register(t0);\n\
                struct PS_INPUT {\n   float4 Pos : SV_POSITION;\n   float4 D0 : COLOR0;\n   float4 T0 : TEXCOORD0;\n};\n\
                void main(\n\tPS_INPUT i,\n\tout float4 oColor : SV_TARGET\n#ifdef ZSPRITE\n\t,out float oDepth : SV_DEPTH\n#endif\n\t)\n{\n\
                half4 t0 = Texture0.Sample(TexS0, i.T0.xy);\n\
                half4 r0;\n\
                r0.a = t0.a;\n\
                r0.rgb = t0.rgb * i.D0.rgb;\n\
                #ifdef BLEND\n\
                r0.a *= i.D0.a;\n\
                #endif\n\
                oColor = r0;\n\
                };\n"
                .to_owned()),
            other => Err(format!("no {other}")),
        };
        let shader = translate_fx("eff.psh", "#version 330\n", &[], read).unwrap();
        let glsl = shader.entry_writing("pixel_main(i, fx_out)");
        assert!(glsl.contains("pixel_main(PS_INPUT i, out vec4 oColor)"), "{glsl}");
        assert!(!glsl.contains("SV_TARGET") && !glsl.contains("oDepth"), "{glsl}");
        assert!(glsl.contains("pixel_main(i, fx_out);") && glsl.contains("out_color = fx_out;"), "{glsl}");
        assert!(glsl.contains("r0.a *= to1(i.D0.a);"), "{glsl}");
        assert_eq!(strip_parameter_semantics("float f(float a, float b)"), "float f(float a, float b)");
    }

    /// A local named as a `cbuffer` uniform is renamed with its uses, so
    /// the member's `#define` reads the uniform, not the local; a body with
    /// no such local, or a uniform past the count, is left alone (the
    /// control: without the rename `c1` would expand to the local `c0`).
    #[test]
    fn a_local_shadowing_a_cbuffer_uniform_is_renamed() {
        let read = |name: &str| match name {
            "mask.psh" => Ok("SamplerState TexS0 : register(s0);\n\
                Texture2D Texture0 : register(t0);\n\
                struct PS_INPUT {\n   float4 Pos : SV_POSITION;\n   float4 T0 : TEXCOORD0;\n};\n\
                cbuffer _cb0 {\n   float4 c1;\n}\n\
                half4 main(PS_INPUT i) : SV_TARGET\n{\n\
                half4 r0;\n\
                half4 c0 = half4(0.5,0.25,0.125,0.0);\n\
                half4 t0 = Texture0.Sample(TexS0, i.T0.xy);\n\
                r0 = saturate(dot(t0.rgb, c0.rgb));\n\
                r0.a = (1-r0.b) * (c1.a) + r0.b;\n\
                return r0;\n\
                };\n"
                .to_owned()),
            other => Err(format!("no {other}")),
        };
        let glsl = translate_fx("mask.psh", "#version 330\n", &[], read).unwrap().entry("pixel_main(i)");
        assert!(glsl.contains("#define c1 c0"), "{glsl}");
        assert!(glsl.contains("vec4 c0_local"), "{glsl}");
        assert!(glsl.contains("c0_local.rgb"), "{glsl}");
        assert!(glsl.contains("(c1.a)"), "the member still reads the uniform: {glsl}");
        assert_eq!(rename_shadowing_locals("half4 c3 = 1;", 2), "half4 c3 = 1;", "past the uniforms");
        assert_eq!(rename_shadowing_locals("r0 = c0;", 1), "r0 = c0;", "no local declared");
        assert_eq!(rename_shadowing_locals("half4 c0 = x; y = c0.r + z.c0;", 1), "half4 c0_local = x; y = c0_local.r + z.c0;");
    }

    /// `#if` conditions with `||`, `&&`, `!`, parentheses and `defined`
    /// (`eff_common.h`'s `#if defined(HAS_SECOND_COLOR_MAP) || defined(ZSPRITE)`),
    /// beside the comparisons the other files use; garbage is refused.
    #[test]
    fn if_conditions_take_defined_and_logic() {
        let macros: HashMap<String, Macro> = [("ZSPRITE", "1"), ("CUBE", "1"), ("ZERO", "0")]
            .into_iter()
            .map(|(name, body)| (name.to_owned(), Macro { parameters: None, body: body.to_owned() }))
            .collect();
        let eval = |text: &str| condition(&macros, text, text);
        assert_eq!(eval("defined(HAS_SECOND_COLOR_MAP) || defined(ZSPRITE)"), Ok(true));
        assert_eq!(eval("defined(HAS_SECOND_COLOR_MAP) && defined(ZSPRITE)"), Ok(false));
        assert_eq!(eval("!defined(HAS_SECOND_COLOR_MAP)"), Ok(true));
        assert_eq!(eval("defined ZSPRITE && !(CUBE != 1)"), Ok(true));
        assert_eq!(eval("CUBE == 1"), Ok(true));
        assert_eq!(eval("MISSING != 1"), Ok(true));
        assert_eq!(eval("ZERO"), Ok(false));
        assert_eq!(eval("ZSPRITE"), Ok(true));
        assert!(eval("defined(ZSPRITE) |").is_err());
        assert!(eval("CUBE < 2").is_err());
        let out = preprocess("#if defined(A) || defined(B)\nboth\n#else\nneither\n#endif\n", &[("B", "1")]).unwrap();
        assert!(out.contains("both") && !out.contains("neither"), "{out}");
        let out = preprocess("#if defined(A) || defined(B)\nboth\n#else\nneither\n#endif\n", &[]).unwrap();
        assert!(out.contains("neither") && !out.contains("both"), "{out}");
    }

    #[test]
    fn a_missing_include_is_an_error() {
        let read = |name: &str| match name {
            "main.h" => Ok("#include \"gone.h\"\n".to_owned()),
            other => Err(format!("no {other}")),
        };
        assert_eq!(translate_fx("main.h", "", &[], read), Err("no gone.h".to_owned()));
    }

    #[test]
    fn an_include_is_read_only_where_it_is_live() {
        let read = |name: &str| match name {
            "helper.h" => Ok("float helped;\n".to_owned()),
            other => Err(format!("no {other}")),
        };
        // Ruled out first, then included for real: the live one is not
        // skipped as already seen, and the dead one is never read.
        let source = "#ifdef NOPE\n#include \"helper.h\"\n#include \"gone.h\"\n#endif\n#include \"helper.h\"\nrest\n";
        let out = preprocess_with(source, "main.h", &[], &read).unwrap();
        assert_eq!(out.matches("float helped;").count(), 1, "{out}");
        assert!(out.contains("rest"), "{out}");
        // Included twice where both are live, it is still read once.
        let twice = preprocess_with("#include \"helper.h\"\n#include \"helper.h\"\n", "main.h", &[], &read).unwrap();
        assert_eq!(twice.matches("float helped;").count(), 1, "{twice}");
    }

    #[test]
    fn a_directive_it_does_not_follow_is_an_error_not_a_guess() {
        let read = |_: &str| Ok("#pragma once\n".to_owned());
        assert!(translate_fx("main.h", "", &[], read).is_err());
    }

    #[test]
    fn macros_expand_and_literal_conditions_fold() {
        let source = "#define ONE 1\n\
            #define PICK(v, n) if(n == 1) v = 2; if(n == 2) v = 3;\n\
            #define CALL(a, b) PICK(a, b)\n\
            #ifdef SETUP\nfloat4 present;\n#else\nfloat4 absent;\n#endif\n\
            #if CUBE != 1\nplain\n#else\ncube\n#endif\n\
            CALL(SETUP)\n";
        let out = preprocess(source, &[("SETUP", "x, ONE"), ("CUBE", "1")]).unwrap();
        assert!(out.contains("float4 present;") && !out.contains("absent"));
        assert!(out.contains("cube") && !out.contains("plain"));
        assert!(out.contains("if(1 == 1) x = 2; if(1 == 2) x = 3;"), "{out}");

        let mut glsl = String::new();
        translate_body("float3 x; if(1 == 1) x = 2; if(1 == 2) x = 3;", &[], &mut HashMap::new(), &mut glsl);
        assert!(glsl.contains("x= to3(2.0);"), "{glsl}");
        assert!(!glsl.contains("3.0"), "{glsl}");
    }

    #[test]
    fn a_false_literal_condition_drops_its_braced_block_and_hands_over_to_else() {
        let mut glsl = String::new();
        translate_body("float3 x; if(1 == 2) { x = 3; } x = 4;", &[], &mut HashMap::new(), &mut glsl);
        assert!(!glsl.contains("3.0") && glsl.contains("4.0"), "{glsl}");

        let mut glsl = String::new();
        translate_body("float3 x; if(1 == 1) x = 2; else x = 3;", &[], &mut HashMap::new(), &mut glsl);
        assert!(glsl.contains("2.0") && !glsl.contains("3.0") && !glsl.contains("else"), "{glsl}");

        let mut glsl = String::new();
        translate_body("float3 x; if(1 == 2) { x = 2; } else { x = 3; }", &[], &mut HashMap::new(), &mut glsl);
        assert!(!glsl.contains("2.0") && glsl.contains("3.0") && !glsl.contains("else"), "{glsl}");

        let mut glsl = String::new();
        translate_body("float3 x; if(1 == 2) x = 2; else if(1 == 1) x = 3; else x = 5;", &[], &mut HashMap::new(), &mut glsl);
        assert!(glsl.contains("3.0") && !glsl.contains("2.0") && !glsl.contains("5.0"), "{glsl}");
    }

    #[test]
    fn a_register_constant_lands_in_the_array_and_a_bool_compares() {
        let constants = [
            RegisterConstant { name: "table".to_owned(), base: 1, array: true, boolean: false, scalar: false },
            RegisterConstant { name: "flags".to_owned(), base: 19, array: true, boolean: true, scalar: false },
            RegisterConstant { name: "one".to_owned(), base: 16, array: false, boolean: false, scalar: false },
        ];
        assert_eq!(rewrite_registers("table[6*(p)-3 + 0].x", &constants), "ce_registers[int(1 + (6*(p)-3 + 0))].x");
        assert_eq!(rewrite_registers("flags[1].y ? a : one.x", &constants), "(ce_registers[int(19 + (1))].y != 0.0) ? a : ce_registers[16].x");
    }

    /// Shapes of kit source that used to panic: a bool array whose `]` ends
    /// the text, an array constant not followed by `[`, and a non-ASCII byte.
    #[test]
    fn odd_register_shapes_are_rewritten_without_panicking() {
        let constants = [
            RegisterConstant { name: "table".to_owned(), base: 1, array: true, boolean: false, scalar: false },
            RegisterConstant { name: "flags".to_owned(), base: 19, array: true, boolean: true, scalar: false },
        ];
        assert_eq!(
            rewrite_registers("table[flags[0]]", &constants),
            "ce_registers[int(1 + ((ce_registers[int(19 + (0))] != 0.0)))]"
        );
        assert_eq!(rewrite_registers("foo(table)", &constants), "foo(table)");
        assert_eq!(rewrite_registers("a = é; // ü", &constants), "a = é; // ü");
        assert_eq!(renamed("x = \"ü\";"), "x = \"ü\";");
        assert_eq!(closing(b"(a)", 1), None, "not an opening bracket");
        assert_eq!(closing(b")(", 0), None);
    }

    #[test]
    fn a_float4_beside_a_float3_is_cut_down() {
        let widths = HashMap::from([("t2".to_owned(), 4), ("mask".to_owned(), 1)]);
        assert_eq!(truncate_to_rgb("r0.rgb = r1 * t2 * mask;", &widths), "r0.rgb = r1 * t2.rgb * mask;");
        assert_eq!(truncate_to_rgb("r0.rgb = t2.aaa;", &widths), "r0.rgb = t2.aaa;");
        assert_eq!(truncate_to_rgb("r0 = t2;", &widths), "r0 = t2;");
        assert_eq!(truncate_to_rgb("r0.rgb = mix(t2, 1);", &widths), "r0.rgb = mix(t2, 1);");
        let widths = HashMap::from([("t1".to_owned(), 4), ("t2".to_owned(), 4), ("m".to_owned(), 3)]);
        // Through brackets and saturate, beside a three-wide read.
        assert_eq!(truncate_to_rgb("r0.rgb = saturate((t1.rgb) * (t2));", &widths), "r0.rgb = saturate((t1.rgb) * (t2.rgb));");
        assert_eq!(truncate_to_rgb("r0.rgb = lerp(t2, m, 0.5);", &widths), "r0.rgb = lerp(t2.rgb, m, 0.5);");
        // Must disagree: nothing three wide inside, the bracket stays four wide.
        assert_eq!(truncate_to_rgb("r0.rgb = saturate(t2 * c0);", &widths), "r0.rgb = saturate(t2 * c0);");
        // An opaque call is not entered, whatever is beside it.
        assert_eq!(truncate_to_rgb("r0.rgb = saturate(dot(t2, t1) * t1.rgb);", &widths), "r0.rgb = saturate(dot(t2, t1) * t1.rgb);");
    }

    #[test]
    fn the_head_of_a_statement_comes_off() {
        assert_eq!(statement_head("if(a == (b)) v = 1;"), Some(("if(a == (b))", " v = 1;")));
        assert_eq!(statement_head("else if (x)"), Some(("else if (x)", "")));
        assert_eq!(statement_head("else"), Some(("else", "")));
        assert_eq!(statement_head("elsewhere = 1;"), None);
    }

    #[test]
    fn a_self_referential_macro_expands_once_rather_than_forever() {
        let out = preprocess("#define X X+1\nX\n", &[]).unwrap();
        assert_eq!(out.trim(), "X+1");
        let out = preprocess("#define F(a) F(a)+1\nF(2)\n", &[]).unwrap();
        assert_eq!(out.trim(), "F(2)+1");
    }

    #[test]
    fn elif_takes_its_branch_only_when_none_before_it_was_taken() {
        let source = "#if MODE == 1\none\n#elif MODE == 2\ntwo\n#else\nother\n#endif\n";
        assert_eq!(preprocess(source, &[("MODE", "1")]).unwrap().trim(), "one");
        assert_eq!(preprocess(source, &[("MODE", "2")]).unwrap().trim(), "two");
        assert_eq!(preprocess(source, &[("MODE", "3")]).unwrap().trim(), "other");
    }

    #[test]
    fn an_unknown_directive_in_a_dead_branch_of_a_live_if_is_still_refused() {
        assert!(preprocess("#ifdef NOPE\n#pragma once\n#endif\n", &[]).is_err());
        assert!(preprocess("#ifdef NOPE\n#ifdef ALSO\n#pragma once\n#endif\n#endif\n", &[]).is_ok());
    }

    #[test]
    fn a_scalar_splats_only_by_its_whole_name() {
        let widths = HashMap::from([("base".to_owned(), 1)]);
        assert_eq!(splat_scalars("base.xxxx + rebase.xxxx", &widths), "vec4(base) + rebase.xxxx");
        assert_eq!(splat_scalars("s.base.xxxx", &widths), "s.base.xxxx");
        assert_eq!(splat_scalars("base.xxxxy", &widths), "base.xxxxy");
    }

    #[test]
    fn a_register_past_the_bound_array_is_refused() {
        let read = |_: &str| {
            Ok("float4 far : register(c40);\nstruct PS_INPUT {\n float4 Pos : SV_POSITION;\n};\n".to_owned())
        };
        let error = translate_fx("main.h", "", &[], read).unwrap_err();
        assert!(error.contains("c40"), "{error}");
    }

    /// `env_spec_light_*.psh`'s shape: `Texture1_CUBE` and `Texture1_3D` both
    /// at `t1`, a spot entry sampling the cube and a point entry sampling the
    /// volume. Selecting the point entry binds the volume alone and drops
    /// the spot entry; the control: keeping both entries samples both
    /// declarations of `t1`, which is refused rather than declared twice.
    const SHARED_REGISTER: &str = "SamplerState TexS0 : register(s0);\n\
        Texture2D Texture0 : register(t0);\n\
        SamplerState TexS1 : register(s1);\n\
        TextureCube Texture1_CUBE : register(t1);\n\
        Texture3D Texture1_3D : register(t1);\n\
        struct PS_INPUT {\n   float4 Pos : SV_POSITION;\n   float4 T0 : TEXCOORD0;\n   float4 T1 : TEXCOORD1;\n};\n\
        cbuffer _cb0 {\n   half4 c_multiplier;\n}\n\
        half4 scale(half4 v)\n{\nreturn v * c_multiplier.z;\n}\n\
        half4 main_T0_P0(PS_INPUT i) : SV_TARGET\n{\n\
        half3 t1 = Texture1_CUBE.Sample(TexS1, i.T1.xyz).rgb;\n\
        return scale(half4(t1, 1));\n};\n\
        half4 main_T0_P1(PS_INPUT i) : SV_TARGET\n{\n\
        half3 t0 = Texture0.Sample(TexS0, i.T0.xy).rgb;\n\
        half3 t1 = Texture1_3D.Sample(TexS1, i.T1.xyz).rgb;\n\
        return scale(half4(t0 * t1, 1));\n};\n";

    #[test]
    fn a_selected_entry_binds_the_texture_its_code_samples() {
        let read = |name: &str| match name {
            "spec.psh" => Ok(SHARED_REGISTER.to_owned()),
            other => Err(format!("no {other}")),
        };
        let shader = translate_fx_entry_for(Target::Gl330, "spec.psh", "main_T0_P1", "#version 330\n", &[], read).unwrap();
        let glsl = shader.entry("main_T0_P1(i)");
        assert!(glsl.contains("uniform sampler3D s1;"), "{glsl}");
        assert!(!glsl.contains("uniform samplerCube"), "{glsl}");
        assert!(!glsl.contains("main_T0_P0"), "the other entry is left out: {glsl}");
        assert!(glsl.contains("vec4 scale(vec4 v)"), "helpers stay: {glsl}");
        assert!(glsl.contains("texture(s1, i.T1.xyz)") && !glsl.contains("Texture1_3D"), "{glsl}");
        assert_eq!(
            shader.samplers,
            [SamplerBinding { slot: 0, kind: SamplerKind::Texture2D }, SamplerBinding { slot: 1, kind: SamplerKind::Volume }]
        );
        // The spot entry binds the cube, and samples no t0, which stays bound.
        let spot = translate_fx_entry_for(Target::Gl330, "spec.psh", "main_T0_P0", "#version 330\n", &[], read).unwrap();
        let glsl = spot.entry("main_T0_P0(i)");
        assert!(glsl.contains("uniform samplerCube s1;") && !glsl.contains("sampler3D"), "{glsl}");
        // Must disagree: every entry kept samples both declarations of t1.
        let error = translate_fx("spec.psh", "#version 330\n", &[], read).unwrap_err();
        assert!(error.contains("t1 holds Texture1_CUBE and Texture1_3D"), "{error}");
    }

    /// A file whose registers are all its own translates exactly as before
    /// the shared-register rule: texture uniforms keep their place among
    /// the others, in declaration order, and selection is opt-in.
    #[test]
    fn distinct_registers_keep_their_uniforms_in_place() {
        let shader = translate_fx("main.h", "#version 330\n", &[], read).unwrap();
        let glsl = shader.entry("Shade(i, mode_add)");
        let (s0, s3, c0) = (
            glsl.find("uniform sampler2D s0;").unwrap(),
            glsl.find("uniform samplerCube s3;").unwrap(),
            glsl.find("uniform vec4 c0;").unwrap(),
        );
        assert!(s0 < s3 && s3 < c0, "textures stay before the cbuffer that follows them: {glsl}");
        assert_eq!(
            shader.samplers,
            [SamplerBinding { slot: 0, kind: SamplerKind::Texture2D }, SamplerBinding { slot: 3, kind: SamplerKind::Cube }]
        );
        assert_eq!(name_texture_samples("x = BTexture1.Sample(s, t);", &mut []), "x = BTexture1.Sample(s, t);");
    }

    /// The fixture for wgpu, with an entry point, through naga.
    #[test]
    fn wgpu_an_fx_shader_is_bound_by_the_convention() {
        let shader = translate_fx_for(Target::Wgpu450, "main.h", "", &[], read).unwrap();
        let glsl = shader.entry_tested("Shade(i, 1.0)", Some(0.5));
        crate::core::hlsl::wgpu_tests::naga_check(&glsl, crate::core::hlsl::emit::Stage::Pixel)
            .unwrap_or_else(|error| panic!("{error}\n{glsl}"));
        let interface = shader.interface.unwrap();
        assert_eq!(interface.textures.iter().map(|texture| texture.name.as_str()).collect::<Vec<_>>(), ["s0", "s3"]);
        assert!(interface.block.unwrap().members.iter().any(|member| member.name == "c0"));
    }

    /// With `BLAM_TEST_HCEEK` (the kit's tags folder) and
    /// `glslangValidator`, every file in the kit's `shaders/fx` (and
    /// `chicago_shader.psh` with and without `USE_CUBE`) whose OpenGL stage
    /// compiles also translates for wgpu and passes naga: the wgpu target
    /// owes what the OpenGL one delivers.
    #[test]
    fn wgpu_every_kit_fx_file_validates_in_naga() {
        let Ok(root) = std::env::var("BLAM_TEST_HCEEK") else {
            eprintln!("skipping: BLAM_TEST_HCEEK is not set");
            return;
        };
        if std::process::Command::new("glslangValidator").arg("--version").output().is_err() {
            eprintln!("skipping: glslangValidator is not on PATH");
            return;
        }
        let scratch = crate::core::test_kits::unique_temp_dir("ce_wgpu_fx");
        let opengl_compiles = |glsl: &str| {
            let file = scratch.join("shader.frag");
            std::fs::write(&file, glsl).unwrap();
            std::process::Command::new("glslangValidator").arg(&file).output().unwrap().status.success()
        };
        let directory = std::path::Path::new(&root).join("../shaders/fx");
        let read = |name: &str| {
            std::fs::read(directory.join(name)).map(|bytes| String::from_utf8_lossy(&bytes).into_owned()).map_err(|error| error.to_string())
        };
        let (mut validated, mut failures) = (0usize, Vec::new());
        let mut files: Vec<String> = std::fs::read_dir(&directory)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        files.sort();
        let mut runs: Vec<(&str, &[(&str, &str)])> = files.iter().map(|file| (file.as_str(), &[][..])).collect();
        runs.push(("chicago_shader.psh", &[("USE_CUBE", "0")]));
        runs.push(("chicago_shader.psh", &[("USE_CUBE", "1")]));
        let mut opengl = 0;
        for (file, defines) in runs {
            match translate_fx(file, "#version 330\n", defines, read) {
                Ok(shader) if opengl_compiles(&shader.entry("vec4(0.0)")) => opengl += 1,
                _ => continue,
            }
            let glsl = match translate_fx_for(Target::Wgpu450, file, "", defines, read) {
                Ok(shader) => shader.entry("vec4(0.0)"),
                Err(error) => {
                    failures.push(format!("{file}: {error}"));
                    continue;
                }
            };
            match crate::core::hlsl::wgpu_tests::naga_check(&glsl, crate::core::hlsl::emit::Stage::Pixel) {
                Ok(_) => validated += 1,
                Err(error) => failures.push(format!("{file}: {}", error.lines().take(3).collect::<Vec<_>>().join(" "))),
            }
        }
        eprintln!("NOTE CE WGPU {validated} of {opengl} OpenGL-compiling stages validated ({} files), {} failed", files.len(), failures.len());
        assert!(validated > 0, "nothing translated under {}", directory.display());
        assert!(failures.is_empty(), "{} failed:\n{}", failures.len(), failures.join("\n"));
    }
}
