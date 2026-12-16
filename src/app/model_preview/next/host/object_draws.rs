//! The object draws' tests that build their frame through Baboon's preview (`frame::build_frame` from a
//! `ModelPreviewState`): the draws themselves are blam-render's
//! (`blam_render::render::views::render_object_view_draws`).

use std::sync::{Arc, Mutex};

use eframe::egui;

use blam_render::render::render::ModelGpuFrame;
use blam_render::render::render_plain_object::plain_object_scene;
use blam_render::render::render_scene::Scene;
use blam_render::render::render_stages::{FrameDesc, TargetRef};
use blam_render::render::render_visibility::VisibleSet;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderCache;
use blam_render::render::views::object_view_halo4::H4ObjectFeatures;
use blam_render::render::views::object_view_reach::features::ObjectFeatureSwitches;
use blam_render::render::views::render_object_view::ObjectDraw;
use blam_render::render::views::render_object_view_draws::{FeatureKey, GridUnder, draws_game_passes, feature_key, grid_under_stage, scene_key};
use blam_sim::models::models::LoadedRenderModel;
use crate::app::model_preview::data::model_preview_data;
use crate::app::model_preview::frame::build_frame;
use crate::app::model_preview::state::{ModelPreviewState, ModelRenderMode};
use blam_render::render::render::ModelGpuFrame;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderCache;
use blam_render::render::TargetRef;
use crate::app::model_preview::next::games::halo4::object_frame::{H4CompositeSettings, H4ObjectFeatures, H4ObjectScene, h4_object_scene};  // MERGE: partially used: H4ObjectFeatures
use crate::app::model_preview::next::games::halo_ce::object_frame::CeObjectScene;  // MERGE: partially used: ce_object_frame
use crate::app::model_preview::next::games::halo_ce::object_frame::ce_object_frame;
use blam_render::render::views::object_view_halo1::ce_object_scene_after;
use blam_render::render::views::object_view_reach::features::ObjectFeatureSwitches;  // MERGE: partially used: ObjectFeatureSwitches
use blam_render::render::views::object_view_reach::features::ReachObjectFeatures;
use blam_render::render::render_scene::Scene;
use blam_render::render::render_visibility::VisibleSet;
use blam_render::render::FrameDesc;
use blam_render::render::render_plain_object::plain_object_scene;
use crate::core::game::GameId;

fn frame_of(state: &ModelPreviewState, time: f32) -> ModelGpuFrame {
    let data = model_preview_data("a.model".to_owned(), "a".to_owned(), LoadedRenderModel { game: Some(GameId::Halo3), ..Default::default() }, Vec::new());
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0));
    build_frame(&data, state, rect, time, [0.1, 0.2, 0.3], &[])
}

/// The camera, the time and the background only bake: the key is the
/// same. What the builders read (the batches drawn, the look, Game
/// Shaders, the source) changes it.
#[test]
fn only_what_the_builders_read_rebuilds() {
    let state = ModelPreviewState::default();
    let frame = frame_of(&state, 1.0);
    let key = scene_key(&frame, true);
    let turned = ModelPreviewState { yaw: state.yaw + 0.5, scale: state.scale * 2.0, ..ModelPreviewState::default() };
    let mut later = frame_of(&turned, 9.0);
    later.geometry_id = frame.geometry_id;
    later.mesh_id = frame.mesh_id;
    later.textures_id = frame.textures_id;
    later.background = [0.9, 0.9, 0.9];
    assert_eq!(scene_key(&later, true), key, "camera, time and background only bake");
    let mut fewer = frame.clone();
    fewer.visible_batches.push(7);
    assert_ne!(scene_key(&fewer, true), key, "another batch drawn rebuilds");
    let mut plain = frame.clone();
    plain.game_shaders = !plain.game_shaders;
    assert_ne!(scene_key(&plain, true), key, "Game Shaders rebuilds");
    assert_ne!(scene_key(&frame, false), key, "a source given or taken rebuilds");
    let mut wire = frame;
    wire.render_mode = ModelRenderMode::Wireframe;
    assert_ne!(scene_key(&wire, true), key, "another look rebuilds");
}

/// A game's passes draw only with Game Shaders on, the materials
/// resolved and a textured look; a preview of no game never.
#[test]
fn game_passes_need_game_shaders_textures_and_a_textured_look() {
    let state = ModelPreviewState { game_shaders: true, render_mode: ModelRenderMode::Textured, ..Default::default() };
    let mut frame = frame_of(&state, 0.0);
    frame.textures = Some(Arc::new(Vec::new()));
    frame.game_shaders = true;
    frame.render_mode = ModelRenderMode::Textured;
    assert!(draws_game_passes(&frame));
    let mut off = frame.clone();
    off.game_shaders = false;
    assert!(!draws_game_passes(&off));
    let mut solid = frame.clone();
    solid.render_mode = ModelRenderMode::Solid;
    assert!(!draws_game_passes(&solid));
    let mut unresolved = frame.clone();
    unresolved.textures = None;
    assert!(!draws_game_passes(&unresolved));
    let mut chimp = frame;
    Arc::make_mut(&mut chimp.preview).game = None;
    assert!(!draws_game_passes(&chimp));
}

/// Reach's and Halo 4's scenes freeze the features their builders
/// decide from the frame, so the key carries exactly those decisions
/// (`ObjectFeatureSwitches::of_frame`, `H4ObjectFeatures::of`) and a
/// change in them rebuilds; Halo 3 decides per frame and carries none,
/// nor does a frame that draws no game passes.
#[test]
fn build_time_features_rebuild() {
    let state = ModelPreviewState { game_shaders: true, render_mode: ModelRenderMode::Textured, ..Default::default() };
    let mut frame = frame_of(&state, 0.0);
    frame.textures = Some(Arc::new(Vec::new()));
    frame.game_shaders = true;
    frame.render_mode = ModelRenderMode::Textured;
    let as_game = |frame: &ModelGpuFrame, game: GameId| {
        let mut frame = frame.clone();
        Arc::make_mut(&mut frame.preview).game = Some(game);
        frame
    };
    let reach = as_game(&frame, GameId::HaloReach);
    assert_eq!(feature_key(&reach), Some(FeatureKey::Reach(ObjectFeatureSwitches::of_frame(&reach))));
    let halo4 = as_game(&frame, GameId::Halo4);
    assert_eq!(feature_key(&halo4), Some(FeatureKey::Halo4(H4ObjectFeatures::of(&halo4))));
    assert_eq!(feature_key(&as_game(&frame, GameId::Halo3)), None, "Halo 3 decides per frame");
    let mut off = reach;
    off.game_shaders = false;
    assert_eq!(feature_key(&off), None, "no game passes, no features");
    for game in [GameId::HaloReach, GameId::Halo4] {
        let base = as_game(&frame, game);
        let key = scene_key(&base, true);
        let mut bloom = base.clone();
        bloom.bloom = !bloom.bloom;
        assert_ne!(feature_key(&bloom), feature_key(&base), "{game:?}: the bloom is a build-time feature");
        assert_ne!(scene_key(&bloom, true), key);
        let mut moved = base;
        moved.time += 3.0;
        assert_eq!(scene_key(&moved, true), key, "{game:?}: time alone does not rebuild");
    }
}

/// A stand-in game draw: an empty scene and `desc` as its frame.
struct FakeGame(FrameDesc, Scene);

impl ObjectDraw for FakeGame {
    fn name(&self) -> &'static str {
        "fake"
    }
    fn scene(&self) -> &Scene {
        &self.1
    }
    fn visible(&self) -> VisibleSet {
        VisibleSet::default()
    }
    fn register(&self, _cache: &mut ShaderCache) {}
    fn bake(&self, _frame: &ModelGpuFrame, _size: [u32; 2]) {}
    fn frame_desc(&self, _frame: &ModelGpuFrame, _size: [u32; 2]) -> FrameDesc {
        self.0.clone()
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn notes(&self) -> &[String] {
        &[]
    }
}

/// OBJ-FX: the grid goes under a game's composite (Halo 4's: the stage
/// after the first that clears the LDR's colour), taking the composite's
/// clear to the background, so the composite blends the picture over
/// it; the pass is depth tested without writing the depth the composite
/// reads. Controls: with the grid hidden the game's frame is untouched
/// and no pass is added; a frame with no composite (Halo CE's, which
/// draws straight into the LDR) has the grid after its last stage, depth
/// written, clearing nothing.
#[test]
fn the_grid_goes_under_the_games_composite() {
    use blam_render::render::views::object_view_halo4::h4_object_frame;
    use blam_render::render::views::object_view_halo1::ce_object_frame;
    let state = ModelPreviewState { show_grid: true, ..ModelPreviewState::default() };
    let frame = frame_of(&state, 1.0);
    let wrap = |desc: FrameDesc| GridUnder { game: Arc::new(FakeGame(desc, Scene::default())), plain: Arc::new(plain_object_scene(&frame)), place: Mutex::new(None) };
    let background = [0.1, 0.2, 0.3];
    let h4 = h4_object_frame(background);
    let composite = h4.stages.iter().position(|stage| stage.name == "composite").expect("a composite");
    let under = wrap(h4.clone());
    let desc = under.frame_desc(&frame, [64, 64]);
    assert_eq!(desc.stages.len(), h4.stages.len(), "no stage is added to the game's frame");
    assert!(desc.stages[composite].clear.is_none(), "the composite no longer clears the LDR");
    let passes = under.frame_passes(&frame, [64, 64]);
    assert_eq!(passes.iter().map(|(at, _)| *at).collect::<Vec<_>>(), [composite], "the grid just before the composite");
    assert_eq!(*under.place.lock().unwrap(), Some((composite, h4.stages[composite].clear.as_ref().and_then(|clear| clear.color))), "the composite's clear moves onto the grid");
    let stage = grid_under_stage(Some([0.0, 0.0, 0.0, 1.0]));
    assert!(stage.depth_read_only, "the grid tests the object's depth without writing it");
    assert_eq!(stage.targets.color, [TargetRef::Ldr]);
    // Control: the grid hidden.
    let hidden = frame_of(&ModelPreviewState { show_grid: false, ..ModelPreviewState::default() }, 1.0);
    let untouched = wrap(h4.clone());
    let desc = untouched.frame_desc(&hidden, [64, 64]);
    assert_eq!(desc.stages[composite].clear.as_ref().and_then(|clear| clear.color), h4.stages[composite].clear.as_ref().and_then(|clear| clear.color), "control: no grid, the composite clears");
    assert!(untouched.frame_passes(&hidden, [64, 64]).is_empty(), "control: no grid, no pass");
    // Control: no composite.
    let ce = ce_object_frame(background);
    let after = wrap(ce.clone());
    let desc = after.frame_desc(&frame, [64, 64]);
    assert_eq!(desc.stages.iter().map(|stage| stage.clear.as_ref().and_then(|clear| clear.color)).collect::<Vec<_>>(), ce.stages.iter().map(|stage| stage.clear.as_ref().and_then(|clear| clear.color)).collect::<Vec<_>>(), "control: Halo CE's clears are kept");
    assert_eq!(after.frame_passes(&frame, [64, 64]).iter().map(|(at, _)| *at).collect::<Vec<_>>(), [ce.stages.len()], "control: after Halo CE's last stage");
    assert!(!grid_under_stage(None).depth_read_only && grid_under_stage(None).clear.is_none(), "control: after a frame the grid writes depth and clears nothing");
}
