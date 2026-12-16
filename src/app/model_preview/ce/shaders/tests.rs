use super::glass::decal_bias;
use crate::core::source::TagSource;
use super::*;
use crate::app::export::load_referenced_tag_from_source;
use blam_render::harness::glslang::assert_links_under_glslang;
use blam_render::harness::glslang::glslang_missing;
use crate::app::model_preview::harness::kit::{kit_root, kit_source, kit_source_at};
use crate::core::game::GameId;
use blam_sim::tag_files::tag_options_halo1::CeOption;
use blam_sim::tag_files::tag_options_halo1::FadeMode;
use blam_sim::tag_files::tag_options_halo1::PeriodicFunction;
use blam_sim::render_methods::render_method_options_halo1::ChicagoFunction;
use std::sync::Arc;

/// With `BLAM_TEST_HCEEK`: every `ShaderModel` the game can ask for links
/// with its stage.
#[test]
fn every_model_shader_links_with_its_stage() {
    let Some(root) = kit_root(GameId::HaloCe) else {
        return;
    };
    if glslang_missing() {
        return;
    }
    let source = kit_source_at(root, GameId::HaloCe);
    let common = read_common(&crate::app::model_preview::load::TagReader::new(&source))
        .expect("the kit's model shader translates");
    let vertex = Dx9VertexStage::CeModel.source(PASS_GLSL_VERSION);
    for (environment, mask, function, before) in (0..2).flat_map(|environment| {
        (0..9).flat_map(move |mask| {
            (0..3).flat_map(move |function| {
                [true, false].map(move |before| (environment, mask, function, before))
            })
        })
    }) {
        let call = format!("ShaderModel(i, {environment}, {mask}, {function}, {before}, false)");
        assert_links_under_glslang(&call, &vertex, &common.entry(&call));
    }
}

/// A kit with no globals says why it has no camouflage, for the footer,
/// rather than leaving Active Camo to draw the plain model unexplained.
#[test]
fn camo_without_globals_says_why() {
    let kit = crate::core::test_kits::unique_temp_dir("ce_camo_no_globals");
    let tags = kit.join("tags");
    std::fs::create_dir_all(&tags).unwrap();
    let source = TagSource::LooseFolder {
        root: tags,
        game: Some(crate::core::game::GameId::HaloCe),
        definitions_root: crate::core::bundled::locate_definitions_root(),
    };
    let Err(error) = read_ce_camo_settings(&crate::app::model_preview::load::TagReader::new(&source)) else {
        panic!("no globals, no camo");
    };
    assert!(error.contains("globals"), "{error}");
}

/// With `BLAM_TEST_HCEEK`: the kit's camouflage reads and links.
#[test]
fn active_camo_links_with_its_stage() {
    let Some(root) = kit_root(GameId::HaloCe) else {
        return;
    };
    if glslang_missing() {
        return;
    }
    let source = kit_source_at(root, GameId::HaloCe);
    let settings = read_ce_camo_settings(&crate::app::model_preview::load::TagReader::new(&source))
        .expect("the kit's camo reads");
    assert!(settings.refraction > 0.0);
    assert!(settings.distortion.is_some());
    let pass = ce_camo_pass(&settings, false, &mut |_, _| None);
    let vertex = pass.stage.source(PASS_GLSL_VERSION);
    assert_links_under_glslang("the camo pass", &vertex, &pass.fragment);
}

/// With `BLAM_TEST_HCEEK`: every transparent shader in the kit translates
/// and links with its stage.
#[test]
fn every_transparent_shader_links_with_its_stage() {
    let Some(root) = kit_root(GameId::HaloCe) else {
        return;
    };
    if glslang_missing() {
        return;
    }
    let tags = root;
    let source = kit_source_at(tags.clone(), GameId::HaloCe);
    let mut folders = vec![tags.clone()];
    let mut drawn = std::collections::HashSet::new();
    let mut shaders = 0;
    // One translation of each file and defines, as a resolve keeps them.
    let mut translated = CeTranslated::default();
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            let extension = path
                .extension()
                .and_then(|name| name.to_str())
                .unwrap_or("");
            let Some((_, group)) = LAYER_GROUPS
                .iter()
                .chain(&SINGLE_GROUPS)
                .find(|(name, _)| *name == extension)
            else {
                continue;
            };
            let relative = path.strip_prefix(&tags).unwrap().with_extension("");
            let relative = relative.to_string_lossy().replace('/', "\\");
            let tag =
                load_referenced_tag_from_source(&source, &relative, extension, **group).unwrap();
            shaders += 1;
            let passes = ce_transparent_passes(
                &crate::app::model_preview::load::TagReader::new(&source),
                tag.root(),
                **group,
                &mut |_, kind| match kind {
                    SamplerKind::Cube => Some(Arc::new(Image::cube_of(1, std::array::from_fn(|_| vec![0; 4])))),
                    SamplerKind::Volume => None,
                    SamplerKind::Texture2D => Some(flat(WHITE)),
                },
                &mut translated,
                &mut Vec::new(),
            )
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
            assert!(!passes.is_empty(), "{} has no passes", path.display());
            for pass in passes {
                if !drawn.insert((pass.stage, pass.fragment.to_string())) {
                    continue;
                }
                let vertex = pass.stage.source(PASS_GLSL_VERSION);
                let name = path.display().to_string();
                assert_links_under_glslang(&name, &vertex, &pass.fragment);
            }
        }
    }
    assert!(shaders > 100, "only {shaders} shaders");
    eprintln!("{shaders} shaders, {} programs", drawn.len());
}

#[test]
fn periodic_functions_keep_their_shape_and_range() {
    assert_eq!(periodic_evaluate(PeriodicFunction::One, 0.3), 1.0);
    assert_eq!(periodic_evaluate(PeriodicFunction::Zero, 0.3), 0.0);
    // Cosine starts at its peak; a slide at nothing, and it wraps.
    assert!(periodic_evaluate(PeriodicFunction::Cosine, 0.0) > 0.99);
    assert!(periodic_evaluate(PeriodicFunction::Slide, 0.0) < 0.01);
    for (function, _) in &PeriodicFunction::NAMED[2..] {
        for step in 0..4096 {
            let value = periodic_evaluate(*function, step as f32 * 0.037);
            assert!((0.0..=1.0).contains(&value), "{function:?} gave {value}");
        }
    }
}

fn map(waves: [TextureWave; 3], sources: [Option<usize>; 3]) -> CeMapAnimation {
    CeMapAnimation {
        row: 0,
        sources,
        waves,
        center: [0.5, 0.5],
        scale: [2.0, 3.0],
        offset: [0.0; 2],
        rotation: 0.0,
    }
}

#[test]
fn a_full_turn_of_rotation_leaves_the_rows_square() {
    let still = TextureWave {
        function: PeriodicFunction::One,
        period: 1.0,
        phase: 0.0,
        scale: 360.0,
    };
    let idle = TextureWave {
        function: PeriodicFunction::Zero,
        period: 1.0,
        phase: 0.0,
        scale: 1.0,
    };
    let animation = map([idle.clone(), idle, still], [None; 3]);
    let mut rows = [[0.0; 4]; DX9_TEXTURE_ROWS];
    animation.apply(&mut rows, 1.0, &[0.0; 4]);
    assert_eq!(rows[0], [2.0, 0.0, 0.0, 0.0]);
    assert_eq!(rows[1], [0.0, 3.0, 0.0, 0.0]);
    assert!(!animation.moves(&[0.0; 4]));
}

#[test]
fn scrolling_moves_and_an_input_that_rests_does_not() {
    let scroll = TextureWave {
        function: PeriodicFunction::Slide,
        period: 2.0,
        phase: 0.0,
        scale: 1.0,
    };
    let idle = TextureWave {
        function: PeriodicFunction::One,
        period: 1.0,
        phase: 0.0,
        scale: 1.0,
    };
    let mut animation = map([scroll, idle.clone(), idle], [None; 3]);
    assert!(animation.moves(&[0.0; 4]));
    animation.sources[0] = Some(0);
    assert!(!animation.moves(&[0.0; 4]));
    assert!(animation.moves(&[1.0, 0.0, 0.0, 0.0]));

    // A pass asks with the outputs as they stand, so an output resting
    // away from 0 keeps its map scrolling.
    let pass = CeModelAnimation {
        maps: vec![animation],
        ..Default::default()
    };
    assert!(!PassAnimation::moves(&pass));
    assert!(pass.moves_with(&[0.5, 0.0, 0.0, 0.0]));
    assert!(!pass.moves_with(&[0.0; 4]));
}

/// With `BLAM_TEST_HCEEK`: the blink reads `A out`, so eyes with no object
/// behind them stay open and its output shuts them.
#[test]
fn an_eye_shader_reads_its_blink_from_an_object_function() {
    let Some(source) = kit_source(GameId::HaloCe) else {
        return;
    };
    let tag = load_referenced_tag_from_source(
        &source,
        "characters\\marine\\shaders\\eyes_charles",
        "shader_model",
        *b"soso",
    )
    .unwrap();
    let animation = read_map_animation(tag.root(), 0, [1.0; 2], [0.0; 2], 0.0);
    assert_eq!(animation.sources, [None, Some(0), None]);
    let mut rows = [[0.0; 4]; DX9_TEXTURE_ROWS];
    animation.apply(&mut rows, 0.0, &[0.0; 4]);
    assert_eq!(rows[1][3], 0.0);
    animation.apply(&mut rows, 0.0, &[1.0, 0.0, 0.0, 0.0]);
    assert_eq!(rows[1][3], -0.06);
    assert!(animation.moves(&[0.0; 4]));
}

#[test]
fn a_meter_follows_its_sources_and_an_unset_one_reads_one() {
    let meter = CeMeter {
        sources: [Some(0), None, Some(1), None],
        flash: [1.0, 0.5, 0.0],
        maximum: [0.0; 3],
        minimum: [0.0; 3],
        background: [0.0; 3],
        tint: [1.0; 3],
        transparency: None,
        negative: true,
    };
    let constants = meter.constants(&[0.25, 0.75, 0.0, 0.0]);
    assert_eq!(constants[0], [1.0, 0.5, 0.0, 0.25]);
    assert_eq!(constants[2][3], 0.75);
    assert_eq!(constants[1][3], 1.0 / 8.0);
    assert_eq!(constants[5], [-1.0, -0.5, -0.0, -1.0]);
}

#[test]
fn plasma_rests_unseen_and_its_output_brings_it_up() {
    let noise = CePlasmaNoise {
        period: 2.0,
        direction: [1.0, 0.0, 0.0],
        scale: 3.0,
    };
    let plasma = CePlasma {
        intensity_source: Some(1),
        intensity_exponent: 1.0,
        offset_source: Some(1),
        offset_exponent: 2.0,
        offset_amount: 0.03,
        perpendicular: [1.0; 4],
        parallel: [1.0; 4],
        primary: noise.clone(),
        secondary: noise,
    };
    let animation = CeModelAnimation {
        plasma: Some(plasma),
        ..Default::default()
    };
    let mut rows = [[0.0; 4]; DX9_TEXTURE_ROWS];
    animation.apply_rows(&mut rows, 4.0, &[0.0; 4]);
    assert_eq!(rows[7][3], 0.0);
    assert_eq!(rows[0], [3.0, 0.0, 0.0, 2.0]);
    assert!(!animation.moves_with(&[0.0; 4]));

    animation.apply_rows(&mut rows, 4.0, &[0.0, 0.5, 0.0, 0.0]);
    assert_eq!(rows[7][3], 0.5);
    assert!((rows[0][2] - 0.0075).abs() < 1e-6);
    assert!(animation.moves_with(&[0.0, 0.5, 0.0, 0.0]));
}

#[test]
fn a_pass_says_which_outputs_it_reads() {
    let idle = TextureWave {
        function: PeriodicFunction::One,
        period: 1.0,
        phase: 0.0,
        scale: 1.0,
    };
    let map = map([idle.clone(), idle.clone(), idle], [None, Some(2), None]);
    let animation = CeModelAnimation {
        maps: vec![map],
        fade_source: Some(1),
        ..Default::default()
    };
    assert_eq!(animation.outputs_read(), [false, true, true, false]);
    assert_eq!(CeModelAnimation::default().outputs_read(), [false; 4]);
}

#[test]
fn only_a_decal_shader_takes_the_depth_bias() {
    assert_eq!(decal_bias(true), TRANSPARENT_DECAL_DEPTH_BIAS);
    assert_eq!(decal_bias(false), 0.0);
    // A bias pulls toward the viewer, by what a 24 bit buffer can hold.
    const { assert!(MODEL_DECAL_DEPTH_BIAS < TRANSPARENT_DECAL_DEPTH_BIAS) };
    const { assert!(TRANSPARENT_DECAL_DEPTH_BIAS < 0.0) };
}

#[test]
fn a_numeric_pass_shows_its_digit_of_its_place() {
    use blam_sim::render::pass_animation_dx9::PassVisibility as _;
    let digit = |digit, place| CeNumeric {
        map: String::new(),
        count: 10,
        limit: 60,
        digit,
        place,
        timer: false,
    };
    let digit_at = |value| digit(value, 1);
    // Half of 60 is 30, read off the first output for ten images.
    let outputs = [0.5, 0.0, 0.0, 0.0];
    assert!(digit(0, 0).shows(&outputs));
    assert!(digit(3, 1).shows(&outputs));
    assert!(!digit(3, 0).shows(&outputs));
    assert!(digit(0, 2).shows(&outputs));
    // Eight images read the fourth output instead.
    let octal = CeNumeric {
        count: 8,
        ..digit(1, 0)
    };
    assert!(octal.shows(&[0.0, 0.0, 0.0, 1.0 / 60.0]));
    assert!(!octal.shows(&[1.0 / 60.0, 0.0, 0.0, 0.0]));
    // A countdown ignores the object, and with no script stays at zero.
    let timer = |digit| CeNumeric {
        timer: true,
        ..digit_at(digit)
    };
    assert!(timer(0).shows(&outputs));
    assert!(!timer(3).shows(&outputs));
    // The limit is a byte to 255: half of it rounds to 128.
    let wide = |value, place| CeNumeric {
        limit: 255,
        ..digit(value, place)
    };
    assert!(wide(8, 0).shows(&outputs) && wide(2, 1).shows(&outputs) && wide(1, 2).shows(&outputs));
    // One read as signed, 255 as -1, counts nothing rather than panicking.
    let signed = CeNumeric {
        limit: -1,
        ..digit(0, 0)
    };
    assert!(signed.shows(&outputs) && signed.shows(&[1.0, 0.0, 0.0, 0.0]));
}

#[test]
fn a_chicago_stage_reads_the_engine_tables() {
    // Add: next map, then the current map through the second product.
    let add = chicago_color_table(ChicagoFunction::Add);
    assert_eq!(add[0], 1.0);
    assert_eq!((add[3], add[9], add[10], add[11]), (1.0, 1.0, 1.0, 1.0));
    // Double multiply scales its only product.
    assert_eq!(chicago_color_table(ChicagoFunction::DoubleMultiply)[10], 2.0);
    // Subtract next map takes it from the current one.
    assert_eq!(chicago_alpha_table(ChicagoFunction::SubtractNextMap)[9], -1.0);
}

#[test]
fn the_fade_stage_follows_the_blend_function() {
    let blend = |blend| generic_fade_stage(blend, FadeMode::None, 3);
    // Alpha blend fades the alpha alone: a stage with no color output.
    assert!(
        blend(FramebufferBlend::AlphaBlend).contains(",0,0,0,0,0,0,0,0,false,0,0,0,0,0,0,11,0,9,0,"),
        "{}",
        blend(FramebufferBlend::AlphaBlend)
    );
    // Multiply fades toward white.
    assert!(
        blend(FramebufferBlend::Multiply).contains(",11,0,19,0,1,0,19,1,false,"),
        "{}",
        blend(FramebufferBlend::Multiply)
    );
    // Double multiply fades toward grey.
    assert!(
        blend(FramebufferBlend::DoubleMultiply).contains(",11,0,19,0,2,0,19,1,false,"),
        "{}",
        blend(FramebufferBlend::DoubleMultiply)
    );
}

/// A resolve translates each pass shader file once per set of defines: the
/// same file and defines again is the one kept, error and all, and other
/// defines are another translation.
#[test]
fn a_pass_shader_is_translated_once_per_file_and_defines() {
    let directory = std::path::Path::new("no such kit/shaders/fx");
    let mut translated = CeTranslated::default();
    let mut source = CeShaderSource {
        directory,
        translated: &mut translated,
    };
    let first = source.translate(CHICAGO_FILE, &[("USE_CUBE", "0")]);
    assert!(first.is_err(), "no source to read");
    let again = source.translate(CHICAGO_FILE, &[("USE_CUBE", "0")]);
    assert_eq!(first, again);
    assert_eq!(source.translated.len(), 1, "the same file and defines are kept once");
    let _ = source.translate(CHICAGO_FILE, &[("USE_CUBE", "1")]);
    let _ = source.translate(METER_FILE, &[]);
    assert_eq!(source.translated.len(), 3);
}
