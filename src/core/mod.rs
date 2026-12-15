//! The application's model, free of any UI: the games, tag sources and their
//! catalogs, value formatting, storage locations, bundled files and helper processes.
//! Nothing here may depend on egui or on `crate::app`; the tests below
//! enforce that.

pub(crate) mod app_shortcut;
pub(crate) mod artifacts;
pub(crate) mod bundled;
pub(crate) mod color;
pub(crate) mod created_tags;
pub(crate) mod document;
pub(crate) mod dxbc;
pub(crate) mod font_package;
pub(crate) mod format;
pub(crate) mod fs_atomic;
pub(crate) mod folder_merge;
pub(crate) mod fs_probe;
pub(crate) mod game;
pub(crate) mod game_cache;
pub(crate) mod group_definitions;
pub(crate) mod group_hierarchy;
pub(crate) mod h2_font;
pub(crate) mod hlsl;
pub(crate) mod index_targets;
pub(crate) mod keyword_catalog;
pub(crate) mod keywords;
pub(crate) mod kit_import;
pub(crate) mod new_tag_defaults;
pub(crate) mod process;
pub(crate) mod recovery;
pub(crate) mod reference_groups;
pub(crate) mod script_paths;
pub(crate) mod script_tags;
pub(crate) mod shader_interface;
pub(crate) mod shader_translate;
pub(crate) mod source;
pub(crate) mod storage;
pub(crate) mod tag_key;
pub(crate) mod tag_path;
pub(crate) mod tag_path_completion;
#[cfg(test)]
pub(crate) mod test_kits;
pub(crate) mod tool_commands;

#[cfg(test)]
mod tests {
    use std::path::Path;

    // `core` must not depend on the UI: no egui or eframe, and nothing from
    // `crate::app` or `crate::window_state`, whether named directly or reached
    // by climbing out of `core` with `super::`.

    /// The UI's crates, each with the names it goes by: egui's family
    /// (`egui_extras`, `egui_tiles`, `egui_glow`, ...) is matched by prefix.
    const UI_CRATES: [&str; 7] = ["egui", "eframe", "epaint", "emath", "ecolor", "rfd", "winit"];

    /// Forbidden paths in a file `depth` modules below the crate root
    /// (`core/mod.rs` is 1, `core/source/mod.rs` is 2), with comments and
    /// string literals ignored.
    fn layering_problems(label: &str, depth: usize, text: &str) -> Vec<String> {
        let code = without_comments(text);
        // `crate :: app` is `crate::app`.
        let code = code.split("::").map(str::trim).collect::<Vec<_>>().join("::");
        let identifiers: Vec<&str> = code
            .split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .filter(|word| !word.is_empty())
            .collect();
        let mut problems = Vec::new();
        for ui_crate in UI_CRATES {
            let family = format!("{ui_crate}_");
            let found = identifiers.iter().find(|word| {
                **word == ui_crate || (ui_crate == "egui" && word.starts_with(&family))
            });
            if let Some(found) = found {
                problems.push(format!("{label} uses `{found}`"));
            }
        }
        for module in ["app", "window_state"] {
            if crate_paths(&code).contains(&module) {
                problems.push(format!("{label} uses `crate::{module}`"));
            }
        }
        let climb_out = "super::".repeat(depth);
        if code.contains(&climb_out) {
            problems.push(format!("{label} climbs out of `core` with `{climb_out}`"));
        }
        problems
    }

    /// The first segment of every path from `crate::`, grouped imports
    /// (`crate::{app::x, core::y}`) included.
    fn crate_paths(code: &str) -> Vec<&str> {
        let head = |text: &str| -> usize {
            text.find(|c: char| !(c.is_alphanumeric() || c == '_')).unwrap_or(text.len())
        };
        let mut heads = Vec::new();
        let mut rest = code;
        while let Some(at) = rest.find("crate::") {
            let before = rest[..at].chars().next_back();
            rest = &rest[at + "crate::".len()..];
            if before.is_some_and(|c| c.is_alphanumeric() || c == '_') {
                continue;
            }
            let Some(group) = rest.strip_prefix('{') else {
                heads.push(&rest[..head(rest)]);
                continue;
            };
            // The group's own segments, at its top level only.
            let mut depth = 0usize;
            let mut start = 0;
            for (index, c) in group.char_indices() {
                match c {
                    '{' => depth += 1,
                    '}' if depth == 0 => {
                        let part = group[start..index].trim_start();
                        heads.push(&part[..head(part)]);
                        break;
                    }
                    '}' => depth -= 1,
                    ',' if depth == 0 => {
                        let part = group[start..index].trim_start();
                        heads.push(&part[..head(part)]);
                        start = index + 1;
                    }
                    _ => {}
                }
            }
        }
        heads
    }

    /// `text` without its comments, and with every string and character
    /// literal emptied, so neither a `"/*"` nor a message naming a crate
    /// reads as code.
    fn without_comments(text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(c) = rest.chars().next() {
            let identifier_before = out.chars().next_back().is_some_and(|c| c.is_alphanumeric() || c == '_');
            if let Some(after) = rest.strip_prefix("//") {
                rest = after.find('\n').map_or("", |end| &after[end..]);
            } else if let Some(after) = rest.strip_prefix("/*") {
                rest = after.find("*/").map_or("", |end| &after[end + 2..]);
            } else if let Some(raw) = rest.strip_prefix('r').filter(|raw| !identifier_before && raw.trim_start_matches('#').starts_with('"')) {
                // `r"..."` and `r#"..."#`: no escapes, closed by the quote
                // and as many `#`.
                let hashes = raw.len() - raw.trim_start_matches('#').len();
                let close = format!("\"{}", "#".repeat(hashes));
                let body = &raw[hashes + 1..];
                rest = body.find(&close).map_or("", |end| &body[end + close.len()..]);
                out.push_str("\"\"");
            } else if let Some(body) = rest.strip_prefix('"') {
                let mut escaped = false;
                let end = body.char_indices().find(|&(_, c)| {
                    let closes = !escaped && c == '"';
                    escaped = !escaped && c == '\\';
                    closes
                });
                rest = end.map_or("", |(end, _)| &body[end + 1..]);
                out.push_str("\"\"");
            } else if let Some(body) = rest.strip_prefix('\'') {
                // A character literal, or else a lifetime, which stays.
                let mut chars = body.char_indices();
                let literal_end = match chars.next() {
                    // The escaped character may itself be a quote: `'\''`.
                    Some((_, '\\')) => body.get(2..).and_then(|after| after.find('\'')).map(|end| end + 3),
                    Some((_, _)) => chars.next().filter(|&(_, c)| c == '\'').map(|(end, _)| end + 1),
                    None => None,
                };
                match literal_end {
                    Some(end) => {
                        rest = &body[end..];
                        out.push_str("' '");
                    }
                    None => {
                        out.push('\'');
                        rest = body;
                    }
                }
            } else {
                out.push(c);
                rest = &rest[c.len_utf8()..];
            }
        }
        out
    }

    const TESTS_START: &str = "\nmod tests {";

    fn walk(dir: &Path, root: &Path, out: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(&path, root, out);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                let relative = path.strip_prefix(root).unwrap();
                let mut depth = relative.components().count();
                if path.file_name().is_some_and(|name| name == "mod.rs") {
                    depth -= 1;
                }
                let label = format!("src/{}", relative.to_string_lossy().replace('\\', "/"));
                let mut text = std::fs::read_to_string(&path).unwrap();
                // These tests name the forbidden paths to test the check itself.
                if path.ends_with("core/mod.rs") {
                    text.truncate(text.find(TESTS_START).expect("core/mod.rs tests"));
                }
                out.extend(layering_problems(&label, depth, &text));
            }
        }
    }

    #[test]
    fn core_does_not_depend_on_the_ui() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut problems = Vec::new();
        walk(&src.join("core"), &src, &mut problems);
        assert!(problems.is_empty(), "{problems:#?}");
    }

    #[test]
    fn the_layering_check_notices_a_dependency_on_the_ui() {
        assert_eq!(
            layering_problems("a.rs", 2, "use eframe::egui::Ui;"),
            ["a.rs uses `egui`", "a.rs uses `eframe`"]
        );
        assert_eq!(
            layering_problems("a.rs", 2, "fn f() { crate::app::thing() }"),
            ["a.rs uses `crate::app`"]
        );
        assert_eq!(
            layering_problems("a.rs", 2, "use super::super::app::Baboon;"),
            ["a.rs climbs out of `core` with `super::super::`"]
        );
        // Within `core`, in comments, or as part of a longer name, it is fine.
        assert!(layering_problems("a.rs", 2, "use super::format::x;").is_empty());
        assert!(layering_problems("a.rs", 2, "// see crate::app::Baboon\n/* egui */").is_empty());
        assert!(layering_problems("a.rs", 2, "let not_egui_x = crate::application;").is_empty());
    }

    #[test]
    fn the_layering_check_sees_grouped_and_spaced_imports() {
        assert_eq!(
            layering_problems("a.rs", 2, "use crate::{core::x, app::shell::Y};"),
            ["a.rs uses `crate::app`"]
        );
        assert_eq!(layering_problems("a.rs", 2, "use crate :: window_state :: S;"), ["a.rs uses `crate::window_state`"]);
        assert!(layering_problems("a.rs", 2, "use crate::{core::{app_shortcut, x}};").is_empty());
    }

    #[test]
    fn the_layering_check_sees_egui_s_sibling_crates() {
        assert_eq!(layering_problems("a.rs", 2, "use egui_extras::TableBuilder;"), ["a.rs uses `egui_extras`"]);
        assert_eq!(layering_problems("a.rs", 2, "fn f() { rfd::FileDialog::new(); }"), ["a.rs uses `rfd`"]);
    }

    #[test]
    fn a_string_holding_a_comment_opener_hides_no_code() {
        assert_eq!(
            layering_problems("a.rs", 2, "let at = rest.find(\"/*\"); crate::app::x();"),
            ["a.rs uses `crate::app`"]
        );
        assert_eq!(
            layering_problems("a.rs", 2, "let at = rest.find(r#\"/*\"#); let c = '\"'; let q = '\\''; crate::app::x();"),
            ["a.rs uses `crate::app`"]
        );
        assert!(layering_problems("a.rs", 2, "let message = \"egui is the UI\";").is_empty());
        assert!(layering_problems("a.rs", 2, "fn f<'a>(x: &'a str) {}").is_empty());
    }
}
