//! The Theme Editor: every token of the theme in use, grouped as the token
//! table groups them, each with its colour, where the colour comes from and a
//! reset. Edits are drawn live; Cancel puts back what was drawn when the
//! editor opened. Its Theme menu chooses another theme to use and edit, as
//! Settings' does, asking first when there are edits to lose. The eye in its
//! header shows the gallery (`theme_gallery`) beside the rows, widening the
//! window to fit it. Save writes a theme file back; Save As writes a new theme
//! that extends the one edited and holds only what changed. The draft and its
//! files are `ui_kit::themes::draft`.

use super::*;
use crate::app::editor::{MaterialColorPopup, draw_color_picker_editor};
use crate::app::prefs::ColorPaletteSwatch;
use crate::app::ui_kit::themes::draft::{RowState, SaveError, ThemeDraft};
use crate::app::ui_kit::themes::library::ThemeEntry;
use crate::app::ui_kit::themes::{self, Token, state::with_state};

/// A colour being picked for one row, and what the row held before, for the
/// picker's Cancel.
struct Picking {
    token: Token,
    popup: MaterialColorPopup,
    held: Option<String>,
}

/// What the editor's body keeps between frames, beside the draft it edits.
#[derive(Default)]
struct EditorBody {
    search: String,
    picking: Option<Picking>,
    swatches: Vec<Option<ColorPaletteSwatch>>,
    /// The name typed for Save As, while it is being asked.
    save_as: Option<String>,
    /// Save found the file changed on disk, and asks before overwriting.
    confirm_overwrite: bool,
    /// The last save's outcome, or why it failed.
    message: Option<String>,
    /// The contrast warnings, and the colours they were worked out for: they
    /// change only when an edit does, not every frame the window draws.
    warnings: Option<(themes::ThemeColors, Vec<themes::contrast::Warning>)>,
}

/// The contrast warnings for `colors`, from `cache`, worked out again only
/// when they differ from the last colours asked about.
fn cached_warnings<'a>(
    cache: &'a mut Option<(themes::ThemeColors, Vec<themes::contrast::Warning>)>,
    colors: &themes::ThemeColors,
) -> &'a [themes::contrast::Warning] {
    if cache.as_ref().is_none_or(|(seen, _)| seen != colors) {
        *cache = Some((colors.clone(), themes::contrast::warnings(colors)));
    }
    cache.as_ref().map_or(&[], |(_, warnings)| warnings.as_slice())
}

/// The Theme Editor window.
pub(in crate::app) struct ThemeEditorWindow {
    /// The draft, or why the theme in use cannot be edited.
    draft: Result<ThemeDraft, String>,
    body: EditorBody,
    /// A theme chosen from the Theme menu while there are edits, until
    /// switching to it is confirmed.
    switching: Option<ThemeEntry>,
    /// The Theme menu is previewing the theme under its pointer.
    previewing: bool,
    /// The gallery beside the rows, and whether it is shown.
    gallery: super::ThemeGallery,
    show_gallery: bool,
    /// The window's content width last frame, and how much of it the
    /// gallery took from the rows (its width, frame and gap).
    width: f32,
    gallery_width: f32,
    /// A width to hold the window's content at, and for how many more
    /// frames, after the gallery is shown or hidden.
    resizing: Option<(f32, u8)>,
    /// The rows' width when the gallery was shown, until the window has been
    /// widened by all the gallery takes.
    rows_width: Option<f32>,
    /// The theme the preferences had chosen when last looked at, to notice
    /// one chosen outside the editor.
    applied_seen: Option<String>,
}

/// The gallery's width when first shown.
const GALLERY_WIDTH: f32 = 440.0;

impl ThemeEditorWindow {
    /// An editor on the theme in use.
    pub(in crate::app) fn for_active_theme() -> Self {
        let applied_seen = with_state(|state| state.applied_id().map(str::to_owned));
        let draft = with_state(|state| {
            let id = state
                .applied_id()
                .unwrap_or(themes::BuiltIn::Light.id())
                .to_owned();
            ThemeDraft::open(state.current_library().clone(), &id, themes::installed())
        })
        .map_err(|report| format!("The theme in use cannot be edited: {report}"));
        Self {
            draft,
            body: EditorBody::default(),
            switching: None,
            previewing: false,
            gallery: super::ThemeGallery::default(),
            show_gallery: false,
            width: 0.0,
            gallery_width: GALLERY_WIDTH,
            resizing: None,
            rows_width: None,
            applied_seen,
        }
    }

    /// Chooses `entry` as the theme in use and edits it in place of the
    /// draft, whose edits are dropped.
    fn switch_to(&mut self, cx: &Ctx, entry: ThemeEntry) {
        self.edit_theme(&entry);
        cx.set_status(Status::info(format!("Switched to the theme {}", entry.name)));
        cx.edit_prefs(move |prefs| super::settings::choose_theme(prefs, &entry));
    }

    /// Edits `entry` in place of the draft, whose edits are dropped, and
    /// draws it now rather than after the preferences apply it.
    fn edit_theme(&mut self, entry: &ThemeEntry) {
        let draft = with_state(|state| {
            ThemeDraft::open(
                state.current_library().clone(),
                &entry.id,
                themes::installed(),
            )
        })
        .map(ThemeDraft::chosen)
        .map_err(|report| format!("{} cannot be edited: {report}", entry.name));
        // Drawn now, before the preferences apply it on a later frame.
        if let Ok(draft) = &draft {
            themes::install(draft.colors());
        }
        self.draft = draft;
        self.body.picking = None;
        self.body.save_as = None;
        self.body.confirm_overwrite = false;
        self.body.message = None;
        self.switching = None;
    }
}

/// The Theme menu: every theme that can be applied, the one edited chosen.
/// Returns the theme picked, and sets `hovered` to the one under the pointer.
fn draw_theme_menu(
    ui: &mut Ui,
    entries: &[ThemeEntry],
    editing: Option<&str>,
    hovered: &mut Option<String>,
) -> Option<ThemeEntry> {
    let mut picked = None;
    ui.horizontal(|ui| {
        ui.label("Theme");
        let selected = editing.map_or_else(
            || "None".to_owned(),
            |id| super::settings::theme_label_of(entries, id),
        );
        crate::app::ui_kit::ValueComboBox::from_id_salt("theme_editor_theme")
            .width(240.0)
            .selected_text(selected)
            .show_ui(ui, |ui| {
                for entry in entries {
                    ui.add_enabled_ui(!entry.broken, |ui| {
                        let chosen = editing == Some(entry.id.as_str());
                        let response =
                            ui.selectable_label(chosen, super::settings::theme_label(entry));
                        if response.hovered() {
                            *hovered = Some(entry.id.clone());
                        }
                        if response.clicked() && !chosen {
                            picked = Some(entry.clone());
                        }
                    });
                }
            });
    });
    picked
}

impl Dialog for ThemeEditorWindow {
    /// Opening the editor again (View or Settings) while it is open leaves
    /// the open one and its draft as they are. Replaced, its edits went
    /// without a prompt, and the new editor took the old draft's colours as
    /// the theme to put back on Cancel.
    fn kept_when_reopened(&self) -> bool {
        true
    }

    fn show(&mut self, cx: &Ctx, _app: &AppReads) -> bool {
        let ctx = cx.egui;
        let mut open = true;
        let mut cancel = false;
        let mut saved_as = false;
        // The draft is what is drawn while the editor is open, unless the
        // Theme menu is previewing another: installing an unchanged theme
        // does nothing.
        // An install changes egui's visuals only on the next frame, which a
        // frame without input would never get: the gallery stayed one edit
        // behind until the pointer moved.
        if !self.previewing
            && let Ok(draft) = &self.draft
            && themes::install(draft.colors())
        {
            ctx.request_repaint();
        }
        // The folder is read again at most once a second, so a theme added
        // while the editor is open appears in its menu.
        let entries = with_state(|state| state.entries(std::time::Instant::now()));
        // A theme chosen outside the editor (Settings' Theme menu) is the one
        // in use now. Left alone, the editor kept drawing its old draft over
        // it, and its Cancel put the old colours back under the new name. An
        // unchanged draft follows the choice; one with edits stays, and its
        // Cancel puts back the theme in use (below). The preferences are not
        // written: Settings already chose, perhaps for one appearance only.
        let chosen_elsewhere = match &self.draft {
            Ok(draft) => with_state(|state| {
                theme_chosen_elsewhere(&mut self.applied_seen, state.applied_id(), draft.id())
            }),
            Err(_) => None,
        };
        if let Some(entry) = chosen_elsewhere
            .and_then(|id| entries.iter().find(|entry| entry.id == id))
            .cloned()
            && !self.draft.as_ref().is_ok_and(ThemeDraft::is_dirty)
        {
            self.edit_theme(&entry);
        }
        let mut hovered = None;
        let mut picked = None;
        let mut window = egui::Window::new("Theme Editor")
            .constrain_to(window_work_area(ctx))
            .id(egui::Id::unique("theme_editor"))
            .title_bar(false)
            .collapsible(false)
            .resizable(true)
            .default_width(window_width(ctx, 720.0))
            .default_height(window_height(ctx, 820.0, false));
        // The window keeps the size it was given, so it is held at the width
        // the gallery needs for long enough that its stored size takes it.
        if let Some((width, frames)) = &mut self.resizing {
            // The window's width counts its inner margin and stroke; the
            // content's does not.
            let style = ctx.global_style();
            let margin = style.spacing.window_margin;
            let width = *width
                + f32::from(margin.left)
                + f32::from(margin.right)
                + 2.0 * style.visuals.window_stroke.width;
            window = window.min_width(width).max_width(width);
            *frames -= 1;
            if *frames == 0 {
                self.resizing = None;
            }
            ctx.request_repaint();
        }
        // An editor opened with the gallery shown widens on its first frame.
        let showing_gallery = self.show_gallery && self.width > 0.0;
        window.show(ctx, |ui| {
            self.width = ui.available_width();
            let title = match &self.draft {
                Ok(draft) => format!("Theme Editor - {}", draft.name()),
                Err(_) => "Theme Editor".to_owned(),
            };
            crate::app::search::draw_icon_window_header_with_toggle(
                ui,
                &title,
                ButtonIcon::ColorPicker,
                &mut open,
                ("Show or hide the gallery", ButtonIcon::View, &mut self.show_gallery),
            );
            if self.show_gallery {
                egui::Panel::right("theme_editor_gallery")
                    .resizable(true)
                    .default_size(GALLERY_WIDTH)
                    .min_size(240.0)
                    .show(ui, |ui| self.gallery.draw(ui));
                self.gallery_width = self.width - ui.available_width();
                // Widened by the gallery's own width, the window gave the
                // rows less than they had by its frame and gap: once that
                // is known, widen it by that too.
                if self.resizing.is_none()
                    && let Some(rows) = self.rows_width.take()
                {
                    let short = rows - ui.available_width();
                    if short > 0.5 {
                        self.resizing = Some((self.width + short, 2));
                        ui.ctx().request_repaint();
                    }
                }
            }
            ui.add_space(6.0);
            let editing = match &self.draft {
                Ok(draft) => Some(draft.id().to_owned()),
                Err(_) => with_state(|state| state.applied_id().map(str::to_owned)),
            };
            picked = draw_theme_menu(ui, &entries, editing.as_deref(), &mut hovered);
            if let Some(entry) = self.switching.clone() {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "Switching to {} drops your unsaved edits.",
                            entry.name
                        ))
                        .color(unapplied_value_text()),
                    );
                    if ui.button("Drop Edits and Switch").clicked() {
                        picked = Some(entry.clone());
                    }
                    if ui.button("Keep Editing").clicked() {
                        self.switching = None;
                    }
                });
            }
            ui.add_space(4.0);
            match &mut self.draft {
                Err(error) => {
                    ui.label(RichText::new(error.as_str()).color(error_text()));
                }
                Ok(draft) => {
                    cancel = draw_editor(cx, ui, draft, &mut self.body, &mut open, &mut saved_as);
                }
            }
        });
        // Showing the gallery widens the window by its width, hiding it gives
        // that width back, so the rows keep theirs.
        if self.show_gallery != showing_gallery {
            let work_area = window_work_area(ctx).width();
            let width = if self.show_gallery {
                self.rows_width = Some(self.width);
                (self.width + GALLERY_WIDTH).min(work_area)
            } else {
                self.rows_width = None;
                (self.width - self.gallery_width).max(360.0)
            };
            self.resizing = Some((width, 2));
            ctx.request_repaint();
        }
        // A theme picked while there are edits waits to be confirmed; picking
        // another from the menu meanwhile waits in its place.
        if let Some(entry) = picked {
            let dirty = self.draft.as_ref().is_ok_and(ThemeDraft::is_dirty);
            if dirty && self.switching.as_ref() != Some(&entry) {
                self.switching = Some(entry);
            } else {
                self.switch_to(cx, entry);
            }
        }
        // The theme under the menu's pointer is drawn until it leaves, then
        // the draft again.
        match hovered {
            Some(id) => {
                with_state(|state| state.preview(Some(&id)));
                self.previewing = true;
            }
            None if self.previewing => {
                with_state(|state| state.preview(None));
                self.previewing = false;
                if let Ok(draft) = &self.draft
                    && themes::install(draft.colors())
                {
                    ctx.request_repaint();
                }
            }
            None => {}
        }
        // Closing without saving is Cancel.
        if (!open || cancel) && self.previewing {
            with_state(|state| state.preview(None));
        }
        if closing_cancels_edits(open, cancel, saved_as)
            && let Ok(draft) = &self.draft
        {
            // The colours to put back are the theme in use: the draft's own
            // `before` unless another theme was chosen while it was open.
            let in_use = with_state(|state| {
                let id = state.applied_id().filter(|id| *id != draft.id())?.to_owned();
                ThemeDraft::open(state.current_library().clone(), &id, themes::installed()).ok()
            })
            .map(ThemeDraft::chosen);
            let restored = in_use.as_ref().map_or_else(|| draft.before(), ThemeDraft::colors);
            if themes::install(restored) {
                ctx.request_repaint();
            }
            if draft.is_dirty() {
                cx.set_status(Status::info("Theme edits cancelled"));
            }
        }
        open && !cancel
    }
}

/// The theme the preferences chose since `seen` was last updated, when it is
/// not the one being edited: one chosen outside the editor. A theme the
/// editor switched to itself reaches the preferences a frame or two later and
/// is by then the one edited, so it is not reported.
fn theme_chosen_elsewhere(
    seen: &mut Option<String>,
    applied: Option<&str>,
    editing: &str,
) -> Option<String> {
    if seen.as_deref() == applied {
        return None;
    }
    *seen = applied.map(str::to_owned);
    applied.filter(|applied| *applied != editing).map(str::to_owned)
}

/// Whether closing the window drops the draft's edits: closed or cancelled,
/// unless it closed because Save As kept them as the new theme in use. Save
/// As used to run the cancel path too, putting the old colours back and
/// replacing its own status with "Theme edits cancelled".
fn closing_cancels_edits(open: bool, cancel: bool, saved_as: bool) -> bool {
    (!open || cancel) && !saved_as
}

/// The editor's body. Returns whether Cancel was pressed; `saved_as` is set
/// when Save As closed the window.
fn draw_editor(
    cx: &Ctx,
    ui: &mut Ui,
    draft: &mut ThemeDraft,
    body: &mut EditorBody,
    open: &mut bool,
    saved_as: &mut bool,
) -> bool {
    let mut cancel = false;
    let EditorBody { search, picking, swatches, save_as, confirm_overwrite, message, warnings } = body;
    let warnings = cached_warnings(warnings, draft.colors());
    if draft.is_built_in() {
        ui.label(
            RichText::new("A built-in theme is kept with Save As, as a new theme that extends it.")
                .color(subtle_dark()),
        );
    }
    ui.horizontal(|ui| {
        ui.label("Search");
        ui.add(
            egui::TextEdit::singleline(search)
                .hint_text("id, description or alias")
                .desired_width(260.0),
        );
    });
    if !warnings.is_empty() {
        ui.label(RichText::new("Hard to read:").color(settings_warning_text()));
        for warning in warnings {
            ui.label(RichText::new(format!("  {warning}")).color(settings_warning_text()));
        }
    }
    ui.add_space(4.0);

    if let Some(pick) = picking {
        let mut close = None;
        super::settings::settings_card(ui, |ui| {
            ui.label(RichText::new(pick.token.id()).strong());
            draw_color_picker_editor(ui, &mut pick.popup, swatches);
            ui.horizontal(|ui| {
                if ui.button("OK").clicked() {
                    close = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    close = Some(false);
                }
            });
        });
        let color = pick.popup.color32();
        if color != draft.color(pick.token) && close != Some(false) {
            draft.set(pick.token, color);
        }
        match close {
            Some(true) => *picking = None,
            Some(false) => {
                draft.write(pick.token, pick.held.clone());
                *picking = None;
            }
            None => {}
        }
        ui.add_space(4.0);
    }

    let footer = 64.0;
    egui::ScrollArea::vertical()
        .id_salt("theme_editor_rows")
        .max_height((ui.available_height() - footer).max(120.0))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let needle = search.trim().to_lowercase();
            let mut group = "";
            for token in Token::ALL {
                if !token_matches(*token, &needle) {
                    continue;
                }
                if token.group() != group {
                    group = token.group();
                    ui.add_space(6.0);
                    ui.label(RichText::new(group).strong());
                    ui.separator();
                }
                draw_row(ui, draft, *token, picking);
            }
        });

    ui.separator();
    if let Some(text) = message.as_deref() {
        ui.label(RichText::new(text).color(subtle_dark()));
    }
    if *confirm_overwrite {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("The file changed on disk since the editor read it.")
                    .color(unapplied_value_text()),
            );
            if ui.button("Overwrite").clicked() {
                *confirm_overwrite = false;
                *message = Some(save(draft, true, confirm_overwrite));
            }
            if ui.button("Keep the file").clicked() {
                *confirm_overwrite = false;
            }
        });
    } else if let Some(name) = save_as {
        let mut done = false;
        ui.horizontal(|ui| {
            ui.label("New theme's name");
            let response = ui.add(egui::TextEdit::singleline(name).desired_width(220.0));
            let enter =
                response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
            if ui.button("Save").clicked() || enter {
                let folder = themes::state::themes_folder();
                match draft.save_as(&folder, name) {
                    Ok((id, path)) => {
                        let dark = draft.colors().appearance.is_dark();
                        with_state(|state| state.reload(std::time::Instant::now()));
                        cx.edit_prefs(move |prefs| {
                            if dark {
                                prefs.dark_theme = id;
                            } else {
                                prefs.light_theme = id;
                            }
                            if !prefs.follow_system_theme {
                                prefs.dark_mode = dark;
                            }
                        });
                        cx.set_status(Status::info(format!(
                            "Saved the theme as {} and chose it",
                            path.display()
                        )));
                        // The new theme is now the one in use, as drawn.
                        *open = false;
                        *saved_as = true;
                        done = true;
                    }
                    Err(error) => *message = Some(format!("Could not save the theme: {error}")),
                }
            }
            if ui.button("Back").clicked() {
                done = true;
            }
        });
        if done {
            *save_as = None;
        }
    } else {
        ui.horizontal(|ui| {
            if ui
                .add_enabled(
                    draft.can_save() && draft.is_dirty(),
                    egui::Button::new("Save"),
                )
                .clicked()
            {
                *message = Some(save(draft, false, confirm_overwrite));
            }
            if ui.button("Save As...").clicked() {
                *save_as = Some(format!("{} (custom)", draft.name()));
            }
            let label = if draft.is_dirty() { "Cancel" } else { "Close" };
            if ui.button(label).clicked() {
                cancel = true;
            }
        });
    }
    cancel
}

/// Saves the draft, and says what came of it.
fn save(draft: &mut ThemeDraft, overwrite: bool, confirm_overwrite: &mut bool) -> String {
    match draft.save(overwrite) {
        Ok(path) => {
            // The theme in use was read from the file just written.
            with_state(|state| state.reload(std::time::Instant::now()));
            format!("Saved {}", path.display())
        }
        Err(SaveError::ChangedOnDisk(_)) => {
            *confirm_overwrite = true;
            String::new()
        }
        Err(error) => format!("Could not save the theme: {error}"),
    }
}

/// One token: its swatch, id, where its colour comes from, its value and a
/// reset.
fn draw_row(ui: &mut Ui, draft: &mut ThemeDraft, token: Token, picking: &mut Option<Picking>) {
    let state = draft.state(token);
    let color = draft.color(token);
    ui.horizontal(|ui| {
        let (rect, response) = ui.allocate_exact_size(egui::vec2(36.0, 18.0), egui::Sense::click());
        ui.painter().rect_filled(rect, 3.0, color);
        ui.painter().rect_stroke(
            rect,
            3.0,
            ui.visuals().widgets.inactive.fg_stroke,
            egui::StrokeKind::Inside,
        );
        let response = response.on_hover_text("Pick a colour");
        if response.clicked() {
            let [r, g, b, a] = color
                .to_srgba_unmultiplied()
                .map(|channel| f32::from(channel) / 255.0);
            *picking = Some(Picking {
                token,
                popup: MaterialColorPopup::new(token.id(), r, g, b, a),
                held: match &state {
                    RowState::Set(value) => Some(value.clone()),
                    _ => None,
                },
            });
        }
        // Built only while hovered: there are a hundred rows, drawn every frame.
        cell(
            ui,
            250.0,
            egui::Label::new(RichText::new(token.id()).monospace()).truncate(),
        )
        .on_hover_ui(|ui| {
            ui.label(token_hover(token));
        });
        let (where_from, value) = match &state {
            RowState::Set(value) => ("set".to_owned(), value.clone()),
            RowState::Following(rule) => (
                format!("follows {rule}"),
                themes::export::straight_hex(color),
            ),
            RowState::Inherited => ("inherited".to_owned(), themes::export::straight_hex(color)),
        };
        cell(ui, 90.0, egui::Label::new(RichText::new(value).monospace()));
        cell(
            ui,
            220.0,
            egui::Label::new(RichText::new(&where_from).color(subtle_dark())).truncate(),
        )
        .on_hover_text(where_from);
        let set = matches!(state, RowState::Set(_));
        if ui
            .add_enabled(set, egui::Button::new("Reset"))
            .on_hover_text("Inherit this colour again, or follow what it is derived from")
            .clicked()
        {
            draft.reset(token);
        }
    });
}

/// A row's hover text: what the token is for, and the names it is also used
/// under.
fn token_hover(token: Token) -> String {
    let aliases: Vec<&str> = themes::aliases::of(token).collect();
    if aliases.is_empty() {
        token.description().to_owned()
    } else {
        format!("{}\nUsed as: {}", token.description(), aliases.join(", "))
    }
}

/// Whether `token` matches the lowercased search `needle`: by id,
/// description, group or alias. An empty search matches everything.
///
/// Compared without lowercasing a copy of the description and group: this
/// runs for every token, every frame the search box holds text.
fn token_matches(token: Token, needle: &str) -> bool {
    use crate::app::browser::contains_ignore_ascii_case;
    needle.is_empty()
        || token.id().contains(needle)
        || contains_ignore_ascii_case(token.description(), needle)
        || contains_ignore_ascii_case(token.group(), needle)
        || themes::aliases::of(token).any(|alias| alias.contains(needle))
}

#[cfg(test)]
impl ThemeEditorWindow {
    /// The editor with its gallery shown.
    pub(in crate::app) fn with_gallery(mut self) -> Self {
        self.show_gallery = true;
        self
    }

    /// Sets `token` to `color` and opens the picker on `picked`, as using the
    /// window would: for screenshots.
    pub(in crate::app) fn edit_for_shot(
        &mut self,
        token: Token,
        color: egui::Color32,
        picked: Token,
    ) {
        let Ok(draft) = &mut self.draft else { return };
        draft.set(token, color);
        let [r, g, b, a] = draft
            .color(picked)
            .to_srgba_unmultiplied()
            .map(|channel| f32::from(channel) / 255.0);
        self.body.picking = Some(Picking {
            token: picked,
            popup: MaterialColorPopup::new(picked.id(), r, g, b, a),
            held: None,
        });
    }
}

/// `widget` at the left of a column `width` wide.
fn cell(ui: &mut Ui, width: f32, widget: impl egui::Widget) -> egui::Response {
    ui.allocate_ui_with_layout(
        egui::vec2(width, 18.0),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_min_width(width);
            ui.add(widget)
        },
    )
    .inner
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_finds_a_token_by_its_alias() {
        let found: Vec<Token> = Token::ALL
            .iter()
            .copied()
            .filter(|token| token_matches(*token, "save_error"))
            .collect();
        assert_eq!(found, [Token::StatusError]);
        assert!(!token_matches(Token::Text, "save_error"));
    }

    /// The description and group match whatever their letter case, as they
    /// did when each was lowercased for the comparison.
    #[test]
    fn search_matches_a_description_and_group_in_any_letter_case() {
        let token = Token::ALL[0];
        let group = token.group().to_lowercase();
        assert!(token_matches(token, &group));
        let description = token.description().to_lowercase();
        assert!(token_matches(token, &description));
    }

    #[test]
    fn contrast_warnings_follow_the_colours_they_were_worked_out_for() {
        let mut cache = None;
        let light = themes::BuiltIn::Light.colors();
        let dark = themes::BuiltIn::Dark.colors();
        assert_eq!(cached_warnings(&mut cache, &light), themes::contrast::warnings(&light).as_slice());
        assert_eq!(cached_warnings(&mut cache, &dark), themes::contrast::warnings(&dark).as_slice());
        assert_eq!(cache.as_ref().map(|(seen, _)| seen), Some(&dark));
    }

    /// A theme chosen in Settings while the editor is open is noticed once;
    /// one the editor switched to itself is not, even though the preferences
    /// only catch up with it a frame later.
    #[test]
    fn a_theme_chosen_outside_the_editor_is_noticed_once() {
        let mut seen = Some("dark".to_owned());
        assert_eq!(theme_chosen_elsewhere(&mut seen, Some("dark"), "dark"), None);
        assert_eq!(
            theme_chosen_elsewhere(&mut seen, Some("light"), "dark"),
            Some("light".to_owned()),
            "chosen in Settings"
        );
        assert_eq!(theme_chosen_elsewhere(&mut seen, Some("light"), "dark"), None, "only once");

        // The editor's own switch: the draft moves first, the preferences after.
        let mut seen = Some("dark".to_owned());
        assert_eq!(theme_chosen_elsewhere(&mut seen, Some("dark"), "warm"), None);
        assert_eq!(theme_chosen_elsewhere(&mut seen, Some("warm"), "warm"), None);
    }

    #[test]
    fn closing_after_save_as_keeps_the_saved_theme() {
        assert!(!closing_cancels_edits(false, false, true), "Save As closed it");
        assert!(closing_cancels_edits(false, false, false), "closed with the X");
        assert!(closing_cancels_edits(true, true, false), "Cancel");
        assert!(!closing_cancels_edits(true, false, false), "still open");
    }
}
