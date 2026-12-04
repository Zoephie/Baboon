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
}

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

/// Empties every recoloured-icon cache, for a theme that changed colours:
/// each would otherwise keep one copy of its icons per colour it was ever
/// drawn in. The URIs they registered are forgotten on the next frame
/// ([`forget_icon_images`]), which has the egui context.
pub(in crate::app) fn forget_recoloured_icons() {
    let mut uris = close::forget_close_svgs();
    uris.extend(selection_art::forget_selection_svgs());
    uris.extend(REGISTERED_ICON_URIS.with(|registered| std::mem::take(&mut *registered.borrow_mut())));
    tag_icons::forget_tag_icon_svgs();
    button_icons::forget_button_icon_svgs();
    game_assets::forget_tiny_icon_svgs();
    FORGOTTEN_ICON_URIS.with(|forgotten| forgotten.borrow_mut().extend(uris));
}

/// Forgets the images a theme change left behind. Called once a frame.
pub(in crate::app) fn forget_icon_images(ctx: &egui::Context) {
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
        forget_recoloured_icons();
        let forgotten = FORGOTTEN_ICON_URIS.with(|forgotten| std::mem::take(&mut *forgotten.borrow_mut()));
        assert_eq!(forgotten.iter().filter(|forgotten| *forgotten == uri).count(), 1);
        forget_recoloured_icons();
        let again = FORGOTTEN_ICON_URIS.with(|forgotten| std::mem::take(&mut *forgotten.borrow_mut()));
        assert!(!again.iter().any(|forgotten| forgotten == uri), "forgotten once, not on every change");
    }
}
