//! What the preview's tests stand on: finding the editing kits, and, on
//! macOS and Windows, a headless GL context the real renderer paints into. `shot`'s
//! docs list every `H2_SHOT_*` variable a manual shot reads, and what it writes.

#[cfg(target_os = "macos")]
pub(in crate::app::model_preview) mod gl;
#[cfg(windows)]
#[path = "gl_win.rs"]
pub(in crate::app::model_preview) mod gl;
/// A headless GL context, for shooting the whole app.
#[cfg(any(target_os = "macos", windows))]
pub(in crate::app) use gl::headless_gl;
#[cfg(any(target_os = "macos", windows))]
mod gl_state;
pub(in crate::app::model_preview) mod kit;

/// The source line a driver's compile log names on its first line
/// (`ERROR: 0:12: …`), or `None` when it names none, or line 0, which some
/// drivers give for errors that belong to no line.
#[cfg(any(target_os = "macos", windows))]
pub(in crate::app::model_preview) fn logged_source_line<'a>(log: &str, text: &'a str) -> Option<&'a str> {
    let line: usize = log.lines().next()?.split(':').nth(2)?.trim().parse().ok()?;
    text.lines().nth(line.checked_sub(1)?)
}

#[cfg(any(target_os = "macos", windows))]
#[test]
fn a_compile_log_names_its_line_and_line_zero_names_none() {
    let text = "first\nsecond\nthird";
    assert_eq!(logged_source_line("ERROR: 0:2: bad thing", text), Some("second"));
    assert_eq!(logged_source_line("ERROR: 0:0: out of registers", text), None);
    assert_eq!(logged_source_line("ERROR: no line here", text), None);
    assert_eq!(logged_source_line("ERROR: 0:9: past the end", text), None);
}
#[cfg(target_os = "macos")]
mod links;
#[cfg(any(target_os = "macos", windows))]
pub(in crate::app::model_preview) mod shot;
#[cfg(target_os = "macos")]
mod sweeps;
