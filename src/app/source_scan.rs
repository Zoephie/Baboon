//! Scans of Baboon's own source under `src/app`, for tests that check a rule
//! across the code, so that moving code between files cannot take it out of
//! their sight.

/// Whether an attribute line, at the start of a line, is a `cfg` that holds
/// only under test: `#[cfg(test)]`, or `#[cfg(all(test, …))]`. `any(…, test)`
/// also holds in a shipped build, and `not(test)` never holds under test.
fn is_test_cfg(line: &str) -> bool {
    let Some(inner) = line
        .trim_end()
        .strip_prefix("#[cfg(")
        .and_then(|rest| rest.strip_suffix(")]"))
    else {
        return false;
    };
    inner == "test"
        || inner
            .strip_prefix("all(")
            .and_then(|args| args.strip_suffix(')'))
            .is_some_and(|args| top_level_args(args).contains(&"test"))
}

/// The comma-separated arguments of a `cfg` predicate list, without
/// splitting inside nested parentheses.
fn top_level_args(args: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut start = 0;
    for (at, ch) in args.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                out.push(args[start..at].trim());
                start = at + 1;
            }
            _ => {}
        }
    }
    out.push(args[start..].trim());
    out
}

/// Where the next top-level test-only `cfg` attribute line starts in `text`.
fn find_test_cfg(text: &str) -> Option<usize> {
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        if is_test_cfg(line) {
            return Some(at);
        }
        at += line.len();
    }
    None
}

/// `text` without its top-level test modules (`#[cfg(test)] mod … { … }`,
/// `#[cfg(all(test, …))] mod …;` and the like, through any further
/// attributes), and the `#[path]` targets of the out-of-line ones, which are
/// test files whatever they are named.
fn split_product_code(text: &str) -> (String, Vec<String>) {
    let mut out = String::new();
    let mut test_paths = Vec::new();
    let mut rest = text;
    while let Some(start) = find_test_cfg(rest) {
        let module = &rest[start..];
        // Past the attribute lines: the test cfg and any that follow it.
        let mut header_end = 0;
        let mut path = None;
        for line in module.split_inclusive('\n') {
            let attribute = line.trim();
            if !attribute.starts_with("#[") {
                break;
            }
            if let Some(target) = attribute
                .strip_prefix("#[path = \"")
                .and_then(|rest| rest.strip_suffix("\"]"))
            {
                path = Some(target.to_owned());
            }
            header_end += line.len();
        }
        let line_end = header_end + module[header_end..].find('\n').unwrap_or(module.len() - header_end);
        let declaration = &module[header_end..line_end];
        let after_visibility = match declaration.strip_prefix("pub") {
            Some(scoped) if scoped.starts_with('(') => {
                scoped.split_once(") ").map_or("", |(_, rest)| rest)
            }
            Some(public) => public.trim_start(),
            None => declaration,
        };
        if !after_visibility.starts_with("mod ") {
            out.push_str(&rest[..start + header_end]);
            rest = &module[header_end..];
            continue;
        }
        out.push_str(&rest[..start]);
        rest = if declaration.trim_end().ends_with('{') {
            // Through the module's closing brace, at the start of a line.
            match module.find("\n}\n") {
                Some(end) => &module[end + 3..],
                None => "",
            }
        } else {
            test_paths.extend(path);
            &module[line_end..]
        };
    }
    out.push_str(rest);
    (out, test_paths)
}

/// `text` without its top-level test modules.
fn product_code(text: &str) -> String {
    split_product_code(text).0
}

/// Every shipped source file under `src/app`, as `(path relative to src/app,
/// text)`: test files (`tests.rs`, `*_tests.rs`, anything under a `tests`
/// folder, and any file a test module brings in through `#[path]`) are left
/// out, and so are the inline test modules of the rest.
pub(crate) fn app_product_sources() -> Vec<(String, String)> {
    struct Scanned {
        path: std::path::PathBuf,
        rel: String,
        code: String,
    }
    fn walk(
        dir: &std::path::Path,
        root: &std::path::Path,
        out: &mut Vec<Scanned>,
        test_files: &mut std::collections::HashSet<std::path::PathBuf>,
    ) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if path.is_dir() {
                if name != "tests" {
                    walk(&path, root, out, test_files);
                }
            } else if name.ends_with(".rs") && name != "tests.rs" && !name.ends_with("_tests.rs") {
                let rel = path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
                let text = std::fs::read_to_string(&path).unwrap().replace("\r\n", "\n");
                let (code, test_paths) = split_product_code(&text);
                // A top-level `#[path]` is relative to the declaring file's folder.
                let folder = path.parent().unwrap_or(root);
                test_files.extend(test_paths.iter().map(|target| folder.join(target)));
                out.push(Scanned { path, rel, code });
            }
        }
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/app");
    let mut scanned = Vec::new();
    let mut test_files = std::collections::HashSet::new();
    walk(&root, &root, &mut scanned, &mut test_files);
    let mut out: Vec<(String, String)> = scanned
        .into_iter()
        .filter(|file| !test_files.contains(&file.path))
        .map(|file| (file.rel, file.code))
        .collect();
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Inline test modules are cut, whatever their visibility; product code
    /// under a `#[cfg(test)]` that is not a module is kept.
    #[test]
    fn product_code_cuts_inline_test_modules_only() {
        let text = "fn a() {}\n\
                    #[cfg(test)]\nmod tests {\n    fn t() {}\n}\n\
                    #[cfg(test)]\npub(in crate::app) mod probe_tests {\n    fn p() {}\n}\n\
                    #[cfg(test)]\nmod file_tests;\n\
                    #[cfg(test)]\nfn helper() {}\n\
                    fn b() {}\n";
        assert_eq!(
            product_code(text),
            "fn a() {}\n\n#[cfg(test)]\nfn helper() {}\nfn b() {}\n"
        );
    }

    /// A module that only builds under test is a test module whatever its
    /// cfg spells, and the file a test module names through `#[path]` is a
    /// test file. A cfg that also holds in a shipped build keeps its module.
    #[test]
    fn test_only_cfg_shapes_and_path_targets_are_cut_too() {
        let text = "fn a() {}\n\
                    #[cfg(all(test, any(target_os = \"macos\", windows)))]\nmod gl_tests {\n    fn g() {}\n}\n\
                    #[cfg(test)]\n#[path = \"hud_lookup_coverage.rs\"]\nmod hud_lookup_coverage;\n\
                    #[cfg(any(windows, test))]\nmod windows_only {\n}\n\
                    #[cfg(not(test))]\nmod shipped;\n\
                    fn b() {}\n";
        let (code, test_paths) = split_product_code(text);
        assert_eq!(
            code,
            "fn a() {}\n\n#[cfg(any(windows, test))]\nmod windows_only {\n}\n#[cfg(not(test))]\nmod shipped;\nfn b() {}\n"
        );
        assert_eq!(test_paths, vec!["hud_lookup_coverage.rs".to_owned()]);
    }

    /// Helper programs Baboon runs out of sight must go through
    /// `background_command`, or a release build (a GUI-subsystem program)
    /// flashes a console window for each one on Windows. `git` and `taskkill`
    /// were launched with a bare `Command::new`. The flag cannot be observed
    /// off Windows, so this checks the launches themselves.
    #[test]
    fn helper_programs_launch_through_background_command() {
        let mut bare = Vec::new();
        let mut routed = 0;
        for (file, text) in crate::app::source_scan::app_product_sources() {
            // Test code launches git to build fixtures; `app_product_sources`
            // has already cut it, and cutting again at the first `#[cfg(test)]`
            // anywhere would hide the product code after it.
            let shipped = text.as_str();
            for program in ["git", "taskkill", "powershell.exe", "cmd"] {
                for call in ["Command::new", "process::Command::new"] {
                    if shipped.contains(&format!("{call}(\"{program}\")")) {
                        bare.push(format!("{file}: {program}"));
                    }
                }
                routed += shipped.matches(&format!("background_command(\"{program}\")")).count();
            }
        }
        assert!(bare.is_empty(), "launched without CREATE_NO_WINDOW: {bare:?}");
        // Git calls now share one launcher each in Compare and Git Review, so
        // there are few launches; still, none at all means a blind scan.
        assert!(routed >= 6, "only {routed} launches found; the scan is not looking");
    }
}
