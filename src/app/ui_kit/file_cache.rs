//! File-system answers the UI asks every frame, re-checked at most once a second.

use super::*;

/// `probe`'s answer, re-asked at most once a second.
///
/// For file-system questions the UI asks every frame — is a tool there, does
/// an output exist. Each is a stat, and on a slow or network drive a stat per
/// frame is a stall per frame. A file created or deleted outside Baboon shows
/// up within the second. Keyed by `key` in egui's memory.
pub(in crate::app) fn recheck_cached<T: Clone + Send + Sync + 'static>(
    ctx: &egui::Context,
    key: impl std::hash::Hash + std::fmt::Debug,
    probe: impl FnOnce() -> T,
) -> T {
    const RECHECK_SECONDS: f64 = 1.0;
    let key = egui::Id::unique(("recheck_cached", key));
    let now = ctx.input(|input| input.time);
    if let Some((value, checked_at)) = ctx.data(|data| data.get_temp::<(T, f64)>(key))
        && (0.0..RECHECK_SECONDS).contains(&(now - checked_at))
    {
        return value;
    }
    let value = probe();
    ctx.data_mut(|data| data.insert_temp(key, (value.clone(), now)));
    value
}

/// Whether `path` is a file, re-checked at most once a second.
pub(in crate::app) fn is_file_cached(ctx: &egui::Context, path: &std::path::Path) -> bool {
    recheck_cached(ctx, ("is_file", path), || crate::core::fs_probe::is_file(path))
}
