//! The dialog host: the windows the application opens over its workspaces, owned and drawn in one place.
//! It owns which dialogs are open and drawing them; what a dialog shows and what it asks for belong to the feature that defines it.

use crate::app::shell::WindowId;
use super::*;
use crate::app::shell::ShellFeature;
use crate::app::kits::KitsFeature;
use crate::app::search::SearchFeature;
use std::any::{Any, TypeId};

/// A window the [`DialogHost`] owns and draws.
///
/// A dialog holds its own state — its draft, its choices, what it was opened
/// on — and reaches the rest of the application only through what it is drawn
/// with: the [`Ctx`], to read the model and send what it decides as commands,
/// and [`AppReads`], to read other features' state. Anything that has to
/// change an open dialog afterwards, such as a handler reporting why a
/// confirmed action was refused, finds it in the host by type.
pub(in crate::app) trait Dialog: Any {
    /// Draw the dialog for this frame. Returns whether it stays open.
    fn show(&mut self, cx: &Ctx, app: &AppReads) -> bool;

    /// Tells apart open dialogs of one type. Opening a dialog whose type and
    /// instance match an open one replaces it, so by default a type is open
    /// at most once.
    fn instance(&self) -> u64 {
        0
    }

    /// Whether an open dialog stays as it is when another of its type and
    /// instance is opened, instead of being replaced. A dialog holding a draft
    /// the user has not saved says so: replacing it dropped the draft without
    /// a prompt, and with it the state its close path restores.
    fn kept_when_reopened(&self) -> bool {
        false
    }
}

/// Other features' state a dialog may read while it draws, lent by the
/// application for the frame. Read-only: a dialog changes only its own state,
/// and asks for anything else with a command.
pub(in crate::app) struct AppReads<'a> {
    pub(in crate::app) kit_tools: &'a KitsFeature,
    pub(in crate::app) search: &'a SearchFeature,
    pub(in crate::app) shell: &'a ShellFeature,
    pub(in crate::app) editor: &'a crate::app::editor::EditorFeature,
    /// Whether the focused kit's terminal is running a command.
    pub(in crate::app) terminal_running: bool,
}

/// The [`AppReads`] of an application, borrowed beside its dialogs.
macro_rules! app_reads {
    ($app:expr) => {
        $crate::app::dialogs::AppReads {
            kit_tools: &$app.kit_tools,
            search: &$app.search,
            shell: &$app.shell,
            editor: &$app.editor,
            terminal_running: $app.terminal().running,
        }
    };
}
pub(in crate::app) use app_reads;

/// Every open dialog, in the order they were opened, each with the window it
/// shows in.
#[derive(Default)]
pub(in crate::app) struct DialogHost {
    open: Vec<Box<dyn Dialog>>,
    /// The window each dialog in `open` shows in, at the same index.
    windows: Vec<WindowId>,
    /// Where a dialog opened now shows: the active window, kept in step by
    /// the app as the active window changes.
    pub(in crate::app) opening_window: WindowId,
}

/// What makes an open dialog the same as another: its type and instance.
fn key_of(dialog: &dyn Dialog) -> (TypeId, u64) {
    ((dialog as &dyn Any).type_id(), dialog.instance())
}

impl DialogHost {
    /// Open `dialog`, replacing an open one with the same type and instance
    /// where it stands.
    pub(in crate::app) fn open(&mut self, dialog: impl Dialog) {
        self.open_boxed(Box::new(dialog));
    }

    /// Reopened from another window, a dialog moves there, its draft kept
    /// where it keeps one.
    pub(in crate::app) fn open_boxed(&mut self, dialog: Box<dyn Dialog>) {
        let key = key_of(&*dialog);
        let window = self.opening_window;
        match self.open.iter().position(|open| key_of(&**open) == key) {
            Some(index) => {
                if !self.open[index].kept_when_reopened() {
                    self.open[index] = dialog;
                }
                self.windows[index] = window;
            }
            None => {
                self.open.push(dialog);
                self.windows.push(window);
            }
        }
    }

    /// The first open dialog of type `T`.
    pub(in crate::app) fn get<T: Dialog>(&self) -> Option<&T> {
        self.open
            .iter()
            .find_map(|dialog| (&**dialog as &dyn Any).downcast_ref::<T>())
    }

    pub(in crate::app) fn get_mut<T: Dialog>(&mut self) -> Option<&mut T> {
        self.open
            .iter_mut()
            .find_map(|dialog| (&mut **dialog as &mut dyn Any).downcast_mut::<T>())
    }

    /// Whether a dialog of type `T` that `which` picks out is open, among
    /// several instances of the type.
    pub(in crate::app) fn any<T: Dialog>(&self, which: impl Fn(&T) -> bool) -> bool {
        self.open
            .iter()
            .filter_map(|dialog| (&**dialog as &dyn Any).downcast_ref::<T>())
            .any(which)
    }

    /// Close the open dialog of type `T` that `which` picks out, handing it
    /// back.
    pub(in crate::app) fn close_where<T: Dialog>(&mut self, which: impl Fn(&T) -> bool) -> Option<T> {
        let index = self.open.iter().position(|dialog| {
            (&**dialog as &dyn Any).downcast_ref::<T>().is_some_and(&which)
        })?;
        self.windows.remove(index);
        let dialog: Box<dyn Any> = self.open.remove(index);
        dialog.downcast::<T>().ok().map(|dialog| *dialog)
    }

    /// Close the first open dialog of type `T`, handing it back.
    pub(in crate::app) fn close<T: Dialog>(&mut self) -> Option<T> {
        let index = self
            .open
            .iter()
            .position(|dialog| (&**dialog as &dyn Any).is::<T>())?;
        self.windows.remove(index);
        let dialog: Box<dyn Any> = self.open.remove(index);
        dialog.downcast::<T>().ok().map(|dialog| *dialog)
    }

    /// Draw every open dialog, dropping the ones that closed.
    pub(in crate::app) fn draw(&mut self, cx: &Ctx, app: &AppReads) {
        let mut index = 0;
        while index < self.open.len() {
            if self.open[index].show(cx, app) {
                index += 1;
            } else {
                self.open.remove(index);
                self.windows.remove(index);
            }
        }
    }

    /// Draw the dialogs that show in `window`, dropping the ones that closed:
    /// those opened there, and in the active window those whose own window
    /// has closed, so none is left with nowhere to show.
    pub(in crate::app) fn draw_in(&mut self, cx: &Ctx, app: &AppReads, window: WindowId, active: WindowId, open_windows: &[WindowId]) {
        let mut index = 0;
        while index < self.open.len() {
            let home = self.windows[index];
            let here = home == window || (window == active && !open_windows.contains(&home));
            if !here || self.open[index].show(cx, app) {
                index += 1;
            } else {
                self.open.remove(index);
                self.windows.remove(index);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A dialog that closes after `frames` draws.
    struct Countdown {
        instance: u64,
        frames: usize,
    }

    impl Dialog for Countdown {
        fn show(&mut self, _cx: &Ctx, _: &AppReads) -> bool {
            self.frames = self.frames.saturating_sub(1);
            self.frames > 0
        }

        fn instance(&self) -> u64 {
            self.instance
        }
    }

    struct Other;

    impl Dialog for Other {
        fn show(&mut self, _cx: &Ctx, _: &AppReads) -> bool {
            true
        }
    }

    /// A dialog holding a draft of its own.
    struct Draft(u32);

    impl Dialog for Draft {
        fn show(&mut self, _cx: &Ctx, _: &AppReads) -> bool {
            true
        }

        fn kept_when_reopened(&self) -> bool {
            true
        }
    }

    /// A dialog that keeps its draft is left as it is when opened again.
    #[test]
    fn a_dialog_that_keeps_its_draft_is_not_replaced_by_reopening() {
        let mut host = DialogHost::default();
        host.open(Draft(1));
        host.open(Draft(2));
        assert_eq!(host.open.len(), 1);
        assert_eq!(host.get::<Draft>().map(|draft| draft.0), Some(1));
    }

    /// Opening a dialog of an open type and instance replaces it in place; a
    /// different instance or type opens beside it.
    #[test]
    fn opening_replaces_the_same_type_and_instance() {
        let mut host = DialogHost::default();
        host.open(Countdown {
            instance: 0,
            frames: 1,
        });
        host.open(Other);
        host.open(Countdown {
            instance: 0,
            frames: 5,
        });
        assert_eq!(host.open.len(), 2);
        assert_eq!(host.get::<Countdown>().map(|dialog| dialog.frames), Some(5));
        assert!(
            (&*host.open[0] as &dyn Any).is::<Countdown>(),
            "replaced where it stood"
        );

        host.open(Countdown {
            instance: 1,
            frames: 2,
        });
        assert_eq!(host.open.len(), 3);
    }

    /// A dialog is taken back out of the host by its type.
    #[test]
    fn closing_hands_the_dialog_back() {
        let mut host = DialogHost::default();
        host.open(Other);
        host.open(Countdown {
            instance: 0,
            frames: 3,
        });
        host.get_mut::<Countdown>().unwrap().frames = 9;
        assert_eq!(
            host.close::<Countdown>().map(|dialog| dialog.frames),
            Some(9)
        );
        assert!(host.get::<Countdown>().is_none());
        assert!(host.get::<Other>().is_some());
        assert!(host.close::<Countdown>().is_none());
    }

    /// A dialog is found and changed by its type.
    #[test]
    fn dialogs_are_found_by_type() {
        let mut host = DialogHost::default();
        assert!(host.get::<Countdown>().is_none());
        host.open(Other);
        host.open(Countdown {
            instance: 0,
            frames: 3,
        });
        host.get_mut::<Countdown>().unwrap().frames = 9;
        assert_eq!(host.get::<Countdown>().map(|dialog| dialog.frames), Some(9));
        assert!(host.get::<Other>().is_some());
    }

    /// Drawing keeps the dialogs that stay open and drops the ones that close.
    #[test]
    fn drawing_drops_the_dialogs_that_close() {
        let app = Baboon::for_test();
        let ctx = egui::Context::default();
        let mut host = DialogHost::default();
        host.open(Countdown {
            instance: 0,
            frames: 1,
        });
        host.open(Countdown {
            instance: 1,
            frames: 2,
        });
        host.open(Other);
        host.draw(&cx!(app, &ctx), &app_reads!(app));
        assert_eq!(host.open.len(), 2);
        host.draw(&cx!(app, &ctx), &app_reads!(app));
        assert_eq!(host.open.len(), 1);
        assert!(host.get::<Other>().is_some());
    }

    /// Each window draws the dialogs opened from it; a dialog whose window
    /// has closed shows in the active window. Reopened from another window, a
    /// dialog moves there.
    #[test]
    fn dialogs_show_in_the_window_they_were_opened_from() {
        let app = Baboon::for_test();
        let ctx = egui::Context::default();
        let (first, second) = (WindowId(0), WindowId(1));
        let mut host = DialogHost { opening_window: second, ..DialogHost::default() };
        host.open(Countdown { instance: 0, frames: 1 });
        host.opening_window = first;
        host.open(Countdown { instance: 1, frames: 1 });

        // Drawn in the first window: only its own dialog closes (counts down).
        host.draw_in(&cx!(app, &ctx), &app_reads!(app), first, first, &[first, second]);
        assert!(host.any::<Countdown>(|dialog| dialog.instance == 0), "the second window's dialog was not drawn there");
        assert!(!host.any::<Countdown>(|dialog| dialog.instance == 1));

        // Its window gone, the dialog shows in the active one.
        host.draw_in(&cx!(app, &ctx), &app_reads!(app), first, first, &[first]);
        assert!(host.get::<Countdown>().is_none());

        // Reopened from the first window, a dialog moves there.
        host.opening_window = second;
        host.open(Countdown { instance: 2, frames: 1 });
        host.opening_window = first;
        host.open(Countdown { instance: 2, frames: 1 });
        host.draw_in(&cx!(app, &ctx), &app_reads!(app), second, first, &[first, second]);
        assert!(host.get::<Countdown>().is_some(), "not drawn in the window it left");
        host.draw_in(&cx!(app, &ctx), &app_reads!(app), first, first, &[first, second]);
        assert!(host.get::<Countdown>().is_none());
    }
}
