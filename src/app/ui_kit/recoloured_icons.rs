//! The cache of icons recoloured for the theme, emptied once a theme change
//! settles.

use super::icon_cache;
use eframe::egui;

std::thread_local! {
    /// Theme changes since the cache was last emptied, and the frames since
    /// the latest of them.
    static PENDING_CHANGES: std::cell::Cell<(u32, u32)> = const { std::cell::Cell::new((0, 0)) };
}

/// Frames without a theme change before the cache is emptied: a colour
/// dragged in the Theme Editor changes the theme every frame, and emptying
/// it each time made every icon recolour and rasterise again each frame,
/// even for a token no icon reads.
const SETTLE_FRAMES: u32 = 10;

/// Theme changes after which the cache is emptied even while the theme is
/// still changing, so a long drag does not keep a set of icons per frame.
const MOST_PENDING_CHANGES: u32 = 120;

/// Notes a theme that changed colours, for [`forget_icon_images`] to empty
/// the recoloured-icon cache once the theme settles: it would otherwise keep
/// one texture per icon for each colour it was ever drawn in. The cache is
/// keyed by colour, so emptied late it never draws a stale colour; it only
/// holds the old ones a little longer.
pub(in crate::app) fn forget_recoloured_icons() {
    PENDING_CHANGES.with(|pending| {
        let (changes, _) = pending.get();
        pending.set((changes.saturating_add(1), 0));
    });
}

/// Empties the recoloured-icon cache once the theme has settled since a
/// change. Called once a frame.
pub(in crate::app) fn forget_icon_images(ctx: &egui::Context) {
    let (changes, quiet) = PENDING_CHANGES.with(std::cell::Cell::get);
    if changes == 0 {
        return;
    }
    let quiet = quiet + 1;
    if quiet >= SETTLE_FRAMES || changes >= MOST_PENDING_CHANGES {
        PENDING_CHANGES.with(|pending| pending.set((0, 0)));
        icon_cache::clear(ctx);
    } else {
        PENDING_CHANGES.with(|pending| pending.set((changes, quiet)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One icon's texture, cached in `ctx`.
    fn cache_an_icon(ctx: &egui::Context) {
        let key = icon_cache::IconKey {
            id: icon_cache::IconId::Close { hovered: false },
            color: egui::Color32::WHITE,
            pixels: [16, 16],
        };
        icon_cache::icon_texture(ctx, key, || {
            include_root_str!("assets/Button Icons/Close.svg").replace("currentColor", "#ffffff")
        });
    }

    /// A theme changing every frame, as a colour dragged in the Theme Editor
    /// changes it, keeps its recoloured icons until it settles, then lets
    /// them go once.
    #[test]
    fn recoloured_icons_are_let_go_once_the_theme_settles() {
        let ctx = egui::Context::default();
        PENDING_CHANGES.with(|pending| pending.set((0, 0)));
        cache_an_icon(&ctx);
        let cached = || !icon_cache::cached(&ctx).is_empty();
        for _ in 0..SETTLE_FRAMES * 2 {
            forget_recoloured_icons();
            forget_icon_images(&ctx);
            assert!(cached(), "emptied while the theme was still changing");
        }
        // The last change's own frame was the first quiet one.
        for _ in 2..SETTLE_FRAMES {
            forget_icon_images(&ctx);
        }
        assert!(cached(), "emptied before the theme settled");
        forget_icon_images(&ctx);
        assert!(!cached(), "the theme settled and the cache was emptied");
        assert_eq!(PENDING_CHANGES.with(std::cell::Cell::get), (0, 0));
        // With no change since, the cache is left alone.
        cache_an_icon(&ctx);
        for _ in 0..SETTLE_FRAMES * 2 {
            forget_icon_images(&ctx);
        }
        assert!(cached(), "emptied without a theme change");
    }

    /// A drag longer than [`MOST_PENDING_CHANGES`] frames empties the cache
    /// without waiting for the theme to settle.
    #[test]
    fn a_long_drag_empties_the_cache_before_it_settles() {
        let ctx = egui::Context::default();
        PENDING_CHANGES.with(|pending| pending.set((0, 0)));
        cache_an_icon(&ctx);
        for _ in 1..MOST_PENDING_CHANGES {
            forget_recoloured_icons();
            forget_icon_images(&ctx);
        }
        assert!(!icon_cache::cached(&ctx).is_empty());
        forget_recoloured_icons();
        forget_icon_images(&ctx);
        assert!(icon_cache::cached(&ctx).is_empty());
    }
}
