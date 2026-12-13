//! ODST's object view on the wgpu renderer: ODST's objects draw through
//! Halo 3's object frame and materials, unchanged, as the GL preview draws
//! them through `H3Game` (`renderer::game`: `Halo3 | Halo3Odst` route to
//! Halo 3's game, `load::games` swapping in `ODST_RULES` alone). Nothing of
//! the level's ODST differences reaches an object view: the `stipple` fade
//! is the level's instance fade. VISR over an object (a screen effect's
//! `vision mode`, or the View menu's toggle) is Halo 3's object frame's
//! too (`halo3::object_picture`).
//!
//! What is here is the gate (SW-H3): ODST kit objects of its own drawn by
//! the GL preview and by Halo 3's featured object frame
//! (`halo3::object_features`, plain look: PRT, bloom and the object's
//! lights off, sprite features dropped on both sides), compared as B-5's
//! Halo 3 gate compares; and (SW-H3c) the same objects with their PRT
//! passes on.

#[cfg(all(test, target_os = "macos"))]
mod gate {
    use crate::app::model_preview::next::games::halo3::object_features::gate::{Proves, run_cases};
    use crate::core::game::GameId;

    /// The Rookie's armour (ODST's own biped) and the Olifaunt (a vehicle
    /// only ODST ships), each at least [`DRAWN_MATCH`](crate::app::model_preview::next::games::halo3::object_features::gate::DRAWN_MATCH)
    /// of its drawn pixels within one byte step; the control, the camera
    /// turned 0.3 radians, must fail.
    #[test]
    fn odst_objects_match_the_gl_preview() {
        run_cases(
            "odst_objects_match_the_gl_preview",
            GameId::Halo3Odst,
            &[("objects\\characters\\odst\\odst", "biped", Proves::Plain), ("objects\\vehicles\\olifaunt\\olifaunt", "vehicle", Proves::Plain)],
        );
    }

    /// The PRT passes on ODST's own objects (SW-H3c): the Rookie bakes PRT
    /// ambient on every mesh, the Olifaunt PRT quadratic. Controls: the
    /// camera turned, and the scene built without its PRT passes.
    #[test]
    fn odst_object_prt_matches_the_gl_preview() {
        run_cases(
            "odst_object_prt_matches_the_gl_preview",
            GameId::Halo3Odst,
            &[("objects\\characters\\odst\\odst", "biped", Proves::Prt), ("objects\\vehicles\\olifaunt\\olifaunt", "vehicle", Proves::Prt)],
        );
    }

    /// The shield impact at half damage (S2-H3) on ODST's own units: the
    /// Brute, whose model's override (`brute_3p_shield_impact`) asks for
    /// procedural UVs, so it draws `shield_impact_procedural_uv`; and the
    /// Engineer, whose override (`engineer_3p_shield_impact`) does not, so
    /// it draws `shield_impact`. Controls: the camera turned, and the shield
    /// stage off.
    #[test]
    fn odst_object_shield_matches_the_gl_preview() {
        run_cases(
            "odst_object_shield_matches_the_gl_preview",
            GameId::Halo3Odst,
            &[("objects\\characters\\brute\\brute", "biped", Proves::Shield), ("objects\\characters\\engineer\\engineer", "biped", Proves::Shield)],
        );
    }
}
