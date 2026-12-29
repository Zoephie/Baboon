//! The system clipboard's change counter, and the marching ants round
//! copied or cut rows.

/// Marching ants round `rect`: copied or cut rows, in the Strings table, a
/// block's table and the Objectives page alike. They march only while the app
/// has focus: a copy can stay up indefinitely, and 30 repaints a second behind
/// another window would keep the app from idling.
pub(in crate::app) fn paint_clipboard_mark(ctx: &egui::Context, painter: &egui::Painter, rect: egui::Rect, color: egui::Color32) {
    if !rect.is_positive() || !rect.is_finite() {
        return;
    }
    let animate = ctx.input(|input| input.focused);
    let offset = if animate { ctx.input(|input| (input.time * 18.0).rem_euclid(12.0) as f32) } else { 0.0 };
    let outline = [rect.left_top(), rect.right_top(), rect.right_bottom(), rect.left_bottom(), rect.left_top()];
    painter.extend(egui::Shape::dashed_line_with_offset(&outline, egui::Stroke::new(1.6, color), &[6.0], &[6.0], offset));
    // A copy mark can stay up indefinitely: decoration's pace, still while
    // the window is in the background.
    super::pace::pace(ctx, super::pace::Pace::Decoration);
}

/// A number the system changes whenever any program writes the clipboard, so a
/// reader can tell that nothing changed without reading it: `NSPasteboard`'s
/// `changeCount` on macOS, `GetClipboardSequenceNumber` on Windows.
///
/// `None` where the platform keeps no such counter (X11 and Wayland), and on
/// Windows when the process may not see the clipboard; a caller then falls back
/// to a schedule of its own. Cheap: one system call, no clipboard data touched.
pub(in crate::app) fn clipboard_generation() -> Option<u64> {
    #[cfg(target_os = "macos")]
    {
        let count = objc2_app_kit::NSPasteboard::generalPasteboard().changeCount();
        Some(count as u64)
    }
    #[cfg(windows)]
    {
        // SAFETY: takes no arguments and touches no memory of ours; 0 means the
        // process has no access to the clipboard.
        let number = unsafe { ::windows::Win32::System::DataExchange::GetClipboardSequenceNumber() };
        (number != 0).then_some(u64::from(number))
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// macOS always keeps a counter and X11/Wayland never do. Windows answers
    /// only when the process can see the clipboard, which a service session may
    /// not, so it is not asserted there.
    #[test]
    fn the_counter_is_offered_only_where_the_platform_keeps_one() {
        let generation = clipboard_generation();
        if cfg!(target_os = "macos") {
            assert!(generation.is_some());
        } else if !cfg!(windows) {
            assert!(generation.is_none());
        }
    }
}
