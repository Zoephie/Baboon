//! C24 Log (P1-A): Sapien's Output window for the tab: status lines, the
//! level's load warnings, reloads and their reasons, and whatever another
//! package reports ([`push`]: "speed is now 5x"). Clear and Copy in the
//! header (CE/H2–Reach's Clear, Halo 4's Copy); the same and Select all on a
//! right click.

use std::collections::VecDeque;

use eframe::egui;

use super::{CardCx, CardDef, CardId, GameSet};
use crate::app::model_preview::next::host::state::with_tab_state;
use crate::app::ui_kit::button_icons::{ButtonIcon, close_menu, context_menu, icon_button};
use crate::app::ui_kit::style::{subtle_dark, text_dark};

pub const CARD: CardDef = CardDef {
    id: CardId::LOG,
    title: "Log",
    icon: ButtonIcon::Doc,
    games: GameSet::ALL,
    default_open: false,
    needs_level: false,
    header: Some(draw_header),
    body: draw_body,
    menu: None,
};

/// The most lines a tab keeps: the oldest go first.
pub const MAX_LINES: usize = 2000;

/// How serious a line is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LogLevel {
    #[default]
    Info,
    Warning,
    Error,
}

/// One line of the log.
#[derive(Clone, Debug, PartialEq)]
pub struct LogLine {
    /// egui's time when it was logged, in seconds.
    pub time: f64,
    pub level: LogLevel,
    pub text: String,
}

/// A tab's log.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScenarioLog {
    pub lines: VecDeque<LogLine>,
    /// Lines the log has dropped to keep [`MAX_LINES`].
    pub dropped: usize,
    /// Warnings and errors since the card was last open, for the rail's
    /// and header's count.
    pub unseen: usize,
}

impl ScenarioLog {
    pub fn push(&mut self, line: LogLine) {
        if line.level != LogLevel::Info {
            self.unseen += 1;
        }
        self.lines.push_back(line);
        while self.lines.len() > MAX_LINES {
            self.lines.pop_front();
            self.dropped += 1;
        }
    }

    pub fn clear(&mut self) {
        self.lines.clear();
        self.dropped = 0;
        self.unseen = 0;
    }

    /// Every line as text, one per line, as Copy puts it on the clipboard.
    pub fn text(&self) -> String {
        let mut text = String::new();
        for line in &self.lines {
            text.push_str(&line_text(line));
            text.push('\n');
        }
        text
    }
}

/// A line as shown and copied: `[12.3s] warning: text`.
pub fn line_text(line: &LogLine) -> String {
    let level = match line.level {
        LogLevel::Info => "",
        LogLevel::Warning => "warning: ",
        LogLevel::Error => "error: ",
    };
    format!("[{:.1}s] {level}{}", line.time, line.text)
}

/// Adds a line to `tab_key`'s log.
pub fn push(ctx: &egui::Context, tab_key: &str, level: LogLevel, text: impl Into<String>) {
    // Read before the memory lock: `with_tab_state` must not call into the
    // context.
    let time = ctx.input(|input| input.time);
    let line = LogLine { time, level, text: text.into() };
    with_tab_state::<ScenarioLog, _>(ctx, tab_key, |log| log.push(line));
}

fn draw_header(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>) {
    let (empty, text) = cx.tab_state::<ScenarioLog, _>(|log| (log.lines.is_empty(), log.text()));
    if icon_button(ui, ButtonIcon::Clear, "Clear the log", !empty, text_dark()).clicked() {
        cx.tab_state::<ScenarioLog, _>(ScenarioLog::clear);
    }
    if icon_button(ui, ButtonIcon::Copy, "Copy the log", !empty, text_dark()).clicked() {
        cx.ctx.copy_text(text);
    }
}

fn draw_body(ui: &mut egui::Ui, cx: &mut CardCx<'_, '_>) {
    // Open, everything in it has been seen.
    let log = cx.tab_state::<ScenarioLog, _>(|log| {
        log.unseen = 0;
        log.clone()
    });
    if log.lines.is_empty() {
        ui.label(egui::RichText::new("Nothing logged yet.").color(subtle_dark()));
        return;
    }
    if log.dropped > 0 {
        ui.label(egui::RichText::new(format!("{} older lines dropped", log.dropped)).color(subtle_dark()).small());
    }
    let row_height = ui.text_style_height(&egui::TextStyle::Small) + 2.0;
    let output = crate::app::ScrollArea::vertical()
        .id_salt(("scenario-log", cx.tab_key))
        .max_height(240.0)
        .auto_shrink([false, true])
        .stick_to_bottom(true)
        .show_rows(ui, row_height, log.lines.len(), |ui, rows| {
            for line in log.lines.range(rows) {
                let colour = match line.level {
                    LogLevel::Info => ui.visuals().text_color(),
                    LogLevel::Warning => ui.visuals().warn_fg_color,
                    LogLevel::Error => ui.visuals().error_fg_color,
                };
                ui.add(egui::Label::new(egui::RichText::new(line_text(line)).small().color(colour)).truncate())
                    .on_hover_text(line.text.as_str());
            }
        });
    let area = ui.interact(output.inner_rect, ui.scope_id().with(("scenario-log-menu", cx.tab_key)), egui::Sense::click());
    let mut clear = false;
    context_menu(&area, |ui| {
        // The log is one block of text: selecting all of it is copying it.
        let copy = ui.button("Copy all").clicked();
        let select = ui.button("Select all").on_hover_text("Copies every line.").clicked();
        if copy || select {
            cx.ctx.copy_text(log.text());
            close_menu(ui);
        }
        if ui.button("Clear all").clicked() {
            clear = true;
            close_menu(ui);
        }
    });
    if clear {
        cx.tab_state::<ScenarioLog, _>(ScenarioLog::clear);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(level: LogLevel, text: &str) -> LogLine {
        LogLine { time: 1.5, level, text: text.to_owned() }
    }

    #[test]
    fn the_log_keeps_its_newest_lines() {
        let mut log = ScenarioLog::default();
        for i in 0..MAX_LINES + 5 {
            log.push(line(LogLevel::Info, &i.to_string()));
        }
        assert_eq!(log.lines.len(), MAX_LINES);
        assert_eq!(log.dropped, 5);
        assert_eq!(log.lines.front().map(|l| l.text.as_str()), Some("5"));
        assert_eq!(log.unseen, 0, "information lines are not counted");
        log.push(line(LogLevel::Warning, "w"));
        assert_eq!(log.unseen, 1);
        log.clear();
        assert!(log.lines.is_empty());
        assert_eq!((log.dropped, log.unseen), (0, 0));
    }

    #[test]
    fn lines_copy_with_their_time_and_level() {
        let mut log = ScenarioLog::default();
        log.push(line(LogLevel::Info, "loaded"));
        log.push(line(LogLevel::Warning, "bsp 2 did not read"));
        assert_eq!(log.text(), "[1.5s] loaded\n[1.5s] warning: bsp 2 did not read\n");
    }

    #[test]
    fn each_tab_has_its_own_log() {
        let ctx = egui::Context::default();
        push(&ctx, "a", LogLevel::Info, "one");
        push(&ctx, "b", LogLevel::Error, "two");
        push(&ctx, "a", LogLevel::Info, "three");
        let a = with_tab_state::<ScenarioLog, _>(&ctx, "a", |log| log.clone());
        let b = with_tab_state::<ScenarioLog, _>(&ctx, "b", |log| log.clone());
        assert_eq!(a.lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["one", "three"]);
        assert_eq!(b.lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["two"]);
        assert_eq!((a.unseen, b.unseen), (0, 1));
    }
}
