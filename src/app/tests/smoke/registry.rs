use super::*;

// ---------------------------------------------------------------------------
// Registry: a window without a case is noticed
// ---------------------------------------------------------------------------

/// The `Baboon` struct's fields and their types, read from `src/app/mod.rs`.
/// A field holding one feature's state (a `…Feature` struct) stands for that
/// struct's fields, named `field.inner`: they are where its windows live. Each
/// dialog the host can hold (an `impl Dialog`) is listed too, as
/// `dialog:Type`.
fn baboon_fields() -> Vec<(String, String)> {
    let source = include_root_str!("src/app/mod.rs");
    let sources = crate::app::source_scan::app_product_sources();
    let mut out = Vec::new();
    for (name, ty) in struct_fields(source, "pub struct Baboon {") {
        if ty.ends_with("Feature") {
            let header = format!("struct {ty} {{");
            let text = sources
                .iter()
                .find(|(_, text)| text.contains(&header))
                .map(|(_, text)| text.as_str())
                .unwrap_or_else(|| panic!("`{ty}` is defined under src/app"));
            out.extend(
                struct_fields(text, &header)
                    .into_iter()
                    .map(|(inner, inner_ty)| (format!("{name}.{inner}"), inner_ty)),
            );
        } else {
            out.push((name, ty));
        }
    }
    // The dialog host's windows are not fields: each `impl Dialog` is one,
    // named `dialog:Type`.
    for (_, text) in &sources {
        for rest in text.split("impl Dialog for ").skip(1) {
            let name: String = rest
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            out.push((format!("dialog:{name}"), "Dialog".to_owned()));
        }
    }
    out
}

/// The fields of the struct whose declaration starts with `header`.
fn struct_fields(source: &str, header: &str) -> Vec<(String, String)> {
    let body = source
        .split_once(header)
        .unwrap_or_else(|| panic!("no `{header}`"))
        .1;
    let body = &body[..body.find("\n}\n").expect("the struct ends")];
    body.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with("//") && !line.starts_with('#'))
        // A line this cannot read fails the check rather than being
        // skipped: a skipped field is a window the registry never sees.
        .map(|line| {
            struct_field(line)
                .unwrap_or_else(|| panic!("cannot read the field line `{line}` in `{header}`"))
        })
        .collect()
}

/// One struct field line's name and type, with any `pub` or `pub(…)` taken
/// off. `None` for a line that is not a whole field on one line.
fn struct_field(line: &str) -> Option<(String, String)> {
    let line = match line.strip_prefix("pub(") {
        Some(rest) => rest.split_once(") ")?.1,
        None => line.strip_prefix("pub ").unwrap_or(line),
    };
    let (name, ty) = line.split_once(':')?;
    let name = name.trim();
    let ty = ty.trim().trim_end_matches(',').trim();
    let named = name.starts_with(|c: char| c.is_ascii_lowercase() || c == '_')
        && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    (named && !ty.is_empty()).then(|| (name.to_owned(), ty.to_owned()))
}

/// Whether a field has the shape of window state: optional, a flag, or a
/// type named like a dialog's.
fn looks_like_a_window(ty: &str) -> bool {
    let leaf = ty.rsplit("::").next().unwrap_or(ty);
    ty.contains("Option<")
        || ty == "bool"
        || ["Dialog", "Prompt", "State", "Confirm", "Popup"]
            .iter()
            .any(|suffix| leaf.ends_with(suffix))
}

/// Whether `code` calls `egui::Window::new`, however it is imported, and not
/// merely a constructor whose name ends in `Window`, like `HelpWindow::new`.
fn opens_a_window(code: &str) -> bool {
    code.match_indices("Window::new(").any(|(at, _)| {
        !code[..at]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

/// Where in `code` each `egui::Window::new` is built without an explicit
/// `.id(..)` before its `.show(`, as line numbers.
fn windows_without_an_id(code: &str) -> Vec<usize> {
    code.match_indices("Window::new(")
        .filter(|(at, _)| {
            !code[..*at]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
        })
        .filter(|(at, _)| {
            let chain = &code[*at..];
            let end = chain.find(".show(").unwrap_or(chain.len());
            !chain[..end].contains(".id(")
        })
        .map(|(at, _)| code[..at].matches('\n').count() + 1)
        .collect()
}

/// Every egui window in product code names its own id. Without one its id
/// is made from its title, so a title holding changing text (a function's
/// name) made a new window each time, and two windows of one title shared
/// a size and place.
#[test]
fn every_egui_window_names_its_own_id() {
    assert_eq!(
        windows_without_an_id("egui::Window::new(\"A\")\n    .resizable(false)\n    .show(ctx, |ui| {});"),
        [1],
        "a window built without .id( is found"
    );
    assert!(windows_without_an_id("egui::Window::new(\"A\").id(id).show(ctx, |ui| {});").is_empty());
    let missing: Vec<String> = crate::app::source_scan::app_product_sources()
        .into_iter()
        .flat_map(|(file, text)| {
            windows_without_an_id(&text).into_iter().map(move |line| format!("src/app/{file}:{line}"))
        })
        .collect();
    assert!(missing.is_empty(), "egui windows without an explicit .id(..): {missing:?}");
}

/// Files under `src/app/` (relative, `/`-separated) whose product code
/// calls `egui::Window::new`.
fn window_sources() -> Vec<String> {
    crate::app::source_scan::app_product_sources()
        .into_iter()
        .filter(|(_, text)| opens_a_window(text))
        .map(|(file, _)| file)
        .collect()
}

/// Everything the registry is missing or names wrongly, given the struct's
/// fields and the files that open windows.
fn registry_problems(
    cases: &[Case],
    fields: &[(String, String)],
    sources: &[String],
) -> Vec<String> {
    let named_fields: HashSet<&str> = cases.iter().flat_map(|c| c.fields.iter().copied()).collect();
    let named_sources: HashSet<&str> =
        cases.iter().flat_map(|c| c.sources.iter().copied()).collect();
    let excused: HashSet<&str> = NOT_WINDOWS.iter().map(|(name, _)| *name).collect();
    let mut problems = Vec::new();
    for (name, ty) in fields {
        if looks_like_a_window(ty)
            && !named_fields.contains(name.as_str())
            && !excused.contains(name.as_str())
        {
            problems.push(format!(
                "`Baboon::{name}: {ty}` has no smoke case: add a row to `cases()` that opens \
             it, or list it in NOT_WINDOWS with the reason"
            ));
        }
    }
    let field_names: HashSet<&str> = fields.iter().map(|(name, _)| name.as_str()).collect();
    for name in named_fields.iter().chain(excused.iter()) {
        if !field_names.contains(name) {
            problems.push(format!("`{name}` is named by the registry but is not a Baboon field"));
        }
    }
    for source in sources {
        if !named_sources.contains(source.as_str()) {
            problems.push(format!(
                "src/app/{source} opens an egui::Window that no smoke case draws"
            ));
        }
    }
    for source in &named_sources {
        if !sources.iter().any(|s| s == source) {
            problems.push(format!("a case names src/app/{source}, which opens no window"));
        }
    }
    problems
}

#[test]
fn every_window_has_a_smoke_case() {
    let fields = baboon_fields();
    assert!(
        fields.len() > 50
            && fields
                .iter()
                .any(|(name, _)| name == "dialog:DeleteConfirm"),
        "the field scan found {} fields; it no longer reads the struct",
        fields.len()
    );
    let sources = window_sources();
    assert!(
        sources.iter().any(|s| s == "tag_ops/rename_tag_window.rs")
            && sources.iter().any(|s| s == "shell/settings.rs"),
        "the source scan found {sources:?}; it no longer finds windows"
    );
    let problems = registry_problems(&cases(), &fields, &sources);
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// The registry check can fail: a new dialog field, and a new file with a
/// window in it, are each reported when nothing names them.
#[test]
fn the_registry_check_notices_a_window_without_a_case() {
    let mut fields = baboon_fields();
    let mut sources = window_sources();
    assert!(registry_problems(&cases(), &fields, &sources).is_empty());
    fields.push(("smoke_dialog".to_owned(), "Option<SmokeDialog>".to_owned()));
    fields.push(("dialog:SmokeHosted".to_owned(), "Dialog".to_owned()));
    sources.push("shell/frame/dialogs/smoke.rs".to_owned());
    let problems = registry_problems(&cases(), &fields, &sources);
    assert!(problems.iter().any(|p| p.contains("Baboon::smoke_dialog")), "{problems:?}");
    assert!(problems.iter().any(|p| p.contains("dialog:SmokeHosted")), "{problems:?}");
    assert!(problems.iter().any(|p| p.contains("shell/frame/dialogs/smoke.rs")), "{problems:?}");
    assert_eq!(problems.len(), 3, "{problems:?}");
}

/// The registry's field reader takes every shape a window field can be
/// written in, and refuses rather than skips a line it cannot read: a
/// name with a digit, a plain `pub` field, a `pub(…)` one, and a type
/// wrapped onto the next line.
#[test]
fn the_registry_reads_every_field_shape_and_refuses_the_rest() {
    let source = "struct Smoke {\n    /// A doc line.\n    h2_import: Option<H2Import>,\n    pub plain_dialog: PlainDialog,\n    pub(in crate::app) scoped: bool,\n    #[allow(dead_code)]\n    last: Option<X>\n}\n";
    assert_eq!(
        struct_fields(source, "struct Smoke {"),
        [
            ("h2_import".to_owned(), "Option<H2Import>".to_owned()),
            ("plain_dialog".to_owned(), "PlainDialog".to_owned()),
            ("scoped".to_owned(), "bool".to_owned()),
            ("last".to_owned(), "Option<X>".to_owned()),
        ]
    );
    assert_eq!(struct_field("wrapped:"), None);
    let wrapped = "struct Wrapped {\n    wrapped:\n        Option<X>,\n}\n";
    assert!(
        std::panic::catch_unwind(|| struct_fields(wrapped, "struct Wrapped {")).is_err(),
        "a field wrapped onto the next line was skipped"
    );
}
