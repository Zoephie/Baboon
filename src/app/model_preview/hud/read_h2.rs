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

use blam_tags::{TagFieldData, TagFile, TagStruct};

use super::read::{
    Base, Collection, Condition, Curvature, HudDefinition, HudGlobals, Layer, Placement, ScreenMode, States, TextFormat,
    Widget, WidgetKind, enum_name, has_flag, plain,
};
use crate::app::model_preview::common::fields::{elements, ref_path};
use crate::app::model_preview::dx9::passes::{Dx9Clock, Dx9DrawPass, PASS_GLSL_VERSION};
use crate::app::model_preview::dx9::stage::Dx9VertexStage;
use crate::app::model_preview::gen3::shaders::Gen3Pass;
use crate::app::model_preview::h2::shader::{prepare_draw_pass, resolve_h2_layer_passes};
use crate::app::model_preview::load::TagReader;
use crate::core::hlsl::parse::TextureKind;
use crate::core::shader_translate::h2::{PixelShaderOptions, translate};

/// The `new_hud_definition` group.
pub(crate) const NHDT: u32 = u32::from_be_bytes(*b"nhdt");

/// A unit's share of the screen's height.
pub(crate) const UNITS_HIGH: f32 = 960.0;
/// How far in from the screen's edges the anchors sit, in units.
pub(crate) const ANCHOR_INSET: f32 = 48.0;

/// Whether the bitmap at `path` is Halo 2's crosshair sheet, which the
/// game draws at half its texels wherever it's used: its one HUD bitmap
/// made at twice the size, with no flag to say so.
pub(crate) fn is_half_sized(path: &str) -> bool {
    super::sources::tag_path_key(path) == r"ui\hud\bitmaps\new_hud\crosshairs\hud_reticles"
}

/// Its fullscreen, halfscreen and quarterscreen placements, with the
/// screen modes each covers.
const MODES: [(&str, u32); 3] = [("fullscreen", 1 | 2), ("halfscreen", 4), ("quarterscreen", 8 | 16)];

/// `tag`, a Halo 2 `new_hud_definition`.
pub(crate) fn read_h2_hud_definition(tag: &TagFile) -> HudDefinition {
    let root = tag.root();
    let mut collections: Vec<Collection> = Vec::new();
    let mut add = |anchor: String, widget: Widget| match collections.iter_mut().find(|collection| collection.base.name == anchor) {
        Some(collection) => collection.widgets.push(widget),
        None => {
            let source = collections.len();
            collections.push(Collection {
                base: Base { name: anchor, ..Base::default() },
                widgets: vec![widget],
                source,
                layer: Layer::default(),
                datasource: None,
            });
        }
    };
    for (index, widget) in elements(root, "bitmap widgets").into_iter().enumerate() {
        let flip = |flag| has_flag(widget, "flags", flag);
        add(
            enum_name(widget, "anchor"),
            Widget {
                source: ("bitmap widgets", index),
                base: read_base(widget, true),
                kind: WidgetKind::Bitmap {
                    bitmap: ref_path(widget, "bitmap"),
                    sequence: widget
                        .read_int_any("fullscreen sequence index")
                        .and_then(|value| usize::try_from(value).ok())
                        .unwrap_or(0),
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
        add(
            enum_name(widget, "anchor"),
            Widget {
                source: ("text widgets", index),
                base: read_base(widget, false),
                kind: WidgetKind::Text {
                    // The engine's font slot, a line of `font_table.txt`:
                    // `default` is the full screen HUD message font (6),
                    // `number font` the HUD number font (8).
                    font: if enum_name(widget, "fullscreen font index") == "number font" { 8 } else { 6 },
                    input: widget.read_string_id("string").unwrap_or_default(),
                    format: TextFormat { number: has_flag(widget, "flags", "string is a number"), ..TextFormat::default() },
                },
            },
        );
    }
    HudDefinition { collections }
}

/// A widget's name, placements and states. Text widgets have no
/// registration point: their offset is where their string starts.
fn read_base(widget: TagStruct<'_>, registered: bool) -> Base {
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
                scale: [0.0, 0.0],
                index,
                // The placements are fields of the widget, not a block the
                // preview's Edit mode can write: left be for now.
                templated: true,
            }
        })
        .collect();
    // The game values its inputs 1 and 2 read (`hud_input1`, `hud_input2`).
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
    Base {
        name: widget.read_string_id("name").unwrap_or_default(),
        external_inputs,
        flat: true,
        h2_shader: ref_path(widget, "shader"),
        states: read_states(widget),
        placements,
        ..Base::default()
    }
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

/// A `point_2d` or `real_point_2d` field.
fn point(holder: TagStruct<'_>, name: &str) -> [f32; 2] {
    match holder.field(name).and_then(|field| field.value()) {
        Some(TagFieldData::Point2d(point)) => [f32::from(point.x), f32::from(point.y)],
        Some(TagFieldData::RealPoint2d(point)) => [point.x, point.y],
        _ => [0.0, 0.0],
    }
}

/// Halo 2's screen in each mode: flat, a unit a 960th of the player's
/// window's height, with nothing kept back for a title-safe area and the
/// anchors inset instead.
pub(crate) fn h2_hud_globals() -> HudGlobals {
    let curvatures = [
        ScreenMode::FullscreenWide,
        ScreenMode::FullscreenStandard,
        ScreenMode::Halfscreen,
        ScreenMode::QuarterscreenWide,
        ScreenMode::QuarterscreenStandard,
    ]
    .into_iter()
    .map(|mode| {
        let width = (UNITS_HIGH * mode.aspect()).round();
        Curvature {
            modes: mode.bit(),
            virtual_size: [width, UNITS_HIGH],
            title_safe: 0.0,
            anchor_inset: [ANCHOR_INSET; 2],
            sensor_origin: [ANCHOR_INSET, UNITS_HIGH - ANCHOR_INSET],
            ..Curvature::flat()
        }
    })
    .collect();
    HudGlobals { skins: 1, curvatures, ..HudGlobals::default() }
}

/// A Halo 2 widget's shader, drawn as the game draws it: its template's
/// pass's pixel shader (the kit's `rasterizer\pixel_shaders_dx9` source,
/// translated) over the widget's bitmap, with the shader's colours, which
/// it keeps as animated parameters, filled in. The pass's `screen` vertex
/// shader is the preview's own.
pub(crate) struct H2Shading {
    /// The pass, as the HUD draws it.
    pub(crate) pass: Arc<Gen3Pass>,
    /// The pass's path, its program's key.
    pub(crate) key: String,
    /// The constants and their animations.
    pub(crate) draw: Dx9DrawPass,
    /// The register components the widget's fade fills (`global_alpha`).
    pub(crate) alpha: Vec<(u32, usize)>,
}

impl H2Shading {
    /// The pixel shader's constants at `seconds`, faded by `alpha`.
    /// The pass's constants at `seconds`, faded to `alpha`, with the
    /// widget's `inputs` as `hud_input1` and `hud_input2`.
    pub(crate) fn constants(&self, seconds: f32, alpha: f32, inputs: [f32; 2]) -> Vec<(u32, [f32; 4])> {
        let values: crate::app::model_preview::functions::FunctionValues =
            [("hud_input1".to_owned(), inputs[0]), ("hud_input2".to_owned(), inputs[1])].into();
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

/// The HUD's vertex stage for a Halo 2 pass: placed and fitted as the
/// preview places its bitmaps, handing the pixel stage what the game's
/// `screen` vertex shader does (the bitmap's coordinates, white).
pub(crate) const H2_VERTEX: &str = "#version 330
in vec2 a_POSITION0;
in vec2 a_TEXCOORD0;
uniform vec4 chud_screen_size;
uniform vec4 chud_screen_scale_and_offset;
uniform vec4 chud_widget_transform1;
uniform vec4 chud_widget_transform2;
uniform vec4 chud_texture_transform;
out vec4 v_color0;
out vec4 v_color1;
out vec4 v_tc0;
out vec4 v_tc1;
out vec4 v_tc2;
out vec4 v_tc3;
out vec4 v_tc4;
out vec4 v_tc5;
out vec4 v_tc6;
out vec4 v_tc7;
out float v_fog;
void main() {
    vec4 local = vec4(a_POSITION0, 0.0, 1.0);
    vec2 share = vec2(dot(local, chud_widget_transform1), dot(local, chud_widget_transform2)) / chud_screen_size.zw;
    vec2 pixel = chud_screen_scale_and_offset.xz + chud_screen_scale_and_offset.yw * 2.0 * share;
    gl_Position = vec4(2.0 * pixel.x / chud_screen_size.x - 1.0, 1.0 - 2.0 * pixel.y / chud_screen_size.y, 0.0, 1.0);
    v_tc0 = vec4(a_TEXCOORD0 * chud_texture_transform.xy + chud_texture_transform.zw, 0.0, 1.0);
    v_color0 = vec4(1.0);
    v_color1 = vec4(0.0);
    v_tc1 = v_tc0;
    v_tc2 = v_tc0;
    v_tc3 = v_tc0;
    v_tc4 = vec4(0.0);
    v_tc5 = vec4(0.0);
    v_tc6 = vec4(0.0);
    v_tc7 = vec4(0.0);
    v_fog = 0.0;
}
";

/// The shading of the Halo 2 HUD shader at `path`.
pub(crate) fn h2_shading(reader: &TagReader, path: &str) -> Result<H2Shading, String> {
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
    let pass = resolve_h2_layer_passes(&shader, load, &layer, 0)?
        .into_iter()
        .next()
        .ok_or_else(|| format!("{path}'s template has no pass"))?;
    let root = reader.source.loose_root().ok_or("Halo 2 HUD shaders need a loose kit")?;
    let file = root.join("rasterizer").join("pixel_shaders_dx9").join(pass.pixel_shader_file());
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
    // The pass's own vertex stage isn't drawn, so any stands in.
    let draw = prepare_draw_pass(
        &pass,
        &psh,
        Default::default(),
        1.0,
        |_, _| None,
        |_| [1.0, 1.0],
        Some((Dx9VertexStage::Default, Arc::from(""))),
    )?;
    let gen3 = Gen3Pass {
        fullscreen: false,
        vertex: H2_VERTEX.to_owned(),
        pixel: draw.fragment.to_string(),
        uniforms: Vec::new(),
        textures: vec![("s0".to_owned(), TextureKind::Flat)],
    };
    Ok(H2Shading { pass: Arc::new(gen3), key: format!("h2:{}", pass.path), draw, alpha })
}
