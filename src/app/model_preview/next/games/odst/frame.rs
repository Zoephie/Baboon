//! An ODST level's frame: Halo 3's (`halo3_frame`; ODST's
//! `c_player_view::render`, `0x140936930`, keeps Halo 3's stage order, 1-odst
//! section 4.1) with ODST's differences put in:
//!
//! - the `stipple` fade around the albedo and static lighting stages
//!   ([`stipple::insert_stipple_stages`]), the fade pass being on from the
//!   view's start to the end of static lighting;
//! - no SSAO after albedo (the Halo 3 frame draws none);
//! - camera fx with the vision overlay and no palette bloom override
//!   ([`camera_fx::odst_camera_fx_values`], per view through
//!   [`odst_view_camera_fx`]);
//! - VISR last, in the HUD stage after the post chain ([`visr::insert_visr`]).

use blam_sim::structures::structure_bsp_constants::ClusterReference;

use super::camera_fx::odst_camera_fx_values;
use super::stipple::{StippleSets, insert_stipple_stages};
use super::visr::{VisrOverlay, insert_visr};
use crate::app::model_preview::next::cache::shaders::ShaderStage;
use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::games::halo3::camera_fx::{CameraFxLayer, CameraFxValues, PostChain};
use crate::app::model_preview::next::games::halo3::level_frame::{Halo3LevelState, Halo3Slot, halo3_frame};
use crate::app::model_preview::next::stages::{FrameDesc, StageDesc};

/// What ODST adds to a frame for one view.
#[derive(Default)]
pub struct OdstFrameExtras<'a> {
    /// The view the frame is drawn from (the fade's and VISR's stages are
    /// made for it); `None` adds nothing.
    pub view: Option<&'a View>,
    /// The frame's visible set split by fade.
    pub stipple: Option<&'a StippleSets>,
    /// VISR, when the preview shows it.
    pub visr: Option<&'a VisrOverlay>,
}

/// What [`odst_frame`] added.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OdstFrameAdded {
    pub stipple_stages: usize,
    pub visr: bool,
}

/// The ODST level frame: [`halo3_frame`] of `post`, `layers` and
/// `layer_shaders`, with `extras` put in.
pub fn odst_frame(post: &PostChain, layers: &[(Halo3Slot, StageDesc)], layer_shaders: &[ShaderStage], extras: &OdstFrameExtras<'_>) -> (FrameDesc, OdstFrameAdded) {
    let mut frame = halo3_frame(post, layers, layer_shaders);
    let mut added = OdstFrameAdded::default();
    if let Some(view) = extras.view {
        if let Some(sets) = extras.stipple {
            added.stipple_stages = insert_stipple_stages(&mut frame, view, sets);
        }
        if let Some(visr) = extras.visr {
            added.visr = insert_visr(&mut frame, view, visr);
        }
    }
    (frame, added)
}

/// The camera fx a view of an ODST level holds (`setup_camera_fx_parameters`):
/// the camera cluster's palette entry and tag, the scenario's and the
/// default tag from `state` (as `Halo3LevelState::view_for` reads them),
/// with `overlay` (the vision mode's `camera fx overlay`, `Some` while VISR
/// is on) first and ODST's palette rule.
pub fn odst_view_camera_fx(state: &Halo3LevelState, camera: Option<ClusterReference>, overlay: Option<&CameraFxLayer>) -> CameraFxValues {
    let palette = camera
        .and_then(|c| state.clusters.iter().find(|(bsp, _)| *bsp == c.bsp).map(|(_, s)| (s, usize::from(c.cluster))))
        .and_then(|(s, c)| s.camera_fx.get(c).copied().flatten())
        .and_then(|p| state.camera_fx.palette.get(usize::from(p)));
    odst_camera_fx_values(
        overlay,
        palette.and_then(|(_, layer)| layer.as_ref()),
        state.camera_fx.scenario.as_ref(),
        state.camera_fx.default.as_ref(),
        palette.map(|(o, _)| o),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::next::camera::projection::{DepthConvention, look_along, reversed_infinite_projection};
    use crate::app::model_preview::next::games::halo3::camera_fx::{Exposure, PaletteOverride, Param};
    use crate::app::model_preview::next::games::halo3::level_frame::ClusterSelections;
    use crate::app::model_preview::next::scene::VisibleSet;
    use crate::app::model_preview::next::stages::StageKind;

    fn view() -> View {
        let position = [0.0, 0.0, 0.0];
        let forward = [1.0, 0.0, 0.0];
        View {
            position,
            view: look_along(position, forward, [0.0, 0.0, 1.0]),
            projection: reversed_infinite_projection(1.2, 16.0 / 9.0, 0.05),
            size: [320, 180],
            forward,
            depth: DepthConvention::Direct,
        }
    }

    /// With nothing to add the frame is Halo 3's (the control); with a
    /// faded instance and VISR it gains the four fade stages around
    /// Halo 3's albedo and static lighting and VISR after the composite.
    #[test]
    fn the_odst_frame_is_halo3_s_with_its_differences() {
        let post = CameraFxValues::default().post_chain();
        let (plain, none) = odst_frame(&post, &[], &[], &OdstFrameExtras::default());
        let halo3 = halo3_frame(&post, &[], &[]);
        assert_eq!(none, OdstFrameAdded::default());
        assert_eq!(plain.stages.iter().map(|s| s.name).collect::<Vec<_>>(), halo3.stages.iter().map(|s| s.name).collect::<Vec<_>>());
        let v = view();
        let sets = StippleSets::split(&VisibleSet { instances: vec![(0, 1.0), (1, 0.4)], objects: vec![] });
        let visr = VisrOverlay::still(super::super::visr::VisionMode::default());
        let (frame, added) = odst_frame(&post, &[], &[], &OdstFrameExtras { view: Some(&v), stipple: Some(&sets), visr: Some(&visr) });
        assert_eq!(added, OdstFrameAdded { stipple_stages: 4, visr: true });
        assert_eq!(frame.stages.len(), halo3.stages.len() + 5);
        let names: Vec<_> = frame.stages.iter().map(|s| s.name).collect();
        let at = |name: &str| names.iter().position(|n| *n == name).unwrap_or_else(|| panic!("{name} in {names:?}"));
        assert!(at("odst stipple (albedo)") < at("halo3 albedo") && at("halo3 albedo") < at("odst albedo (faded)"));
        assert!(at("odst static lighting (faded)") < at("halo3 composite"));
        assert_eq!(names.last(), Some(&"odst visr"));
        assert!(matches!(frame.stages.last().unwrap().kind, StageKind::FullScreen(_)));
        assert_eq!(frame.shaders.len(), halo3.shaders.len() + 1);
    }

    fn layer(stops: f32) -> CameraFxLayer {
        let mut l = CameraFxLayer::engine_defaults();
        l.exposure = Param::new(false, Exposure { auto: false, stops, min: -6.0, max: 6.0, brightness: 0.0, blend_speed: 0.05, delay: 0.5 });
        l
    }

    /// The camera cluster's palette entry is found as Halo 3 finds it; the
    /// overlay beats it while VISR is on.
    #[test]
    fn a_view_takes_its_cluster_palette_then_the_overlay() {
        let mut state = Halo3LevelState::default();
        state.clusters.push((0, ClusterSelections { atmosphere: vec![None, None], camera_fx: vec![None, Some(0)] }));
        state.camera_fx.palette.push((PaletteOverride::default(), Some(layer(3.0))));
        state.camera_fx.default = Some(layer(0.0));
        let camera = Some(ClusterReference { bsp: 0, cluster: 1 });
        assert_eq!(odst_view_camera_fx(&state, camera, None).exposure.stops, 3.0);
        assert_eq!(odst_view_camera_fx(&state, Some(ClusterReference { bsp: 0, cluster: 0 }), None).exposure.stops, 0.0, "the control: no palette entry");
        assert_eq!(odst_view_camera_fx(&state, camera, Some(&layer(-2.0))).exposure.stops, -2.0);
    }
}
