//! Game display names and embedded banner/emblem asset mappings.
//! It owns this focused support concern; application workflow coordination and unrelated UI behavior belong elsewhere.

use crate::core::game::{GameFacts, GameId};

/// The banner for a game, or Halo CE's for a game id this build does not know.
pub(in crate::app) fn get_game_banner_bytes(game: Option<GameId>) -> &'static [u8] {
    let Some(game) = game else {
        return include_root_bytes!("assets/Game Icons/ce.png");
    };
    match game {
        GameId::HaloCe => include_root_bytes!("assets/Game Icons/ce.png"),
        GameId::Halo2 => include_root_bytes!("assets/Game Icons/h2.png"),
        GameId::Halo2Amp => include_root_bytes!("assets/Game Icons/h2amp.png"),
        GameId::Halo3 => include_root_bytes!("assets/Game Icons/h3.png"),
        GameId::Halo3Odst => include_root_bytes!("assets/Game Icons/h3odst.png"),
        GameId::HaloReach => include_root_bytes!("assets/Game Icons/reach.png"),
        GameId::Halo4 => include_root_bytes!("assets/Game Icons/h4.png"),
        GameId::CampaignEvolved => {
            include_root_bytes!("assets/Game Icons/campaignevolved.png")
        }
    }
}

/// Compact engine emblems used by editing-kit links on the welcome screen.
/// These intentionally remain separate from the larger game banner artwork.
pub(in crate::app) fn get_game_emblem_bytes(game: GameId) -> &'static [u8] {
    match game {
        GameId::HaloCe => include_root_bytes!("assets/Game Icons/emblems/h1.png"),
        GameId::Halo2 => include_root_bytes!("assets/Game Icons/emblems/h2.png"),
        GameId::Halo2Amp => include_root_bytes!("assets/Game Icons/emblems/h2a.png"),
        GameId::Halo3 => include_root_bytes!("assets/Game Icons/emblems/h3.png"),
        GameId::Halo3Odst => include_root_bytes!("assets/Game Icons/emblems/h3odst.png"),
        GameId::HaloReach => include_root_bytes!("assets/Game Icons/emblems/hreach.png"),
        GameId::Halo4 => include_root_bytes!("assets/Game Icons/emblems/h4.png"),
        GameId::CampaignEvolved => include_root_bytes!("assets/Game Icons/emblems/campaignevolved.png"),
    }
}

/// A game's tiny engine icon, drawn `size` points wide in the theme's text
/// colour on its own disc: dark in dark themes, white in light ones. Halo 3:
/// ODST keeps its green disc and white eyes; only its ring follows the
/// theme. `None` for a game without one yet (Campaign Evolved).
pub(in crate::app) fn tiny_game_icon(
    ctx: &egui::Context,
    game: GameId,
    size: f32,
) -> Option<egui::Image<'static>> {
    let (name, svg) = match game {
        GameId::HaloCe => ("ce", include_root_str!("assets/Game Icons/tiny/Halo CE.svg")),
        GameId::Halo2 => ("h2", include_root_str!("assets/Game Icons/tiny/Halo 2.svg")),
        GameId::Halo2Amp => ("h2amp", include_root_str!("assets/Game Icons/tiny/H2A MP.svg")),
        GameId::Halo3 => ("h3", include_root_str!("assets/Game Icons/tiny/Halo 3.svg")),
        GameId::Halo3Odst => ("odst", include_root_str!("assets/Game Icons/tiny/ODST.svg")),
        GameId::HaloReach => ("reach", include_root_str!("assets/Game Icons/tiny/Reach.svg")),
        GameId::Halo4 => ("h4", include_root_str!("assets/Game Icons/tiny/Halo 4.svg")),
        GameId::CampaignEvolved => return None,
    };
    // fixed: light themes draw a white disc, a different picture chosen by appearance
    let dark = super::style::is_dark_mode();
    let [r, g, b, _] = super::style::text_dark().to_array();
    let bytes = tiny_icon_svg(svg, [r, g, b], dark);
    let pixels = (size * ctx.pixels_per_point()).round() as u32;
    let uri = format!(
        "bytes://tiny-game-icon-{name}-{r:02x}{g:02x}{b:02x}-{}-{pixels}px.svg",
        if dark { "dark" } else { "light" }
    );
    super::recoloured_icons::note_recoloured_uri(&uri);
    Some(egui::Image::from_bytes(uri, bytes).fit_to_exact_size(egui::vec2(size, size)))
}

/// By icon, tint and state, the tiny icon's SVG bytes.
type TinyIconSvgs = std::collections::HashMap<(usize, [u8; 3], bool), std::sync::Arc<[u8]>>;

std::thread_local! {
    static TINY_ICON_SVGS: std::cell::RefCell<TinyIconSvgs> =
        Default::default();
}

/// Empties the recoloured tiny game icons, for a theme that changed colours:
/// each colouring was otherwise kept for good.
pub(super) fn forget_tiny_icon_svgs() {
    TINY_ICON_SVGS.with(|made| made.borrow_mut().clear());
}

/// A tiny icon's artwork with `currentColor` in `color`, and its disc white
/// in light themes. Each colouring is made once.
fn tiny_icon_svg(svg: &'static str, color: [u8; 3], dark: bool) -> std::sync::Arc<[u8]> {
    TINY_ICON_SVGS.with(|made| {
        made.borrow_mut()
            .entry((svg.as_ptr() as usize, color, dark))
            .or_insert_with(|| {
                let [r, g, b] = color;
                let mut svg = svg.replace("currentColor", &format!("#{r:02x}{g:02x}{b:02x}"));
                if !dark {
                    svg = svg.replace(r#"fill="black" fill-opacity="0.5""#, r#"fill="white""#);
                }
                svg.into_bytes().into()
            })
            .clone()
    })
}

/// The display name for a saved game id, which may be one this build does not
/// know; a [`GameId`] in hand has [`GameFacts::display_name`].
pub(in crate::app) fn game_display_name(game: &str) -> &'static str {
    GameId::from_id(game).map_or("Unknown Game", GameFacts::display_name)
}

/// Platform/edition suffix shown after the game name (e.g. "MCC", "PC").
pub(in crate::app) fn game_platform_label(game: GameId) -> &'static str {
    if game.is_campaign_evolved() {
        "PC"
    } else {
        "MCC"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_emblems_are_separate_from_game_banners() {
        // Every game has an emblem, distinct from its banner and from the others.
        let emblems: std::collections::HashSet<_> =
            GameId::ALL.iter().map(|game| get_game_emblem_bytes(*game)).collect();
        assert_eq!(emblems.len(), GameId::ALL.len());
        assert_ne!(
            get_game_emblem_bytes(GameId::HaloCe),
            get_game_banner_bytes(Some(GameId::HaloCe))
        );
        assert_ne!(
            get_game_banner_bytes(Some(GameId::CampaignEvolved)),
            get_game_banner_bytes(Some(GameId::HaloCe))
        );
        // A saved id this build does not know falls back to Halo CE's banner.
        assert_eq!(get_game_banner_bytes(None), get_game_banner_bytes(Some(GameId::HaloCe)));
    }

    #[test]
    fn tiny_engine_icons_follow_the_theme_but_odst_keeps_its_green() {
        let ce = include_root_str!("assets/Game Icons/tiny/Halo CE.svg");
        let dark = String::from_utf8(tiny_icon_svg(ce, [1, 2, 3], true).to_vec()).unwrap();
        assert!(dark.contains("#010203") && dark.contains(r#"fill="black""#));
        let light = String::from_utf8(tiny_icon_svg(ce, [1, 2, 3], false).to_vec()).unwrap();
        assert!(light.contains("#010203") && !light.contains("black"));
        let odst = include_root_str!("assets/Game Icons/tiny/ODST.svg");
        let light = String::from_utf8(tiny_icon_svg(odst, [1, 2, 3], false).to_vec()).unwrap();
        assert!(light.contains("#337326") && light.contains(r#"fill="white""#));
        assert_eq!(light.matches("#010203").count(), 1, "only ODST's ring follows the theme");
    }
}
