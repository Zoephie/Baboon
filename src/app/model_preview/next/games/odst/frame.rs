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

use blam_sim::render::camera_fx_settings_odst::odst_camera_fx_values;
use super::stipple::{StippleSets, insert_stipple_stages};
use super::visr::{VisrOverlay, insert_visr};
use crate::app::model_preview::next::cache::shaders::ShaderStage;
use blam_sim::render::render_view::View;
use crate::app::model_preview::next::games::halo3::camera_fx::PostChain;
use blam_sim::render::camera_fx_settings::{CameraFxLayer, CameraFxValues};
use crate::app::model_preview::next::games::halo3::level_frame::{Halo3LevelState, Halo3Slot, halo3_frame};
use crate::app::model_preview::next::stages::{FrameDesc, StageDesc};
#[cfg(test)]
use crate::app::model_preview::next::games::halo3::camera_fx::PostChainOf as _;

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
    // ODST's own bloom threshold (its compiled shader's decode of the taps'
    // sum: `halo3::camera_fx::threshold_stage`), with Halo 3's constants.
    let odst_post = crate::app::model_preview::next::games::halo3::camera_fx::PostChain {
        threshold: crate::app::model_preview::next::games::halo3::camera_fx::odst_threshold(&post.threshold),
        ..post.clone()
    };
    let mut frame = halo3_frame(&odst_post, layers, layer_shaders);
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
/// is on) first and ODST's palette rule. An auto level keeps the exposure
/// its meter holds (`c_exposure::m_exposure`, as `Halo3LevelState::view_at`
/// carries it): the tag's values alone would put the view back at the
/// starting target each time the camera moved (the walk runs then), so the
/// bloom threshold and light scales a moving camera's frames are built with
/// differed from a still one's (EXPOSURE-MOVE, sc110).
pub fn odst_view_camera_fx(state: &Halo3LevelState, camera: Option<ClusterReference>, overlay: Option<&CameraFxLayer>) -> CameraFxValues {
    let palette = camera
        .and_then(|c| state.clusters.iter().find(|(bsp, _)| *bsp == c.bsp).map(|(_, s)| (s, usize::from(c.cluster))))
        .and_then(|(s, c)| s.camera_fx.get(c).copied().flatten())
        .and_then(|p| state.camera_fx.palette.get(usize::from(p)));
    let mut values = odst_camera_fx_values(
        overlay,
        palette.and_then(|(_, layer)| layer.as_ref()),
        state.camera_fx.scenario.as_ref(),
        state.camera_fx.default.as_ref(),
        palette.map(|(o, _)| o),
    );
    if values.exposure.auto {
        values.metered = state.metered_exposure();
    }
    values
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::render::render_view::{DepthConvention, look_along, reversed_infinite_projection};
    use blam_sim::render::camera_fx_settings::{Exposure, PaletteOverride, Param};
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
        let visr = VisrOverlay::still(blam_sim::scenario::scenario_level_assembly_odst::VisionMode::default());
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

    /// An auto level's view keeps its metered exposure through
    /// `odst_view_camera_fx` (what the walk sets each time the camera
    /// moves): the stops it holds are the meter's, not the starting target.
    /// The control: a fixed level carries no metered value.
    #[test]
    fn a_view_keeps_the_metered_exposure_of_an_auto_level() {
        let mut state = Halo3LevelState::default();
        let mut auto = layer(1.0);
        auto.exposure.value.auto = true;
        state.camera_fx.default = Some(auto);
        state.set_camera_fx(odst_view_camera_fx(&state, None, None));
        // Four surfaces two stops under the target brightness: the meter
        // moves off the starting 1 stop.
        state.meter_exposure(&[-2.0; 4]);
        let metered = state.metered_exposure().expect("metered");
        assert!((metered - 1.0).abs() > 1e-4, "the meter moved ({metered})");
        let walked = odst_view_camera_fx(&state, None, None);
        assert_eq!(walked.metered, Some(metered));
        assert_eq!(walked.stops(), metered);
        assert_eq!(CameraFxValues { metered: None, ..walked }.stops(), 1.0, "without it, the starting target");
        state.camera_fx.default = Some(layer(1.0));
        assert_eq!(odst_view_camera_fx(&state, None, None).metered, None, "control: a fixed level");
    }

    /// EXPOSURE-MOVE: sc110 at the user's camera through the level view's
    /// frame path (the panel's order: the walk when the camera moved,
    /// `advance_level`, `layered_frame`, then the host's meter step), for
    /// the same number of frames with the camera still and turning to and
    /// fro. The meter is fed the surface of a view `L` under its exposure
    /// (`L + e`, settling 1.5 stops off the starting target). Every frame
    /// of the two is built at the same exposure and bloom threshold (the
    /// threshold stage's constants). The control: the values the walk left
    /// before (the tag's alone, the meter's exposure dropped) differ from
    /// the still view's by over a tenth of a stop by the end.
    #[test]
    fn kit_odst_sc110_moving_and_still_views_build_the_same_exposure_and_bloom() {
        use blam_sim::camera::flying_camera::FlyingCamera;
        use crate::app::model_preview::next::host::layers::{LevelLayers, layered_frame, visible_level_layered};
        use crate::app::model_preview::next::level::debug_frame::{DebugColour, LevelMoment, advance_level};
        use crate::app::model_preview::next::level::load::{LevelRequest, load_level};
        use crate::core::game::GameId;
        use blam_sim::visibility::visibility_collection::CameraClusterState;
        use blam_tags::math::RealPoint3d;
        let game = GameId::Halo3Odst;
        let tags = crate::core::test_kits::kit_tags(game);
        let scenario = r"levels\atlas\sc110\sc110";
        let file = tags.join("levels/atlas/sc110/sc110.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing(crate::core::test_kits::kit_var(game).unwrap_or("a kit"), &file);
            return;
        }
        const SIZE: [u32; 2] = [1280, 720];
        // Odd: the last frame is at the base camera in both runs.
        const FRAMES: usize = 121;
        let base = FlyingCamera { position: RealPoint3d { x: -227.48, y: -623.49, z: 17.99 }, yaw: 0.6, pitch: 0.0, fov_y: 1.2, speed: 14.0 };
        // Per frame: the stops the frame was built at, its threshold
        // constants, and the stops without the meter's value.
        let run = |moving: bool| -> Vec<(f32, Vec<[f32; 4]>, f32)> {
            let loaded = load_level(LevelRequest {
                tags_root: tags.clone(),
                kit_root: None,
                game,
                definitions_root: crate::core::bundled::locate_definitions_root(),
                scenario: scenario.to_owned(),
                document: None,
                selection: None,
            })
            .expect("sc110 loads");
            let halo3 = loaded.scene.halo3.as_ref().expect("a Halo 3 frame");
            let mut clusters = CameraClusterState::default();
            let mut target = None;
            let mut out = Vec::with_capacity(FRAMES);
            for k in 0..FRAMES {
                let camera = if moving && k % 2 == 1 { FlyingCamera { yaw: base.yaw + 0.002, ..base } } else { base };
                // The panel walks when its key (the camera) changes.
                if moving || k == 0 {
                    visible_level_layered(&loaded.level, &loaded.scene, &camera, SIZE, false, &mut clusters, LevelLayers::ALL_ON);
                }
                advance_level(&loaded.scene, &camera, SIZE, LevelMoment { time: (k + 1) as f32 / 60.0, dt: 1.0 / 60.0 });
                let frame = layered_frame(&loaded.scene, DebugColour::Game, LevelLayers::ALL_ON);
                let fx = halo3.state.view().camera_fx;
                assert!(fx.exposure.auto, "sc110 at the user's camera meters its exposure");
                let threshold = frame
                    .stages
                    .iter()
                    .find(|s| s.name == "halo3 bloom threshold")
                    .and_then(|s| s.kind.full_screen_constants())
                    .expect("the frame's bloom threshold")
                    .to_vec();
                out.push((fx.stops(), threshold, CameraFxValues { metered: None, ..fx }.stops()));
                // The host's prepare: the meter steps on what came back.
                let x = fx.exposure;
                let settle_at = *target.get_or_insert_with(|| {
                    let up = (x.stops + 1.5).clamp(x.min.min(x.max), x.max.max(x.min));
                    if (up - x.stops).abs() > 0.5 { up } else { x.stops - 1.5 }
                });
                let drawn_at = halo3.state.metered_exposure().unwrap_or(fx.stops());
                halo3.state.meter_exposure(&[x.brightness - settle_at + drawn_at]);
            }
            out
        };
        let still = run(false);
        let moving = run(true);
        let close = |a: f32, b: f32| (a - b).abs() <= 1e-4 * a.abs().max(b.abs()).max(1.0);
        for (k, (s, m)) in still.iter().zip(&moving).enumerate() {
            assert!(close(s.0, m.0), "frame {k}: built at {} stops moving, {} still", m.0, s.0);
            let same = s.1.len() == m.1.len() && s.1.iter().flatten().zip(m.1.iter().flatten()).all(|(a, b)| close(*a, *b));
            assert!(same, "frame {k}: bloom threshold {:?} moving, {:?} still", m.1, s.1);
        }
        let (last_still, last_moving) = (&still[FRAMES - 1], &moving[FRAMES - 1]);
        println!(
            "sc110: after {FRAMES} frames still {} stops (threshold {:?}), moving {} stops (threshold {:?}); the walk's old values {} stops",
            last_still.0, last_still.1, last_moving.0, last_moving.1, last_moving.2
        );
        assert!((last_moving.2 - last_still.0).abs() > 0.1, "control: the old walk's values differ from the still view ({} vs {})", last_moving.2, last_still.0);
    }

    /// ODST's bloom threshold follows its compiled shader (H4-EXPOSURE
    /// §8): the four taps' sum through the piecewise map, squared, × 128,
    /// no ¼. The ODST frame draws it with Halo 3's constants; Halo 3's frame
    /// keeps its own (the control). The decode agrees with Halo 3's `S/4` at
    /// the segment ends and departs from it in between and in the dim
    /// (the must-disagree case: `S` 0.1 reads 0.01, Halo 3's 0.025).
    #[test]
    fn odst_threshold_decodes_the_taps_sum() {
        use crate::app::model_preview::next::cache::shaders::StageSource;
        use crate::app::model_preview::next::games::halo3::camera_fx::odst_threshold_decode;
        use blam_sim::render::camera_fx_settings::CameraFxValues;
        use crate::app::model_preview::next::games::halo3::level_frame::halo3_frame;
        let decode = odst_threshold_decode;
        assert!((decode(0.25) - 0.0625).abs() < 2e-3 && (decode(1.0) - 0.252).abs() < 2e-3, "{} {}", decode(0.25), decode(1.0));
        assert!((decode(4.0) - 1.0).abs() < 1e-2, "{}", decode(4.0));
        assert!((decode(0.1) - 0.01).abs() < 1e-3 && (decode(0.1) - 0.1 / 4.0).abs() > 0.01, "dim: {}", decode(0.1));
        assert!((decode(2.0) - 0.5666).abs() < 1e-3, "{}", decode(2.0));
        let post = CameraFxValues::default().post_chain();
        let (odst, _) = odst_frame(&post, &[], &[], &OdstFrameExtras { view: None, stipple: None, visr: None });
        let halo3 = halo3_frame(&post, &[], &[]);
        let threshold = |frame: &crate::app::model_preview::next::stages::FrameDesc| frame.stages.iter().find(|s| s.name == "halo3 bloom threshold").expect("a threshold").clone();
        let (o, h) = (threshold(&odst), threshold(&halo3));
        assert_ne!(o.kind.full_screen_shader(), h.kind.full_screen_shader(), "ODST draws its own threshold");
        assert_eq!(o.kind.full_screen_constants(), h.kind.full_screen_constants(), "with Halo 3's constants");
        let source = |frame: &crate::app::model_preview::next::stages::FrameDesc, id| {
            frame.shaders.iter().find(|s| Some(s.id()) == id).map(|s| match &s.source {
                StageSource::Wgsl(w) => w.to_string(),
                _ => String::new(),
            })
        };
        let odst_source = source(&odst, o.kind.full_screen_shader()).expect("the ODST threshold's shader is registered");
        assert!(odst_source.contains("odst_decode") && !source(&halo3, h.kind.full_screen_shader()).unwrap_or_default().contains("odst_decode"));
        let module = naga::front::wgsl::parse_str(&odst_source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&odst_source)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(&module).expect("valid");
    }

}
