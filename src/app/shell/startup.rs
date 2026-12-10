//! Process startup: the native window, its icon and taskbar identity, and the
//! placement it is restored to. What runs inside the window is `Baboon`'s.

use anyhow::Result;

use super::{parse_startup_arguments, window_state};

#[cfg(windows)]
#[link(name = "shell32")]
unsafe extern "system" {
    fn SetCurrentProcessExplicitAppUserModelID(app_id: *const u16) -> i32;
}

/// Start the application and run it until its window closes.
pub(crate) fn run() -> Result<()> {
    install_panic_report();
    let result = run_window();
    if let Err(error) = &result {
        report_failure(&format!("Baboon could not start: {error:#}"), true);
    }
    result
}

/// A release build on Windows has no console when started from Explorer, so
/// a startup failure or a panic used to end the app with nothing said
/// anywhere. Each is now appended to `crash.log` in Baboon's data folder, and
/// one that ends the app is also shown in a message box there.
fn install_panic_report() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        // Workers catch their panics and carry on, so only one on the main
        // thread, which ends the app, gets a message box.
        let fatal = std::thread::current().name() == Some("main");
        report_failure(&format!("Baboon panicked: {info}"), fatal);
        previous(info);
    }));
}

/// Stderr already gets the message (the default panic hook, and `main`'s
/// error return); this keeps it where a GUI launch can find it.
fn report_failure(message: &str, fatal: bool) {
    let log = crate::core::storage::data_path("crash.log");
    if let Some(parent) = log.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(&log) {
        use std::io::Write as _;
        let _ = writeln!(file, "{message}");
    }
    if fatal {
        show_failure(message, &log);
    }
}

#[cfg(all(windows, not(debug_assertions)))]
fn show_failure(message: &str, log: &std::path::Path) {
    use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
    use windows::core::PCWSTR;
    let wide = |text: &str| text.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
    let text = wide(&format!("{message}\n\nThis was also written to {}.", log.display()));
    let caption = wide("Baboon");
    // SAFETY: both strings are NUL-terminated UTF-16 buffers that outlive the
    // call, and no owner window is passed.
    unsafe {
        MessageBoxW(None, PCWSTR(text.as_ptr()), PCWSTR(caption.as_ptr()), MB_OK | MB_ICONERROR);
    }
}

/// Elsewhere stderr reaches the user: a console, or the log a launcher keeps.
#[cfg(not(all(windows, not(debug_assertions))))]
fn show_failure(_message: &str, _log: &std::path::Path) {}

fn run_window() -> Result<()> {
    set_windows_app_user_model_id();
    let startup_arguments = parse_startup_arguments(std::env::args_os().skip(1));
    let window_state::StartupWindowState { restored, tracker } = window_state::load_startup_state();
    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_inner_size(window_state::DEFAULT_INNER_SIZE)
        .with_min_inner_size(window_state::MIN_INNER_SIZE)
        .with_title("Baboon");
    if let Some(restored) = restored {
        viewport = viewport
            .with_inner_size(restored.inner_size)
            .with_maximized(restored.maximized);
        // Fullscreen is issued by WindowStateTracker during eframe's hidden
        // first frame. winit 0.30 can cache a ViewportBuilder fullscreen flag
        // without applying the native transition, making later retries no-ops.
        if let Some(position) = restored.position {
            viewport = viewport.with_position(position);
        }
    }
    if let Some(icon) = app_icon() {
        viewport = viewport.with_icon(icon);
    }

    let native_options = native_options(viewport);

    eframe::run_native(
        "Baboon",
        native_options,
        Box::new(move |cc| Ok(Box::new(crate::app::Baboon::new(cc, tracker, startup_arguments)))),
    )
    .map_err(|e| anyhow::anyhow!("{e}"))
}

/// Glow, unless the `wgpu-preview` build is run with `BABOON_RENDERER=wgpu`.
#[cfg(not(feature = "wgpu-preview"))]
fn native_options(viewport: eframe::egui::ViewportBuilder) -> eframe::NativeOptions {
    eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Glow,
        // The shared model viewport renders through an egui Glow callback and
        // relies on hardware depth testing for dense, overlapping geometry.
        depth_buffer: 24,
        ..Default::default()
    }
}

/// Glow, unless `BABOON_RENDERER=wgpu` asks for eframe's wgpu backend, on
/// which the scenario preview's renderer is installed. Both backends are
/// compiled in; one is chosen per run.
#[cfg(feature = "wgpu-preview")]
fn native_options(viewport: eframe::egui::ViewportBuilder) -> eframe::NativeOptions {
    use crate::app::model_preview::next::{gpu::Gpu, host::state::wgpu_requested};
    use eframe::egui_wgpu::{SurfaceConfig, WgpuConfiguration, WgpuSetup, WgpuSetupCreateNew};
    if !wgpu_requested() {
        return eframe::NativeOptions {
            viewport,
            renderer: eframe::Renderer::Glow,
            // The shared model viewport renders through an egui Glow callback
            // and relies on hardware depth testing for dense, overlapping
            // geometry.
            depth_buffer: 24,
            ..Default::default()
        };
    }
    eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Wgpu,
        // The new renderer's views draw into their own depth targets (route
        // A); egui's pass needs none, and has one sample.
        depth_buffer: 0,
        wgpu_options: WgpuConfiguration {
            surface: SurfaceConfig {
                present_mode: wgpu::PresentMode::AutoVsync,
                desired_maximum_frame_latency: Some(1),
            },
            wgpu_setup: WgpuSetup::CreateNew(WgpuSetupCreateNew {
                device_descriptor: std::sync::Arc::new(Gpu::device_descriptor),
                ..WgpuSetupCreateNew::without_display_handle()
            }),
            ..Default::default()
        },
        ..Default::default()
    }
}

#[cfg(windows)]
fn set_windows_app_user_model_id() {
    use std::os::windows::ffi::OsStrExt;

    let app_id = std::ffi::OsStr::new("Zoephie.Baboon")
        .encode_wide()
        .chain(std::iter::once(0))
        .collect::<Vec<_>>();
    // A stable process identity keeps debug, release and portable launches in
    // Baboon's own taskbar group instead of inheriting a generic launcher icon.
    // SAFETY: `app_id` is a NUL-terminated UTF-16 string that outlives the
    // call, which copies it.
    let _ = unsafe { SetCurrentProcessExplicitAppUserModelID(app_id.as_ptr()) };
}

#[cfg(not(windows))]
fn set_windows_app_user_model_id() {}

fn app_icon() -> Option<eframe::egui::IconData> {
    let image = image::load_from_memory_with_format(
        include_root_bytes!("icon/baboon.ico"),
        image::ImageFormat::Ico,
    )
    .ok()?
    .to_rgba8();
    Some(eframe::egui::IconData {
        width: image.width(),
        height: image.height(),
        rgba: image.into_raw(),
    })
}

#[cfg(test)]
mod tests {
    use super::app_icon;

    #[test]
    fn bundled_application_icon_decodes_for_the_native_window() {
        let icon = app_icon().expect("bundled Baboon icon should decode");
        assert!(icon.width >= 32);
        assert!(icon.height >= 32);
        assert_eq!(
            icon.rgba.len(),
            icon.width as usize * icon.height as usize * 4
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_process_uses_baboon_taskbar_identity() {
        use std::ffi::OsString;
        use std::os::windows::ffi::OsStringExt;

        #[link(name = "shell32")]
        unsafe extern "system" {
            fn GetCurrentProcessExplicitAppUserModelID(app_id: *mut *mut u16) -> i32;
        }
        #[link(name = "ole32")]
        unsafe extern "system" {
            fn CoTaskMemFree(memory: *mut std::ffi::c_void);
        }

        super::set_windows_app_user_model_id();
        let mut app_id = std::ptr::null_mut();
        assert_eq!(
            unsafe { GetCurrentProcessExplicitAppUserModelID(&mut app_id) },
            0
        );
        assert!(!app_id.is_null());
        let length = unsafe {
            (0..)
                .find(|offset| *app_id.add(*offset) == 0)
                .expect("AppUserModelID should be null terminated")
        };
        let value = unsafe { OsString::from_wide(std::slice::from_raw_parts(app_id, length)) };
        unsafe { CoTaskMemFree(app_id.cast()) };
        assert_eq!(value, "Zoephie.Baboon");
    }
}
