//! Halo 2's weather particles are blam-render's (`render::render_weather_halo2`);
//! this keeps the kit tests, which read through the kit harness.

#[cfg(test)]
pub(in crate::app::model_preview::next::games::halo2) mod kit_tests {
    #![allow(unused_imports)]
    use blam_render::render::render_weather_halo2::*;
    use std::collections::HashMap;
    use std::fmt::Write as _;
    use std::sync::{Arc, Mutex, PoisonError};
    use blam_sim::render::render_weather_halo2::{TagWind, WeatherCamera, WeatherLive, WeatherParticle, WeatherParticleSystem, WindModel, weather_fade};
    use blam_render::render::render_structure_halo2::bitmap_texture;
    use blam_render::render::screen_postprocess_halo2::H2ScreenStage;
    use blam_render::render::screen_postprocess_halo2::screen_stage;
    use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
    use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
    use blam_sim::render::render_view::View;
    use blam_render::rasterizer::rasterizer_states::BlendKey;
    use blam_render::rasterizer::rasterizer_states::CompareKey;
    use blam_render::rasterizer::rasterizer_states::CullKey;
    use blam_render::rasterizer::rasterizer_sampler_state_cache::Filter;
    use blam_render::rasterizer::rasterizer_states::PassState;
    use blam_render::rasterizer::rasterizer_sampler_state_cache::SamplerState;
    use blam_render::rasterizer::rasterizer_states::ShaderId;
    use blam_render::render_methods::render_method_submit::MaterialTexture;
    use blam_render::render_methods::render_method_submit::StorageData;
    use blam_render::render_methods::render_method_submit::DrawContext;
    use blam_render::render_methods::render_method_submit::EntryName;
    use blam_render::render_methods::render_method_submit::MaterialPasses;
    use blam_render::render_methods::render_method_submit::PassRef;
    use blam_render::render_methods::render_method_submit::VertexKind;
    use blam_render::render::render_visibility::VisibleSet;
    use blam_render::render::render_stages::DrawOrder;
    use blam_render::render::render_stages::FrameDesc;
    use blam_render::render::render_stages::PassFilter;
    use blam_render::render::render_stages::Select;
    use blam_render::render::render_stages::StageDesc;
    use blam_render::render::render_stages::StageKind;
    use blam_render::render::render_stages::StageView;
    use blam_render::render::render_stages::TargetRef;
    use blam_render::render::render_stages::TargetSet;
    use blam_shade::dxbc::{Library, Role};
    use blam_shade::interface::{Attribute, StorageBinding, UniformBlock, ValueType};
    use blam_tags::tag_file_backends::TagSource;
    use blam_sim::render::render_weather_halo2::{WeatherCorner, WeatherKind};

    /// The Halo 2 kit's folder holding its executables (`halo2_tag_test.exe`,
    /// the DXBC scan's root): skipped without `BLAM_TEST_H2EK`, a failure
    /// when it is set and the executable is missing (no vacuous pass).
    pub(in crate::app::model_preview::next::games::halo2) fn kit_exe_root() -> Option<std::path::PathBuf> {
        let root = crate::core::test_kits::h2ek_tags().parent().map(std::path::Path::to_path_buf)?;
        let exe = root.join("halo2_tag_test.exe");
        if exe.is_file() {
            Some(root)
        } else {
            crate::core::test_kits::skip_missing("BLAM_TEST_H2EK", &exe);
            None
        }
    }

    /// The kit's weather blobs translate and re-bind (`weather.tinted`
    /// binds one texture, the vertex colour blob none).
    #[test]
    fn kit_weather_roles_bind() {
        let Some(root) = kit_exe_root() else { return };
        let library = blam_shade::dxbc::scan::cached(&root);
        let tinted = screen_stage(&library, Role::WeatherTinted).expect("weather.tinted");
        let plain = screen_stage(&library, Role::VertexColor).expect("shared.vertex_color");
        eprintln!("NOTE weather.tinted slots {:?} rows {}; vertex colour slots {:?}", tinted.texture_slots, tinted.rows, plain.texture_slots);
        assert_eq!(tinted.texture_slots.len(), 1);
        assert!(plain.texture_slots.is_empty());
    }

    /// The material keeps its field between draws (`M 0x6ACD90`): turned
    /// with the clock standing, the flakes stay in the world, so their
    /// corners move on the screen; the control, the still corners rebuilt
    /// from the turned camera, sit where they did on the screen. With time
    /// they fall.
    #[test]
    fn kit_weather_flakes_stay_in_the_world() {
        use blam_sim::render::render_weather_halo2::{WeatherKind, WeatherWind, weather_corners, weather_field, weather_world_to_camera};
        let Some(root) = kit_exe_root() else { return };
        let library = blam_shade::dxbc::scan::cached(&root);
        let source = TagSource::LooseFolder { root: crate::core::test_kits::h2ek_tags(), game: Some(blam_tags::game::GameId::Halo2), definitions_root: crate::core::bundled::locate_definitions_root() };
        // 06a's snow_light, as the tag reads (its kit test in blam-sim).
        let wind = WeatherWind { turbulence_scale: [1.0, 1.0, 0.0], turbulence_rate: 1.0, gravity: 9.8, ..WeatherWind::default() };
        let system = WeatherParticleSystem {
            sprites: Some(blam_tags_definitions::runtime::TagReference { group: Some(u32::from_be_bytes(*b"bitm")), path: "scenarios\\bitmaps\\solo\\sentinelhq\\snow_flake_dark".to_owned() }),
            view_box: [5.0; 3],
            max_velocity: 0.9,
            mass: (0.5, 1.0),
            size: (0.01, 0.02),
            max_particles: 256,
            kind: WeatherKind::Snow,
            wind,
            ..WeatherParticleSystem::default()
        };
        let weather = blam_sim::render::render_weather_halo2::WeatherSystem { turbulence_scale: wind.turbulence_scale, turbulence_rate: 1.0, gravity: 9.8, ..Default::default() };
        let field: Arc<[WeatherParticle]> = Arc::from(weather_field(&weather, &system, 5));
        let material = H2WeatherMaterial::new(&library, &source, 0, system.clone(), Arc::clone(&field), 3.0, Arc::default()).expect("snow material");
        let positions = |bytes: &[u8]| -> Vec<[f32; 3]> {
            let float = |i: usize| f32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap());
            // Each sprite's centre: the mean of its six corners (they face
            // the camera, so the corners themselves turn with it).
            (0..bytes.len() / (CORNER_FLOATS * 4))
                .step_by(6)
                .map(|c| std::array::from_fn(|k| (0..6).map(|n| float((c + n) * CORNER_FLOATS + k)).sum::<f32>() / 6.0))
                .collect()
        };
        let mut free = blam_sim::camera::flying_camera::FlyingCamera::default();
        let first = free.view([640, 480]);
        let before = positions(&material.corners(&first, 2.0));
        free.yaw += 0.3;
        let turned = free.view([640, 480]);
        let after = positions(&material.corners(&turned, 2.0));
        let same = |a: &[f32; 3], b: &[f32; 3]| (0..3).all(|k| (a[k] - b[k]).abs() < 1e-4);
        let kept = before.iter().zip(&after).filter(|(a, b)| same(a, b)).count();
        eprintln!("NOTE turned 0.3 rad: {kept} of {} sprites kept their world place", before.len());
        assert!(kept > before.len() / 2, "the flakes stay in the world: {kept}");
        // On the screen they moved: a kept corner's camera-space x changed.
        let (a, _) = before.iter().zip(&after).find(|(a, b)| same(a, b)).expect("one kept");
        let (c0, c1) = (weather_world_to_camera(&weather_camera(&first), *a), weather_world_to_camera(&weather_camera(&turned), *a));
        assert!((c0[0] - c1[0]).abs() > 0.05, "{c0:?} → {c1:?}");
        // The control: the old still corners are screen-locked.
        let still = |view: &View| weather_corners(&system, &field, &weather_camera(view), 1.0);
        let (s0, s1) = (still(&first)[0].position, still(&turned)[0].position);
        let (k0, k1) = (weather_world_to_camera(&weather_camera(&first), s0), weather_world_to_camera(&weather_camera(&turned), s1));
        assert!((0..3).all(|i| (k0[i] - k1[i]).abs() < 1e-3), "screen-locked: {k0:?} {k1:?}");
        // Time: a quarter second on, most flakes are lower (or wrapped).
        let later = positions(&material.corners(&turned, 2.25));
        let lower = after.iter().zip(&later).filter(|(a, b)| b[2] < a[2]).count();
        assert!(lower > after.len() / 2, "they fall: {lower} of {}", after.len());
    }
}
