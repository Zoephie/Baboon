//! A Halo 2 `new_hud_definition` read into what the preview lays out:
//! a flat list of bitmap and text widgets, each placed by its own anchor
//! with an offset and registration point per screen mode, and shown by
//! `[Y]` and `[N]` state flags. They are gathered into one collection per
//! anchor for the Widgets pane.
//!
//! Halo 2 has no curvature. Its HUD art is drawn at half size on a 640 by
//! 480 screen, so a unit is a 960th of the screen's height, the screen is
//! as wide as its shape, and the anchors sit 48 units (5% of the height)
//! in from its edges: measured against an in-game shot of the Master
//! Chief's HUD, where the battle rifle's 206-unit panel and the shield
//! meter 192 units above the motion sensor anchor land on the game's.

use std::sync::Arc;

use blam_tags::{TagFieldData, TagFile, TagFunction, TagStruct};

use super::read::{
    Base, Condition, Curvature, FieldsAt, HudDefinition, HudGlobals, Placement, PlacementWrite, ScreenMode, ScreenModes, States,
    TextFormat, Widget, WidgetKind, enum_name, has_flag, plain, point,
};
use blam_sim::tag_files::tag_fields::{elements, ref_path};
use blam_sim::math::function_definitions::tag_function_at;
use blam_render::render_methods::render_method_submit_dx9::{Dx9DrawPass, Dx9TextureSource, PASS_GLSL_VERSION};
use blam_sim::render::pass_animation_dx9::Dx9Clock;
use blam_sim::bitmaps::bitmap_images::Gen3Bitmap;
use super::scene::read_hud_bitmap;
use blam_render::rasterizer::dx9::compile_vertex_shaders::vertex_stage::Dx9VertexStage;
use super::pass::HudPass;
use blam_render::render_methods::render_method_submit_halo2::prepare_draw_pass;
use blam_sim::render_methods::render_method_definitions_halo2::{Dx9Pass, Dx9ParameterValue};
use blam_sim::render_methods::render_method_definitions_halo2::passes::{reads_frame_copy, resolve_h2_layer_passes};

/// Whether a pass reads the scene already drawn behind it (the framebuffer,
/// a copy of the frame, depth, texaccum): a HUD widget that does distorts
/// the game world, which a HUD preview has none of.
fn h2_pass_reads_scene(pass: &Dx9Pass) -> bool {
    pass.textures.iter().any(|texture| {
        matches!(
            &texture.value,
            Dx9ParameterValue::Extern(name) if name.starts_with("GLOBAL target") || reads_frame_copy(name)
        )
    })
}

/// The HUD's own colours, which the game sets as it plays: the shield bar
/// reads them as its flash, its gradient's dark end and its light end.
/// These stand-ins are the blues of an in-game shot.
fn hud_custom_color(name: &str) -> Option<[f32; 3]> {
    match name {
        "HUD custom color 1" => Some([0.6, 0.85, 1.0]),
        "HUD custom color 2" => Some([0.25, 0.55, 0.85]),
        "HUD custom color 3" => Some([0.32, 0.68, 1.0]),
        "HUD custom color 4" => Some([1.0; 3]),
        _ => None,
    }
}
use crate::app::model_preview::load::TagReader;
use blam_shade::translate::translate_halo2::{PixelShaderOptions, translate};

/// The `new_hud_definition` group.
pub(crate) const NHDT: u32 = u32::from_be_bytes(*b"nhdt");

/// A unit's share of the screen's height.
pub(crate) const UNITS_HIGH: f32 = 960.0;

/// How a split screen's units compare with the full screen's: a unit is
/// the original game's, a 480th of the whole television's height, where
/// MCC's full screen halved it for art at twice the size. So a player's
/// window is 240 high, and art is half as many units as full screen.
///
/// Read from the shipped tags, not measured in game: their split offsets
/// are half the full screen's (an ammo meter 205 wide sits at -204, and at
/// -98 in split screen), and the two sides of a scope, 94 wide, meet only
/// drawn 47 wide.
pub(crate) const SPLIT_ART: f32 = 0.5;

/// The units a player's window is high in `mode`.
fn units_high(mode: ScreenMode) -> f32 {
    if mode.is_split() { UNITS_HIGH * SPLIT_ART / mode.split()[1] } else { UNITS_HIGH }
}
/// How far in from the screen's edges the anchors sit, in units.
pub(crate) const ANCHOR_INSET: f32 = 48.0;
/// How far below the screen's centre the crosshair and lock-on anchors
/// sit, in units: measured in Tag Test at 1080p (17 Dec 2026), 0.081 of
/// the screen's height.
pub(crate) const CROSSHAIR_DROP: f32 = 78.0;

/// Whether the bitmap at `path` is Halo 2's crosshair sheet, which the
/// game draws at half its texels wherever it's used: its one HUD bitmap
/// made at twice the size, with no flag to say so.
pub(crate) fn is_half_sized(path: &str) -> bool {
    super::sources::tag_path_key(path) == r"ui\hud\bitmaps\new_hud\crosshairs\hud_reticles"
}

/// Its fullscreen, halfscreen and quarterscreen placements, with the
/// screen modes each covers.
const MODES: [(&str, ScreenModes); 3] = [
    ("fullscreen", ScreenModes::of(&[ScreenMode::FullscreenWide, ScreenMode::FullscreenStandard])),
    ("halfscreen", ScreenModes::of(&[ScreenMode::Halfscreen])),
    ("quarterscreen", ScreenModes::of(&[ScreenMode::QuarterscreenWide, ScreenMode::QuarterscreenStandard])),
];

/// `tag`, a Halo 2 `new_hud_definition`, with the sprites, fonts and text
/// sizes its widgets name for the screen `mode`: split screen has smaller
/// ones of its own.
pub(crate) fn read_h2_hud_definition(tag: &TagFile, mode: ScreenMode) -> HudDefinition {
    let root = tag.root();
    let split = MODES.iter().find(|(_, modes)| modes.covers(mode)).map_or("fullscreen", |(name, _)| name);
    let (sequence_field, font_field) = (format!("{split} sequence index"), format!("{split} font index"));
    let mut hud = HudDefinition::default();
    for (index, widget) in elements(root, "bitmap widgets").into_iter().enumerate() {
        let flip = |flag| has_flag(widget, "flags", flag);
        // No sequence (-1, the scoreboard's in quarter screen) draws
        // nothing there.
        let sequence = usize::try_from(widget.read_int_any(&sequence_field).unwrap_or(0)).ok();
        hud.add(
            &enum_name(widget, "anchor"),
            Widget {
                source: ("bitmap widgets", index),
                base: read_base(widget, true, ("bitmap widgets", index)),
                kind: WidgetKind::Bitmap {
                    bitmap: sequence.and_then(|_| ref_path(widget, "bitmap")),
                    sequence: sequence.unwrap_or(0),
                    manual: None,
                    mirror_horizontal: flip("(scope) mirror horizontally"),
                    mirror_vertical: flip("(scope) mirror vertically"),
                    flip: [flip("flip horizontally"), flip("flip vertically")],
                    permute: false,
                    extend_border: flip("(scope) stretch"),
                },
            },
        );
    }
    for (index, widget) in elements(root, "text widgets").into_iter().enumerate() {
        hud.add(
            &enum_name(widget, "anchor"),
            Widget {
                source: ("text widgets", index),
                base: read_base(widget, false, ("text widgets", index)),
                kind: WidgetKind::Text {
                    // The engine's font slot, a line of `font_table.txt`:
                    // `default` is the full screen HUD message font (6),
                    // `number font` the HUD number font (8).
                    font: if enum_name(widget, &font_field) == "number font" { 8 } else { 6 },
                    input: widget.read_string_id("string").unwrap_or_default(),
                    format: TextFormat { number: has_flag(widget, "flags", "string is a number"), ..TextFormat::default() },
                },
            },
        );
    }
    hud
}

/// A widget's name, placements and states. Text widgets have no
/// registration point: their offset is where their string starts.
fn read_base(widget: TagStruct<'_>, registered: bool, at: (&'static str, usize)) -> Base {
    let anchor = enum_name(widget, "anchor");
    // A text widget's justification is where its offset holds it: its
    // top left, top middle or top right.
    let justified = match enum_name(widget, "justification").as_str() {
        "center" => [0.0, -1.0],
        "right" => [1.0, -1.0],
        _ => [-1.0, -1.0],
    };
    let placements = MODES
        .iter()
        .enumerate()
        .map(|(index, (mode, modes))| {
            // A share of the sprite from its top left, where Reach's origin
            // runs -1 to 1.
            let origin = if registered {
                point(widget, &format!("{mode} registration point")).map(|share| share * 2.0 - 1.0)
            } else {
                justified
            };
            Placement {
                modes: *modes,
                anchor: anchor.clone(),
                origin,
                offset: point(widget, &format!("{mode} offset")),
                // Text has a size of its own; sprites don't.
                scale: if registered { [0.0; 2] } else { [widget.read_real(&format!("{mode} scale")).unwrap_or(0.0); 2] },
                index,
                templated: false,
                // Each mode's offset and registration point, fields of the
                // widget's own.
                write: Some(Arc::new(PlacementWrite {
                    offset: format!("{mode} offset"),
                    origin: registered.then(|| format!("{mode} registration point")),
                    sign: [1.0, 1.0],
                    shift: [0.0, 0.0],
                })),
            }
        })
        .collect();
    // The game values its inputs read (`hud_input1` to `hud_input4`).
    let input = |field: &str| {
        let name = enum_name(unnamed_holding(widget, "input 1").unwrap_or(widget), field);
        if name.starts_with("BASIC zero") || name.is_empty() { "zero".to_owned() } else { name }
    };
    // A shield meter's shader is handed the shield by the game: input 1
    // is how far the bar is lit (`flash_extension`), input 2 where the
    // shield stood before a hit (`flash_leading_edge_position`), the part
    // between flashing as the shield lost. With nothing lost, both are the
    // shield.
    let external_inputs = if enum_name(widget, "special hud type") == "unit shield meter" {
        ["UNIT shield".to_owned(), "UNIT shield".to_owned()]
    } else {
        [input("input 1"), input("input 2")]
    };
    let h2_effect = elements(widget, "effect").first().and_then(|effect| read_effect(*effect, &input)).map(Arc::new);
    Base {
        name: widget.read_string_id("name").unwrap_or_default(),
        h2_effect,
        fields_at: Some(Arc::new(FieldsAt { hud: None, steps: vec![at], run: None })),
        external_inputs,
        flat: true,
        h2_shader: ref_path(widget, "shader"),
        states: read_states(widget),
        placements,
        ..Base::default()
    }
}

/// One of a widget effect's functions: what it reads, and its curve.
#[derive(Debug, Clone)]
pub(crate) struct EffectFunction {
    /// The game value it reads (`input name`), or the time when unnamed.
    input: Option<String>,
    /// The game value its range reads (`range name`), or 1 when unnamed.
    range: Option<String>,
    /// Seconds to a cycle of the time.
    period: f32,
    /// None where its bytes don't read, when it stands still.
    function: Option<TagFunction>,
}

impl EffectFunction {
    /// Its value at the game `values`, `clock` milliseconds since the HUD
    /// last changed (infinite once settled, which reads the time as 0), or
    /// `rest` with no function.
    pub(crate) fn value(&self, values: &super::layout::Values, clock: f32, rest: f32) -> f32 {
        let Some(function) = &self.function else {
            return rest;
        };
        let input = match &self.input {
            Some(name) => values.get(name),
            None if self.period > 0.0 && clock.is_finite() => (clock / 1000.0 / self.period).rem_euclid(1.0),
            None => 0.0,
        };
        let range = self.range.as_ref().map_or(1.0, |name| values.get(name));
        function.evaluate(input, range)
    }
}

/// A widget's `effect`: its scale across and down, turn (clockwise, in
/// radians) and offset across and down (in units), each where its flag
/// applies it.
#[derive(Debug, Clone, Default)]
pub(crate) struct H2Effect {
    pub(crate) scale: Option<[EffectFunction; 2]>,
    pub(crate) theta: Option<EffectFunction>,
    pub(crate) offset: Option<[EffectFunction; 2]>,
}

impl H2Effect {
    /// The game values its applied functions read.
    pub(crate) fn reads(&self) -> impl Iterator<Item = &String> {
        let scale = self.scale.iter().flatten();
        let offset = self.offset.iter().flatten();
        scale.chain(&self.theta).chain(offset).flat_map(|function| function.input.iter().chain(&function.range))
    }

    /// `pose` with the effect applied at the game `values`.
    pub(crate) fn apply(&self, pose: &mut super::layout::Pose, values: &super::layout::Values, clock: f32) {
        if let Some(scale) = &self.scale {
            for (axis, function) in scale.iter().enumerate() {
                pose.scale[axis] *= function.value(values, clock, 1.0);
            }
        }
        if let Some(theta) = &self.theta {
            pose.rotation += theta.value(values, clock, 0.0);
        }
        if let Some(offset) = &self.offset {
            for (axis, function) in offset.iter().enumerate() {
                pose.offset[axis] += function.value(values, clock, 0.0);
            }
        }
    }
}

/// A widget's `effect`, its five functions in order: horizontal and
/// vertical scale, theta, horizontal and vertical offset. `input` names
/// the game value each of the widget's `hud_input1` to `4` reads.
fn read_effect(effect: TagStruct<'_>, input: &dyn Fn(&str) -> String) -> Option<H2Effect> {
    let applies = |flag| has_flag(effect, "flags", flag);
    let named = |holder: TagStruct<'_>, field: &str| {
        let name = holder.read_string_id(field).filter(|name| !name.is_empty())?;
        // `hud_inputN` reads the widget's input N; other names are read as
        // they are.
        Some(match name.strip_prefix("hud_input").and_then(|slot| slot.parse::<u8>().ok()) {
            Some(slot @ 1..=4) => input(&format!("input {slot}")),
            _ => name,
        })
    };
    let functions: Vec<EffectFunction> = effect
        .fields()
        .filter_map(|field| field.as_struct())
        .map(|holder| EffectFunction {
            input: named(holder, "input name"),
            range: named(holder, "range name"),
            period: holder.read_real("time period in seconds").unwrap_or(0.0),
            function: tag_function_at(&holder, "function/function"),
        })
        .collect();
    let [horizontal, vertical, theta, across, down]: [EffectFunction; 5] = functions.try_into().ok()?;
    let effect = H2Effect {
        scale: applies("apply scale").then_some([horizontal, vertical]),
        theta: applies("apply theta").then_some(theta),
        offset: applies("apply offset").then_some([across, down]),
    };
    (effect.scale.is_some() || effect.theta.is_some() || effect.offset.is_some()).then_some(effect)
}

/// The `[Y]` words: each with a bit set is a group, any of whose bits will
/// do. Any `[N]` bit hides the widget.
fn read_states(widget: TagStruct<'_>) -> States {
    let mut states = States::default();
    let mut hidden = Vec::new();
    let holder = unnamed_holding(widget, "[Y]").unwrap_or(widget);
    for field in holder.fields() {
        // The `[Y]` and `[N]` marks are cut from the names as shown.
        let name = field.name();
        let set = match field.value() {
            Some(TagFieldData::ByteFlags { names, .. } | TagFieldData::WordFlags { names, .. } | TagFieldData::LongFlags { names, .. }) => names,
            _ => continue,
        };
        let conditions = set.iter().map(|(_, bit)| Condition { name: plain(bit), invert: false });
        if name.starts_with("[Y]") {
            let group: Vec<Condition> = conditions.collect();
            if !group.is_empty() {
                states.active.push(group);
            }
        } else if name.starts_with("[N]") {
            hidden.extend(conditions);
        }
    }
    if !hidden.is_empty() {
        states.hidden.push(hidden);
    }
    states
}

/// The widget's unnamed struct with a field whose name starts `start`:
/// one holds its inputs, the next its `[Y]` and `[N]` words.
fn unnamed_holding<'a>(widget: TagStruct<'a>, start: &str) -> Option<TagStruct<'a>> {
    widget.fields().find_map(|field| {
        field.as_struct().filter(|inner| inner.fields().any(|field| field.name().starts_with(start)))
    })
}

/// Halo 2's screen in each mode: flat, [`units_high`], with nothing kept
/// back for a title-safe area and the anchors inset instead, by as much of
/// the television in split screen as in full. The crosshair is as far down
/// its window in each.
pub(crate) fn h2_hud_globals() -> HudGlobals {
    HudGlobals::flat(units_high, |screen| {
        let high = screen.virtual_size[1];
        let inset = if high < UNITS_HIGH { ANCHOR_INSET * SPLIT_ART } else { ANCHOR_INSET };
        Curvature {
            anchor_inset: [inset; 2],
            sensor_origin: [inset, high - inset],
            crosshair: [0.0, CROSSHAIR_DROP * high / UNITS_HIGH],
            ..screen
        }
    })
}

/// A Halo 2 widget's shader, drawn as the game draws it: its template's
/// pass's pixel shader (the kit's `rasterizer\pixel_shaders_dx9` source,
/// translated) over the widget's bitmap, with the shader's colours, which
/// it keeps as animated parameters, filled in. The pass's `screen` vertex
/// shader is the preview's own.
pub(crate) struct H2Shading {
    /// The pass, as the HUD draws it.
    pub(crate) pass: Arc<HudPass>,
    /// The pass's path, its program's key.
    pub(crate) key: String,
    /// The constants and their animations.
    pub(crate) draw: Dx9DrawPass,
    /// The register components the widget's fade fills (`global_alpha`).
    pub(crate) alpha: Vec<(u32, usize)>,
    /// The shader's own bitmaps (a mask, say), each on its sampler slot;
    /// every other slot samples the widget's bitmap.
    pub(crate) maps: ShaderMaps,
    /// The game values its animations read besides the widget's own
    /// inputs (`hud_input1`, `hud_input2`).
    pub(crate) reads: Vec<String>,
    /// It distorts the game world behind the HUD (a scope's blur): over the
    /// preview's plain background that looks like nothing at all, so it
    /// isn't drawn.
    pub(crate) reads_screen: bool,
}

/// A Halo 2 HUD shader's own bitmaps: what they're known by (the texture
/// bind groups' key), and each with its sampler slot.
#[derive(Clone)]
pub(crate) struct ShaderMaps {
    pub(crate) key: Arc<str>,
    pub(crate) maps: Arc<[ShaderMap]>,
}

/// One of a shader's own bitmaps, on sampler slot `slot`.
pub(crate) struct ShaderMap {
    pub(crate) slot: u32,
    /// Path and image index: what the texture is kept under.
    pub(crate) key: (String, usize),
    pub(crate) bitmap: Gen3Bitmap,
}

impl H2Shading {
    /// The pixel shader's constants at `seconds`, faded by `alpha`.
    /// The pass's constants at `seconds`, faded to `alpha`, with the
    /// widget's `inputs` as `hud_input1` and `hud_input2`.
    /// The pass's constants at `seconds`, faded to `alpha`, with the
    /// widget's `inputs` as `hud_input1` and `hud_input2` and the game
    /// `values` for the rest it reads.
    pub(crate) fn constants(&self, seconds: f32, alpha: f32, inputs: [f32; 2], game: &super::layout::Values) -> Vec<(u32, [f32; 4])> {
        let values: blam_sim::objects::object_functions::FunctionValues =
            [("hud_input1".to_owned(), inputs[0]), ("hud_input2".to_owned(), inputs[1])]
                .into_iter()
                .chain(self.reads.iter().map(|name| (name.clone(), game.get(name))))
                .collect();
        let clock = Dx9Clock { time: seconds, values: Some(&values) };
        let mut constants = self.draw.constants.clone();
        for (register, value) in &mut constants {
            self.draw.animate_constant(*register, value, clock);
            for (faded, component) in &self.alpha {
                if faded == register {
                    value[*component] = alpha;
                }
            }
        }
        constants
    }
}

/// Whether the Halo 2 HUD shader at `path` distorts the world behind the
/// HUD, read from its pass alone: a shader whose source can't be drawn
/// here is still left out if it does, rather than shown as its bitmap.
pub(crate) fn h2_shader_reads_scene(reader: &TagReader, path: &str) -> bool {
    h2_pass_of(reader, path).is_ok_and(|pass| h2_pass_reads_scene(&pass))
}

/// The one pass of the Halo 2 HUD shader at `path`, the game's HUD colours
/// in place of the externs it reads them by.
fn h2_pass_of(reader: &TagReader, path: &str) -> Result<Dx9Pass, String> {
    let shader = reader.load(path, "shader", *b"shad").map_err(|error| format!("{path}: {error}"))?;
    let load = |path: &str, group: &str, tag: &[u8; 4]| reader.load(path, group, *tag).ok();
    // A HUD template's one pass, on whatever layer it names.
    let template_path = shader.root().read_tag_ref_path("template").filter(|path| !path.is_empty());
    let template = template_path
        .as_deref()
        .and_then(|template| load(template, "shader_template", b"stem"))
        .ok_or_else(|| format!("{path} has no template"))?;
    let layer = elements(template.root(), "LODs")
        .first()
        .and_then(|lod| elements(*lod, "pass").first().and_then(|pass| pass.read_enum_option("layer")))
        .ok_or_else(|| format!("{path}'s template has no pass"))?;
    let mut pass = resolve_h2_layer_passes(&shader, load, &layer, 0)?
        .into_iter()
        .next()
        .ok_or_else(|| format!("{path}'s template has no pass"))?;
    for (_, value) in &mut pass.parameters {
        if let Dx9ParameterValue::Extern(name) = value
            && let Some(color) = hud_custom_color(name)
        {
            *value = Dx9ParameterValue::Color(color);
        }
    }
    Ok(pass)
}

/// The shading of the Halo 2 HUD shader at `path`.
pub(crate) fn h2_shading(reader: &TagReader, path: &str) -> Result<H2Shading, String> {
    let pass = h2_pass_of(reader, path)?;
    let root = reader.source().loose_root().ok_or("Halo 2 HUD shaders need a loose kit")?;
    // The tag names the file in whatever case; Linux's disks care.
    let shader_file = pass.pixel_shader_file();
    let names = ["rasterizer", "pixel_shaders_dx9", shader_file.as_str()];
    let file = crate::core::folder_merge::matching_path_under(root, &names)?
        .ok_or_else(|| format!("{}: not found", names.join("/")))?;
    let psh = std::fs::read(&file).map_err(|error| format!("{}: {error}", file.display()))?;
    let psh = String::from_utf8_lossy(&psh);
    let alpha = translate(&psh, PASS_GLSL_VERSION, &PixelShaderOptions::default())?
        .constants
        .iter()
        .filter(|binding| binding.source.trim_start_matches('$') == "global_alpha")
        .flat_map(|binding| {
            binding.components.chars().map(|component| {
                let index = match component {
                    'r' | 'x' => 0,
                    'g' | 'y' => 1,
                    'b' | 'z' => 2,
                    _ => 3,
                };
                (binding.register, index)
            })
        })
        .collect();
    // The pass's own vertex stage isn't drawn, so any stands in. Its own
    // bitmaps decode as the widget's do.
    let mut loaded: Vec<(String, Gen3Bitmap)> = Vec::new();
    let draw = prepare_draw_pass(
        &pass,
        &psh,
        Default::default(),
        1.0,
        |path, _| {
            let mut bitmap = read_hud_bitmap(reader, path, 0)?;
            // Read raw, as the widget's own (Halo 2's HUD shaders apply no
            // sRGB curve).
            bitmap.1 = blam_sim::bitmaps::bitmap_images::ImageTexels::Linear;
            let image = Arc::clone(&bitmap.0);
            loaded.push((path.to_owned(), bitmap));
            Some(image)
        },
        |_| [1.0, 1.0],
        Some((Dx9VertexStage::Default, Arc::from(""))),
    )?;
    let maps: Arc<[ShaderMap]> = draw
        .textures
        .iter()
        .filter_map(|texture| {
            let Dx9TextureSource::Image(Some(image)) = &texture.source else {
                return None;
            };
            let (path, bitmap) = loaded.iter().find(|(_, bitmap)| Arc::ptr_eq(&bitmap.0, image))?;
            Some(ShaderMap { slot: texture.slot, key: (path.clone(), 0), bitmap: bitmap.clone() })
        })
        .collect();
    let key = maps.iter().map(|map| format!("{}={}", map.slot, map.key.0)).collect::<Vec<_>>().join(";");
    let gen3 = HudPass::flat(&draw.fragment)?;
    let mut reads: Vec<String> = draw
        .function_inputs()
        .filter(|name| !name.is_empty() && !name.starts_with("hud_input"))
        .map(str::to_owned)
        .collect();
    reads.sort();
    reads.dedup();
    let reads_screen = h2_pass_reads_scene(&pass);
    Ok(H2Shading {
        pass: Arc::new(gen3),
        key: format!("h2:{}", pass.path),
        draw,
        alpha,
        maps: ShaderMaps { key: Arc::from(key), maps },
        reads,
        reads_screen,
    })
}
