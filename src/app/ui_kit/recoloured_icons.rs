//! The caches of icons recoloured for the theme, emptied when a theme changes
//! colours.

use super::{button_icons, close, game_assets, selection_art, tag_icons};
use eframe::egui;

std::thread_local! {
    /// Image URIs a theme change left behind, for the next frame to forget.
    static FORGOTTEN_ICON_URIS: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
    /// Every recoloured image URI handed to egui since the last theme change.
    static REGISTERED_ICON_URIS: std::cell::RefCell<std::collections::HashSet<String>> =
        std::cell::RefCell::new(std::collections::HashSet::new());
    /// Theme changes since the caches were last emptied, and the frames
    /// since the latest of them.
    static PENDING_CHANGES: std::cell::Cell<(u32, u32)> = const { std::cell::Cell::new((0, 0)) };
}

/// Frames without a theme change before the caches are emptied: a colour
/// dragged in the Theme Editor changes the theme every frame, and emptying
/// them each time made every icon recolour and rasterise again each frame,
/// even for a token no icon reads.
const SETTLE_FRAMES: u32 = 10;

/// Theme changes after which the caches are emptied even while the theme is
/// still changing, so a long drag does not keep a set of icons per frame.
const MOST_PENDING_CHANGES: u32 = 120;

/// Record a recoloured image URI given to egui, so a theme change can have
/// egui forget it. The URIs carry their colours, so each colour a theme was
/// ever drawn in would otherwise keep its bytes, decoded SVG and texture in
/// egui's loaders for the rest of the session; the Theme Editor makes a new
/// colour on every change of the draft.
pub(in crate::app) fn note_recoloured_uri(uri: &str) {
    REGISTERED_ICON_URIS.with(|registered| {
        let mut registered = registered.borrow_mut();
        if !registered.contains(uri) {
            registered.insert(uri.to_owned());
        }
    });
}

/// Notes a theme that changed colours, for [`forget_icon_images`] to empty
/// every recoloured-icon cache once the theme settles: each would otherwise
/// keep one copy of its icons per colour it was ever drawn in. Every cache is
/// keyed by its colours, so a cache emptied late never draws a stale colour;
/// it only holds the old ones a little longer.
pub(in crate::app) fn forget_recoloured_icons() {
    PENDING_CHANGES.with(|pending| {
        let (changes, _) = pending.get();
        pending.set((changes.saturating_add(1), 0));
    });
}

/// Empties every recoloured-icon cache now, leaving the URIs they registered
/// for [`forget_icon_images`], which has the egui context, to forget.
fn empty_recoloured_icon_caches() {
    let mut uris = close::forget_close_svgs();
    uris.extend(selection_art::forget_selection_svgs());
    uris.extend(REGISTERED_ICON_URIS.with(|registered| std::mem::take(&mut *registered.borrow_mut())));
    tag_icons::forget_tag_icon_svgs();
    button_icons::forget_button_icon_svgs();
    game_assets::forget_tiny_icon_svgs();
    FORGOTTEN_ICON_URIS.with(|forgotten| forgotten.borrow_mut().extend(uris));
}

/// Forgets the images a theme change left behind, once the theme has
/// settled. Called once a frame.
pub(in crate::app) fn forget_icon_images(ctx: &egui::Context) {
    let (changes, quiet) = PENDING_CHANGES.with(std::cell::Cell::get);
    if changes > 0 {
        let quiet = quiet + 1;
        if quiet >= SETTLE_FRAMES || changes >= MOST_PENDING_CHANGES {
            PENDING_CHANGES.with(|pending| pending.set((0, 0)));
            empty_recoloured_icon_caches();
        } else {
            PENDING_CHANGES.with(|pending| pending.set((changes, quiet)));
        }
    }
    let forgotten = FORGOTTEN_ICON_URIS.with(|forgotten| std::mem::take(&mut *forgotten.borrow_mut()));
    if forgotten.is_empty() {
        return;
    }
    for uri in forgotten {
        ctx.forget_image(&uri);
    }
    button_icons::forget_icon_textures(ctx);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A theme change hands every recoloured URI given to egui since the
    /// last one to the next frame to forget, once each.
    #[test]
    fn a_theme_change_forgets_every_recoloured_image_it_left_behind() {
        let uri = "bytes://test-recoloured-icon-0a0b0c.svg";
        note_recoloured_uri(uri);
        note_recoloured_uri(uri);
        empty_recoloured_icon_caches();
        let forgotten = FORGOTTEN_ICON_URIS.with(|forgotten| std::mem::take(&mut *forgotten.borrow_mut()));
        assert_eq!(forgotten.iter().filter(|forgotten| *forgotten == uri).count(), 1);
        empty_recoloured_icon_caches();
        let again = FORGOTTEN_ICON_URIS.with(|forgotten| std::mem::take(&mut *forgotten.borrow_mut()));
        assert!(!again.iter().any(|forgotten| forgotten == uri), "forgotten once, not on every change");
    }

    /// A theme changing every frame, as a colour dragged in the Theme Editor
    /// changes it, keeps its recoloured icons until it settles, then lets
    /// them go once.
    #[test]
    fn recoloured_icons_are_let_go_once_the_theme_settles() {
        let ctx = egui::Context::default();
        let uri = "bytes://test-recoloured-icon-settle-0d0e0f.svg";
        PENDING_CHANGES.with(|pending| pending.set((0, 0)));
        note_recoloured_uri(uri);
        let registered = || REGISTERED_ICON_URIS.with(|registered| registered.borrow().contains(uri));
        for _ in 0..SETTLE_FRAMES * 2 {
            forget_recoloured_icons();
            forget_icon_images(&ctx);
            assert!(registered(), "emptied while the theme was still changing");
        }
        // The last change's own frame was the first quiet one.
        for _ in 2..SETTLE_FRAMES {
            forget_icon_images(&ctx);
        }
        assert!(registered(), "emptied before the theme settled");
        forget_icon_images(&ctx);
        assert!(!registered(), "the theme settled and the caches were emptied");
        assert_eq!(PENDING_CHANGES.with(std::cell::Cell::get), (0, 0));
    }
}
