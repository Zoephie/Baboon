//! The system clipboard's change counter.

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
