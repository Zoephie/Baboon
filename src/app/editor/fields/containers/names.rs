//! Explanation rows and the name helpers that title containers and hide schema markers.

use super::*;

pub(in crate::app) fn draw_foundation_explanation_row(
    ui: &mut Ui,
    name: &str,
    body: Option<&str>,
    // The header draws the same at every depth; callers still pass theirs.
    _depth: usize,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    open_override: Option<bool>,
) {
    // `name` is the explanation's title (often a section header like
    // "$$$ WEAPON $$$", sometimes empty); `body` is its text, read straight
    // from the loaded layout (the schema `definition`), with a hardcoded
    // fallback for the few explanations whose text isn't in the definition.
    //
    // Section titles use an underline; explanations add a subtly tinted,
    // wrapped body beneath the same collapsible heading.
    let title = clean_field_name(name);
    let body = body.or_else(|| known_explanation_text(name)).unwrap_or_default();
    let has_body = !body.trim().is_empty();
    if title.is_empty() && !has_body {
        return;
    }
    let header = if title.is_empty() {
        "(explanation)".to_owned()
    } else {
        title
    };
    draw_foundation_collapsing_header(
            ui,
            &header,
            ("foundation_explanation", id_salt),
            HeaderStyle {
                default_open: true,
                open_override,
                bar_fill: foundation_section_bar(),
                find_kind: FindTargetKind::Documentation,
                collapsible: has_body,
                leading_icon: has_body.then_some(ButtonIcon::Doc),
            },
            |ui| {
                if has_body {
                    Frame::NONE
                        .fill(foundation_documentation_bg())
                        .inner_margin(egui::Margin::same(20))
                        .show(ui, |ui| {
                            // The box spans the full parent width (Foundation's
                            // border is Width=Auto in a stretch StackPanel).
                            ui.set_min_width(ui.available_width());
                            // Wrap to the current pane width while retaining the
                            // definition's explicit line breaks and Find highlights.
                            // egui caches this layout until its text/style/width changes.
                            let galley = findable_wrapped_galley(
                                ui,
                                body.trim_end(),
                                FontId::monospace(12.0),
                                text_dark(),
                                FindTargetKind::Documentation,
                            );
                            ui.add(egui::Label::new(galley));
                        });
                }
            },
        );
}

pub(in crate::app::editor::fields) fn draw_injected_explanation_row(
    ui: &mut Ui,
    title: &str,
    body: &str,
    depth: usize,
    path_prefix: &str,
    entry_index: usize,
    edit: &FieldEditContext<'_>,
) {
    let path = documentation_path(path_prefix, entry_index);
    if !edit.field_visible(&path) {
        return;
    }
    let scroll_here = edit.field_nav.is_some()
        && ui
            .data(|data| data.get_temp::<String>(field_jump_target_id(edit.tag_key)))
            .as_deref()
            == Some(path.as_str());
    if scroll_here {
        let target = egui::Rect::from_min_size(
            ui.cursor().min,
            Vec2::new(ui.available_width().max(1.0), 28.0),
        );
        ui.scroll_to_rect(target, Some(egui::Align::Center));
        ui.data_mut(|data| {
            data.remove::<String>(field_jump_target_id(edit.tag_key));
            if data.get_temp::<String>(jump_target_id(edit.tag_key)).as_deref() == Some(path.as_str()) {
                data.remove::<String>(jump_target_id(edit.tag_key));
            }
        });
        ui.ctx().request_repaint();
    }
    mark_find_render_cell(ui, edit.tag_key, &path);
    draw_foundation_explanation_row(
        ui,
        title,
        Some(body),
        depth,
        &path,
        edit.resolve_open(&path, true),
    );
}

/// The `screen flash` explanation, word for word as the definitions spell it
/// (unbalanced `+ A)` on the INVERT line included), for layouts that dropped the
/// explanation field.
const SCREEN_FLASH_EXPLANATION: &str = "There are seven screen flash types:\n\n\
    NONE: DST'= DST\n\
    LIGHTEN: DST'= DST(1 - A) + C\n\
    DARKEN: DST'= DST(1 - A) - C\n\
    MAX: DST'= MAX[DST(1 - C), (C - A)(1-DST)]\n\
    MIN: DST'= MIN[DST(1 - C), (C + A)(1-DST)]\n\
    TINT: DST'= DST(1 - C) + (A*PIN[2C - 1, 0, 1] + A)(1-DST)\n\
    INVERT: DST'= DST(1 - C) + A)\n\n\
    In the above equations C and A represent the color and alpha of the screen flash, \
    DST represents the color in the framebuffer before the screen flash is applied, \
    and DST' represents the color after the screen flash is applied.";

pub(in crate::app::editor::fields) fn known_explanation_text(name: &str) -> Option<&'static str> {
    (clean_field_key(name) == "screen flash").then_some(SCREEN_FLASH_EXPLANATION)
}

pub(in crate::app::editor::fields) fn visible_container_title(name: &str, path_prefix: &str) -> String {
    if is_internal_placeholder_name(name) {
        path_prefix
            .rsplit('/')
            .next()
            .map(strip_index_suffix)
            .filter(|parent| !parent.is_empty())
            .map(clean_field_name)
            .unwrap_or_else(|| "function".to_owned())
    } else {
        clean_field_name(name)
    }
}

pub(in crate::app) fn foundation_block_title(name: &str) -> String {
    display_field_name(name)
        .split_whitespace()
        .fold(String::new(), |mut title, word| {
            if !title.is_empty() {
                title.push(' ');
            }
            let mut chars = word.chars();
            if let Some(first) = chars.next() {
                title.extend(first.to_uppercase());
                title.push_str(chars.as_str());
            }
            title
        })
}

pub(in crate::app::editor::fields) fn inline_function_label(name: &str, path_prefix: &str) -> String {
    if is_internal_placeholder_name(name) {
        "function".to_owned()
    } else {
        visible_container_title(name, path_prefix)
    }
}

pub(super) fn is_internal_placeholder_name(name: &str) -> bool {
    matches!(
        internal_marker_key(name).as_str(),
        "dirty whore" | "whore function" | "hide group id" | "end hide group id"
    )
}

pub(in crate::app::editor::fields) fn is_internal_schema_marker_name(name: &str) -> bool {
    // Asked of every field row on every frame. The exact test parses the name
    // as a field path, which was a fifth of a frame's allocations; a name
    // that doesn't contain a marker's words at all can't be one.
    if !contains_marker_words(name) {
        return false;
    }
    matches!(
        internal_marker_key(name).as_str(),
        "hide group id" | "end hide group id" | "whore function"
    )
}

/// Whether `name` contains "hide group id" or "whore function", in any case
/// and with `_` for a space, without allocating.
pub(super) fn contains_marker_words(name: &str) -> bool {
    let name = name.as_bytes();
    [b"hide group id".as_slice(), b"whore function".as_slice()].iter().any(|words| {
        name.windows(words.len()).any(|window| {
            window.iter().zip(words.iter()).all(|(&have, &want)| {
                have.eq_ignore_ascii_case(&want) || (have == b'_' && want == b' ')
            })
        })
    })
}

pub(super) fn internal_marker_key(name: &str) -> String {
    clean_field_key(name).replace('_', " ")
}

pub(super) fn strip_index_suffix(segment: &str) -> &str {
    segment.split_once('[').map_or(segment, |(name, _)| name)
}
