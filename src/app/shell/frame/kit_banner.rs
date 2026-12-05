//! Kit banners and the editing-kit menu: the game banner header and tile, the
//! index progress bar, the editing-kit rows, and the terminal line styles.

use super::*;

pub(in crate::app) fn editing_kit_menu_shortcuts() -> impl Iterator<Item = EditingKitShortcut> {
    EDITING_KIT_SHORTCUTS.into_iter().rev()
}

pub(in crate::app) fn visible_builtin_editing_kit_shortcuts(
    validation: &EditingKitValidationCache,
) -> Vec<EditingKitShortcut> {
    editing_kit_menu_shortcuts()
        .filter(|shortcut| validation.builtin(*shortcut).layout().is_some())
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) enum EditingKitMenuEntry {
    // Boxed: a profile is hundreds of bytes (more on Windows), a built-in a few.
    Custom(Box<CustomEditingKitProfile>),
    BuiltIn(EditingKitShortcut),
}

pub(in crate::app) fn visible_editing_kit_menu_entries(
    profiles: &[CustomEditingKitProfile],
    validation: &EditingKitValidationCache,
) -> Vec<EditingKitMenuEntry> {
    profiles
        .iter()
        .cloned()
        .map(|profile| EditingKitMenuEntry::Custom(Box::new(profile)))
        .chain(
            visible_builtin_editing_kit_shortcuts(validation)
                .into_iter()
                .map(EditingKitMenuEntry::BuiltIn),
        )
        .collect()
}

pub(in crate::app) const EDITING_KIT_MENU_MIN_WIDTH: f32 = 240.0;
const EDITING_KIT_MENU_ICON_SIZE: f32 = 24.0;
const EDITING_KIT_MENU_HORIZONTAL_PADDING: f32 = 8.0;
const EDITING_KIT_MENU_ICON_GAP: f32 = 8.0;

#[derive(Clone, Copy, Debug)]
struct EditingKitMenuRowLayout {
    label_rect: egui::Rect,
    icon_rect: egui::Rect,
}

fn editing_kit_menu_row_layout(row_rect: egui::Rect) -> EditingKitMenuRowLayout {
    let content = row_rect.shrink2(Vec2::new(EDITING_KIT_MENU_HORIZONTAL_PADDING, 2.0));
    let icon_rect = egui::Rect::from_center_size(
        egui::pos2(
            content.left() + EDITING_KIT_MENU_ICON_SIZE * 0.5,
            content.center().y,
        ),
        Vec2::splat(EDITING_KIT_MENU_ICON_SIZE),
    );
    let label_rect = egui::Rect::from_min_max(
        egui::pos2(icon_rect.right() + EDITING_KIT_MENU_ICON_GAP, content.min.y),
        content.max,
    );
    EditingKitMenuRowLayout {
        label_rect,
        icon_rect,
    }
}

pub(in crate::app) fn editing_kit_title_text(
    ui: &Ui,
    name: &str,
    read_only: bool,
    size: f32,
    bold: bool,
) -> egui::WidgetText {
    editing_kit_title_text_with_style(ui.style(), name, read_only, size, bold)
}

pub(in crate::app) fn editing_kit_title_text_with_style(
    style: &egui::Style,
    name: &str,
    read_only: bool,
    size: f32,
    bold: bool,
) -> egui::WidgetText {
    let mut job = egui::text::LayoutJob::default();
    let mut title = RichText::new(name).size(size).color(text_dark());
    if bold {
        title = title.strong();
    }
    title.append_to(
        &mut job,
        style,
        egui::FontSelection::Default,
        egui::Align::Center,
    );
    if read_only {
        RichText::new(" (read-only)")
            .size(size)
            .color(text_dark().gamma_multiply(0.5))
            .append_to(
                &mut job,
                style,
                egui::FontSelection::Default,
                egui::Align::Center,
            );
    }
    job.into()
}

pub(in crate::app) fn editing_kit_menu_row_with_read_only(
    ui: &mut Ui,
    label: &str,
    fallback: &str,
    texture: Option<&egui::TextureHandle>,
    default_project_icon: bool,
    enabled: bool,
    read_only: bool,
) -> egui::Response {
    let row_height = ui
        .spacing()
        .interact_size
        .y
        .max(EDITING_KIT_MENU_ICON_SIZE + 4.0);
    let response = ui.add_enabled(
        enabled,
        egui::Button::new("").min_size(Vec2::new(EDITING_KIT_MENU_MIN_WIDTH, row_height)),
    );
    // `add_enabled` disables only the button, not `ui`, so the row's own
    // `enabled` is what the accessibility tree and the paint below must read.
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));
    let layout = editing_kit_menu_row_layout(response.rect);
    // A kit that fails validation is muted like the read-only suffix, so it
    // does not look exactly like a row that can be picked.
    let text_color = if enabled { text_dark() } else { text_dark().gamma_multiply(0.5) };
    let icon_tint = if enabled { Color32::WHITE } else { Color32::WHITE.gamma_multiply(0.5) };
    let title = editing_kit_title_text(
        ui,
        label,
        read_only,
        TextStyle::Button.resolve(ui.style()).size,
        false,
    )
    .into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        TextStyle::Button,
    );
    let title_position = layout.label_rect.left_center() - Vec2::new(0.0, title.size().y * 0.5);
    let label_painter = ui.painter().with_clip_rect(layout.label_rect);
    // The title's sections carry their own colours, which a plain galley
    // paint keeps; a disabled row overrides them all.
    if enabled {
        label_painter.galley(title_position, title, text_color);
    } else {
        label_painter.galley_with_override_text_color(title_position, title, text_color);
    }
    if let Some(texture) = texture {
        ui.painter().image(
            texture.id(),
            layout.icon_rect,
            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
            icon_tint,
        );
    } else if default_project_icon {
        paint_button_icon_at(ui, ButtonIcon::FolderOpen, layout.icon_rect, text_color);
    } else {
        ui.painter().with_clip_rect(layout.icon_rect).text(
            layout.icon_rect.center(),
            egui::Align2::CENTER_CENTER,
            fallback,
            egui::FontId::proportional(8.0),
            text_color,
        );
    }
    response
}

pub(in crate::app) fn terminal_line_color(severity: TerminalLineSeverity) -> Color32 {
    match severity {
        TerminalLineSeverity::Normal | TerminalLineSeverity::Summary => {
            terminal_text()
        }
        TerminalLineSeverity::Warning => terminal_warning_text(),
        TerminalLineSeverity::Error => terminal_error_text(),
        TerminalLineSeverity::Success => terminal_success_text(),
    }
}

pub(in crate::app) fn terminal_line_is_strong(severity: TerminalLineSeverity) -> bool {
    matches!(
        severity,
        TerminalLineSeverity::Error | TerminalLineSeverity::Summary
    )
}

pub(in crate::app) fn draw_index_progress_bar(ui: &mut Ui, width: f32, fraction: Option<f32>, text: &str) {
    let size = egui::vec2(width, 18.0);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let radius = 6.0;
    let bg = progress_track();
    let fill = progress_fill();
    ui.painter().rect_filled(rect, radius, bg);
    if let Some(fraction) = fraction {
        let fill_width = rect.width() * fraction.clamp(0.0, 1.0);
        if fill_width > 0.0 {
            let fill_rect = egui::Rect::from_min_max(
                rect.left_top(),
                egui::pos2(rect.left() + fill_width, rect.bottom()),
            );
            ui.painter().rect_filled(fill_rect, radius, fill);
        }
    }
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        text,
        egui::TextStyle::Small.resolve(ui.style()),
        text_dark(),
    );
}

/// The kit's game card: emblem, game name, and source path.
///
/// Fills the sidebar width with a fixed-height banner. Source paths wrap to
/// at most three lines. Break opportunities after path separators keep Windows
/// paths readable without changing the text the user sees.
/// `texture` is the banner [`Baboon::workspace_banner_texture`] resolved for
/// this game and profile; resolving it can load it, so it is done before the
/// draw. `read_only` is the kit's own answer from
/// [`Model::editing_kit_is_read_only`], the rule saving obeys, so the banner
/// can never say read-only while a save goes through, or the reverse.
pub(in crate::app) fn draw_game_banner_header(
    ui: &mut Ui,
    model: &Model,
    texture: Option<&egui::TextureHandle>,
    game: GameId,
    path_label: &str,
    profile_id: Option<&str>,
    read_only: bool,
) {
    // Borrowed when a profile names the kit, so only the fallback title is
    // formatted each frame.
    let title: std::borrow::Cow<'_, str> = profile_id
        .and_then(|id| {
            model.prefs
                .custom_editing_kit_profiles
                .iter()
                .find(|profile| profile.id == id)
                .map(|profile| std::borrow::Cow::Borrowed(profile.name.as_str()))
        })
        .unwrap_or_else(|| {
            std::borrow::Cow::Owned(format!(
                "Tags - {} ({})",
                game.display_name(),
                game_platform_label(game)
            ))
        });
    draw_kit_banner_tile(ui, &title, path_label, texture, read_only);
}

/// Used by the kit browser and the live editing-kit form preview.
pub(in crate::app) fn draw_kit_banner_tile(
    ui: &mut Ui,
    title_label: &str,
    path_label: &str,
    texture: Option<&egui::TextureHandle>,
    read_only: bool,
) {
    const EMBLEM: f32 = 72.0;
    const MARGIN: f32 = 8.0;
    const GAP: f32 = 8.0;
    const TITLE_TOP: f32 = 8.0;
    let card_width = ui.available_width();
    let text_width = (card_width - MARGIN * 2.0 - EMBLEM - GAP).max(1.0);
    let title = editing_kit_title_text(ui, title_label, read_only, 14.0, true).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        text_width,
        TextStyle::Body,
    );
    // Whole folders move between rows as the pane resizes, each row after
    // the first starting at a separator; only a folder wider than the row
    // breaks inside itself.
    let path_font = TextStyle::Small.resolve(ui.style());
    // Splitting re-measures every folder, and the card draws every frame for
    // each visible sidebar; the rows change only with the path, the width or
    // the font, so they are kept until one of those does.
    let rows_id = egui::Id::unique(("kit_banner_path_rows", path_label));
    let rows_key = (text_width.to_bits(), ui.ctx().pixels_per_point().to_bits(), path_font.clone());
    let cached = ui
        .data(|data| data.get_temp::<((u32, u32, FontId), String)>(rows_id))
        .filter(|(key, _)| *key == rows_key);
    let path_rows = match cached {
        Some((_, rows)) => rows,
        None => {
            let rows = ui.fonts_mut(|fonts| {
                path_rows_at_separators(path_label, text_width, |text| {
                    fonts.layout_no_wrap(text.to_owned(), path_font.clone(), Color32::WHITE).size().x
                })
            });
            ui.data_mut(|data| data.insert_temp(rows_id, (rows_key, rows.clone())));
            rows
        }
    };
    let mut path_job = egui::text::LayoutJob::default();
    RichText::new(path_rows).color(subtle_dark()).small().append_to(
        &mut path_job, ui.style(), egui::FontSelection::Style(TextStyle::Small), egui::Align::Min,
    );
    path_job.wrap.max_width = text_width;
    path_job.wrap.max_rows = 3;
    path_job.wrap.break_anywhere = true;
    let path = ui.fonts_mut(|fonts| fonts.layout_job(path_job));

    let card_height = MARGIN * 2.0 + EMBLEM;
    let (full, response) = ui.allocate_exact_size(Vec2::new(card_width, card_height), Sense::hover());
    // Formatted only while the tooltip shows, not every frame the card does.
    response.on_hover_ui(|ui| {
        ui.label(format!("{title_label}{}\n{path_label}", if read_only { " (read-only)" } else { "" }));
    });

    let painter = ui.painter_at(full);
    painter.rect_filled(full, 0.0, foundation_documentation_bg());
    if let Some(texture) = texture {
        painter.image(
            texture.id(),
            egui::Rect::from_min_size(full.min + Vec2::splat(MARGIN), Vec2::splat(EMBLEM)),
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    }
    let text_x = full.min.x + MARGIN + EMBLEM + GAP;
    let title_y = full.min.y + MARGIN + TITLE_TOP;
    let text_painter = painter.with_clip_rect(egui::Rect::from_min_max(
        egui::pos2(text_x, title_y), full.max - Vec2::splat(MARGIN),
    ).intersect(full));
    text_painter.galley(egui::pos2(text_x, title_y), title.clone(), text_dark());
    text_painter.galley(
        egui::pos2(text_x, title_y + title.size().y),
        path,
        subtle_dark(),
    );
}

/// `path` in rows no wider than `width`, as `measure` sizes text: each row
/// after the first starts at a `\` or `/`, so folder names stay whole.
pub(in crate::app) fn path_rows_at_separators(
    path: &str,
    width: f32,
    mut measure: impl FnMut(&str) -> f32,
) -> String {
    let mut segments = Vec::new();
    let mut start = 0;
    for (at, character) in path.char_indices() {
        if matches!(character, '\\' | '/') && at > start {
            segments.push(&path[start..at]);
            start = at;
        }
    }
    segments.push(&path[start..]);
    let mut rows = String::with_capacity(path.len() + 4);
    let mut row = String::new();
    for segment in segments {
        let joined = format!("{row}{segment}");
        if row.is_empty() || measure(&joined) <= width {
            row = joined;
        } else {
            rows.push_str(&row);
            rows.push('\n');
            segment.clone_into(&mut row);
        }
    }
    rows.push_str(&row);
    rows
}

pub(in crate::app) fn monitor_commands_for_game(game: Option<GameId>) -> &'static [&'static str] {
    game
        .map_or(&[], GameFacts::monitor_commands)
}
