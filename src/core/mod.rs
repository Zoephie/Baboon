//! The application's model, free of any UI: the games, tag sources and their
//! catalogs, value formatting, storage locations, bundled files and helper processes.
//! Nothing here may depend on egui or on `crate::app`; the tests below
//! enforce that.

pub(crate) mod app_shortcut;
pub(crate) mod bundled;
pub(crate) mod created_tags;
pub(crate) mod document;
pub(crate) mod format;
pub(crate) mod folder_merge;
pub(crate) mod game;
pub(crate) mod group_definitions;
pub(crate) mod group_hierarchy;
pub(crate) mod ce_pixel_shader;
pub(crate) mod h2_pixel_shader;
pub(crate) mod hlsl;
pub(crate) mod index_targets;
pub(crate) mod keyword_catalog;
pub(crate) mod keywords;
pub(crate) mod kit_import;
pub(crate) mod process;
pub(crate) mod recovery;
pub(crate) mod reference_groups;
pub(crate) mod script_paths;
pub(crate) mod script_tags;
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

    /// Forbidden paths in a file `depth` modules below the crate root
    /// (`core/mod.rs` is 1, `core/source/mod.rs` is 2), with comments ignored.
    fn layering_problems(label: &str, depth: usize, text: &str) -> Vec<String> {
        let code = without_comments(text);
        let mut problems = Vec::new();
        for word in ["egui", "eframe", "crate::app", "crate::window_state"] {
            let mut rest = code.as_str();
            while let Some(at) = rest.find(word) {
                let before = rest[..at].chars().next_back();
                let after = rest[at + word.len()..].chars().next();
                let boundary = |c: Option<char>| !c.is_some_and(|c| c.is_alphanumeric() || c == '_');
                if boundary(before) && boundary(after) {
                    problems.push(format!("{label} uses `{word}`"));
                    break;
                }
                rest = &rest[at + word.len()..];
            }
        }
        let climb_out = "super::".repeat(depth);
        if code.contains(&climb_out) {
            problems.push(format!("{label} climbs out of `core` with `{climb_out}`"));
        }
        problems
    }

    fn without_comments(text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while !rest.is_empty() {
            if let Some(after) = rest.strip_prefix("//") {
                rest = after.find('\n').map_or("", |end| &after[end..]);
            } else if let Some(after) = rest.strip_prefix("/*") {
                rest = after.find("*/").map_or("", |end| &after[end + 2..]);
            } else {
                let c = rest.chars().next().unwrap();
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
}
