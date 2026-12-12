//! Each game's own field of view, as MCC builds its render camera: the
//! level view starts at it so LOD and fade distances (which read the view's
//! field of view) switch where they do in the game.
//!
//! Every MCC game turns the observer's horizontal field of view into the
//! render camera's vertical one the same way: the observer's vertical
//! `2·atan(tan(h/2) / aspect)`, then times `k_single_wide_fov_scale` 0.785
//! (`render_camera_build`):
//! - Halo CE (MCC tag_test `sub_6129D0`): the aspect is the constant 4/3
//!   (`0xC1FD78`, written nowhere), whatever the window. The other path
//!   (no 0.785, `sub_511B10`) is taken only while the cinematic globals'
//!   (`sub_511C20`: `dword_F45E08`) byte +10 is set, i.e. in a cinematic;
//! - Halo 2 (MCC tag_test observer `sub_444390`, camera `sub_6A5FB0`,
//!   0.785 at `0xE953D4`);
//! - Halo 3 (MCC halo3.dll observer `0x1801815F4`, camera `0x1802A628C`);
//! - Reach (X `render_camera_build` 0x82768558; MCC observer `0x1800CAD04`);
//! - Halo 4 (MCC tag_test `sub_1408AB580`).
//!
//! The horizontal default is the observer's suggested field of view:
//! 70° in Halo CE (`0xC03520`), Halo 2 (`0xBB2F34`), Halo 3 (halo3.dll
//! `sub_18017EB88`: 1.2217305 unless the player's MCC setting is set) and
//! ODST (atlas_tag_test `0x14112EB70`); 78° in Reach (`sub_1800C8554`,
//! global `0x180B42C10`) and Halo 4 (tag_test global `0x1422E6800`).

use crate::core::game::GameId;

/// `k_single_wide_fov_scale`: the render camera's vertical field of view
/// over the observer's.
pub const SINGLE_WIDE_FOV_SCALE: f32 = 0.785;

/// Halo CE's fixed aspect for the observer's vertical field of view.
pub const HALO_CE_FOV_ASPECT: f32 = 4.0 / 3.0;

/// The game's default horizontal field of view, degrees.
pub fn default_horizontal_fov_degrees(game: GameId) -> f32 {
    match game {
        GameId::HaloReach | GameId::Halo4 => 78.0,
        _ => 70.0,
    }
}

/// The render camera's vertical field of view (radians) for a horizontal
/// field of view of `horizontal_degrees` on a view `aspect` wide (width
/// over height), as `game` builds it.
pub fn game_vertical_fov(game: GameId, horizontal_degrees: f32, aspect: f32) -> f32 {
    let aspect = if game == GameId::HaloCe { HALO_CE_FOV_ASPECT } else { aspect.max(1e-3) };
    let half = horizontal_degrees.to_radians() * 0.5;
    let observer_vertical = 2.0 * (half.tan() / aspect).atan();
    observer_vertical * SINGLE_WIDE_FOV_SCALE
}

/// The observer's horizontal field of view (radians) behind a render camera
/// `vertical` radians tall at `aspect`: the inverse of [`game_vertical_fov`]
/// (the observer's `field_of_view_scale` reads it).
pub fn observer_horizontal_fov(vertical: f32, aspect: f32) -> f32 {
    let observer_vertical = vertical / SINGLE_WIDE_FOV_SCALE;
    2.0 * ((observer_vertical * 0.5).tan() * aspect).atan()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Halo 4's 78° at 16:9: the observer's vertical is 2·atan(tan 39° /
    /// 16·9) ≈ 48.98°, the render camera's 0.785 of it ≈ 38.45°; Halo 3's
    /// 70° gives ≈ 33.8°. Halo CE keeps 4/3 whatever the aspect. The
    /// controls: the plain vertical conversion (no 0.785) and the aspect
    /// change for a game that follows it.
    #[test]
    fn each_game_builds_its_vertical_field_of_view() {
        let wide = 16.0 / 9.0;
        let h4 = game_vertical_fov(GameId::Halo4, 78.0, wide).to_degrees();
        assert!((h4 - 38.45).abs() < 0.05, "{h4}");
        let h3 = game_vertical_fov(GameId::Halo3, default_horizontal_fov_degrees(GameId::Halo3), wide).to_degrees();
        assert!((h3 - 33.77).abs() < 0.05, "{h3}");
        let plain = (2.0 * ((39f32.to_radians()).tan() / wide).atan()).to_degrees();
        assert!((plain - h4).abs() > 10.0, "control: without the 0.785");
        let ce_wide = game_vertical_fov(GameId::HaloCe, 70.0, wide);
        let ce_square = game_vertical_fov(GameId::HaloCe, 70.0, 1.0);
        assert_eq!(ce_wide, ce_square, "Halo CE's aspect is 4/3");
        assert_ne!(game_vertical_fov(GameId::Halo2, 70.0, wide), game_vertical_fov(GameId::Halo2, 70.0, 1.0), "control: Halo 2 follows the view");
        assert_eq!((default_horizontal_fov_degrees(GameId::HaloReach), default_horizontal_fov_degrees(GameId::Halo3Odst)), (78.0, 70.0));
        let back = observer_horizontal_fov(game_vertical_fov(GameId::Halo4, 78.0, wide), wide).to_degrees();
        assert!((back - 78.0).abs() < 1e-3, "{back}");
    }
}
