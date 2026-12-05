//! Keeps colours in the style module. A colour written as numbers anywhere
//! else in the app, or a branch on the theme, fails this test, so every
//! colour has a name and a theme can change it in one place.
//!
//! A colour that must not follow the theme (a mark drawn over an image, a
//! backdrop the user picks) says so with a `// fixed:` comment and its reason,
//! on its line or the line above.

use std::path::Path;

/// Folders whose colours belong to a 3D scene, not to the interface.
const ALLOWED_FOLDERS: &[(&str, &str)] = &[
    ("model_preview/renderer/", "the 3D scene's own colours, drawn over the model"),
    ("model_preview/viewport/", "markers and outlines drawn over the 3D scene"),
];

const CONSTRUCTORS: &[&str] = &[
    "from_rgb",
    "from_rgb_additive",
    "from_rgba_unmultiplied",
    "from_rgba_unmultiplied_const",
    "from_rgba_premultiplied",
    "from_gray",
    "from_white_alpha",
    "from_black_alpha",
    "from_additive_luminance",
    "from_hex",
];

/// egui's named colours, other than black, white and transparent, which are
/// plain values rather than a palette choice.
const NAMED: &[&str] = &[
    "RED", "GREEN", "BLUE", "YELLOW", "GRAY", "DARK_GRAY", "LIGHT_GRAY", "LIGHT_BLUE",
    "DARK_RED", "LIGHT_RED", "LIGHT_GREEN", "DARK_GREEN", "DARK_BLUE", "GOLD", "KHAKI",
    "BROWN", "ORANGE", "LIGHT_YELLOW", "CYAN", "MAGENTA", "PURPLE", "DEBUG_COLOR",
];

const THEME_READS: &[&str] = &["is_dark_mode()", "visuals().dark_mode", "visuals.dark_mode"];

fn is_literal(arg: &str) -> bool {
    let arg = arg.trim();
    let digits = arg.trim_end_matches("u8").trim_end_matches('_');
    let hex = digits.strip_prefix("0x").or_else(|| digits.strip_prefix("0X"));
    (!digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()))
        || hex.is_some_and(|hex| !hex.is_empty() && hex.chars().all(|c| c.is_ascii_hexdigit() || c == '_'))
        || (arg.starts_with('"') && arg.ends_with('"') && arg.len() >= 2)
}

/// The lines (1-based) of `source` holding a colour or theme branch that
/// belongs in the style module.
fn offending_lines(source: &str) -> Vec<usize> {
    let source = &without_inline_test_modules(source);
    let lines: Vec<&str> = source.split('\n').collect();
    let line_of = |offset: usize| source[..offset].matches('\n').count() + 1;
    let marked = |line: usize| {
        lines[line - 1].contains("// fixed:")
            || (line >= 2 && lines[line - 2].trim_start().starts_with("// fixed:"))
    };
    let mut found = Vec::new();
    for (start, _) in source.match_indices("Color32::") {
        let rest = &source[start + "Color32::".len()..];
        let name_len = rest
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .unwrap_or(rest.len());
        let name = &rest[..name_len];
        let after = rest[name_len..].trim_start();
        let literal_call = CONSTRUCTORS.contains(&name)
            && after.starts_with('(')
            && after[1..].find(')').is_some_and(|close| {
                let args = &after[1..1 + close];
                !args.contains('(') && args.split(',').filter(|a| !a.trim().is_empty()).all(is_literal)
            });
        if literal_call || NAMED.contains(&name) {
            found.push(line_of(start));
        }
    }
    for read in THEME_READS {
        for (start, _) in source.match_indices(read) {
            found.push(line_of(start));
        }
    }
    found.retain(|&line| !marked(line));
    found.sort_unstable();
    found.dedup();
    found
}

/// `source` with each inline test module, `#[cfg(test)] mod tests { .. }`,
/// blanked to its newlines, so line numbers hold. Only the module's own
/// braces are skipped: product code after it is still scanned. A one-line
/// `mod fixture;` behind `#[cfg(test)]` is not a module body.
fn without_inline_test_modules(source: &str) -> String {
    let mut out = source.as_bytes().to_vec();
    let marker = "#[cfg(test)]\n";
    let mut from = 0;
    while let Some(found) = source[from..].find(marker) {
        let start = from + found;
        let header = &source[start + marker.len()..];
        let line = &header[..header.find('\n').unwrap_or(header.len())];
        // `mod x {`, with or without a visibility (`pub(super) mod tests {`
        // is how a test module shared with a sibling file is declared).
        let declares_module = line
            .split_whitespace()
            .skip_while(|word| word.starts_with("pub"))
            .next()
            == Some("mod");
        if !declares_module || !line.trim_end().ends_with('{') {
            from = start + marker.len();
            continue;
        }
        let open = start + marker.len() + line.rfind('{').unwrap_or(0);
        let end = matching_brace(source, open).map_or(source.len(), |close| close + 1);
        for byte in &mut out[start..end] {
            if *byte != b'\n' {
                *byte = b' ';
            }
        }
        from = end;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The offset of the `}` closing the `{` at `open`, past braces inside
/// strings, character literals and line comments.
fn matching_brace(source: &str, open: usize) -> Option<usize> {
    let bytes = source.as_bytes();
    let mut depth = 0usize;
    let mut at = open;
    while at < bytes.len() {
        match bytes[at] {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(at);
                }
            }
            b'/' if bytes.get(at + 1) == Some(&b'/') => {
                at += source[at..].find('\n').unwrap_or(source.len() - at);
                continue;
            }
            b'r' if matches!(bytes.get(at + 1), Some(b'"' | b'#'))
                && !bytes[at.saturating_sub(1)].is_ascii_alphanumeric() =>
            {
                let hashes = bytes[at + 1..].iter().take_while(|&&byte| byte == b'#').count();
                if bytes.get(at + 1 + hashes) == Some(&b'"') {
                    let closing = format!("\"{}", "#".repeat(hashes));
                    let body = at + 2 + hashes;
                    at = source[body..].find(&closing).map_or(source.len(), |end| body + end + closing.len());
                    continue;
                }
            }
            b'"' => {
                at += 1;
                while at < bytes.len() && bytes[at] != b'"' {
                    at += if bytes[at] == b'\\' { 2 } else { 1 };
                }
            }
            b'\'' => {
                // A character literal, not a lifetime: `'{'` or `'\''`.
                if bytes.get(at + 1) == Some(&b'\\') {
                    // Past the backslash and the character it escapes.
                    let body = (at + 3).min(source.len());
                    at = source[body..].find('\'').map_or(source.len(), |end| body + end + 1);
                    continue;
                }
                if bytes.get(at + 2) == Some(&b'\'') {
                    at += 3;
                    continue;
                }
            }
            _ => {}
        }
        at += 1;
    }
    None
}

/// Whether `relative` (a path under `src/app`) is held to the rule: every
/// file but the style module, the theme registry, and the scanner itself.
fn gated(relative: &str) -> bool {
    !(relative == "ui_kit/style.rs"
        || relative.starts_with("ui_kit/themes/")
        || relative == "ui_kit/palette_gate.rs")
}

#[test]
fn colours_and_theme_branches_live_in_the_style_module() {
    let app = Path::new(env!("CARGO_MANIFEST_DIR")).join("src").join("app");
    let mut offences = Vec::new();
    for entry in walkdir::WalkDir::new(&app).into_iter().filter_map(Result::ok) {
        let path = entry.path();
        if path.extension().is_none_or(|ext| ext != "rs") {
            continue;
        }
        let relative = path.strip_prefix(&app).unwrap().to_string_lossy().replace('\\', "/");
        if !gated(&relative)
            || relative.ends_with("tests.rs")
            || relative.contains("tests/")
            || ALLOWED_FOLDERS.iter().any(|(folder, _)| relative.starts_with(folder))
        {
            continue;
        }
        let source = std::fs::read_to_string(path).unwrap().replace("\r\n", "\n");
        let lines: Vec<&str> = source.split('\n').collect();
        for line in offending_lines(&source) {
            offences.push(format!("{relative}:{line}: {}", lines[line - 1].trim()));
        }
    }
    assert!(
        offences.is_empty(),
        "Colours belong in ui_kit/style.rs as named accessors. Name these there, \
         or mark a colour that must not follow the theme with `// fixed: <reason>`:\n{}",
        offences.join("\n")
    );
}

#[test]
fn the_scan_finds_inline_colours_and_respects_fixed_marks() {
    let source = "\
let a = Color32::from_rgb(1, 2, 3);
let b = Color32::from_rgba_unmultiplied(
    255, 214, 0, 38,
);
let c = Color32::DARK_RED;
let d = if is_dark_mode() { a } else { b };
let e = Color32::from_rgb(r, g, b);
let f = Color32::from_gray(value.max(3));
let g = Color32::WHITE;
let h = Color32::from_white_alpha(9); // fixed: over an image
// fixed: over an image
let i = Color32::from_black_alpha(9);
let j = ui.visuals().dark_mode;
let k = Color32::from_rgb(0xEB, 0x47, 0x47);
#[cfg(test)]
mod fixture;
let l = if is_dark_mode() { a } else { b };
#[cfg(test)]
mod tests {
    let m = Color32::from_rgb(1, 2, 3);
    let s = \"}\";
}
let n = Color32::PURPLE;
const O: Color32 = Color32::from_rgba_unmultiplied_const(255, 0, 0, 40);
let p = Color32::from_rgb_additive(1, 2, 3);
let q = Color32::from_additive_luminance(9);
";
    // Code after the test module is scanned too: a test module that ends
    // the scan hid it.
    assert_eq!(offending_lines(source), vec![1, 2, 5, 6, 13, 14, 17, 23, 24, 25, 26]);
}

/// The rest of `ui_kit` is held to the rule too: only the style module and
/// the theme registry may write colours.
#[test]
fn only_the_style_module_and_registry_are_exempt() {
    assert!(gated("ui_kit/slider.rs"));
    assert!(gated("ui_kit/button_icons.rs"));
    assert!(gated("shell/frame.rs"));
    assert!(!gated("ui_kit/style.rs"));
    assert!(!gated("ui_kit/themes/table.rs"));
}

/// A test module declared with a visibility, as a module shared with a
/// sibling file is, is still test code; the plain-`mod` rule alone missed it
/// and flagged its assertions' colours as product colours.
#[test]
fn a_visible_test_module_is_still_skipped() {
    let source = "fn a() {}\n#[cfg(test)]\npub(super) mod tests {\n    fn b() { Color32::RED }\n}\nfn c() {}\n";
    let stripped = without_inline_test_modules(source);
    assert!(!stripped.contains("Color32"), "{stripped}");
    assert!(stripped.contains("fn c()"), "product code after the module is still scanned");
    assert_eq!(stripped.lines().count(), source.lines().count());
}
