//! Quitting from macOS itself: the app menu's Quit (Cmd+Q), the Dock's Quit,
//! and logging out.
//!
//! winit's default app menu gives Quit `terminate:`, which ends the app
//! through `applicationWillTerminate:` without any window being asked to
//! close, so Baboon's save prompt never ran. winit's app delegate has no
//! `applicationShouldTerminate:`, so one is added to it: with nothing unsaved
//! it lets the quit go ahead at once (the session is still written as the
//! event loop tears down); with unsaved work it cancels the quit, and the next
//! frame quits the way closing the last window does, save prompt and all.

#[cfg(target_os = "macos")]
mod imp {
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicBool, Ordering};

    use objc2::runtime::{AnyObject, Imp, Sel};
    use objc2::{MainThreadMarker, sel};
    use objc2_app_kit::NSApplication;

    /// Whether a quit now would lose work, as of the last frame.
    static WOULD_LOSE_WORK: AtomicBool = AtomicBool::new(false);
    /// macOS asked to quit, and was told to wait for the prompt.
    static QUIT_ASKED: AtomicBool = AtomicBool::new(false);
    /// Wakes the UI to answer it.
    static WAKE: OnceLock<egui::Context> = OnceLock::new();

    /// `NSApplicationTerminateReply`.
    const TERMINATE_CANCEL: usize = 0;
    const TERMINATE_NOW: usize = 1;

    unsafe extern "C-unwind" fn should_terminate(_this: *mut AnyObject, _cmd: Sel, _sender: *mut AnyObject) -> usize {
        if !WOULD_LOSE_WORK.load(Ordering::Relaxed) {
            return TERMINATE_NOW;
        }
        QUIT_ASKED.store(true, Ordering::Relaxed);
        if let Some(ctx) = WAKE.get() {
            ctx.request_repaint();
        }
        TERMINATE_CANCEL
    }

    /// Give winit's app delegate its `applicationShouldTerminate:`. Once, on
    /// the main thread, after the event loop has set its delegate. A delegate
    /// that already answers it is left alone.
    pub(in crate::app) fn install(ctx: &egui::Context) {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let app = NSApplication::sharedApplication(mtm);
        let Some(delegate) = app.delegate() else {
            return;
        };
        let object: &AnyObject = delegate.as_ref();
        let class = object.class();
        let handler: unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> usize = should_terminate;
        // SAFETY: the method's types match its encoding: it returns an
        // NSUInteger (Q) and takes self (@), the selector (:) and the sender
        // (@); an `Imp` is called with the arguments its encoding declares.
        let added = unsafe {
            let imp: Imp = std::mem::transmute::<_, Imp>(handler);
            objc2::ffi::class_addMethod(
                std::ptr::from_ref(class).cast_mut(),
                sel!(applicationShouldTerminate:),
                imp,
                c"Q@:@".as_ptr(),
            )
        };
        if added.as_bool() {
            let _ = WAKE.set(ctx.clone());
        }
    }

    pub(in crate::app) fn set_would_lose_work(would: bool) {
        WOULD_LOSE_WORK.store(would, Ordering::Relaxed);
    }

    pub(in crate::app) fn take_quit_request() -> bool {
        QUIT_ASKED.swap(false, Ordering::Relaxed)
    }
}

#[cfg(not(target_os = "macos"))]
mod imp {
    pub(in crate::app) fn install(_ctx: &egui::Context) {}
    pub(in crate::app) fn set_would_lose_work(_would: bool) {}
    pub(in crate::app) fn take_quit_request() -> bool {
        false
    }
}

pub(in crate::app) use imp::{install, set_would_lose_work, take_quit_request};
