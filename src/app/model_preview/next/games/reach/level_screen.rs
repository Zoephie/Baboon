//! Reach's area screen effects in a level (RH-FX).
//!
//! `event_generate_part` (reach_tag_test 0x140374BC0) makes a screen effect
//! of every `sefc` part as the effect's event starts (`sub_1402A8850`, at
//! the part's location, on its object), and each view's sample
//! (`sub_1402A8AA0`) applies the scenario's `global screen effect` (its
//! scenario offset 1732, `sub_1402A84C0`, ignoring the falloff curves),
//! then every live area screen effect by its distance from the view.
//!
//! The gathering and the sample are H3-SCREENFX's, which are not Halo 3's
//! alone (`EffectSceneryLoader::screen_effects`, `Halo3LevelScreen::read`
//! with the global effect, `sample`: `gen3_screen_settings` per placement,
//! merged). Reach takes the sample as its object view does (`object_screen`,
//! `ReachGame::stops`):
//!
//! - **Exposure.** Its stops add to the view's camera effects' stops, which
//!   every pass that exposes per view takes (the materials, the lights, the
//!   fogs, the effects).
//! - **Composite.** Gamma, the colour matrix (hue, saturation) and the view
//!   scale go to Reach's composite (`ReachCompositeSettings::from_screen`),
//!   whose stage is rebuilt when they change.
//!
//! Not drawn `[named]`: the screen effects' blur and screen shaders, and the
//! composite's noise (the level composite has none); the camera effects'
//! own values the decal and water layers read (`set_camera_fx`) do not
//! carry the screen effects' stops.

use std::sync::{Mutex, PoisonError};

use crate::app::model_preview::gen3::effects::screen::Gen3ScreenSettings;
use crate::app::model_preview::next::cache::shaders::ShaderStage;
use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::games::halo3::level_screen::Halo3LevelScreen;

use super::object_frame::{ReachCompositeSettings, reach_bloomed_composite_stage};

/// A level's screen effects and the composite they last asked for.
pub struct ReachLevelScreen {
    screen: Halo3LevelScreen,
    /// The level's clock: the still's moment until the live view runs it.
    time: Mutex<f32>,
    composite: Mutex<Option<(ReachCompositeSettings, ShaderStage)>>,
}

impl ReachLevelScreen {
    pub fn new(screen: Halo3LevelScreen, time: f32) -> Self {
        Self { screen, time: Mutex::new(time), composite: Mutex::new(None) }
    }

    /// How many effects it holds (the global one aside).
    pub fn len(&self) -> usize {
        self.screen.len()
    }

    pub fn is_empty(&self) -> bool {
        self.screen.is_empty()
    }

    /// Sample at the level's clock `time`.
    pub fn advance_to(&self, time: f32) {
        *self.time.lock().unwrap_or_else(PoisonError::into_inner) = time;
    }

    /// The sample from `view` (module doc).
    pub fn settings(&self, view: &View) -> Gen3ScreenSettings {
        let time = *self.time.lock().unwrap_or_else(PoisonError::into_inner);
        self.screen.sample(view, time)
    }

    /// Reach's composite at `settings`, the one built last while they hold.
    pub fn composite(&self, settings: &Gen3ScreenSettings) -> ShaderStage {
        let wanted = ReachCompositeSettings::from_screen(settings);
        let mut held = self.composite.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((last, stage)) = held.as_ref()
            && *last == wanted
        {
            return stage.clone();
        }
        let stage = reach_bloomed_composite_stage(&wanted);
        *held = Some((wanted, stage.clone()));
        stage
    }
}

/// The stops a view's passes take: the camera effects' and the screen
/// effects' together.
pub fn view_stops(camera_fx: f32, screen: Option<&Gen3ScreenSettings>) -> f32 {
    camera_fx + screen.map_or(0.0, Gen3ScreenSettings::stops)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With `BLAM_TEST_H3EK`: a screen effect's real stops add to the camera
    /// effects' (descent's `global screen effect`, `exposure boost` 0.15,
    /// read as the level reads it), so 1 stop of camera effects becomes
    /// 1.15. Control: the same camera stops with no screen effect stay 1.
    #[test]
    fn screen_effects_add_their_stops() {
        use crate::app::model_preview::harness::kit::kit_source;
        use crate::app::model_preview::load::TagReader;
        use crate::core::game::GameId;
        assert_eq!(view_stops(1.0, None), 1.0, "control: no screen effect");
        let Some(source) = kit_source(GameId::Halo3) else {
            eprintln!("screen_effects_add_their_stops: kit skipped (no Halo 3 kit)");
            return;
        };
        let reader = TagReader::new(&source);
        let scenario = reader.load("levels\\dlc\\descent\\descent", "scenario", *b"scnr").expect("descent");
        let global = crate::app::model_preview::gen3::effects::screen::read_global_screen_effect(&reader, scenario.root()).expect("descent's global screen effect");
        assert!((global.stops() - 0.15).abs() < 1e-5, "descent's boost: {}", global.stops());
        assert!((view_stops(1.0, Some(&global)) - 1.15).abs() < 1e-5);
    }
}
