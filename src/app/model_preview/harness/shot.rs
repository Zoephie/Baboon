//! Renders a real model through the real renderer with no window, so a pass
//! can be looked at without opening the app: through CGL on macOS, a hidden
//! window's WGL context on Windows.
//!
//! `H2_SHOT="<model path>|<out file>|<shaders 0/1>|<lights 0/1>|<yaw>|<pitch>"`,
//! several separated by `;`, with the shot game's kit variable naming its
//! tags (`BLAM_TEST_H2EK` for Halo 2, `BLAM_TEST_HCEEK` with `H2_SHOT_CE`, and
//! so on, as [`kit_root`](super::kit::kit_root) reads them).
//! With `H2_SHOT_CE` set, the kit is Halo CE's and the models gbxmodels, or
//! bipeds with `H2_SHOT_BIPED`, or vehicles with `H2_SHOT_OBJECT=vehicle`, whose
//! function inputs `H2_SHOT_INPUTS` can set, posed at `H2_SHOT_CLIP`,
//! holding `H2_SHOT_WEAPON` and `H2_SHOT_SECONDARY`, with named Halo 2
//! function inputs from `H2_SHOT_FUNCTIONS=name=value,..`, leaving out the
//! features `H2_SHOT_DROP` names by their paths (`h2.flares`, `particles`,
//! `gen3.prt`, `reach.shield` …), and exports forced by `H2_SHOT_FORCE`.
//! `H2_SHOT_MARKERS=<text>` draws the markers whose names hold the text
//! (empty for all).
//! `H2_SHOT_PLAY=<text>@<seconds>` plays each Halo CE event effect whose
//! name holds the text, that long before the shot, and
//! `H2_SHOT_FIRE=<trigger>@<seconds>` fires the held weapon's trigger; a
//! shot takes one of the two, and refuses both.
//!
//! Each `<out file>` gets the shot's raw RGBA bytes, bottom row first, with
//! no header or size: read it back at [`SHOT_SIZE`].
//!
//! The rest, each a flag (set to anything) unless it shows a value:
//!
//! | Variable | Effect |
//! |---|---|
//! | `H2_SHOT_H3`, `_ODST`, `_REACH`, `_H4` | The shot's game, as `H2_SHOT_CE` is (Halo 2 with none) |
//! | `H2_SHOT_FIXED_LIGHT` | A light fixed to the model rather than to the camera |
//! | `H2_SHOT_VARIANT=<name>` | The model variant shown |
//! | `H2_SHOT_FOCUS=<x>,<y>,<z>` | The point to orbit, in the model's space |
//! | `H2_SHOT_SCALE=<times>` | Times the fit |
//! | `H2_SHOT_HIDE=<suffix>,..` | Materials whose shaders end in these are left out |
//! | `H2_SHOT_TIME=<seconds>` | How far the scene has run |
//! | `H2_SHOT_MODE=<mode>` | `solid`, `wire`, `solid_wire` or `textured_wire` |
//! | `H2_SHOT_LIGHT` | The light theme's background |
//! | `H2_SHOT_GRID` | The ground grid drawn |
//! | `H2_SHOT_IMPOSTER` | The imposter drawn beside the model |
//! | `H2_SHOT_CAMO` | Active camouflage on |
//! | `H2_SHOT_BLOOM` | Bloom on |
//! | `H2_SHOT_SHADOW` | Self shadow on |
//! | `H2_SHOT_NO_PRT` | Precomputed radiance transfer off |
//! | `H2_SHOT_VISION` | VISR on, its ping counted from a frame before |
//! | `H2_SHOT_NO_GAME` | The preview keeps no game, as one from a source that names none |
//! | `H4_TEXTURES` | Reports each pass's samplers, and whether one is bound |
//! | `H3_PICTURE_FORMAT_SHOT=<folder>` | Not a shot's: `frame_cost_picture_format` writes WP16-a-S4-02's pair there, an ODST snapshot matte (fit and close-up) and a light-theme shot with `picture`/`behind` as `SRGB8_ALPHA8` and as `RGBA16F`, and their channel deltas; `H3_PICTURE_FORMAT_TARGET=<path>\|<kind>` picks the object |
//!
//! The `shot` and `imposter_shots` tools are `#[ignore]`d, so a plain run
//! reports them as ignored: run one with `cargo test --release <name> --
//! --ignored` and its variable set.

use crate::app::model_preview::*;
use crate::app::model_preview::state::ModelRenderMode;
use crate::app::export::load_referenced_tag_from_source;
use crate::app::model_preview::ce::frame::object_states;
use crate::app::model_preview::common::camera::PreviewCamera;
use crate::app::model_preview::common::camera::preview_center_radius;
use crate::app::model_preview::frame::ModelGpuFrame;
use crate::app::model_preview::load::PreviewLoadSettings;
use crate::app::model_preview::load::load_model_preview;
use crate::app::model_preview::renderer::ModelGlRenderer;
use crate::app::model_preview::renderer::preview_background;
use crate::app::model_preview::selection::default_variant_index;
use crate::app::model_preview::selection::reset_model_preview_selection;
use super::gl::{headless_gl, headless_gl_recording, take_feedback_loops, take_gl_log, unlogged};
use super::gl_state::gl_state;
use crate::core::game::GameId;
use crate::core::source::TagSource;
use eframe::egui;
use eframe::glow::{self, HasContext as _};
use std::sync::Arc;

/// The `H2_SHOT_*` game flag.
fn shot_game() -> GameId {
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

/// How a shot is taken beyond its model and angle: what [`shot`] reads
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
        }
    }

    fn from_env() -> Self {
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
        }
    }
}

#[derive(Clone)]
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
pub(super) const OBJECT_KINDS: [(&str, &str, &[u8; 4], bool); 14] = [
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

/// What [`render`] gives back of a shot.
pub(super) struct Rendered {
    /// RGBA, bottom row first.
    pub(super) pixels: Vec<u8>,
    /// The load's, which names its slot in the renderer.
    pub(super) geometry_id: u64,
    /// [`gl_state`] as the paint left it.
    pub(super) gl_state: String,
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
/// it: what [`render`] paints, and what a snapshot test draws again.
pub(in crate::app::model_preview) struct ShotFrame {
    pub(in crate::app::model_preview) data: ModelPreviewData,
    pub(in crate::app::model_preview) state: ModelPreviewState,
    pub(in crate::app::model_preview) frame: ModelGpuFrame,
    pub(in crate::app::model_preview) rect: egui::Rect,
}

/// Takes `shot` with `renderer`.
pub(super) fn render(
    gl: &Arc<glow::Context>,
    renderer: &mut ModelGlRenderer,
    source: &TagSource,
    shot: &Shot,
    options: &ShotOptions,
) -> Rendered {
    let ShotFrame { data, mut state, mut frame, rect } = shot_frame(source, shot, options);
    paint_shot(gl, renderer, options, &data, &mut state, &mut frame, rect)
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
    ShotFrame { data, state, frame, rect }
}

/// [`render`]'s painting of a shot's frame, played or fired up to its time
/// as `options` say, and read back, at `rect`'s size in pixels.
pub(super) fn paint_shot(
    gl: &Arc<glow::Context>,
    renderer: &mut ModelGlRenderer,
    options: &ShotOptions,
    data: &ModelPreviewData,
    state: &mut ModelPreviewState,
    frame: &mut ModelGpuFrame,
    rect: egui::Rect,
) -> Rendered {
    let (width, height) = (rect.width() as i32, rect.height() as i32);
    eprintln!("NOTE moves {}", frame.moves());
    unsafe {
        let target = begin_shot(gl, [width, height], frame.background);
        let framebuffer = target.framebuffer;
        // The target and clear above are the harness's setup, not the shot's:
        // the call log starts with the paint.
        take_gl_log();
        // VISR's ping counts from when it comes on, which takes a frame before.
        if options.vision {
            let end = std::mem::replace(&mut frame.time, 0.0);
            renderer.paint(gl, frame);
            frame.time = end;
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
            gl.clear(glow::COLOR_BUFFER_BIT | glow::DEPTH_BUFFER_BIT);
        }
        let play = options.play.as_ref().map(|play| (play, false));
        if let Some((play, fire)) = play.or_else(|| options.fire.as_ref().map(|fire| (fire, true)))
        {
            let (text, before) = play
                .split_once('@')
                .expect("a play or fire is <what>@<seconds>");
            let end = frame.time;
            frame.time = end - before.parse::<f32>().unwrap();
            renderer.paint(gl, frame);
            if fire {
                let weapon = data.preview.ce.firing.last().expect("a weapon to fire");
                let fired = state
                    .ce
                    .shots
                    .entry((data.geometry_id, weapon.object))
                    .or_default();
                let effect = fired.fire(
                    weapon,
                    text.parse().unwrap(),
                    state.ce.event_scales[0],
                    frame.time,
                );
                // With the effects dropped (`H2_SHOT_DROP=ce.effects`) the
                // shot still raises the weapon's inputs, and plays nothing.
                let played = effect.filter(|at| *at < data.preview.ce.effects.len());
                eprintln!(
                    "NOTE fired, playing {:?}",
                    played.and_then(|at| data.preview.ce.effects[at].event.as_ref())
                );
                if let Some(effect) = played {
                    frame.ce.plays.counts[effect] += 1;
                }
            }
            for (index, effect) in data.preview.ce.effects.iter().enumerate() {
                if let Some(event) = effect
                    .event
                    .as_ref()
                    .filter(|event| !fire && event.name.contains(text))
                {
                    eprintln!("NOTE playing {}", event.name);
                    frame.ce.plays.counts[index] += 1;
                }
            }
            // Step to the shot a frame at a time, as the app would.
            let mut at = frame.time;
            while at < end {
                at = (at + 1.0 / 60.0).min(end);
                frame.time = at;
                frame.ce.objects =
                    object_states(data, &state.ce.function_inputs, &state.ce.shots, at);
                frame.ce.points = frame.ce_point_lights();
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
                renderer.paint(gl, frame);
            }
            eprintln!(
                "NOTE states {:?}",
                frame
                    .ce
                    .objects
                    .iter()
                    .map(|state| state.outputs)
                    .collect::<Vec<_>>()
            );
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
            gl.clear(glow::COLOR_BUFFER_BIT | glow::DEPTH_BUFFER_BIT);
        }
        // Flares' occlusion comes back a frame late (`gl::occlusion`): paint
        // again, at the same time, while a result is owed, as the viewport
        // does, so the shot shows them settled. The call log is the last
        // paint's.
        crate::app::model_preview::gl::occlusion::take_owed();
        renderer.paint(gl, frame);
        for _ in 0..4 {
            if !crate::app::model_preview::gl::occlusion::take_owed() {
                break;
            }
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
            gl.clear(glow::COLOR_BUFFER_BIT | glow::DEPTH_BUFFER_BIT);
            take_gl_log();
            renderer.paint(gl, frame);
        }
        assert_eq!(gl.get_error(), 0, "GL error during the frame");
        // The probe's own calls (a glActiveTexture per unit) are the
        // harness's, not the shot's, so they stay out of its call log.
        let gl_state = unlogged(|| gl_state(gl, framebuffer));
        let mut pixels = read_shot(gl, &target, [width, height]);
        target.delete(gl);
        if options.markers.is_some() {
            draw_markers(&mut pixels, data, state, rect, frame.bones.as_deref());
        }
        Rendered {
            pixels,
            geometry_id: data.geometry_id,
            gl_state,
        }
    }
}

/// A shot's framebuffer and the two renderbuffers it draws into. A sweep
/// takes hundreds of shots in one context, so each is deleted when read.
struct ShotTarget {
    framebuffer: glow::NativeFramebuffer,
    color: glow::NativeRenderbuffer,
    depth: glow::NativeRenderbuffer,
}

impl ShotTarget {
    /// Deletes the framebuffer and its renderbuffers.
    unsafe fn delete(self, gl: &glow::Context) {
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            gl.delete_framebuffer(self.framebuffer);
            gl.delete_renderbuffer(self.color);
            gl.delete_renderbuffer(self.depth);
        }
    }
}

/// An RGBA8 colour and depth framebuffer of `width` by `height`, bound, as
/// the window's is to the viewport.
unsafe fn shot_framebuffer(gl: &glow::Context, width: i32, height: i32) -> ShotTarget {
    unsafe {
        let color = gl.create_renderbuffer().unwrap();
        gl.bind_renderbuffer(glow::RENDERBUFFER, Some(color));
        gl.renderbuffer_storage(glow::RENDERBUFFER, glow::RGBA8, width, height);
        let depth = gl.create_renderbuffer().unwrap();
        gl.bind_renderbuffer(glow::RENDERBUFFER, Some(depth));
        gl.renderbuffer_storage(glow::RENDERBUFFER, glow::DEPTH_COMPONENT24, width, height);
        let framebuffer = gl.create_framebuffer().unwrap();
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
        gl.framebuffer_renderbuffer(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::RENDERBUFFER, Some(color));
        gl.framebuffer_renderbuffer(glow::FRAMEBUFFER, glow::DEPTH_ATTACHMENT, glow::RENDERBUFFER, Some(depth));
        assert_eq!(gl.check_framebuffer_status(glow::FRAMEBUFFER), glow::FRAMEBUFFER_COMPLETE);
        ShotTarget {
            framebuffer,
            color,
            depth,
        }
    }
}

/// A shot's target of `size`, bound and cleared to `background` with depth
/// at its farthest, every channel and depth written.
unsafe fn begin_shot(gl: &glow::Context, [width, height]: [i32; 2], background: [f32; 3]) -> ShotTarget {
    unsafe {
        let target = shot_framebuffer(gl, width, height);
        // As the renderer's own targets leave it, so no shot's state says
        // whether the renderer made its targets in it.
        gl.bind_renderbuffer(glow::RENDERBUFFER, None);
        gl.viewport(0, 0, width, height);
        gl.color_mask(true, true, true, true);
        gl.depth_mask(true);
        let [r, g, b] = background;
        gl.clear_color(r, g, b, 1.0);
        gl.clear_depth_f32(1.0);
        gl.clear(glow::COLOR_BUFFER_BIT | glow::DEPTH_BUFFER_BIT);
        target
    }
}

/// `target`'s pixels, of `size`: RGBA, bottom row first.
unsafe fn read_shot(gl: &glow::Context, target: &ShotTarget, [width, height]: [i32; 2]) -> Vec<u8> {
    let mut pixels = vec![0u8; (width * height * 4) as usize];
    unsafe {
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(target.framebuffer));
        gl.read_pixels(
            0,
            0,
            width,
            height,
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            glow::PixelPackData::Slice(Some(&mut pixels)),
        );
    }
    pixels
}

/// `frame` painted as the viewport paints it, into a byte framebuffer of
/// `size` cleared to its background: RGBA, bottom row first. Only the snapshot tests,
/// which run on macOS, use it.
#[cfg(target_os = "macos")]
pub(in crate::app::model_preview) unsafe fn paint_frame(
    gl: &glow::Context,
    renderer: &mut ModelGlRenderer,
    frame: &ModelGpuFrame,
    size: [i32; 2],
) -> Vec<u8> {
    unsafe {
        let target = begin_shot(gl, size, frame.background);
        renderer.paint(gl, frame);
        // As `paint_shot` does: a GL error here would otherwise go unseen, and a
        // test comparing two paints could compare two failures to each other.
        assert_eq!(gl.get_error(), 0, "GL error during the viewport's frame");
        let pixels = read_shot(gl, &target, size);
        target.delete(gl);
        pixels
    }
}

/// The viewport's marker overlay (`viewport::markers`), which egui paints
/// over the GL image in the app, drawn into `pixels` (RGBA, bottom row first)
/// the same way: each marker the filter shows, where the pose puts it, its
/// forward, left and up as red, green and blue strokes, dimmed where the
/// selection doesn't show its region and permutation.
fn draw_markers(
    pixels: &mut [u8],
    data: &ModelPreviewData,
    state: &ModelPreviewState,
    rect: egui::Rect,
    bones: Option<&Vec<[f32; 4]>>,
) {
    use crate::app::model_preview::viewport::{
        DIMMED_MARKER_OPACITY, animated_marker_transform, marker_axis_screen_deltas, marker_shown,
    };
    const COLORS: [[u8; 3]; 3] = [[220, 35, 28], [20, 180, 45], [40, 85, 235]];
    let (width, height) = (rect.width() as i32, rect.height() as i32);
    let camera = PreviewCamera::new(data, state, rect);
    let filter = state.marker_filter.trim().to_ascii_lowercase();
    let mut plot = |x: i32, y: i32, color: [u8; 3], opacity: f32| {
        if (0..width).contains(&x) && (0..height).contains(&y) {
            let at = (((height - 1 - y) * width + x) * 4) as usize;
            for (under, over) in pixels[at..at + 3].iter_mut().zip(color) {
                *under = (f32::from(*under) + (f32::from(over) - f32::from(*under)) * opacity).round() as u8;
            }
        }
    };
    for marker in &data.preview.markers {
        if !filter.is_empty() && !marker.name.to_ascii_lowercase().contains(&filter) {
            continue;
        }
        let (position, axes) = animated_marker_transform(marker, bones.map(Vec::as_slice));
        let projected = camera.project(position);
        if !projected.in_front {
            continue;
        }
        let opacity = if marker_shown(marker, &state.region_selections) {
            1.0
        } else {
            DIMMED_MARKER_OPACITY
        };
        for (delta, color) in marker_axis_screen_deltas(&camera, axes)
            .into_iter()
            .zip(COLORS)
        {
            let steps = delta.length().ceil().max(1.0) as i32;
            for step in 0..=steps {
                let at = projected.pos + delta * (step as f32 / steps as f32);
                plot(at.x.round() as i32, at.y.round() as i32, color, opacity);
            }
        }
    }
}

/// What [`shoot`] gives back of a shot.
// The pixel gates that read it run on macOS only.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(in crate::app::model_preview) struct Shown {
    /// RGBA, bottom row first.
    pub(in crate::app::model_preview) pixels: Vec<u8>,
    /// A line per simulation field its slot kept: [`crate::app::model_preview::gates::field_lines`].
    pub(in crate::app::model_preview) simulation: String,
    /// A line per GL setting the paint left.
    pub(in crate::app::model_preview) gl_state: String,
    /// Every GL state call the shot made, in order: [`take_gl_log`].
    pub(in crate::app::model_preview) gl_calls: Vec<String>,
    /// Each draw that sampled what it drew into: [`take_feedback_loops`].
    pub(in crate::app::model_preview) feedback_loops: Vec<String>,
}

/// Takes each shot in one headless context, from the kit `source` reads.
pub(in crate::app::model_preview) fn shoot(
    source: &TagSource,
    shots: &[(Shot, ShotOptions)],
) -> Vec<Shown> {
    let gl = Arc::new(headless_gl_recording());
    let mut renderer = ModelGlRenderer::new(&gl).unwrap();
    take_gl_log();
    shots
        .iter()
        .map(|(shot, options)| {
            // Each shot starts from the same bindings, so what G-gl reads
            // after it is the shot's own, not the shots before it.
            unsafe { reset_bindings(&gl) };
            take_gl_log();
            take_feedback_loops();
            let Rendered {
                pixels,
                geometry_id,
                gl_state,
            } = render(&gl, &mut renderer, source, shot, options);
            let gl_calls = take_gl_log();
            let mut simulation = String::new();
            renderer.for_each_simulation(geometry_id, |name, state| {
                crate::app::model_preview::gates::field_lines(&mut simulation, name, &state);
            });
            let feedback_loops = take_feedback_loops();
            Shown {
                pixels,
                simulation,
                gl_state,
                gl_calls,
                feedback_loops,
            }
        })
        .collect()
}

/// Unbinds what a paint may leave bound: every unit's textures, the program,
/// the vertex array and the buffers, with the first unit active.
unsafe fn reset_bindings(gl: &glow::Context) {
    unsafe {
        for unit in 0..16 {
            gl.active_texture(glow::TEXTURE0 + unit);
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.bind_texture(glow::TEXTURE_CUBE_MAP, None);
            gl.bind_texture(glow::TEXTURE_3D, None);
            gl.bind_texture(glow::TEXTURE_2D_ARRAY, None);
            gl.bind_texture(glow::TEXTURE_BUFFER, None);
        }
        gl.active_texture(glow::TEXTURE0);
        gl.use_program(None);
        gl.bind_vertex_array(None);
        gl.bind_buffer(glow::ARRAY_BUFFER, None);
        gl.bind_renderbuffer(glow::RENDERBUFFER, None);
        gl.bind_framebuffer(glow::FRAMEBUFFER, None);
    }
}

/// The size [`render`] shoots at.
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

#[test]
#[ignore = "manual: set H2_SHOT (see the module doc)"]
fn shot() {
    let Ok(shots) = std::env::var("H2_SHOT") else {
        return;
    };
    // Each game's kit from its own variable: a Halo 4 shot never reads the
    // Halo 2 kit's tags.
    let game = shot_game();
    let Some(root) = super::kit::kit_root(game) else {
        return;
    };
    let source = TagSource::LooseFolder {
        root,
        game: Some(game),
        definitions_root: crate::core::bundled::locate_definitions_root(),
    };
    let options = ShotOptions::from_env();
    let gl = Arc::new(headless_gl());
    unsafe {
        eprintln!("GL {}", gl.get_parameter_string(glow::VERSION));
        eprintln!("renderer {}", gl.get_parameter_string(glow::RENDERER));
    }
    let mut renderer = ModelGlRenderer::new(&gl).unwrap();
    for spec in shots.split(';') {
        let f: Vec<&str> = spec.split('|').collect();
        let shot = Shot {
            model: f[0].to_owned(),
            shaders: f[2] == "1",
            lights: f[3] == "1",
            yaw: f[4].parse().unwrap(),
            pitch: f[5].parse().unwrap(),
            kind: None,
        };
        std::fs::write(
            f[1],
            render(&gl, &mut renderer, &source, &shot, &options).pixels,
        )
        .unwrap();
    }
}

/// Halo 3's self shadow applies by its own pipeline's normals. The gen3
/// games share one set of targets, so a Reach preview drawn between two
/// Halo 3 shots must leave Halo 3's normals for its next shadow intact. The
/// shadow is seen to apply at all: without it the shot differs.
#[test]
fn halo_3s_self_shadow_reads_its_own_normals_after_another_gen3_preview() {
    let (Some(halo3), Some(reach)) = (
        super::kit::kit_source(GameId::Halo3),
        super::kit::kit_source(GameId::HaloReach),
    ) else {
        return;
    };
    let shot = |model: &str, kind: &str| Shot {
        model: model.to_owned(),
        shaders: true,
        lights: true,
        yaw: 0.6,
        pitch: 0.25,
        kind: Some(kind.to_owned()),
    };
    let chief = shot("objects\\characters\\masterchief\\masterchief", "biped");
    let warthog = shot("objects\\vehicles\\human\\warthog\\warthog", "vehicle");
    let h3 = ShotOptions {
        shadow: true,
        ..ShotOptions::new(GameId::Halo3)
    };
    let on_reach = ShotOptions {
        shadow: true,
        ..ShotOptions::new(GameId::HaloReach)
    };
    let gl = Arc::new(headless_gl());
    let mut renderer = ModelGlRenderer::new(&gl).unwrap();
    let before = render(&gl, &mut renderer, &halo3, &chief, &h3).pixels;
    let reach_drawn = render(&gl, &mut renderer, &reach, &warthog, &on_reach).pixels;
    let after = render(&gl, &mut renderer, &halo3, &chief, &h3).pixels;
    let unshadowed = render(&gl, &mut renderer, &halo3, &chief, &ShotOptions::new(GameId::Halo3)).pixels;
    let drew = drawn_pixels(&reach_drawn, shot_background(&on_reach));
    assert!(drew > 10_000, "the Reach warthog drew ({drew} pixels)");
    // Without this, a self shadow never applied would pass as well.
    assert!(before != unshadowed, "Halo 3's self shadow changed nothing");
    assert!(
        before == after,
        "Halo 3's shadow read another pipeline's normals"
    );
}

/// WP16-a-S7-01, with `BLAM_TEST_H3EK`: with camo on, turning bloom on only
/// adds light. The Phantom's gravity lift runs at rest, its particles between
/// the eye and the hull from below, and camo is one sorted transparent at
/// the object's origin, so they draw after it: the old `blend_func(ZERO,
/// ZERO)` pass under the bloom erased them, and the object's own light under
/// the camo with them, only when bloom was on. The bloom is built once, after
/// everything, from a source the light camo lets through from the backdrop
/// is taken out of: over the light theme's bright backdrop it adds no more
/// than over the dark one.
#[test]
fn halo_3_camo_with_bloom_only_adds_light() {
    let Some(halo3) = super::kit::kit_source(GameId::Halo3) else {
        return;
    };
    let phantom = Shot {
        model: "objects\\vehicles\\phantom\\phantom".to_owned(),
        shaders: true,
        lights: true,
        yaw: 0.6,
        pitch: -0.35,
        kind: Some("vehicle".to_owned()),
    };
    let camo = |light_theme: bool, bloom: bool| ShotOptions {
        camo: true,
        grid: true,
        time: 3.0,
        light_theme,
        bloom,
        ..ShotOptions::new(GameId::Halo3)
    };
    let gl = Arc::new(headless_gl());
    let mut renderer = ModelGlRenderer::new(&gl).unwrap();
    let mut take = |options: &ShotOptions| render(&gl, &mut renderer, &halo3, &phantom, options).pixels;
    let (plain, bloomed) = (take(&camo(false, false)), take(&camo(false, true)));
    let (light_plain, light_bloomed) = (take(&camo(true, false)), take(&camo(true, true)));
    assert!(
        drawn_pixels(&plain, shot_background(&camo(false, false))) > 10_000,
        "the camo Phantom drew"
    );
    // Without this, a bloom that never built would pass as well.
    assert!(changed_pixels(&plain, &bloomed) > 1_000, "bloom changed nothing under camo");
    let darker = |before: &[u8], after: &[u8]| {
        before
            .chunks(4)
            .zip(after.chunks(4))
            .filter(|(before, after)| (0..3).any(|channel| after[channel].saturating_add(4) < before[channel]))
            .count()
    };
    let darkened = darker(&plain, &bloomed);
    assert!(darkened < 200, "bloom darkened {darkened} pixels of the camo Phantom");
    // The light the bloom adds, summed: the backdrop seen through the camo
    // is not in its source, so a brighter backdrop adds none.
    let added = |before: &[u8], after: &[u8]| -> u64 {
        before
            .chunks(4)
            .zip(after.chunks(4))
            .flat_map(|(before, after)| (0..3).map(move |channel| u64::from(after[channel].saturating_sub(before[channel]))))
            .sum()
    };
    let (dark_added, light_added) = (added(&plain, &bloomed), added(&light_plain, &light_bloomed));
    assert!(
        light_added <= dark_added + dark_added / 20 + 1_000,
        "the light backdrop bloomed through the camo: {light_added} added over it, {dark_added} over the dark one"
    );
}

/// `game`'s decorator sets `swaying` (in the wind) and `still`, drawn with
/// Game Shaders at 0 and 2.5 seconds from `pitch`: both draw each time, the
/// swaying set moves more than `min_moved` pixels, and the still set none.
fn assert_sways_only_in_wind(
    source: &TagSource,
    game: GameId,
    [swaying, still]: [&str; 2],
    pitch: f32,
    min_moved: usize,
) {
    let shot = |model: &str| Shot {
        model: model.to_owned(),
        shaders: true,
        lights: false,
        yaw: 0.6,
        pitch,
        kind: Some("decorator_set".to_owned()),
    };
    let at = |time: f32| ShotOptions {
        time,
        ..ShotOptions::new(game)
    };
    let gl = Arc::new(headless_gl());
    let mut renderer = ModelGlRenderer::new(&gl).unwrap();
    let (swaying, still) = (shot(swaying), shot(still));
    let [swaying_before, swaying_after, still_before, still_after] =
        [(&swaying, 0.0), (&swaying, 2.5), (&still, 0.0), (&still, 2.5)]
            .map(|(shot, time)| render(&gl, &mut renderer, source, shot, &at(time)).pixels);
    let drawn = |pixels: &[u8]| drawn_pixels(pixels, shot_background(&at(0.0)));
    assert!(drawn(&swaying_before) > 10_000 && drawn(&still_before) > 10_000, "both sets drew");
    // Still drawn once moved: a set that vanished would count as moved too.
    assert!(drawn(&swaying_after) > 10_000 && drawn(&still_after) > 10_000, "both sets drew later");
    assert!(changed_pixels(&swaying_before, &swaying_after) > min_moved, "the wind moved the swaying set");
    assert_eq!(changed_pixels(&still_before, &still_after), 0, "nothing moved the still set");
}

/// `game`'s screen-facing decorators at `path` (of `kind`): with Game
/// Shaders they cover as much of the picture from two headings a
/// quarter-turn apart, and baked facing one way they all but vanish edge-on
/// from one of them.
fn assert_faces_eye(source: &TagSource, game: GameId, path: &str, kind: &str) {
    let shot = |shaders: bool, yaw: f32| Shot {
        model: path.to_owned(),
        shaders,
        lights: false,
        yaw,
        pitch: 0.05,
        kind: Some(kind.to_owned()),
    };
    let gl = Arc::new(headless_gl());
    let mut renderer = ModelGlRenderer::new(&gl).unwrap();
    let options = ShotOptions::new(game);
    let mut covered = |shaders: bool, yaw: f32| {
        let pixels = render(&gl, &mut renderer, source, &shot(shaders, yaw), &options).pixels;
        drawn_pixels(&pixels, shot_background(&options)) as f32
    };
    let ratio = |a: f32, b: f32| a.min(b) / a.max(b).max(1.0);
    let turning = ratio(covered(true, 0.0), covered(true, std::f32::consts::FRAC_PI_2));
    let (along, across) = (covered(false, 0.0), covered(false, std::f32::consts::FRAC_PI_2));
    // One heading must draw: two empty pictures give a ratio of 0 as well.
    assert!(along.max(across) > 10_000.0, "baked, the set drew from one heading");
    let baked = ratio(along, across);
    assert!(turning > 0.6, "with Game Shaders they face the eye from both: {turning}");
    assert!(baked < 0.4, "baked one way, they go edge-on from one: {baked}");
}

/// With `BLAM_TEST_H3EK`: Game Shaders draw a Halo 3 decorator set through
/// its own explicit shader, instanced: the Isolation dead grass, whose
/// `wind + dynamic lights` sways, moves between two times, and the
/// Bunkerworld crapweed, `still + dynamic lights`, does not.
#[test]
fn a_halo_3_decorator_set_sways_only_in_the_wind() {
    let Some(halo3) = super::kit::kit_source(GameId::Halo3) else {
        return;
    };
    assert_sways_only_in_wind(
        &halo3,
        GameId::Halo3,
        [
            "levels\\shared\\decorators\\outskirts_tall_grass\\isolation_deadgrass",
            "levels\\dlc\\bunkerworld\\decorators\\crapweed",
        ],
        0.12,
        10_000,
    );
}

/// With `BLAM_TEST_HREK`: Reach's decorators draw through Reach's own
/// shaders, their positions packed in one `uint` each: the M70 gorse,
/// `billboard + wind + dynamic lights`, sways, and the M20 rocks, `solid
/// mesh + dynamic lights`, hold still.
#[test]
fn a_reach_decorator_set_sways_only_in_the_wind() {
    let Some(reach) = super::kit::kit_source(GameId::HaloReach) else {
        return;
    };
    assert_sways_only_in_wind(
        &reach,
        GameId::HaloReach,
        [
            "levels\\shared\\decorators\\gorse_bush\\gorse_bush_m70",
            "levels\\shared\\decorators\\rock_small_m20\\rock_small_m20",
        ],
        0.2,
        5_000,
    );
}

/// With `BLAM_TEST_H4EK`: Halo 4's decorators draw through the source their
/// `material_shader`s carry, their `RGBk` read back: `bush_a`, `billboard +
/// wind + dynamic lights`, sways, and the crash site's rocks, `solid mesh +
/// dynamic lights`, hold still.
#[test]
fn a_halo_4_decorator_set_sways_only_in_the_wind() {
    let Some(halo4) = super::kit::kit_source(GameId::Halo4) else {
        return;
    };
    assert_sways_only_in_wind(
        &halo4,
        GameId::Halo4,
        [
            "environments\\shared\\decorators\\bush_a\\bush_a",
            "environments\\shared\\decorators\\crash\\crash_rock_med\\crash_rock_med",
        ],
        0.2,
        5_000,
    );
}

/// With `BLAM_TEST_HREK`: Reach's arid grass cross-fades between its levels
/// with the Distance card's fade on. Up close it draws its nearest level
/// whole either way; stood back into its first cross-fade (6 to 10 units
/// past each block) the fade changes the picture; and the shown level, with
/// the fade off, swaps the model drawn.
#[test]
fn reach_decorators_cross_fade_between_levels() {
    let Some(reach) = super::kit::kit_source(GameId::HaloReach) else {
        return;
    };
    let shot = Shot {
        model: "levels\\shared\\decorators\\grass_arid\\grass_arid".to_owned(),
        shaders: true,
        lights: false,
        yaw: 0.6,
        pitch: 0.3,
        kind: Some("decorator_set".to_owned()),
    };
    let layout = |fade: bool, level: usize| crate::app::model_preview::decorators::Layout {
        fade,
        level,
        sway: false,
        ..Default::default()
    };
    let at = |scale: f32, fade: bool, level: usize| ShotOptions {
        scale: Some(scale),
        decorator_layout: layout(fade, level),
        ..ShotOptions::new(GameId::HaloReach)
    };
    let gl = Arc::new(headless_gl());
    let mut renderer = ModelGlRenderer::new(&gl).unwrap();
    let mut pixels = |options: &ShotOptions| render(&gl, &mut renderer, &reach, &shot, options).pixels;
    let differ = changed_pixels;
    let near = [pixels(&at(8.0, false, 0)), pixels(&at(8.0, true, 0))];
    let drawn = drawn_pixels(&near[0], shot_background(&at(8.0, false, 0)));
    assert!(drawn > 10_000, "the grass drew: {drawn}");
    assert_eq!(differ(&near[0], &near[1]), 0, "up close the fade changes nothing");
    let far = [pixels(&at(0.5, false, 0)), pixels(&at(0.5, true, 0))];
    // Both pictures drew: a fade that blanked the grass would differ too.
    let background = shot_background(&at(0.5, false, 0));
    for (picture, image) in [("off", &far[0]), ("on", &far[1])] {
        assert!(drawn_pixels(image, background) > 0, "stood back, the fade {picture} drew nothing");
    }
    assert!(differ(&far[0], &far[1]) > 500, "stood back, the levels cross-fade");
    let level_3 = pixels(&at(8.0, false, 2));
    let level_3_drawn = drawn_pixels(&level_3, shot_background(&at(8.0, false, 2)));
    assert!(level_3_drawn > 1_000, "the third level drew: {level_3_drawn}");
    // `DECORATOR_SHOT_DIR`: each picture as a PNG, to look at.
    if let Some(dir) = std::env::var_os("DECORATOR_SHOT_DIR") {
        let named = [("near_off", &near[0]), ("near_on", &near[1]), ("far_off", &far[0]), ("far_on", &far[1]), ("level_3", &level_3)];
        for (name, image) in named {
            save_shot_png(&std::path::Path::new(&dir).join(format!("grass_arid_{name}.png")), image);
        }
    }
    assert!(differ(&near[0], &level_3) > 1_000, "the shown level swaps the model");
}

/// WP19-a-S4-03, with `BLAM_TEST_HREK` (owed, not yet run): a Reach
/// `use parent position but world orientation` effect on the opened object's
/// own marker draws, laid out about its node's bind origin. The drop shield's
/// bubble attaches `drop_shield\fx\active` (world-oriented) under
/// `shield_vitality`; its particles at `up` draw over the bubble once the
/// event has run a while, and leaving them out changes the picture.
/// `REACH_WORLD_FX_SHOT_DIR`: both pictures as PNGs, to look at. Of the
/// kit's 26 world-oriented effects, this and the damage sphere's (a screen
/// effect alone) are the only ones an object attaches at rest.
#[test]
fn a_reach_world_oriented_effect_draws_on_its_own_marker() {
    let Some(reach) = super::kit::kit_source(GameId::HaloReach) else {
        return;
    };
    let shot = Shot {
        model: "objects\\equipment\\drop_shield\\drop_shield_shield\\drop_shield_shield".to_owned(),
        shaders: true,
        lights: true,
        yaw: 0.6,
        pitch: 0.3,
        kind: Some("equipment".to_owned()),
    };
    let on = |dropped: Vec<String>| ShotOptions {
        time: 2.0,
        forced: vec![("shield_vitality".to_owned(), 1.0), ("activation".to_owned(), 1.0)],
        dropped,
        ..ShotOptions::new(GameId::HaloReach)
    };
    let gl = Arc::new(headless_gl());
    let mut renderer = ModelGlRenderer::new(&gl).unwrap();
    let with = render(&gl, &mut renderer, &reach, &shot, &on(Vec::new())).pixels;
    let without = render(&gl, &mut renderer, &reach, &shot, &on(vec!["particles".to_owned()])).pixels;
    if let Some(dir) = std::env::var_os("REACH_WORLD_FX_SHOT_DIR") {
        for (name, image) in [("with_particles", &with), ("without_particles", &without)] {
            save_shot_png(&std::path::Path::new(&dir).join(format!("drop_shield_{name}.png")), image);
        }
    }
    let drawn = drawn_pixels(&with, shot_background(&on(Vec::new())));
    assert!(drawn > 1_000, "the drop shield drew: {drawn}");
    let particles = changed_pixels(&with, &without);
    assert!(particles > 200, "its world-oriented particles drew: {particles}");
}

/// With `BLAM_TEST_H4EK`: Halo 4's juniper swaps levels with the fade on:
/// up close its nearest whole either way, stood back another level.
#[test]
fn halo_4_decorators_swap_levels_with_distance() {
    let Some(halo4) = super::kit::kit_source(GameId::Halo4) else {
        return;
    };
    let shot = Shot {
        model: "levels\\multi\\ca_gore_valley\\decorators\\ca_longbow_juniper_bush\\ca_longbow_juniper_bush".to_owned(),
        shaders: true,
        lights: false,
        yaw: 0.6,
        pitch: 0.3,
        kind: Some("decorator_set".to_owned()),
    };
    let at = |scale: f32, fade: bool| ShotOptions {
        scale: Some(scale),
        decorator_layout: crate::app::model_preview::decorators::Layout {
            fade,
            sway: false,
            ..Default::default()
        },
        ..ShotOptions::new(GameId::Halo4)
    };
    let gl = Arc::new(headless_gl());
    let mut renderer = ModelGlRenderer::new(&gl).unwrap();
    let mut pixels = |options: &ShotOptions| render(&gl, &mut renderer, &halo4, &shot, options).pixels;
    let differ = changed_pixels;
    let near = [pixels(&at(8.0, false)), pixels(&at(8.0, true))];
    assert!(drawn_pixels(&near[0], shot_background(&at(8.0, false))) > 10_000, "the juniper drew");
    assert_eq!(differ(&near[0], &near[1]), 0, "up close the fade changes nothing");
    let far = [pixels(&at(0.5, false)), pixels(&at(0.5, true))];
    // Both pictures drew: a level swap to nothing would differ too.
    let background = shot_background(&at(0.5, false));
    for (picture, image) in [("off", &far[0]), ("on", &far[1])] {
        assert!(drawn_pixels(image, background) > 0, "stood back, the fade {picture} drew nothing");
    }
    assert!(differ(&far[0], &far[1]) > 200, "stood back, another level draws");
}

/// With `BLAM_TEST_H2EK`: Halo 2's screen-facing decorators turn to the eye
/// through their own vertex shader, translated: with Game Shaders the grass
/// field covers as much of the picture from two headings a quarter-turn
/// apart, and without them, baked facing one way, it all but vanishes edge-on
/// from one of them.
#[test]
fn halo_2_decorators_turn_to_the_eye_with_game_shaders() {
    let Some(halo2) = super::kit::kit_source(GameId::Halo2) else {
        return;
    };
    assert_faces_eye(
        &halo2,
        GameId::Halo2,
        "scenarios\\decorators\\grass\\grass_field\\grass_field",
        "decorator_set",
    );
}

/// With `BLAM_TEST_HCEEK`: Halo CE's viewer-facing detail objects turn
/// about the vertical to the eye through the kit's own vertex shader,
/// translated: with Game Shaders the grass field covers as much of the
/// picture from two headings a quarter-turn apart, and without them, baked
/// facing one way, it all but vanishes edge-on from one of them.
#[test]
fn halo_ce_detail_objects_turn_to_the_eye_with_game_shaders() {
    let Some(halo_ce) = super::kit::kit_source(GameId::HaloCe) else {
        return;
    };
    assert_faces_eye(
        &halo_ce,
        GameId::HaloCe,
        "effects\\detail_objects\\grass_field\\grass_field",
        "detail_object_collection",
    );
}

/// The gen3 pipelines share one set of targets: a Reach frame after a Halo 3
/// one, at the same size, draws through the set Halo 3 made rather than a
/// second, and hands it back.
#[test]
fn gen3_games_share_one_set_of_targets() {
    let (Some(halo3), Some(reach)) = (
        super::kit::kit_source(GameId::Halo3),
        super::kit::kit_source(GameId::HaloReach),
    ) else {
        return;
    };
    let shot = |model: &str, kind: &str| Shot {
        model: model.to_owned(),
        shaders: true,
        lights: true,
        yaw: 0.6,
        pitch: 0.25,
        kind: Some(kind.to_owned()),
    };
    let gl = Arc::new(headless_gl());
    let mut renderer = ModelGlRenderer::new(&gl).unwrap();
    let chief = shot("objects\\characters\\masterchief\\masterchief", "biped");
    render(
        &gl,
        &mut renderer,
        &halo3,
        &chief,
        &ShotOptions::new(GameId::Halo3),
    );
    let made = renderer.gen3_targets_normal();
    assert!(made.is_some(), "Halo 3's frame handed its targets back");
    let warthog = shot("objects\\vehicles\\human\\warthog\\warthog", "vehicle");
    render(
        &gl,
        &mut renderer,
        &reach,
        &warthog,
        &ShotOptions::new(GameId::HaloReach),
    );
    assert_eq!(
        renderer.gen3_targets_normal(),
        made,
        "Reach drew through Halo 3's set"
    );
}

/// A context too old for the gen3 passes draws Reach's materials as with
/// Game Shaders off, and says so; one that runs them says nothing. Needs
/// `BLAM_TEST_HREK` set to the Reach kit's tags folder.
#[test]
fn a_context_without_gen3_shaders_says_so() {
    let Some(source) = super::kit::kit_source(GameId::HaloReach) else {
        return;
    };
    let shot = Shot {
        model: "objects\\characters\\elite\\elite".to_owned(),
        shaders: true,
        lights: false,
        yaw: 0.0,
        pitch: 0.0,
        kind: None,
    };
    let options = ShotOptions::new(GameId::HaloReach);
    let gl = Arc::new(headless_gl());
    let noted = |shot: &Shot, gen3_supported: bool| {
        let mut renderer = ModelGlRenderer::new(&gl).unwrap();
        renderer.core_mut().gen3_supported = gen3_supported;
        let pixels = render(&gl, &mut renderer, &source, shot, &options).pixels;
        (pixels, std::mem::take(&mut renderer.core_mut().notes))
    };
    let (without_pixels, without) = noted(&shot, false);
    assert!(
        without
            .iter()
            .any(|note| note.contains("need desktop OpenGL 4.1")),
        "{without:?}"
    );
    let (with_pixels, with) = noted(&shot, true);
    assert!(with.is_empty(), "{with:?}");
    // The picture too, not only the note: the materials still draw, and
    // draw as with Game Shaders off, not through the gen3 programs.
    let drew = drawn_pixels(&without_pixels, shot_background(&options));
    assert!(drew > 10_000, "the elite drew without the gen3 passes ({drew} pixels)");
    assert!(without_pixels != with_pixels, "the gen3 passes changed nothing");
    let (off_pixels, _) = noted(&Shot { shaders: false, ..shot }, true);
    let off_by_much = without_pixels
        .chunks(4)
        .zip(off_pixels.chunks(4))
        .filter(|(a, b)| a[..3].iter().zip(&b[..3]).any(|(a, b)| a.abs_diff(*b) > 8))
        .count();
    assert!(
        off_by_much * 200 < without_pixels.len() / 4,
        "{off_by_much} pixels differ from the shot with Game Shaders off"
    );
}

/// Halo CE's and Halo 2's passes are the game's shaders, transparent ones
/// too: without Game Shaders only the preview's own program draws, and with
/// them the same objects draw through more. Each object has transparent
/// passes, so the check cannot pass by having none.
#[test]
#[cfg_attr(
    not(target_os = "macos"),
    ignore = "reads the GL calls, which only the macOS context records"
)]
fn without_game_shaders_no_game_pass_draws() {
    let cases = [
        (GameId::HaloCe, "vehicles\\warthog\\warthog"),
        (GameId::Halo2, "objects\\vehicles\\warthog\\warthog"),
    ];
    for (game, model) in cases {
        let Some(source) = super::kit::kit_source(game) else {
            continue;
        };
        let root = source.loose_root().unwrap();
        let data = super::kit::kit_preview(root, game, model, "vehicle", *b"vehi");
        let textures = materials::resolve_model_textures(&source, None, &data.preview.materials, true);
        assert!(
            textures.iter().any(|texture| {
                !texture.dx9_layers[crate::app::model_preview::dx9::passes::Dx9Layer::Transparent
                    as usize]
                    .is_empty()
            }),
            "{game:?} {model}: no transparent pass to leave out"
        );
        let programs = |shaders| {
            let shot = Shot {
                model: model.to_owned(),
                shaders,
                lights: true,
                yaw: 0.6,
                pitch: 0.25,
                kind: Some("vehicle".to_owned()),
            };
            let shown = shoot(&source, &[(shot, ShotOptions::new(game))]).remove(0);
            shown
                .gl_calls
                .iter()
                .filter_map(|line| line.strip_prefix("glUseProgram "))
                .filter(|program| *program != "0")
                .map(str::to_owned)
                .collect::<std::collections::BTreeSet<_>>()
        };
        assert_eq!(programs(false).len(), 1, "{game:?} {model}: off");
        assert!(programs(true).len() > 1, "{game:?} {model}: on");
    }
}

/// Shoots Reach's banshee imposter on its own and beside its model, as PNGs
/// in `BABOON_IMPOSTER_SHOTS`, with `BLAM_TEST_HREK` naming the kit's tags.
#[test]
#[ignore = "manual: set BABOON_IMPOSTER_SHOTS and BLAM_TEST_HREK"]
fn imposter_shots() {
    let (Some(dir), Some(source)) = (
        std::env::var_os("BABOON_IMPOSTER_SHOTS"),
        super::kit::kit_source(GameId::HaloReach),
    ) else {
        eprintln!("imposter_shots: skipped; set BABOON_IMPOSTER_SHOTS and BLAM_TEST_HREK to shoot");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let gl = Arc::new(headless_gl());
    unsafe {
        eprintln!("GL {}", gl.get_parameter_string(glow::VERSION));
    }
    let mut renderer = ModelGlRenderer::new(&gl).unwrap();
    let model = r"objects\vehicles\covenant\banshee\banshee";
    for (name, kind, imposter) in [
        ("imposter", Some("imposter"), false),
        ("model", None, false),
        ("model_with_imposter", None, true),
    ] {
        let options = ShotOptions { imposter, ..ShotOptions::new(GameId::HaloReach) };
        let shot = Shot {
            model: model.to_owned(),
            shaders: false,
            lights: true,
            yaw: 0.6,
            pitch: 0.25,
            kind: kind.map(str::to_owned),
        };
        let pixels = render(&gl, &mut renderer, &source, &shot, &options).pixels;
        // Something drew: not every pixel is the background's.
        assert!(drawn_pixels(&pixels, shot_background(&options)) > 0, "banshee_{name}: nothing drawn");
        save_shot_png(&dir.join(format!("banshee_{name}.png")), &pixels);
    }
}
