//! The notice window reporting how a container operation ended.
//! It owns presentation only; the operations belong to their owning subsystems.

use super::*;

impl Dialog for OperationNotice {
    fn show(&mut self, cx: &Ctx, _: &AppReads) -> bool {
        let ctx = cx.egui;
        let notice = &*self;
        let mut open = true;
        let mut dismiss = false;
        egui::Window::new(notice.title.as_str())
            // Each notice is its own window: with one id, a second notice
            // drawn while the first was open would be the same egui area.
            .id(egui::Id::unique(("operation_notice", notice.instance())))
            .collapsible(false)
            .resizable(false)
            .default_width(window_width(ctx, 620.0))
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .title_bar(false)
            .show(ctx, |ui| {
                crate::app::search::draw_window_header(ui, &notice.title, &mut open);
                ui.add_space(8.0);
                if let Some(note) = notice.failure_note {
                    ui.label(RichText::new(note).color(text_dark()));
                    ui.add_space(7.0);
                }
                // A read-only multiline edit rather than a label: the message
                // carries paths and a writer error, and it is only useful if it
                // can be selected and copied. A `&str` buffer keeps it
                // read-only; an edit of a copy would change and snap back.
                crate::app::ScrollArea::vertical()
                    .max_height(220.0)
                    .show(ui, |ui| {
                        ui.add(
                            egui::TextEdit::multiline(&mut notice.message.as_str())
                                .desired_width(f32::INFINITY)
                                .font(egui::TextStyle::Monospace),
                        );
                    });
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui.button("Copy").clicked() {
                        ui.copy_text(notice.message.clone());
                    }
                    if ui.button("OK").clicked() {
                        dismiss = true;
                    }
                });
            });
        open && !dismiss
    }

    /// One per distinct outcome. With one for the whole app, a second
    /// operation finishing before the first notice was read replaced it, and
    /// the unread result was lost the way the status line loses it.
    fn instance(&self) -> u64 {
        egui::Id::unique(("operation_notice", &self.title, &self.message)).value()
    }
}

/// The outcome of a container write, kept on screen until dismissed.
///
/// These operations rewrite the game's own pak and take long enough that the
/// user has looked away, so their result cannot live in the status bar: it is
/// gone before it can be read, and a failure that scrolls past is a failure that
/// gets reported as "nothing happened". The message is selectable and copyable
/// because the useful ones are too long to retype.
pub(in crate::app) struct OperationNotice {
    pub(in crate::app) title: String,
    pub(in crate::app) message: String,
    /// The line shown above a failed operation's message, saying what state
    /// it left things in. Only the sender knows: a failed container write left
    /// the container as it was ([`OperationNotice::CONTAINER_UNCHANGED`]), but
    /// a loose-folder refactor or an extraction may have changed files before
    /// it stopped, and saying otherwise contradicts the message below it.
    pub(in crate::app) failure_note: Option<&'static str>,
}

impl OperationNotice {
    /// The failure note of a container write that was refused or rolled back
    /// before it changed anything.
    pub(in crate::app) const CONTAINER_UNCHANGED: &'static str =
        "The container was left as it was; nothing was changed.";
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notice(title: &str, message: &str) -> OperationNotice {
        OperationNotice {
            title: title.to_owned(),
            message: message.to_owned(),
            failure_note: None,
        }
    }

    /// A second notice opened before the first is dismissed sits beside it
    /// rather than replacing the unread one.
    #[test]
    fn a_second_notice_does_not_replace_an_unread_one() {
        let mut host = crate::app::dialogs::DialogHost::default();
        host.open(notice("Delete failed", "first"));
        host.open(notice("Extraction finished", "second"));
        assert!(host.any::<OperationNotice>(|n| n.message == "first"));
        assert!(host.any::<OperationNotice>(|n| n.message == "second"));
    }

    /// The same outcome reported twice is one notice, not a stack of copies.
    #[test]
    fn the_same_notice_opened_twice_is_shown_once() {
        let mut host = crate::app::dialogs::DialogHost::default();
        host.open(notice("Delete failed", "same"));
        host.open(notice("Delete failed", "same"));
        assert!(host.close::<OperationNotice>().is_some());
        assert!(host.close::<OperationNotice>().is_none());
    }
}
