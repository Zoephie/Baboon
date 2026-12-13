//! The View menus' toggles (`panel/view_menu.rs`) on the wgpu renderer: each
//! toggle that changes the picture the object view draws, flipped on a kit
//! model of a game it applies to, must change the picture
//! (`next::harness::object_shot`, the view's own draws). The model is
//! loaded as the panel loads it (`harness::shot::shot_frame`); the toggle is
//! flipped on its state and the frame built again as the viewport builds it
//! (`build_frame`).
//!
//! Each case's control is the picture with the toggle as it was, which must
//! disagree with the flipped one by [`MIN_CHANGED`] pixels; the same state
//! shot twice must agree, so a difference is the toggle's and not noise.
//!
//! Not here, with why: the markers, errors, bounding sphere and armature are
//! egui's painter over the picture, not the renderer's (the viewport's own
//! tests); Show Unsaved Edits changes what loads, not the frame; the
//! collision and physics layers and the levels of detail load on the
//! overlay worker, which a shot frame does not run.

use crate::app::model_preview::frame::build_frame;
use crate::app::model_preview::harness::kit::kit_source;
use crate::app::model_preview::harness::shot::{SHOT_SIZE, Shot, ShotFrame, ShotOptions, shot_frame};
use crate::app::model_preview::next::gpu::Gpu;
use crate::app::model_preview::next::harness::device;
use crate::app::model_preview::next::harness::object_shot::shoot_object;
use crate::app::model_preview::common::grid::preview_background;
use crate::app::model_preview::state::{ModelPreviewBackground, ModelPreviewState, ModelShading};
use crate::core::game::GameId;
use crate::core::source::TagSource;
use eframe::egui;

/// The fewest pixels a toggle must change.
const MIN_CHANGED: usize = 200;

/// The time every frame is drawn at.
const TIME: f32 = 1.5;

/// One toggle on one model: the menu's label, the model, whether it loads
/// with Game Shaders, the fit's scale (`None`: the panel's), what is set
/// before either picture (`None`: nothing), and the flip.
struct Case {
    toggle: &'static str,
    game: GameId,
    model: &'static str,
    kind: &'static str,
    shaders: bool,
    scale: Option<f32>,
    setup: Option<fn(&mut ModelPreviewState)>,
    flip: fn(&mut ModelPreviewState),
}

const H3_CHIEF: &str = "objects\\characters\\masterchief\\masterchief";
const H2_CHIEF: &str = "objects\\characters\\masterchief\\masterchief";

const fn case(toggle: &'static str, game: GameId, model: &'static str, kind: &'static str, shaders: bool, flip: fn(&mut ModelPreviewState)) -> Case {
    Case { toggle, game, model, kind, shaders, scale: None, setup: None, flip }
}

/// Every toggle the renderer draws, with a model it shows on.
const CASES: &[Case] = &[
    // The shading menu, on a textured load: its shadings and overlays.
    case("Shading: Solid", GameId::Halo3, H3_CHIEF, "biped", false, |state| {
        state.set_shading(ModelShading::Solid);
    }),
    case("Shading: Wireframe", GameId::Halo3, H3_CHIEF, "biped", false, |state| {
        state.set_shading(ModelShading::Wireframe);
    }),
    case("Wireframe", GameId::Halo3, H3_CHIEF, "biped", false, |state| {
        let on = state.wireframe_overlay();
        state.set_wireframe_overlay(!on);
    }),
    // On the wireframe shading, which has no fill to hide the far side:
    // its edges (back faces, from here) draw only with Render Backfaces on.
    // (Zoomed 20 times into the Chief, as the GL gate shot it, the eye sits
    // between the legs and sees no back face either way.)
    Case {
        setup: Some(|state| {
            state.set_shading(ModelShading::Wireframe);
        }),
        ..case("Render Backfaces", GameId::Halo3, H3_CHIEF, "biped", false, |state| state.show_backfaces = !state.show_backfaces)
    },
    // Game Shaders' own options, each on a game it applies to.
    case("Default Lights", GameId::Halo2, H2_CHIEF, "biped", true, |state| state.default_lights = !state.default_lights),
    case("PRT", GameId::Halo3, H3_CHIEF, "biped", true, |state| state.prt = !state.prt),
    case("Light Follows Camera", GameId::Halo2, H2_CHIEF, "biped", true, |state| {
        // Enabled only with Default Lights off, which places the lights itself.
        state.default_lights = false;
        state.light_follows_camera = !state.light_follows_camera;
    }),
    case("Active Camo", GameId::HaloCe, "characters\\cyborg\\cyborg", "biped", true, |state| state.active_camo = !state.active_camo),
    case("Bloom", GameId::Halo3, H3_CHIEF, "biped", true, |state| state.bloom = !state.bloom),
    case("Self Shadow", GameId::Halo3, H3_CHIEF, "biped", true, |state| state.self_shadow = !state.self_shadow),
    // The View menu.
    case("Show Grid", GameId::Halo3, H3_CHIEF, "biped", false, |state| state.show_grid = !state.show_grid),
    case("Background Color: White", GameId::Halo3, H3_CHIEF, "biped", false, |state| state.background = ModelPreviewBackground::White),
    case("Background Color: Green Screen", GameId::Halo3, H3_CHIEF, "biped", false, |state| state.background = ModelPreviewBackground::GreenScreen),
    case("Perspective Projection", GameId::Halo3, H3_CHIEF, "biped", false, |state| state.perspective = !state.perspective),
    // The header's layer toggles.
    case("Render Model", GameId::Halo3, H3_CHIEF, "biped", false, |state| state.show_render = !state.show_render),
    case("Imposter", GameId::HaloReach, "objects\\vehicles\\covenant\\banshee\\banshee", "vehicle", false, |state| state.show_imposter = !state.show_imposter),
];

/// `state`'s frame of `loaded`, as the viewport builds it, shot through the
/// object view's draws.
fn shoot(gpu: &Gpu, source: &TagSource, loaded: &ShotFrame, state: &ModelPreviewState) -> Vec<u8> {
    let background = state.background.color(preview_background(&egui::Visuals::dark()));
    let frame = build_frame(&loaded.data, state, loaded.rect, TIME, background, &[]);
    let (shot, notes) = shoot_object(gpu, Some(source), &frame, SHOT_SIZE).unwrap_or_else(|why| panic!("the draws did not build: {why}"));
    for note in notes {
        eprintln!("NOTE {note}");
    }
    shot.ldr
}

fn changed(a: &[u8], b: &[u8]) -> usize {
    a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0.iter()).filter(|(a, b)| a[..3] != b[..3]).count()
}

/// Each toggle changes the picture the wgpu renderer draws, and the same
/// state drawn twice does not (see the module doc).
#[test]
fn every_view_toggle_changes_the_wgpu_picture() {
    let Some(gpu) = device::gpu_for("every_view_toggle_changes_the_wgpu_picture") else { return };
    let mut failures = Vec::new();
    let mut ran = 0;
    for case in CASES {
        let Some(source) = kit_source(case.game) else {
            eprintln!("{}: skipped, no {:?} kit", case.toggle, case.game);
            continue;
        };
        let shot = Shot { model: case.model.to_owned(), shaders: case.shaders, lights: true, yaw: 0.6, pitch: 0.25, kind: Some(case.kind.to_owned()) };
        let options = ShotOptions { scale: case.scale, time: TIME, ..ShotOptions::new(case.game) };
        let mut loaded = shot_frame(&source, &shot, &options);
        if let Some(setup) = case.setup {
            setup(&mut loaded.state);
        }
        let before = shoot(gpu, &source, &loaded, &loaded.state);
        let again = shoot(gpu, &source, &loaded, &loaded.state);
        (case.flip)(&mut loaded.state);
        let after = shoot(gpu, &source, &loaded, &loaded.state);
        let (noise, toggled) = (changed(&before, &again), changed(&before, &after));
        eprintln!("{} ({:?} {}): {toggled} pixels changed; {noise} drawn again", case.toggle, case.game, case.model);
        // `BABOON_APP_SHOTS` keeps each case's two pictures, to look at.
        if let Some(dir) = std::env::var_os("BABOON_APP_SHOTS") {
            let stem: String = case.toggle.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
            let dir = std::path::Path::new(&dir).join("view_menu_gate");
            crate::app::model_preview::harness::shot::save_shot_png(&dir.join(format!("{stem}_before.png")), &before);
            crate::app::model_preview::harness::shot::save_shot_png(&dir.join(format!("{stem}_after.png")), &after);
        }
        if noise != 0 {
            failures.push(format!("{}: the same state drew {noise} pixels differently: the comparison is noise", case.toggle));
        }
        if toggled < MIN_CHANGED {
            failures.push(format!("{}: the toggle changed {toggled} pixels", case.toggle));
        }
        ran += 1;
    }
    eprintln!("{ran} of {} toggles checked", CASES.len());
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Game Shaders against Textured, two loads of the model (the choice
/// reads the preview again): their pictures differ, where two Textured
/// loads (the control) agree.
#[test]
fn the_game_shaders_choice_changes_the_wgpu_picture() {
    let Some(gpu) = device::gpu_for("the_game_shaders_choice_changes_the_wgpu_picture") else { return };
    let Some(source) = kit_source(GameId::Halo3) else { return };
    let options = ShotOptions { time: TIME, ..ShotOptions::new(GameId::Halo3) };
    let load = |shaders: bool| {
        let shot = Shot { model: H3_CHIEF.to_owned(), shaders, lights: true, yaw: 0.6, pitch: 0.25, kind: Some("biped".to_owned()) };
        let loaded = shot_frame(&source, &shot, &options);
        shoot(gpu, &source, &loaded, &loaded.state)
    };
    let (textured, again, shaded) = (load(false), load(false), load(true));
    let (noise, toggled) = (changed(&textured, &again), changed(&textured, &shaded));
    eprintln!("Game Shaders: {toggled} pixels changed; two Textured loads differ at {noise}");
    assert_eq!(noise, 0, "two Textured loads agree");
    assert!(toggled >= MIN_CHANGED, "Game Shaders changed {toggled} pixels");
}
