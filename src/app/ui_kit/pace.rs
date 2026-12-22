//! When a window is drawn again: the only door to egui's repaint requests
//! for anything that repeats or waits.
//!
//! What moves says what it is ([`Pace`]), and the one table here
//! ([`interval`]) says how soon that is due, by whether its window has the
//! focus and can be seen. A one-time change (a click that altered state) may
//! still ask egui itself.

use std::time::Duration;

use eframe::egui;

/// Why something on screen needs another frame.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub(in crate::app) enum Pace {
    /// An object, a clip, a HUD in motion. Focused: the display's next frame.
    /// Without focus: 33 ms.
    Moving,
    /// A level in motion. Focused: the next frame. Without focus: 100 ms.
    MovingLevel,
    /// Marching borders, loading rings. Focused: 33 ms. Without focus: not at
    /// all.
    Decoration,
    /// Something heard is shown with a moving mark (the player's bar, a
    /// caption). 33 ms focused, 100 ms without. Sound that shows nothing asks
    /// for no frame.
    Sound,
    /// Waiting for something that cannot wake us (a GPU read-back). 100 ms.
    Waiting,
}

/// Thirty frames a second.
const FAST: Duration = Duration::from_millis(33);
const SLOW: Duration = Duration::from_millis(100);
/// Never due: [`pace`] asks for nothing.
const NEVER: Duration = Duration::MAX;
/// How long a worker's answer waits for others to come with it. Not zero:
/// egui answers a request without delay with two frames.
const ANSWER: Duration = Duration::from_millis(8);

/// Ask for the next frame of the window being drawn. Nothing for a window
/// that is minimized, hidden or (Windows) fully covered.
#[track_caller]
pub(in crate::app) fn pace(ctx: &egui::Context, pace: Pace) {
    match interval(ctx, pace) {
        None => ctx.request_repaint(),
        Some(after) if after < NEVER => ctx.request_repaint_after(after),
        Some(_) => {}
    }
}

/// How long after its last frame a view of this pace is due; `None`: it is
/// due at every frame. [`Duration::MAX`]: not at all, while its window stays
/// as it is. The table behind [`pace`].
pub(in crate::app) fn interval(ctx: &egui::Context, pace: Pace) -> Option<Duration> {
    if window_hidden(ctx) {
        return Some(NEVER);
    }
    let focused = ctx.input(|input| input.focused);
    match (pace, focused) {
        (Pace::Moving | Pace::MovingLevel, true) => None,
        (Pace::Moving, false) | (Pace::Decoration | Pace::Sound, true) => Some(FAST),
        (Pace::MovingLevel | Pace::Sound, false) | (Pace::Waiting, _) => Some(SLOW),
        (Pace::Decoration, false) => Some(NEVER),
    }
}

/// From a worker: its answer is in. One frame about 8 ms later, so ten
/// answers make one frame and none costs egui's second pass. Any thread.
#[track_caller]
pub(in crate::app) fn answer(ctx: &egui::Context) {
    // Every window is drawn inside the root's frame, and on a worker the
    // "current" window is whichever one is being drawn at that moment.
    ctx.request_repaint_after_for(ANSWER, egui::ViewportId::ROOT);
}

/// The window being drawn cannot be seen: minimized, occluded as egui
/// reports it, or on Windows cloaked or fully behind others (asked at most
/// once a second).
pub(in crate::app) fn window_hidden(ctx: &egui::Context) -> bool {
    #[cfg(windows)]
    {
        ctx.input(|input| input.viewport().visible()) == Some(false) || behind::window_behind(ctx)
    }
    #[cfg(not(windows))]
    {
        ctx.input(|input| input.viewport().visible()) == Some(false)
    }
}

/// Whether `covers` together leave nothing of `window` in sight. Rectangles
/// are left, top, right, bottom.
#[cfg(any(windows, test))]
fn all_covered(window: [i32; 4], covers: impl IntoIterator<Item = [i32; 4]>) -> bool {
    let mut open = vec![window];
    for cover in covers {
        open = open.into_iter().flat_map(|part| outside(part, cover)).collect();
        if open.is_empty() {
            return true;
        }
    }
    false
}

/// What is left of `part` beside `cover`: at most a strip on each side.
#[cfg(any(windows, test))]
fn outside(part: [i32; 4], cover: [i32; 4]) -> impl Iterator<Item = [i32; 4]> {
    let [left, top, right, bottom] = part;
    let apart = cover[0] >= right || cover[2] <= left || cover[1] >= bottom || cover[3] <= top;
    let pieces = if apart {
        [part, [0; 4], [0; 4], [0; 4]]
    } else {
        let (from, to) = (cover[1].max(top), cover[3].min(bottom));
        [
            [left, top, right, from],
            [left, to, right, bottom],
            [left, from, cover[0].max(left), to],
            [cover[2].min(right), from, right, to],
        ]
    };
    pieces.into_iter().filter(|[left, top, right, bottom]| left < right && top < bottom)
}

/// Windows tells a program neither that its window lies behind others nor
/// that it is on another virtual desktop, so the desktop is asked.
#[cfg(windows)]
mod behind {
    use std::ffi::c_void;
    use std::time::Duration;

    use ::windows::Win32::Foundation::{HWND, LPARAM, RECT};
    use ::windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DWMWINDOWATTRIBUTE, DwmGetWindowAttribute};
    use ::windows::Win32::Graphics::Gdi::GetWindowRgnBox;
    use ::windows::Win32::System::Threading::GetCurrentProcessId;
    use ::windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GW_HWNDPREV, GWL_EXSTYLE, GetForegroundWindow, GetWindow, GetWindowLongPtrW, GetWindowRect, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
        WINDOW_EX_STYLE, WS_EX_LAYERED, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TRANSPARENT,
    };
    use ::windows::core::BOOL;
    use eframe::egui;

    /// How long an answer holds.
    const LOOK_AGAIN: Duration = Duration::from_secs(1);
    /// The most windows walked: the order may change while it is read.
    const MOST_WINDOWS: usize = 1024;
    /// Pixels a window's place may be off through egui's points.
    const SLACK: i32 = 2;

    /// When a window was last looked for, and what was found.
    #[derive(Clone, Copy)]
    struct Look {
        at: f64,
        behind: bool,
    }

    /// Whether the window being drawn is cloaked or fully behind others.
    pub(super) fn window_behind(ctx: &egui::Context) -> bool {
        let id = egui::Id::unique(("baboon-window-behind", ctx.viewport_id()));
        let (now, focused, outer) = ctx.input(|input| (input.time, input.focused, input.viewport().outer_rect));
        let last = ctx.data(|data| data.get_temp::<Look>(id)).filter(|look| (0.0..LOOK_AGAIN.as_secs_f64()).contains(&(now - look.at)));
        let look = last.unwrap_or_else(|| {
            // The window with the focus is in front.
            let behind = !focused && outer.is_some_and(|outer| look_for(outer * ctx.pixels_per_point()));
            let look = Look { at: now, behind };
            ctx.data_mut(|data| data.insert_temp(id, look));
            look
        });
        if look.behind {
            // Nothing tells the window when it comes back into sight.
            ctx.request_repaint_after(LOOK_AGAIN);
        }
        look.behind
    }

    /// Our window at `outer` (pixels) cannot be seen. `false` when it is not
    /// sure which window that is.
    fn look_for(outer: egui::Rect) -> bool {
        let place = [outer.min.x, outer.min.y, outer.max.x, outer.max.y].map(|side| side.round() as i32);
        let Some(window) = our_window(place) else { return false };
        if cloaked(window) {
            return true;
        }
        let Some(bounds) = visible_bounds(window) else { return false };
        super::all_covered(bounds, windows_above(window).filter(|above| hides_what_is_behind(*above)).filter_map(visible_bounds))
    }

    /// The one window of this process at `place` that is not in front.
    fn our_window(place: [i32; 4]) -> Option<HWND> {
        struct Search {
            process: u32,
            place: [i32; 4],
            found: std::cell::RefCell<Vec<HWND>>,
        }

        unsafe extern "system" fn visit(window: HWND, lparam: LPARAM) -> BOOL {
            // SAFETY: `lparam` is the address of the `Search` below, alive
            // until `EnumWindows` returns, which is after the last callback.
            let search = unsafe { &*(lparam.0 as *const Search) };
            let (mut owner, mut rect) = (0u32, RECT::default());
            // SAFETY: both are live and writable for the calls; a window
            // destroyed meanwhile leaves them 0, which matches nothing.
            let placed = unsafe {
                GetWindowThreadProcessId(window, Some(&mut owner));
                owner == search.process && IsWindowVisible(window).as_bool() && GetWindowRect(window, &mut rect).is_ok()
            };
            let near = [rect.left, rect.top, rect.right, rect.bottom].iter().zip(&search.place).all(|(a, b)| a.abs_diff(*b) <= SLACK as u32);
            if placed && near {
                search.found.borrow_mut().push(window);
            }
            BOOL::from(true)
        }

        let search = Search {
            // SAFETY: no arguments; returns this process's id.
            process: unsafe { GetCurrentProcessId() },
            place,
            found: std::cell::RefCell::default(),
        };
        // SAFETY: `search` lives on this frame until after `EnumWindows`
        // returns, and the callback only reads it through a shared reference.
        unsafe { EnumWindows(Some(visit), LPARAM(&search as *const Search as isize)) }.ok()?;
        // SAFETY: no arguments; may return null, which equals no window.
        let front = unsafe { GetForegroundWindow() };
        let mut found = search.found.into_inner().into_iter().filter(|window| *window != front);
        let window = found.next()?;
        // Two of ours in one place (both maximized): it could be either.
        found.next().is_none().then_some(window)
    }

    /// The top-level windows in front of `window`, the nearest first.
    fn windows_above(window: HWND) -> impl Iterator<Item = HWND> {
        // SAFETY: a stale handle makes the call fail, which ends the walk.
        std::iter::successors(Some(window), |window| unsafe { GetWindow(*window, GW_HWNDPREV) }.ok()).skip(1).take(MOST_WINDOWS)
    }

    /// Whether nothing shows through `window`: on screen, opaque, and the
    /// whole of its rectangle.
    fn hides_what_is_behind(window: HWND) -> bool {
        // SAFETY: these read a window's state; a stale handle yields 0 or an
        // error, which reads as "not on screen".
        let (shown, style, region) = unsafe {
            let shown = IsWindowVisible(window).as_bool() && !IsIconic(window).as_bool();
            let style = WINDOW_EX_STYLE(GetWindowLongPtrW(window, GWL_EXSTYLE) as u32);
            (shown, style, GetWindowRgnBox(window, &mut RECT::default()))
        };
        let see_through = [WS_EX_LAYERED, WS_EX_TRANSPARENT, WS_EX_NOREDIRECTIONBITMAP].into_iter().any(|bit| style.contains(bit));
        // 0 (`ERROR`): it has no region of its own.
        shown && !see_through && region.0 == 0 && !cloaked(window)
    }

    /// Kept off the screen by the desktop: another virtual desktop, a
    /// suspended app.
    fn cloaked(window: HWND) -> bool {
        attribute::<u32>(window, DWMWA_CLOAKED).is_some_and(|why| why != 0)
    }

    /// A window's rectangle without the invisible border it is resized by.
    fn visible_bounds(window: HWND) -> Option<[i32; 4]> {
        let rect = attribute::<RECT>(window, DWMWA_EXTENDED_FRAME_BOUNDS)?;
        Some([rect.left, rect.top, rect.right, rect.bottom])
    }

    /// `T` is the plain type `which` is documented to fill in.
    fn attribute<T: Copy + Default>(window: HWND, which: DWMWINDOWATTRIBUTE) -> Option<T> {
        let mut value = T::default();
        // SAFETY: `value` is live, writable and of the size passed; a stale
        // handle or an unknown attribute is an error.
        unsafe { DwmGetWindowAttribute(window, which, (&raw mut value).cast::<c_void>(), size_of::<T>() as u32) }.ok()?;
        Some(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Pace; 5] = [Pace::Moving, Pace::MovingLevel, Pace::Decoration, Pace::Sound, Pace::Waiting];

    /// What the table says in a window with `focused`, minimized or not.
    fn table(focused: bool, minimized: bool) -> [Option<Duration>; 5] {
        let mut input = egui::RawInput { focused, ..Default::default() };
        let window = input.viewports.entry(egui::ViewportId::ROOT).or_default();
        window.minimized = Some(minimized);
        window.occluded = Some(false);
        let mut said = [None; 5];
        let mut output = egui::Context::default().run_ui(input, |ui| said = ALL.map(|pace| interval(ui.ctx(), pace)));
        output.textures_delta.clear();
        said
    }

    #[test]
    fn how_soon_something_is_due_follows_its_window() {
        assert_eq!(table(true, false), [None, None, Some(FAST), Some(FAST), Some(SLOW)], "focused");
        assert_eq!(table(false, false), [Some(FAST), Some(SLOW), Some(NEVER), Some(SLOW), Some(SLOW)], "without focus");
        for focused in [false, true] {
            assert_eq!(table(focused, true), [Some(NEVER); 5], "minimized");
        }
    }

    #[test]
    fn a_window_is_covered_only_when_nothing_of_it_is_left() {
        let window = [0, 0, 100, 80];
        assert!(!all_covered(window, []));
        assert!(all_covered(window, [[-10, -10, 200, 200]]));
        assert!(!all_covered(window, [[0, 0, 100, 79]]), "one row is left");
        assert!(!all_covered(window, [[20, 20, 60, 60]]), "a hole is no cover");
        assert!(all_covered(window, [[0, 0, 60, 80], [50, -5, 120, 90]]), "two beside each other");
        assert!(!all_covered(window, [[0, 0, 60, 80], [61, 0, 120, 80]]), "a gap of one pixel");
        assert!(!all_covered(window, [[100, 0, 300, 80]]), "beside it");
    }
}
