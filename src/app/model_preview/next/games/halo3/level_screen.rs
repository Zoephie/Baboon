//! Halo 3's (and ODST's) area screen effects on a level's objects
//! (H3-SCREENFX, fx-audit G.1).
//!
//! `event_generate_part` (MCC halo3.dll 0x180154288) makes a `sefc` part of
//! every effect an object starts, as it makes its particle systems and light
//! volumes; `c_player_view::render` then samples them all from the camera
//! (`screen_effect_sample`, Ares `render_player_view.cpp:1427`) and hands the
//! result to the frame: the boost to `setup_camera_fx_parameters`, the hue,
//! saturation, colour filters and contrast to `postprocess_player_view`
//! ([`ScreenFx`]). A level's compose drew none of them (census: 17
//! placements of 8 effects across the H3 MCC levels: descent's gravlift,
//! 040's lightning, 070's frigate dust, bubble shields...).
//!
//! - **What.** Each started attachment's `sefc` parts, as the object preview
//!   reads them (`gen3.screen_effects` of the placed object's preview, the
//!   attachment filter `EffectSceneryLoader` gives its systems and volumes),
//!   carried to the world at the placement
//!   (`Gen3ScreenEffectAt::placed_in_world`).
//! - **Global.** `screen_effect_sample` (halo3.dll 0x1801C64E8, read
//!   against Ares `screen_effect.cpp:345`) starts every view from the
//!   scenario's `global screen effect`: its first definition at full
//!   strength (`read_global_screen_effect`). 13 H3 MCC scenarios name one
//!   (descent, sandbox, docks, 010 jungle...), and ODST's levels too.
//! - **Sample.** Per view, the object view's own `gen3_screen_settings`
//!   over each placement's effects with that placement's function values and
//!   onsets, from the world camera; the placements' results folded as one
//!   sample folds its effects (`Gen3ScreenSettings::merge`).
//! - **Not here.** The blur and the `shader_screen`s: Halo 3's definitions
//!   have neither field, and no ODST level object starts one at rest (the
//!   kit's blurring `sefc`s are cinematic, scripted or equipment).
//!
//! [`ScreenFx`]: super::camera_fx::ScreenFx

use std::sync::{Arc, Mutex, PoisonError};

use super::camera_fx::{CameraFxValues, ScreenFx};
use crate::app::model_preview::effects::EffectOnsets;
use crate::app::model_preview::functions::FunctionValues;
use crate::app::model_preview::gen3::effects::screen::{Gen3ScreenEffectAt, Gen3ScreenSettings, gen3_screen_settings};
use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::effects::systems::view_frame_of;

/// One placed object's screen effects, in the world.
pub struct LevelScreenPlacement {
    pub(in crate::app::model_preview) effects: Vec<Gen3ScreenEffectAt>,
    /// The object's function values (its own, owner 0).
    pub values: Option<Arc<FunctionValues>>,
}

impl LevelScreenPlacement {
    /// `effects` of an object `to_world` places, read in its space.
    pub(in crate::app::model_preview) fn new(effects: &[Gen3ScreenEffectAt], to_world: &[f32; 12], values: Option<Arc<FunctionValues>>) -> Self {
        Self { effects: effects.iter().map(|effect| effect.placed_in_world(to_world)).collect(), values }
    }
}

/// A level's screen effects (module doc).
pub struct Halo3LevelScreen {
    /// The scenario's global screen effect, which every view starts from.
    global: Option<Gen3ScreenSettings>,
    placements: Vec<LevelScreenPlacement>,
    /// Each placement's onsets, kept across views.
    onsets: Mutex<Vec<EffectOnsets>>,
}

impl Halo3LevelScreen {
    /// None when no placement has any and the scenario names no global one.
    pub(in crate::app::model_preview) fn new(placements: Vec<LevelScreenPlacement>, global: Option<Gen3ScreenSettings>) -> Option<Self> {
        let placements: Vec<_> = placements.into_iter().filter(|placement| !placement.effects.is_empty()).collect();
        if placements.is_empty() && global.is_none() {
            return None;
        }
        let onsets = Mutex::new(vec![EffectOnsets::default(); placements.len()]);
        Some(Self { global, placements, onsets })
    }

    /// `placements` with the global screen effect of the scenario at
    /// `scenario` (its path) read through `source`.
    pub fn read(placements: Vec<LevelScreenPlacement>, source: &crate::core::source::TagSource, scenario: &str) -> Option<Self> {
        let reader = crate::app::model_preview::load::TagReader::new(source);
        let global = reader
            .load(scenario, "scenario", *b"scnr")
            .ok()
            .and_then(|tag| crate::app::model_preview::gen3::effects::screen::read_global_screen_effect(&reader, tag.root()));
        Self::new(placements, global)
    }

    /// How many effects it holds.
    pub fn len(&self) -> usize {
        self.placements.iter().map(|placement| placement.effects.len()).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// `screen_effect_sample` from `view` at the level's clock `time`.
    pub(in crate::app::model_preview) fn sample(&self, view: &View, time: f32) -> Gen3ScreenSettings {
        let world = view_frame_of(view);
        let mut onsets = self.onsets.lock().unwrap_or_else(PoisonError::into_inner);
        let mut settings = self.global.unwrap_or_default();
        for (placement, onsets) in self.placements.iter().zip(onsets.iter_mut()) {
            let values = |object: u8| placement.values.as_deref().filter(|_| object == 0);
            let (sampled, _) = gen3_screen_settings(&placement.effects, values, onsets, None, &world, time);
            settings.merge(&sampled);
        }
        settings
    }

    /// `values` with what `view` sees of them at `time` ([`ScreenFx`]).
    pub fn apply(&self, values: CameraFxValues, view: &View, time: f32) -> CameraFxValues {
        CameraFxValues { screen: ScreenFx::from_settings(&self.sample(view, time)), ..values }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::next::camera::free::FreeCamera;
    use crate::app::model_preview::next::effects::scenery::EffectSceneryLoader;
    use crate::app::model_preview::next::effects::systems::STILL_TIME;
    use crate::core::game::GameId;
    use blam_sim::objects::object_placement::CreationOptions;
    use blam_sim::scenario::scenario_zone_state::level_load;
    use blam_tags::math::RealPoint3d;

    fn camera_at(place: [f32; 3]) -> View {
        FreeCamera { position: RealPoint3d { x: place[0], y: place[1], z: place[2] }, yaw: 0.0, pitch: 0.0, fov_y: 1.2, speed: 1.0 }.view([64, 64])
    }

    /// Descent's gravlifts (effect scenery attaching `fx\gravlift\gravlift`,
    /// whose one definition boosts 3 stops, desaturates 0.35, takes 0.75 off
    /// the gamma and filters blue within 2 units): from inside a lift the
    /// view's camera fx carry the boost (8× the render exposure, the illum
    /// scale untouched) and the colouring; the controls: from 500 units above
    /// and with no screen effects the values are the level's own.
    #[test]
    fn kit_halo3_descent_gravlift_boosts_and_tints_the_view_inside_it() {
        let game = GameId::Halo3;
        let tags = crate::core::test_kits::kit_tags(game);
        let scenario = r"levels\dlc\descent\descent";
        let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing(crate::core::test_kits::kit_var(game).unwrap_or("a kit"), &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut provider = crate::app::model_preview::next::level::provider::SourceProvider::loose(&tags, game, &definitions);
        let level = level_load(&mut provider, scenario, None, &CreationOptions::default()).expect("the level loads");
        let source = crate::app::model_preview::harness::kit::kit_source_at(&tags, game);
        let mut loader = EffectSceneryLoader::new(&source, game);
        let placements = loader.screen_effects(&level, STILL_TIME);
        let screen = Halo3LevelScreen::new(placements, None).expect("descent's gravlifts place screen effects");
        println!("descent: {} screen effects; notes {:?}", screen.len(), loader.notes);
        let lift = screen.placements.iter().flat_map(|p| p.effects.iter()).find(|e| (e.reach() - 2.0).abs() < 1e-4).expect("a 2-unit gravlift effect");
        let at = lift.place();
        let base = CameraFxValues::default();
        let inside = screen.apply(base, &camera_at(at), STILL_TIME);
        println!("inside at {at:?}: {:?}", inside.screen);
        assert!((inside.screen.exposure_boost - 3.0).abs() < 1e-3, "the full boost at the lift's centre: {}", inside.screen.exposure_boost);
        assert!((inside.render_exposure() / base.render_exposure() - 8.0).abs() < 1e-3);
        assert_eq!(inside.illum_scale(), base.illum_scale(), "get_illum_render_scale reads no boost");
        assert!((inside.screen.contrast - 0.25).abs() < 1e-3, "1 − 0.75 gamma reduce");
        assert!(inside.screen.colours());
        // Grey goes blue-ish and darker in red (the filter's 0.18 red).
        let grey = super::super::camera_fx::screen_colour(&inside.screen, [0.5; 3]);
        assert!(grey[2] > grey[0], "the blue filter: {grey:?}");
        // Controls: 500 units above the lift, past every effect's reach,
        // and the level's values with nothing sampled.
        let most = screen.placements.iter().flat_map(|p| p.effects.iter()).map(|e| e.reach()).fold(0.0, f32::max);
        assert!(most < 500.0, "no effect reaches 500 units: {most}");
        let outside = screen.apply(base, &camera_at([at[0], at[1], at[2] + 500.0]), STILL_TIME);
        assert_eq!(outside.screen, ScreenFx::default(), "outside every effect, no screen effect");
        assert_eq!(outside, base);
        assert_eq!(base.screen, ScreenFx::default());

        // The scenario's global screen effect (`levels\dlc\descent\sky\descent`:
        // boost 0.15, desaturation 0.28, a lilac filter) holds everywhere,
        // past every placement; inside the lift the stronger of each wins.
        let placements = loader.screen_effects(&level, STILL_TIME);
        let global = Halo3LevelScreen::read(placements, &source, scenario).expect("descent's screen");
        assert!(global.global.is_some(), "descent names a global screen effect");
        let far = global.apply(base, &camera_at([at[0], at[1], at[2] + 500.0]), STILL_TIME);
        println!("descent's global: {:?}", far.screen);
        assert!((far.screen.exposure_boost - 0.15).abs() < 1e-4, "the global boost everywhere: {}", far.screen.exposure_boost);
        assert!(far.screen.colours(), "the global desaturation and filter colour every view");
        let lift = global.apply(base, &camera_at(at), STILL_TIME);
        assert!((lift.screen.exposure_boost - 3.0).abs() < 1e-3, "the lift's boost is the stronger");
    }
}
