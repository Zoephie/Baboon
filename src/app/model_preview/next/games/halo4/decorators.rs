//! Halo 4's decorators: the kit tests that read through Baboon's kits, and
//! the wind test every game's decorators share. The draw is blam-render's
//! `decorators::decorators_halo4`; the LOD and the wind are blam-sim's
//! `decorators::decorator_draw_halo4` and `scenario::wind_halo4`.
//!
//! Test host only.

#![cfg(test)]

#[allow(unused_imports)]
use blam_render::decorators::decorators_halo4::*;
#[allow(unused_imports)]
use blam_render::decorators::decorators_reach::decorator_layout;
#[allow(unused_imports)]
use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
#[allow(unused_imports)]
use blam_render::rasterizer::rasterizer_shader_definitions_halo4::H4Shaders;
#[allow(unused_imports)]
use blam_shade::hlsl::emit::Stage;
#[allow(unused_imports)]
use blam_shade::shader_compiler::material_shader_halo4::ExplicitStage;
use blam_render::rasterizer::rasterizer_shader_definitions_halo4::h4_explicit_path;
#[allow(unused_imports)]
use blam_sim::decorators::decorator_draw_halo4::decorator_tan_half_fov;
#[allow(unused_imports)]
use blam_sim::render::render_view::View;
use blam_sim::scenario::wind_halo4::{H4WindClock, WindRule};
#[allow(unused_imports)]
use crate::app::model_preview::load::TagReader;

/// The world-space xy a decorator vertex moves by in the wind, as
/// `decorators.hlsl`'s `DECORATOR_WIND` block computes it (shared by Halo 3,
/// ODST, Reach and Halo 4): `w = (sample(xy·wind_data.z + wind_data.xy).xy
/// · wind_data2.z + wind_data2.xy) · motion · saturate(z)`, then `w ·
/// height_scale`, `height_scale = √(h / (h + |w|²))`, `h = scale·z + 0.01`.
/// `sample` stands for the gust texture. For tests: the shader itself is
/// what draws.
pub fn decorator_wind_offset(constants: [[f32; 4]; 2], sample: &dyn Fn([f32; 2]) -> [f32; 2], instance_xy: [f32; 2], vertex_z: f32, motion: f32, instance_scale: f32) -> [f32; 2] {
    let [data, data2] = constants;
    let gust = sample([instance_xy[0] * data[2] + data[0], instance_xy[1] * data[2] + data[1]]);
    let motion = motion * vertex_z.clamp(0.0, 1.0);
    let wind = [(gust[0] * data2[2] + data2[0]) * motion, (gust[1] * data2[2] + data2[1]) * motion];
    let h = instance_scale * vertex_z + 0.01;
    let height_scale = (h / (h + wind[0] * wind[0] + wind[1] * wind[1])).sqrt();
    [wind[0] * height_scale, wind[1] * height_scale]
}

/// The wind test every game's decorators share (Halo 3, ODST, Reach): the
/// kit's `scenario` (BSP 0's wind) read as the level reads it, its
/// constants at two moments fed through the shader's wind
/// ([`decorator_wind_offset`]) with a gust texture that varies: a vertex
/// moves between them. Controls: a standing clock (the same moment again,
/// Animate off) gives the same offset; a level without a wind gives none;
/// and `rule`'s scroll is the game's (Halo 3 along the wind, Reach
/// against it: one step from zero of each sums to 2²⁰). `None` where the
/// kit is missing.
pub(crate) fn wind_moves_decorators(game: crate::core::game::GameId, scenario: &str, rule: WindRule) -> Option<()> {
    let tags = crate::core::test_kits::kit_tags(game);
    let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
    if !file.is_file() {
        crate::core::test_kits::skip_missing_kit_file(game.as_str(), &file);
        return None;
    }
    let p = crate::core::source::store::loose_tags(&tags, game, &crate::core::bundled::locate_definitions_root());
    let wind = H4DecoratorWind::read_gen3(&p, scenario, rule, &mut |_| None);
    let (_, bsp_wind) = wind.by_bsp.iter().find(|(b, _)| *b == 0).unwrap_or_else(|| panic!("{scenario}: BSP 0 names a wind"));
    assert!(wind.default.is_some(), "the globals' default wind reads");
    let gust = |uv: [f32; 2]| [(uv[0] * std::f32::consts::TAU).sin() * 0.5 + 0.5, (uv[1] * std::f32::consts::TAU).cos() * 0.5 + 0.5];
    let offset = |c: [[f32; 4]; 2]| decorator_wind_offset(c, &gust, [12.3, -4.5], 1.0, 0.8, 1.0);
    let early = wind.constants_at(Some(0), 1.0);
    let late = wind.constants_at(Some(0), 3.0);
    let held = wind.constants_at(Some(0), 3.0);
    let (a, b) = (offset(early), offset(late));
    eprintln!("{scenario}: wind_data {early:?} -> {late:?}; offset {a:?} -> {b:?}");
    assert!(early.iter().flatten().chain(late.iter().flatten()).all(|v| v.is_finite()), "finite constants");
    assert!((late[1][3] - 3.0).abs() < 0.04, "wind_data2.w is the wind's time");
    assert!(a[0].hypot(a[1]) > 1e-4 || b[0].hypot(b[1]) > 1e-4, "the wind bends the decorator");
    assert!((a[0] - b[0]).hypot(a[1] - b[1]) > 1e-4, "the decorator vertex moves between 1 s and 3 s");
    assert_eq!(late, held, "control: a standing clock holds the wind");
    // Control: a camera in a BSP naming no wind (none here) takes nothing.
    let still = H4DecoratorWind { rule, default_outside_bsps_only: true, ..H4DecoratorWind::default() };
    assert_eq!(offset(still.constants_at(Some(0), 3.0)), [0.0, 0.0], "control: no wind, no motion");
    // The scroll's sign: one step of each rule from zero.
    let (mut along, mut against) = (H4WindClock::default(), H4WindClock::default());
    along.step_by(bsp_wind, 0.25, WindRule::Halo3);
    against.step_by(bsp_wind, 0.25, WindRule::Reach);
    for k in 0..2 {
        let sum = (along.scroll[k] + against.scroll[k]) & 0xF_FFFF;
        assert!(sum <= 1 || sum == 0xF_FFFF, "the rules scroll opposite ways: {along:?} {against:?}");
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `f` and `S`: a whole-screen view's backbuffer quotients are 1 and 1
    /// at every size (the game divides the backbuffer's size, not 1080 and
    /// 1920, by the window's), so 1920×1080, 1280×720 and an 800×600 panel
    /// all give tan(vfov/2). The control: the old literal division gave the
    /// 800×600 panel 1.5·tan, drawing its decorators at 2/3 the distance.
    /// The LOD's lens: with one (an object preview's draws) it is what they
    /// measure with; without (a level) the free camera's view gives its own
    /// tan(vfov/2) (the control). The object preview's own view is no lens:
    /// read as one, its `[1][1]` measures a million times too far (GL-P1).
    #[test]
    fn an_object_preview_measures_through_its_lens() {
        use crate::app::model_preview::data::{model_preview_data};
        use blam_sim::models::models::LoadedRenderModel;
        use crate::app::model_preview::frame::build_frame;
        use crate::app::model_preview::state::ModelPreviewState;
        let free = blam_sim::camera::flying_camera::FlyingCamera { fov_y: 78f32.to_radians(), ..Default::default() }.view([1280, 720]);
        assert!((decorator_tan_half_fov(None, &free) - 39f32.to_radians().tan()).abs() < 1e-4, "control: a level's view");
        let lens = (crate::app::model_preview::common::camera::PERSPECTIVE_FOV_Y * 0.5).tan();
        assert_eq!(decorator_tan_half_fov(Some(lens), &free), lens);
        let data = model_preview_data("a.model".to_owned(), "a".to_owned(), LoadedRenderModel::default(), Vec::new());
        let rect = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, eframe::egui::vec2(64.0, 64.0));
        let frame = build_frame(&data, &ModelPreviewState::default(), rect, 0.0, [0.0; 3], &[]);
        let object = View::of_orbit(&frame.camera, [64, 64]);
        assert!(decorator_tan_half_fov(None, &object) > 1000.0, "the preview's view read as a lens: {}", decorator_tan_half_fov(None, &object));
        assert_eq!(decorator_tan_half_fov(Some(lens), &object), lens);
        assert_eq!(H4DecoratorWind::default().with_lens(lens).lens, Some(lens));
    }

    /// With `BLAM_TEST_H4EK`: every decorator explicit shader and 144 build
    /// their passes (naga-validated), and the decorator's integer
    /// `POSITION1` is in its layout as an integer.
    #[test]
    fn halo4_decorator_passes_build() {
        use crate::app::model_preview::harness::kit::kit_source;
        use crate::core::game::GameId;
        use blam_shade::hlsl::naga_check::naga_check;
        let Some(source) = kit_source(GameId::Halo4) else {
            eprintln!("halo4_decorator_passes_build: kit skipped (no Halo 4 kit)");
            return;
        };
        let mut shaders = H4Shaders::new(&crate::app::model_preview::load::render_host::render_host(), &source);
        let reader = TagReader::new(&source);
        let mut built = 0;
        let mut failures = Vec::new();
        for (k, index) in DECORATOR_EXPLICIT.iter().enumerate() {
            let paths = h4_explicit_path(&reader, *index, ExplicitStage::Vertex).and_then(|v| Ok((v, h4_explicit_path(&reader, *index, ExplicitStage::Pixel)?)));
            let made = paths.and_then(|(v, p)| translated_pass(&mut shaders, &v, &p, "_default", ("decorator", "decorator"), &["POSITION1"], &decorator_sampler_group, "test"));
            match made {
                Ok((stages, ..)) => {
                    for stage in &stages {
                        let StageSource::Glsl { source, fragment } = &stage.source else { continue };
                        if let Err(e) = naga_check(source, if *fragment { Stage::Pixel } else { Stage::Vertex }) {
                            failures.push(format!("{k}: {e}"));
                        }
                    }
                    built += 1;
                }
                Err(e) => failures.push(format!("explicit {index}: {e}")),
            }
        }
        let composite = H4SinglePassComposite::new(&mut shaders, &source);
        eprintln!("NOTE decorators: {built} of 7 explicit passes built; composite {}", if composite.is_ok() { "built" } else { "failed" });
        for f in &failures {
            eprintln!("NOTE FAIL {f}");
        }
        assert!(failures.is_empty());
        assert!(composite.is_ok(), "{:?}", composite.err());
        let position1 = decorator_layout().attributes.iter().find(|a| a.offset == 36).map(|a| a.format);
        assert_eq!(position1, Some(blam_render::rasterizer::rasterizer_vertex_definitions::VertexFormat::Uint32));
    }

    /// Halo 4's decorators sway in the level's wind on the scene clock (its
    /// update is Reach's rule); controls in [`wind_moves_decorators`].
    #[test]
    fn halo4_decorators_sway_in_the_levels_wind() {
        let _ = wind_moves_decorators(crate::core::game::GameId::Halo4, "levels\\multi\\ca_canyon\\ca_canyon", WindRule::Reach);
    }
}
