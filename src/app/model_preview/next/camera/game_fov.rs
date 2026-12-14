//! Each game's own field of view, as MCC builds its render camera: the
//! level view starts at it so LOD and fade distances (which read the view's
//! field of view) switch where they do in the game.
//!
//! Every MCC game turns the observer's horizontal field of view into the
//! render camera's vertical one the same way: the observer's vertical
//! `2·atan(tan(h/2) / aspect)`, then times `k_single_wide_fov_scale` 0.785
//! (`render_camera_build`). The aspect is the observer's, a constant 4/3,
//! not the window's; the window's shape only widens or narrows the
//! horizontal extent of the same vertical field of view:
//! - Halo CE (MCC tag_test `sub_6129D0`): the constant 4/3 (`0xC1FD78`,
//!   written nowhere), whatever the window. The other path (no 0.785,
//!   `sub_511B10`) is taken only while the cinematic globals'
//!   (`sub_511C20`: `dword_F45E08`) byte +10 is set, i.e. in a cinematic;
//! - Halo 3, ODST, Reach, Halo 4 and Halo 2 Anniversary multiplayer: each
//!   MCC Sapien writes 4/3 (`0x3FAAAAAB`) into the observer's aspect when it
//!   builds the observer and again on every observer update, and nothing
//!   else writes it (F15 REACH-MISSING, a byte search of each binary for
//!   the constant):
//!   - Reach Sapien: build `sub_14055EF00`, update `sub_14055F7D0`
//!     (`[observer+0x58]`); the observer's vertical in `sub_1405617C0`
//!     (`atan2(tan(h/2) / observer[22])`); `render_camera_build`
//!     `sub_140B12EC0` takes it × 0.785 (`0x14193F974`) whenever an
//!     observer is given (the player window `sub_140B75520` passes one);
//!   - Halo 2 Anniversary multiplayer Sapien: update `sub_1405BD950`
//!     (`[observer+0x60]`), observer `sub_1405BFA80`, camera
//!     `sub_140BE3C70` (0.785 at `0x141BF3554`);
//!   - Halo 4 Sapien: update `sub_1405FEAE0` (`[observer+0x60]`), observer
//!     `sub_140600C10`, 0.785 at `0x141BFF954`;
//!   - Halo 3 Sapien: update `sub_1404998C0` (`[observer+0x58]`), observer
//!     `sub_14049B780`, 0.785 at `0x140EB72A0`;
//!   - ODST Sapien: update `sub_1404EE8B0` (`[observer+0x58]`), observer
//!     `sub_1404F0790`.
//!     The user's forge_halo picture 464 (Sapien's 2249 × 1068 game window)
//!     agrees: at 78° Reach's vertical is 49.10°, and two rocks 54° apart
//!     land within a few pixels of where Sapien draws them.
//! - Halo 2 Classic (MCC tag_test observer `sub_444390`, camera
//!   `sub_6A5FB0`, 0.785 at `0xE953D4`): its observer's aspect is not
//!   read yet; it keeps the window's.
//!
//! The horizontal default is the observer's suggested field of view:
//! 70° in Halo CE (`0xC03520`), Halo 2 (`0xBB2F34`), Halo 3 (halo3.dll
//! `sub_18017EB88`: 1.2217305 unless the player's MCC setting is set) and
//! ODST (atlas_tag_test `0x14112EB70`); 78° in Reach (`sub_1800C8554`,
//! global `0x180B42C10`; Reach Sapien `sub_140561E70`, global
//! `0x14226C710`), Halo 4 (tag_test global `0x1422E6800`) and Halo 2
//! Anniversary multiplayer (MCC Sapien `sub_1405C0120`, global
//! `0x1425F9FF0` = 78, the same `(78, 10, 10, 1)` vector as Halo 4's, and
//! the same 1.3613569 fallback).

use crate::core::game::GameId;

/// `k_single_wide_fov_scale`: the render camera's vertical field of view
/// over the observer's.
pub const SINGLE_WIDE_FOV_SCALE: f32 = 0.785;

/// The observer's aspect, a constant 4/3 whatever the window: the
/// observer's vertical field of view is taken at it (see the module doc).
pub const OBSERVER_ASPECT: f32 = 4.0 / 3.0;

/// The game's default horizontal field of view, degrees.
pub fn default_horizontal_fov_degrees(game: GameId) -> f32 {
    match game {
        GameId::HaloReach | GameId::Halo4 | GameId::Halo2Amp => 78.0,
        _ => 70.0,
    }
}

/// The aspect `game`'s observer takes its vertical field of view at, on a
/// view `aspect` wide (width over height): [`OBSERVER_ASPECT`], except Halo 2
/// Classic's, not read yet, which keeps the view's.
pub fn observer_aspect(game: GameId, aspect: f32) -> f32 {
    if game == GameId::Halo2 { aspect.max(1e-3) } else { OBSERVER_ASPECT }
}

/// The render camera's vertical field of view (radians) for a horizontal
/// field of view of `horizontal_degrees` on a view `aspect` wide (width
/// over height), as `game` builds it.
pub fn game_vertical_fov(game: GameId, horizontal_degrees: f32, aspect: f32) -> f32 {
    let aspect = observer_aspect(game, aspect);
    let half = horizontal_degrees.to_radians() * 0.5;
    let observer_vertical = 2.0 * (half.tan() / aspect).atan();
    observer_vertical * SINGLE_WIDE_FOV_SCALE
}

/// The observer's horizontal field of view (radians) behind a render camera
/// `vertical` radians tall, the observer's aspect `aspect`: the inverse of
/// [`game_vertical_fov`] (the observer's `field_of_view_scale` reads it).
pub fn observer_horizontal_fov(vertical: f32, aspect: f32) -> f32 {
    let observer_vertical = vertical / SINGLE_WIDE_FOV_SCALE;
    2.0 * ((observer_vertical * 0.5).tan() * aspect).atan()
}

/// The observer's `field_of_view_scale` behind an MCC render camera
/// `vertical` radians tall: the observer's horizontal field of view over
/// `reference` (radians; Ares `observer_result_compute_parameters`,
/// `observer.cpp:2380`). The horizontal is the observer's own (the Camera
/// card's, else the game's default), taken at [`OBSERVER_ASPECT`]: the
/// window's shape does not change it (CAMERA, round 16b).
pub fn observer_fov_scale(vertical: f32, reference: f32) -> f32 {
    observer_horizontal_fov(vertical, OBSERVER_ASPECT) / reference
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Halo 4's 78°: the observer's vertical at 4/3 is 2·atan(tan 39° /
    /// (4/3)) ≈ 62.54°, the render camera's 0.785 of it ≈ 49.10°, whatever
    /// the window; Halo 3's 70° gives ≈ 43.50°. The controls: the plain
    /// vertical conversion (no 0.785), and Halo 2 Classic, which still
    /// follows the view.
    #[test]
    fn each_game_builds_its_vertical_field_of_view() {
        let wide = 16.0 / 9.0;
        let h4 = game_vertical_fov(GameId::Halo4, 78.0, wide).to_degrees();
        assert!((h4 - 49.10).abs() < 0.05, "{h4}");
        let h3 = game_vertical_fov(GameId::Halo3, default_horizontal_fov_degrees(GameId::Halo3), wide).to_degrees();
        assert!((h3 - 43.50).abs() < 0.05, "{h3}");
        let plain = (2.0 * ((39f32.to_radians()).tan() / OBSERVER_ASPECT).atan()).to_degrees();
        assert!((plain - h4).abs() > 10.0, "control: without the 0.785");
        for game in [GameId::HaloCe, GameId::Halo3, GameId::Halo3Odst, GameId::HaloReach, GameId::Halo4, GameId::Halo2Amp] {
            assert_eq!(game_vertical_fov(game, 70.0, wide), game_vertical_fov(game, 70.0, 2249.0 / 1068.0), "{game:?}: the observer's aspect is 4/3");
        }
        assert_ne!(game_vertical_fov(GameId::Halo2, 70.0, wide), game_vertical_fov(GameId::Halo2, 70.0, 1.0), "control: Halo 2 Classic follows the view");
        assert_eq!((default_horizontal_fov_degrees(GameId::HaloReach), default_horizontal_fov_degrees(GameId::Halo3Odst)), (78.0, 70.0));
        assert_eq!(default_horizontal_fov_degrees(GameId::Halo2Amp), default_horizontal_fov_degrees(GameId::Halo4), "H2AMP's is Halo 4's 78");
        assert_eq!(default_horizontal_fov_degrees(GameId::Halo2), 70.0, "control: Halo 2 Classic's 70");
        let back = observer_horizontal_fov(game_vertical_fov(GameId::Halo4, 78.0, wide), OBSERVER_ASPECT).to_degrees();
        assert!((back - 78.0).abs() < 1e-3, "{back}");
    }

    /// The observer's `field_of_view_scale` (the particle LOD distance's
    /// factor) is its horizontal over the reference, whatever the window:
    /// 1 for Halo 3's 70° on the app's 2460 × 1568 view and on the owner's
    /// Sapien 2556 × 1182 one, and for Halo 4's 78°. A Camera card 90°
    /// gives 90/70. The control: the horizontal taken at the window's
    /// aspect (the rule this replaced) gives ≈ 1.13 on the app's view.
    #[test]
    fn the_observer_fov_scale_ignores_the_window() {
        let reference = 70f32.to_radians();
        for size in [[2460.0, 1568.0], [2556.0, 1182.0], [1230.0, 784.0]] {
            let aspect = size[0] / size[1];
            let h3 = observer_fov_scale(game_vertical_fov(GameId::Halo3, 70.0, aspect), reference);
            assert!((h3 - 1.0).abs() < 1e-4, "{size:?}: {h3}");
            let h4 = observer_fov_scale(game_vertical_fov(GameId::Halo4, 78.0, aspect), 78f32.to_radians());
            assert!((h4 - 1.0).abs() < 1e-4, "{size:?}: {h4}");
        }
        let card = observer_fov_scale(game_vertical_fov(GameId::Halo3, 90.0, 1.5), reference);
        assert!((card - 90.0 / 70.0).abs() < 1e-4, "{card}");
        let aspect = 2460.0 / 1568.0;
        let control = observer_horizontal_fov(game_vertical_fov(GameId::Halo3, 70.0, aspect), aspect) / reference;
        assert!((control - 1.128).abs() < 0.005, "control: at the window's aspect {control}");
    }

    /// The user's forge_halo picture 464: MCC Reach Sapien's 2249 × 1068
    /// game window, camera (22.18, 72.50, 39.54). Two rock tops 54° apart:
    /// the near rock's (50.43, −120.76, 14.34), drawn at (1583, 500), and the
    /// far left rock's (284.75, −64.04, 16.75), drawn at (370, 450) (window
    /// pixels, read off the picture; the world points picked in our level).
    /// With yaw and pitch fitted so the first lands on its pixel, Reach's
    /// field of view puts the second within 10 pixels of Sapien's. The
    /// control: the vertical taken at the window's aspect (the rule this
    /// replaced) puts it hundreds of pixels off.
    #[test]
    fn reach_sapien_464_frames_both_rocks() {
        use crate::app::model_preview::next::camera::free::FreeCamera;
        use blam_tags::math::RealPoint3d;
        const SIZE: [u32; 2] = [2249, 1068];
        let near = ([50.43, -120.76, 14.34], [1583.0, 500.0]);
        let far = ([284.75, -64.04, 16.75], [370.0, 450.0]);
        let pixel = |camera: &FreeCamera, p: [f32; 3]| -> [f32; 2] {
            let c = camera.view(SIZE).clip(p);
            [(c[0] / c[3] + 1.0) * 0.5 * SIZE[0] as f32, (1.0 - c[1] / c[3]) * 0.5 * SIZE[1] as f32]
        };
        let miss = |a: [f32; 2], b: [f32; 2]| ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt();
        // Yaw and pitch putting `near` on its pixel, by a coarse search then
        // finer ones about the best.
        let fitted = |fov_y: f32| -> FreeCamera {
            let mut camera = FreeCamera { position: RealPoint3d { x: 22.18, y: 72.50, z: 39.54 }, fov_y, ..Default::default() };
            let (mut yaw, mut pitch, mut step) = (-1.0f32, -0.1f32, 0.02f32);
            for _ in 0..6 {
                let mut best = (f32::MAX, yaw, pitch);
                for i in -25..=25 {
                    for j in -25..=25 {
                        camera.yaw = yaw + i as f32 * step;
                        camera.pitch = pitch + j as f32 * step;
                        let m = miss(pixel(&camera, near.0), near.1);
                        if m < best.0 {
                            best = (m, camera.yaw, camera.pitch);
                        }
                    }
                }
                (yaw, pitch) = (best.1, best.2);
                step *= 0.1;
            }
            camera.yaw = yaw;
            camera.pitch = pitch;
            camera
        };
        let aspect = SIZE[0] as f32 / SIZE[1] as f32;
        let reach = fitted(game_vertical_fov(GameId::HaloReach, 78.0, aspect));
        assert!(miss(pixel(&reach, near.0), near.1) < 1.0, "the fit");
        let off = miss(pixel(&reach, far.0), far.1);
        assert!(off < 10.0, "the far rock lands {off} pixels from Sapien's");
        let window = fitted(2.0 * ((39f32.to_radians()).tan() / aspect).atan() * SINGLE_WIDE_FOV_SCALE);
        let control = miss(pixel(&window, far.0), far.1);
        assert!(control > 200.0, "control: at the window's aspect it lands {control} pixels off");
    }
}
