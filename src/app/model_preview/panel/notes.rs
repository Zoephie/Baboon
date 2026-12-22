//! What a preview has to say about itself: what was not drawn, and why.
//! One list per tab, filled by each part that knows something ([`Notes::set`]),
//! shown as one line under the picture and in full by a card.

use std::sync::Arc;

use eframe::egui::{self, Color32, Rect, Response, RichText, Sense, Ui};

use crate::app::ui_kit::panel_error_text;
use crate::app::ui_kit::style::{subtle_dark, text_dark};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(in crate::app) enum NoteLevel {
    /// Nothing of it is on screen.
    NotDrawn,
    /// Drawn, with something left out or replaced.
    Partial,
    #[cfg(test)]
    Info,
}

impl NoteLevel {
    fn color(self, ui: &Ui) -> Color32 {
        match self {
            Self::NotDrawn => panel_error_text(),
            Self::Partial => ui.visuals().warn_fg_color,
            #[cfg(test)]
            Self::Info => subtle_dark(),
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub(in crate::app) struct Note {
    pub(in crate::app) level: NoteLevel,
    pub(in crate::app) text: Arc<str>,
}

/// Who says something. What each said before goes when it speaks again.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::app) enum NoteSource {
    Load,
    Frame,
    Change,
    Reports,
    Sound,
}

/// What the user should know about this preview. Each text once, worst first,
/// then in the order it came.
#[derive(Clone, Default, PartialEq, Debug)]
pub(in crate::app) struct Notes {
    /// All that was said and still stands, in the order it came.
    came: Vec<(NoteSource, Note)>,
    /// The same as it is shown.
    shown: Vec<Note>,
}

impl Notes {
    /// All that `source` has to say now. Cheap to call in every frame: what
    /// it said before keeps its place, and the same again changes nothing.
    pub(in crate::app) fn set(&mut self, source: NoteSource, notes: impl IntoIterator<Item = Note>) {
        let mut said: Vec<Note> = Vec::new();
        for note in notes {
            if !said.contains(&note) {
                said.push(note);
            }
        }
        let before = self.came.len();
        self.came.retain(|(from, note)| *from != source || said.contains(note));
        let mut changed = self.came.len() != before;
        for note in said {
            if !self.came.iter().any(|(from, old)| *from == source && *old == note) {
                self.came.push((source, note));
                changed = true;
            }
        }
        if changed {
            self.arrange();
        }
    }

    fn arrange(&mut self) {
        let mut sorted: Vec<&Note> = self.came.iter().map(|(_, note)| note).collect();
        sorted.sort_by_key(|note| note.level);
        let mut shown: Vec<Note> = Vec::with_capacity(sorted.len());
        for note in sorted {
            if !shown.iter().any(|other| other.text == note.text) {
                shown.push(note.clone());
            }
        }
        self.shown = shown;
    }

    pub(in crate::app) fn iter(&self) -> impl Iterator<Item = &Note> {
        self.shown.iter()
    }

    pub(in crate::app) fn is_empty(&self) -> bool {
        self.shown.is_empty()
    }
}

/// One line in `rect`: the worst note, cut short, and how many more there
/// are. Its hover text has all of them; a click is for the page to open the
/// card that lists them. Nothing is drawn while there is no note.
pub(in crate::app) fn draw_note_line(ui: &mut Ui, rect: Rect, notes: &Notes) -> Response {
    let id = ui.scope_id().with("preview_note_line");
    let mut all = notes.iter();
    let Some(worst) = all.next() else {
        return ui.interact(Rect::from_min_size(rect.min, egui::Vec2::ZERO), id, Sense::hover());
    };
    let more = all.count();
    let font = egui::TextStyle::Small.resolve(ui.style());
    let color = worst.level.color(ui);
    let painter = ui.painter_at(rect);
    let count = (more > 0).then(|| painter.layout_no_wrap(format!("  +{more} more"), font.clone(), subtle_dark()));
    let room = rect.width() - count.as_ref().map_or(0.0, |count| count.size().x);
    let mut line = egui::text::LayoutJob::simple_singleline(worst.text.lines().next().unwrap_or_default().to_owned(), font, color);
    line.wrap = egui::text::TextWrapping::truncate_at_width(room.max(0.0));
    let line = painter.layout_job(line);

    let width = (line.size().x + count.as_ref().map_or(0.0, |count| count.size().x)).min(rect.width());
    let response = ui
        .interact(Rect::from_min_size(rect.min, egui::vec2(width, rect.height())), id, Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), &worst.text));
    let end = line.size().x;
    painter.galley(egui::pos2(rect.left(), rect.center().y - line.size().y * 0.5), line, color);
    if let Some(count) = count {
        painter.galley(egui::pos2(rect.left() + end, rect.center().y - count.size().y * 0.5), count, subtle_dark());
    }
    response.on_hover_ui(|ui| {
        for note in notes.iter() {
            ui.label(&*note.text);
        }
    })
}

/// The Notes card's body: every note in full, a mark in its level's color
/// before it.
pub(super) fn draw_notes(ui: &mut Ui, notes: &Notes) {
    for note in notes.iter() {
        ui.horizontal_top(|ui| {
            ui.label(RichText::new("•").color(note.level.color(ui)));
            ui.add(egui::Label::new(RichText::new(&*note.text).color(text_dark())).wrap());
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(level: NoteLevel, text: &str) -> Note {
        Note { level, text: text.into() }
    }

    fn texts(notes: &Notes) -> Vec<&str> {
        notes.iter().map(|note| &*note.text).collect()
    }

    #[test]
    fn the_worst_note_comes_first_and_each_text_stands_once() {
        let mut notes = Notes::default();
        assert!(notes.is_empty());
        notes.set(NoteSource::Load, [note(NoteLevel::Info, "a"), note(NoteLevel::Partial, "b"), note(NoteLevel::Partial, "b")]);
        notes.set(NoteSource::Frame, [note(NoteLevel::NotDrawn, "c"), note(NoteLevel::NotDrawn, "a")]);
        assert_eq!(texts(&notes), ["c", "a", "b"]);
    }

    /// A source replaces what it said itself, never what another one did,
    /// and a note that is said again stays where it stood.
    #[test]
    fn a_source_replaces_its_own_notes() {
        let mut notes = Notes::default();
        notes.set(NoteSource::Load, [note(NoteLevel::Partial, "load"), note(NoteLevel::Partial, "both")]);
        notes.set(NoteSource::Sound, [note(NoteLevel::Partial, "sound"), note(NoteLevel::Partial, "both")]);
        notes.set(NoteSource::Load, [note(NoteLevel::Partial, "late"), note(NoteLevel::Partial, "load")]);
        assert_eq!(texts(&notes), ["load", "sound", "both", "late"]);
        notes.set(NoteSource::Load, []);
        assert_eq!(texts(&notes), ["sound", "both"]);
        notes.set(NoteSource::Sound, []);
        assert!(notes.is_empty());
    }
}
