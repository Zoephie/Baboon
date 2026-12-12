//! A shot of a real model as the preview loads it: what it shows ([`Shot`],
//! [`ShotOptions`]), its size ([`SHOT_SIZE`]) and its frame on the processor
//! ([`shot_frame`], the `ModelGpuFrame` the panel would draw), which the wgpu
//! gates load too; and the GL oracle's names and records ([`oracle`]). These
//! outlive the GL preview.
//!
//! `gl_render` is GL's half: the headless paint, its read-back and `shoot`,
//! with the GL tests, whose docs list every `H2_SHOT_*` variable a manual
//! shot reads. Deleting GL deletes that module and the re-exports below.

use crate::app::model_preview::*;
use crate::app::model_preview::state::ModelRenderMode;
use crate::app::export::load_referenced_tag_from_source;
use crate::app::model_preview::common::camera::preview_center_radius;
use crate::app::model_preview::frame::ModelGpuFrame;
use crate::app::model_preview::load::PreviewLoadSettings;
use crate::app::model_preview::load::load_model_preview;
use crate::app::model_preview::renderer::preview_background;
use crate::app::model_preview::selection::default_variant_index;
use crate::app::model_preview::selection::reset_model_preview_selection;
use crate::core::game::GameId;
use crate::core::source::TagSource;
use eframe::egui;
use std::sync::Arc;

#[cfg(any(target_os = "macos", windows))]
mod gl_render;
pub(in crate::app::model_preview) mod oracle;

// The GL snapshot tests used it; they run on wgpu now (P1), and P5 deletes it.
#[cfg(target_os = "macos")]
#[allow(unused_imports)]
pub(in crate::app::model_preview) use gl_render::paint_frame;
#[cfg(any(target_os = "macos", windows))]
pub(in crate::app::model_preview) use gl_render::{Shown, shoot};
#[cfg(any(target_os = "macos", windows))]
pub(super) use gl_render::{paint_shot, render};


/// The `H2_SHOT_*` game flag.
pub(in crate::app::model_preview) fn shot_game() -> GameId {
    if std::env::var_os("H2_SHOT_CE").is_some() {
        GameId::HaloCe
    } else if std::env::var_os("H2_SHOT_ODST").is_some() {
        GameId::Halo3Odst
    } else if std::env::var_os("H2_SHOT_H4").is_some() {
        GameId::Halo4
    } else if std::env::var_os("H2_SHOT_REACH").is_some() {
        GameId::HaloReach
    } else if std::env::var_os("H2_SHOT_H3").is_some() {
        GameId::Halo3
    } else {
        GameId::Halo2
    }
}

/// How a shot is taken beyond its model and angle: what `gl_render::shot` reads
/// from its `H2_SHOT_*` variables, and what the gates set themselves.
#[derive(Debug, Clone)]
pub(in crate::app::model_preview) struct ShotOptions {
    pub(in crate::app::model_preview) game: GameId,
    /// An object tag's kind (`H2_SHOT_OBJECT`), for every shot without its own.
    pub(in crate::app::model_preview) kind: Option<ObjectKind>,
    pub(in crate::app::model_preview) biped: bool,
    pub(in crate::app::model_preview) weapon: Option<String>,
    pub(in crate::app::model_preview) secondary_weapon: Option<String>,
    /// `H4_TEXTURES`: each pass's samplers, and whether one is bound.
    pub(in crate::app::model_preview) report_textures: bool,
    /// Whole features left out (`H2_SHOT_DROP`).
    pub(in crate::app::model_preview) dropped: Vec<String>,
    pub(in crate::app::model_preview) fixed_light: bool,
    pub(in crate::app::model_preview) variant: Option<String>,
    /// The point to orbit, in the model's space.
    pub(in crate::app::model_preview) focus: Option<[f32; 3]>,
    /// Times the fit.
    pub(in crate::app::model_preview) scale: Option<f32>,
    pub(in crate::app::model_preview) clip: Option<String>,
    /// Materials whose shaders end in these are left out.
    pub(in crate::app::model_preview) hidden: Vec<String>,
    pub(in crate::app::model_preview) time: f32,
    /// `H2_SHOT_MODE`: `solid`, `wire`, `solid_wire` or `textured_wire`.
    pub(in crate::app::model_preview) mode: Option<ModelRenderMode>,
    pub(in crate::app::model_preview) light_theme: bool,
    pub(in crate::app::model_preview) grid: bool,
    /// The markers drawn, those whose names hold this (`H2_SHOT_MARKERS`;
    /// empty draws them all).
    pub(in crate::app::model_preview) markers: Option<String>,
    /// The imposter drawn beside the model (`H2_SHOT_IMPOSTER`).
    pub(in crate::app::model_preview) imposter: bool,
    pub(in crate::app::model_preview) camo: bool,
    pub(in crate::app::model_preview) bloom: bool,
    pub(in crate::app::model_preview) shadow: bool,
    pub(in crate::app::model_preview) no_prt: bool,
    /// The opened Halo CE object's four inputs.
    pub(in crate::app::model_preview) inputs: Option<[f32; 4]>,
    /// Named Halo 2 function inputs.
    pub(in crate::app::model_preview) functions: Vec<(String, f32)>,
    /// What functions export, set over what they make.
    pub(in crate::app::model_preview) forced: Vec<(String, f32)>,
    /// VISR's ping counts from when it comes on, a frame before.
    pub(in crate::app::model_preview) vision: bool,
    /// `<text>@<seconds>`: plays each Halo CE event effect named with the text.
    pub(in crate::app::model_preview) play: Option<String>,
    /// `<trigger>@<seconds>`: fires the held weapon's trigger.
    pub(in crate::app::model_preview) fire: Option<String>,
    /// The preview keeps no game, as one from a source that names none.
    pub(in crate::app::model_preview) no_game: bool,
    /// The Material Editor's hover over the material of its list whose shader
    /// path ends in this (empty: the first), counting those with a part shown.
    pub(in crate::app::model_preview) highlight: Option<String>,
    /// Leave out the parts of the material `highlight` would name by this.
    pub(in crate::app::model_preview) without_material: Option<String>,
    /// Draw the parts of the material `highlight` would name by this alone.
    pub(in crate::app::model_preview) only_material: Option<String>,
    /// A decorator set's patch and its cards' settings.
    pub(in crate::app::model_preview) decorator_layout: crate::app::model_preview::decorators::Layout,
    /// An `area_screen_effect` whose blurring definitions are laid over the model's centre,
    /// running from 0 s (`Gen3ScreenEffectAt::blurring_at`; tests only).
    pub(in crate::app::model_preview) screen_effect: Option<String>,
    /// GL only: the frame painted without `apply_distortions`
    /// (`gen3::pipeline::SKIP_DISTORTION_APPLY`, set for the paint), the
    /// distortion gate's base (F7-DIST). Its own GL oracle case; the wgpu
    /// frame (`shot_frame`) ignores it.
    pub(in crate::app::model_preview) skip_distortion_apply: bool,
}

impl ShotOptions {
    /// A plain shot of `game`: dark theme, at rest, nothing set or left out.
    pub(in crate::app::model_preview) fn new(game: GameId) -> Self {
        Self {
            game,
            kind: None,
            biped: false,
            weapon: None,
            secondary_weapon: None,
            report_textures: false,
            dropped: Vec::new(),
            fixed_light: false,
            variant: None,
            focus: None,
            scale: None,
            clip: None,
            hidden: Vec::new(),
            time: 0.0,
            mode: None,
            light_theme: false,
            grid: false,
            markers: None,
            imposter: false,
            camo: false,
            bloom: false,
            shadow: false,
            no_prt: false,
            inputs: None,
            functions: Vec::new(),
            forced: Vec::new(),
            vision: false,
            play: None,
            fire: None,
            no_game: false,
            highlight: None,
            without_material: None,
            only_material: None,
            decorator_layout: Default::default(),
            screen_effect: None,
            skip_distortion_apply: false,
        }
    }

    pub(in crate::app::model_preview) fn from_env() -> Self {
        let var = |name: &str| std::env::var(name).ok();
        let set = |name: &str| std::env::var_os(name).is_some();
        let list = |name: &str| {
            var(name).map_or_else(Vec::new, |list| {
                // A variable set but empty lists nothing: an empty item would
                // hide every batch, or name no feature.
                list.split(',').filter(|item| !item.is_empty()).map(str::to_owned).collect()
            })
        };
        let pairs = |name: &str| {
            list(name)
                .iter()
                .map(|pair| {
                    let (name, value) = pair.split_once('=').unwrap();
                    (name.to_owned(), value.parse().unwrap())
                })
                .collect()
        };
        let floats = |text: String| {
            text.split(',')
                .map(|value| value.parse().unwrap())
                .collect::<Vec<f32>>()
        };
        Self {
            game: shot_game(),
            kind: var("H2_SHOT_OBJECT").map(|kind| ObjectKind::named(&kind)),
            biped: set("H2_SHOT_BIPED"),
            weapon: var("H2_SHOT_WEAPON"),
            secondary_weapon: var("H2_SHOT_SECONDARY"),
            report_textures: set("H4_TEXTURES"),
            dropped: list("H2_SHOT_DROP"),
            fixed_light: set("H2_SHOT_FIXED_LIGHT"),
            variant: var("H2_SHOT_VARIANT"),
            focus: var("H2_SHOT_FOCUS").map(|focus| {
                let point = floats(focus);
                std::array::from_fn(|axis| point[axis])
            }),
            scale: var("H2_SHOT_SCALE").map(|scale| scale.parse().unwrap()),
            clip: var("H2_SHOT_CLIP"),
            hidden: list("H2_SHOT_HIDE"),
            time: var("H2_SHOT_TIME").map_or(0.0, |time| time.parse().unwrap()),
            mode: var("H2_SHOT_MODE").map(|mode| shot_mode(&mode)),
            light_theme: set("H2_SHOT_LIGHT"),
            grid: set("H2_SHOT_GRID"),
            markers: var("H2_SHOT_MARKERS"),
            imposter: set("H2_SHOT_IMPOSTER"),
            camo: set("H2_SHOT_CAMO"),
            bloom: set("H2_SHOT_BLOOM"),
            shadow: set("H2_SHOT_SHADOW"),
            no_prt: set("H2_SHOT_NO_PRT"),
            inputs: var("H2_SHOT_INPUTS").map(|values| {
                let values = floats(values);
                std::array::from_fn(|index| values[index])
            }),
            functions: pairs("H2_SHOT_FUNCTIONS"),
            forced: pairs("H2_SHOT_FORCE"),
            vision: set("H2_SHOT_VISION"),
            // A shot plays or fires, not both: the paint takes one, and the
            // other would be dropped without a word.
            play: var("H2_SHOT_PLAY").inspect(|_| {
                assert!(var("H2_SHOT_FIRE").is_none(), "H2_SHOT_PLAY and H2_SHOT_FIRE are exclusive");
            }),
            fire: var("H2_SHOT_FIRE"),
            no_game: set("H2_SHOT_NO_GAME"),
            highlight: None,
            without_material: None,
            only_material: None,
            decorator_layout: Default::default(),
            screen_effect: None,
            skip_distortion_apply: false,
        }
    }
}

#[derive(Debug, Clone)]
pub(in crate::app::model_preview) struct Shot {
    pub(in crate::app::model_preview) model: String,
    pub(in crate::app::model_preview) shaders: bool,
    pub(in crate::app::model_preview) lights: bool,
    pub(in crate::app::model_preview) yaw: f32,
    pub(in crate::app::model_preview) pitch: f32,
    /// An object tag's kind; else the options'.
    pub(in crate::app::model_preview) kind: Option<String>,
}

/// `H2_SHOT_OBJECT`'s kinds: each kind's name, its object tag's extension
/// and group, and whether `h4_kit_sweep`'s `H4_KIT_OBJECTS` takes it.
pub(super) const OBJECT_KINDS: [(&str, &str, &[u8; 4], bool); 15] = [
    ("biped", "biped", b"bipd", true),
    ("scenery", "scenery", b"scen", true),
    ("machine", "device_machine", b"mach", true),
    ("control", "device_control", b"ctrl", true),
    ("crate", "crate", b"bloc", true),
    ("giant", "giant", b"gint", true),
    ("equipment", "equipment", b"eqip", true),
    ("weapon", "weapon", b"weap", true),
    ("vehicle", "vehicle", b"vehi", true),
    ("effect_scenery", "effect_scenery", b"efsc", true),
    ("projectile", "projectile", b"proj", true),
    ("creature", "creature", b"crea", false),
    ("imposter", "imposter_model", b"impo", false),
    ("decorator_set", "decorator_set", b"dctr", false),
    ("detail_object_collection", "detail_object_collection", b"dobc", false),
];

/// One of [`OBJECT_KINDS`]: an object tag's extension and group.
#[derive(Debug, Clone, Copy)]
pub(in crate::app::model_preview) struct ObjectKind {
    extension: &'static str,
    group: &'static [u8; 4],
}

impl ObjectKind {
    /// The kind [`OBJECT_KINDS`] names `kind`; a dev tool's panic for a name
    /// it lacks, rather than a shot of something else.
    pub(in crate::app::model_preview) fn named(kind: &str) -> Self {
        let Some((_, extension, group, _)) = OBJECT_KINDS.iter().find(|(name, ..)| *name == kind) else {
            let names: Vec<_> = OBJECT_KINDS.iter().map(|(name, ..)| *name).collect();
            panic!("no object kind {kind:?}; the kinds are {}", names.join(", "));
        };
        Self { extension, group }
    }
}

/// `H2_SHOT_MODE`'s render mode, panicking for a name it lacks.
fn shot_mode(mode: &str) -> ModelRenderMode {
    match mode {
        "solid" => ModelRenderMode::Solid,
        "wire" => ModelRenderMode::Wireframe,
        "solid_wire" => ModelRenderMode::SolidWireframe,
        "textured_wire" => ModelRenderMode::TexturedWireframe,
        other => panic!("no render mode {other:?}; the modes are solid, wire, solid_wire, textured_wire"),
    }
}

/// The colour a shot clears to: the theme's panel fill, as the viewport's.
fn shot_clear_color(options: &ShotOptions) -> [f32; 3] {
    preview_background(&if options.light_theme {
        egui::Visuals::light()
    } else {
        egui::Visuals::dark()
    })
}

/// The colour a shot clears to, as the bytes its pixels hold.
pub(super) fn shot_background(options: &ShotOptions) -> [u8; 3] {
    shot_clear_color(options).map(|channel| (channel * 255.0).round() as u8)
}

/// How many of a shot's pixels are not its cleared background, give or take
/// a step of rounding. Pixel 0 is the frame's bottom-left corner, which a
/// drawn field may cover, so tests compare against the cleared colour.
pub(super) fn drawn_pixels(pixels: &[u8], background: [u8; 3]) -> usize {
    pixels
        .chunks(4)
        .filter(|pixel| pixel[..3].iter().zip(background).any(|(channel, clear)| channel.abs_diff(clear) > 1))
        .count()
}

/// How many pixels two shots of one size differ at, colour only.
pub(super) fn changed_pixels(a: &[u8], b: &[u8]) -> usize {
    a.chunks(4)
        .zip(b.chunks(4))
        .filter(|(a, b)| a[..3] != b[..3])
        .count()
}

/// A shot's model loaded and posed, and the frame the viewport would draw of
/// it: what `render` paints, and what a snapshot test draws again.
pub(in crate::app::model_preview) struct ShotFrame {
    pub(in crate::app::model_preview) data: ModelPreviewData,
    pub(in crate::app::model_preview) state: ModelPreviewState,
    pub(in crate::app::model_preview) frame: ModelGpuFrame,
    pub(in crate::app::model_preview) rect: egui::Rect,
}

/// `shot`'s model loaded, posed and set as `options` say, and its frame.
pub(in crate::app::model_preview) fn shot_frame(source: &TagSource, shot: &Shot, options: &ShotOptions) -> ShotFrame {
    let names = super::kit::kit_names(source.definitions_root().unwrap(), options.game).unwrap();
    let root = source.loose_root().unwrap();
    // A sky has a render_model and nothing above it.
    let file = root.join(format!("{}.model", shot.model.replace('\\', "/")));
    let kind = shot.kind.as_deref().map(ObjectKind::named).or(options.kind);
    let (extension, group) = if let Some(ObjectKind { extension, group }) = kind {
        (extension, group)
    } else if options.biped {
        ("biped", b"bipd")
    } else if options.game == GameId::HaloCe {
        ("gbxmodel", b"mod2")
    } else if file.exists() {
        ("model", b"hlmt")
    } else {
        ("render_model", b"mode")
    };
    let tag = load_referenced_tag_from_source(source, &shot.model, extension, *group).unwrap();
    let entry = super::kit::kit_entry(root, &shot.model, extension, *group);
    let settings = PreviewLoadSettings {
        weapon: options.weapon.clone(),
        secondary_weapon: options.secondary_weapon.clone(),
        equippable: None,
        decorator_layout: options.decorator_layout,
        ..Default::default()
    };
    let mut data = load_model_preview(&tag, &entry, &names, Some(source), &settings).unwrap();
    if options.no_game {
        Arc::make_mut(&mut data.preview).game = None;
    }
    let textures = materials::resolve_model_textures(source, None, &data.preview.materials, shot.shaders);
    let with_passes = textures
        .iter()
        .filter(|t| t.dx9_layers.iter().any(|l| !l.is_empty()))
        .count();
    eprintln!(
        "{}: {} materials, {with_passes} with passes",
        shot.model,
        textures.len()
    );
    for (material, texture) in data.preview.materials.iter().zip(textures.iter()) {
        eprintln!(
            "NOTE MAT {} h3 {} {:?}",
            material.shader_path,
            texture.gen3.is_some(),
            texture.error
        );
        // `H4_TEXTURES=1`: each pass's samplers, and whether one is bound.
        if options.report_textures
            && let Some(h3) = &texture.gen3
        {
            let passes = h3.albedo.iter().chain(std::iter::once(&h3.lit));
            for (name, kind) in passes.flat_map(|pass| pass.textures.iter()) {
                let bound = h3.textures.iter().find(|known| &known.uniform == name);
                let detail = bound
                    .map(|known| format!("{:?} {:?}", known.texels, known.sampler))
                    .unwrap_or_else(|| "UNBOUND".to_owned());
                eprintln!("NOTE   TEX {name} {kind:?} {detail}");
            }
        }
    }
    data.textures = Some(Arc::new(textures));
    eprintln!(
        "NOTE {} cheap particle emitters",
        data.preview.gen3.cheap_emitters.len()
    );
    eprintln!(
        "NOTE H4 {} lights, {} cheap lights, {} light passes, {} flares, {} particle systems ({} on materials), {} light volumes ({} on materials), {} tracers",
        data.preview.h4.lights.len(),
        data.preview.h4.cheap_lights.len(),
        data.preview.h4.light_passes.len(),
        data.preview.h4.flares.len(),
        data.preview.particles.len(),
        data.preview
            .particles
            .iter()
            .filter(|system| system.look.material.is_some())
            .count(),
        data.preview.gen3.light_volumes.len(),
        data.preview
            .gen3
            .light_volumes
            .iter()
            .filter(|volume| volume.h4_material().is_some())
            .count(),
        data.preview.h4.tracers.len()
    );
    // Whole features left out, to see one on its own.
    if !options.dropped.is_empty() {
        let preview = Arc::make_mut(&mut data.preview);
        for feature in &options.dropped {
            match feature.as_str() {
                // Not features: data the materials draw with.
                "gen3.prt" => preview.gen3.prt = None,
                "reach.shield" => preview.reach.shield = None,
                path => {
                    assert!(
                        preview.clear_feature(path),
                        "H2_SHOT_DROP: no feature {path}"
                    );
                    // The sheet's own batches go with it; its vertices stay, unused.
                    if path == "cloth" {
                        preview
                            .batches
                            .retain(|batch| batch.permutation_name != "cloth");
                    }
                }
            }
        }
    }
    let mut state = ModelPreviewState {
        light_follows_camera: !options.fixed_light,
        ..Default::default()
    };
    let variant = options.variant.as_ref();
    let variant = variant.and_then(|name| {
        data.variants
            .iter()
            .position(|variant| &variant.name == name)
    });
    reset_model_preview_selection(&mut state, &data, variant.or(default_variant_index(&data)));
    // The Material Editor's list, of the materials with a part shown: what
    // `highlight` and `without_material` count in.
    let shown = crate::app::model_preview::frame::visible_batch_indices(&data.preview, &state);
    let editor_materials: Vec<_> = crate::app::model_preview::material_editor::editor_materials(&data.preview)
        .into_iter()
        .filter(|material| {
            shown
                .iter()
                .any(|&batch| material.indices.contains(&data.preview.batches[batch].material_index))
        })
        .collect();
    let pick = |name: &Option<String>| {
        let name = name.as_deref()?.to_ascii_lowercase();
        editor_materials.iter().find(|material| material.key.path.ends_with(&name))
    };
    if let Some(material) = pick(&options.highlight) {
        state.material_editor = Some(crate::app::model_preview::material_editor::MaterialEditorState {
            hovered: Some(material.key.clone()),
            ..Default::default()
        });
    }
    state.game_shaders = shot.shaders;
    state.default_lights = shot.lights;
    state.yaw = shot.yaw;
    state.pitch = shot.pitch;
    state.perspective = true;
    // The focus is orbited, at the scale times the fit.
    let (center, radius) = preview_center_radius(&data.preview);
    eprintln!("NOTE center {center:?} radius {radius}");
    if let Some(point) = options.focus {
        state.focus = std::array::from_fn(|axis| point[axis] - center[axis]);
    }
    if let Some(scale) = options.scale {
        state.scale = scale;
    }
    state.weapon = settings.weapon.clone();
    state.secondary_weapon = settings.secondary_weapon;
    if let Some(clip) = &options.clip {
        animation::pose_for_shot(source, &entry, &mut data, &mut state, clip);
    }

    let (width, height) = (SHOT_SIZE[0] as i32, SHOT_SIZE[1] as i32);
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width as f32, height as f32));
    // The shot's options, as the panel would set them.
    if let Some(mode) = options.mode {
        state.render_mode = mode;
    }
    state.show_grid = options.grid;
    if let Some(filter) = &options.markers {
        state.show_markers = true;
        state.marker_filter = filter.clone();
    }
    state.show_imposter = options.imposter;
    state.active_camo = options.camo;
    state.bloom = options.bloom;
    state.self_shadow = options.shadow;
    state.prt = !options.no_prt;
    if let Some(values) = options.inputs {
        state
            .ce
            .function_inputs
            .insert((data.geometry_id, 0), values);
    }
    for (name, value) in &options.functions {
        state
            .function_inputs
            .insert(data.geometry_id, name.clone(), *value);
    }
    let background = shot_clear_color(options);
    let mut frame = crate::app::model_preview::frame::build_frame(
        &data,
        &state,
        rect,
        options.time,
        background,
        &options.forced,
    );
    let preview = Arc::clone(&frame.preview);
    if let Some(material) = pick(&options.without_material) {
        frame.visible_batches.retain(|&batch| !material.indices.contains(&preview.batches[batch].material_index));
    }
    if let Some(material) = pick(&options.only_material) {
        frame.visible_batches.retain(|&batch| material.indices.contains(&preview.batches[batch].material_index));
    }
    frame.visible_batches.retain(|&batch| {
        let material = preview.batches[batch].material_index as usize;
        !options.hidden.iter().any(|name| {
            preview.materials[material]
                .shader_path
                .ends_with(name.as_str())
        })
    });
    #[cfg(all(test, target_os = "macos"))]
    if let Some(path) = &options.screen_effect {
        let (center, _) = preview_center_radius(&data.preview);
        let reader = crate::app::model_preview::load::TagReader::new(source);
        let effect = crate::app::model_preview::gen3::effects::screen::Gen3ScreenEffectAt::blurring_at(&reader, path, center)
            .unwrap_or_else(|| panic!("{path}: no blurring definition"));
        Arc::make_mut(&mut frame.preview).gen3.screen_effects.push(effect);
    }
    ShotFrame { data, state, frame, rect }
}

/// The size `render` shoots at.
pub(in crate::app::model_preview) const SHOT_SIZE: [u32; 2] = [1000, 760];

/// Saves a [`SHOT_SIZE`] shot (bottom row first) as a PNG, upright, making
/// its folder; panics naming the path when either fails.
pub(in crate::app::model_preview) fn save_shot_png(path: &std::path::Path, pixels: &[u8]) {
    let row = SHOT_SIZE[0] as usize * 4;
    let upright: Vec<u8> = pixels.chunks_exact(row).rev().flatten().copied().collect();
    let image =
        image::RgbaImage::from_raw(SHOT_SIZE[0], SHOT_SIZE[1], upright).expect("a whole shot");
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)
            .unwrap_or_else(|error| panic!("{}: {error}", folder.display()));
    }
    image
        .save(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}
