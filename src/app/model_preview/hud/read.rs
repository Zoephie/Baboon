//! A Reach `chud_definition` and the `chud_globals_definition` it draws
//! with, read into what the preview lays out and draws.
//!
//! A widget's placement, state and render data are either its own or a
//! template tag's (`chud_widget_*_template`): the template wins when the
//! widget names one, as Reach's tools read them.

use std::sync::Arc;

use blam_tags::{TagFile, TagStruct};

use crate::app::model_preview::common::fields::{argb, elements, ref_path};
use crate::app::model_preview::load::TagReader;

/// Where the HUD globals sit in every Reach kit.
pub(crate) const GLOBALS_PATH: &str = "ui\\chud\\globals";

/// The screen modes a placement or curvature can cover
/// (`chud_curvature_res_flags`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScreenMode {
    FullscreenWide,
    FullscreenStandard,
    Halfscreen,
    QuarterscreenWide,
    QuarterscreenStandard,
}

impl ScreenMode {
    /// Its bit in a `window state` or `res flags` field.
    pub(crate) fn bit(self) -> u32 {
        match self {
            Self::FullscreenWide => 1,
            Self::FullscreenStandard => 2,
            Self::Halfscreen => 4,
            Self::QuarterscreenWide => 8,
            Self::QuarterscreenStandard => 16,
        }
    }

    /// The `chud_state_enum` condition that holds in this mode.
    pub(crate) fn condition(self) -> &'static str {
        match self {
            Self::FullscreenWide => "fullscreen wide",
            Self::FullscreenStandard => "fullscreen standard",
            Self::Halfscreen => "halfscreen",
            Self::QuarterscreenWide => "quarterscreen wide",
            Self::QuarterscreenStandard => "quarterscreen standard",
        }
    }
}

/// One condition of a state tree, perhaps inverted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Condition {
    /// As `chud_state_enum` names it: `"zoomed"`.
    pub(crate) name: String,
    pub(crate) invert: bool,
}

/// One of a widget's Active, Flash or Hidden trees: every group must hold,
/// and a group holds when any of its conditions does. Empty means unset.
pub(crate) type StateTree = Vec<Vec<Condition>>;

#[derive(Debug, Clone, Default)]
pub(crate) struct States {
    pub(crate) active: StateTree,
    pub(crate) flash: StateTree,
    pub(crate) hidden: StateTree,
}

impl States {
    /// Every condition any of the three trees names.
    pub(crate) fn conditions(&self) -> impl Iterator<Item = &Condition> {
        [&self.active, &self.flash, &self.hidden]
            .into_iter()
            .flatten()
            .flatten()
    }
}

/// Where a widget or collection sits in one or more screen modes.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Placement {
    /// The `window state` bits it covers; none means it is the default.
    pub(crate) modes: u32,
    /// As `chud_anchor_type_enum` names it: `"top right"`, `"crosshair"`.
    pub(crate) anchor: String,
    /// The pivot, -1 to 1 on each axis from the left or top edge.
    pub(crate) origin: [f32; 2],
    pub(crate) offset: [f32; 2],
    /// 0 on an axis means 1.
    pub(crate) scale: [f32; 2],
}

/// How a widget is shaded: its shader type and what feeds its inputs.
#[derive(Debug, Clone, Default)]
pub(crate) struct Render {
    /// The index of `chud_shader_type_enum`, which picks the globals'
    /// `shaders` element.
    pub(crate) shader_type: usize,
    pub(crate) custom_colors: [[f32; 4]; 4],
    pub(crate) custom_scalars: [f32; 4],
    /// `chud_render_color_output_enum` names for outputs A to F.
    pub(crate) color_outputs: [String; 6],
    /// `chud_render_scalar_output_enum` names for outputs A to F.
    pub(crate) scalar_outputs: [String; 6],
    /// `render_blend_mode`'s name: `"alpha blend"`.
    pub(crate) blend: String,
}

/// What a widget draws.
#[derive(Debug, Clone)]
pub(crate) enum WidgetKind {
    Bitmap {
        bitmap: Option<String>,
        sequence: usize,
        mirror_horizontal: bool,
        mirror_vertical: bool,
    },
    /// Not drawn yet: its string comes from the game.
    Text,
}

/// The fields widgets and their collections share (`base`).
#[derive(Debug, Clone, Default)]
pub(crate) struct Base {
    pub(crate) name: String,
    pub(crate) sort_layer: i32,
    pub(crate) inherit_sort_layer: bool,
    /// `no curvature (and on top)`.
    pub(crate) flat: bool,
    pub(crate) states: States,
    pub(crate) placements: Vec<Placement>,
    pub(crate) render: Option<Render>,
    /// `chud_render_external_input_enum` names for external inputs A and B:
    /// the game values its animations and shader read.
    pub(crate) external_inputs: [String; 2],
    /// The animation it plays while active, which places, turns and fades
    /// it by its input (a crosshair's pieces spreading as it blooms).
    pub(crate) active_animation: Option<Animation>,
}

/// One track's keyframes: a time in milliseconds and the value there.
pub(crate) type Track<T> = Vec<(f32, T)>;

/// A `chud_animation_definition`, as one widget plays it.
#[derive(Debug, Clone, Default)]
pub(crate) struct Animation {
    /// `chud_widget_animation_input_type_enum`: `"time"`, `"extern 1"`,
    /// `"extern 2"` or `"zero"`.
    pub(crate) input: String,
    pub(crate) position: Track<[f32; 2]>,
    /// About the screen's axis, in radians.
    pub(crate) rotation: Track<f32>,
    pub(crate) scale: Track<[f32; 2]>,
    pub(crate) alpha: Track<f32>,
}

#[derive(Debug, Clone)]
pub(crate) struct Widget {
    pub(crate) base: Base,
    pub(crate) kind: WidgetKind,
}

#[derive(Debug, Clone)]
pub(crate) struct Collection {
    pub(crate) base: Base,
    pub(crate) widgets: Vec<Widget>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct HudDefinition {
    pub(crate) collections: Vec<Collection>,
}

impl HudDefinition {
    /// Every condition any widget or collection names, sorted, once each.
    pub(crate) fn conditions(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .collections
            .iter()
            .flat_map(|collection| {
                std::iter::once(&collection.base)
                    .chain(collection.widgets.iter().map(|widget| &widget.base))
            })
            .flat_map(|base| base.states.conditions())
            .map(|condition| condition.name.clone())
            .collect();
        names.sort();
        names.dedup();
        names
    }
}

/// One `curvature infos` element: the virtual screen, safe frame and bend
/// for the screen modes it covers.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Curvature {
    pub(crate) modes: u32,
    /// TL, CL, BL, TM, CM, BM, TR, CR, BR: where the corners, edge midpoints
    /// and centre of the HUD land, -1 to 1.
    pub(crate) points: [[f32; 2]; 9],
    pub(crate) virtual_size: [f32; 2],
    /// `global safe frame horiz.` and `vert.`: the share of the screen the
    /// HUD may use.
    pub(crate) safe_frame: [f32; 2],
    /// `safe frame horizontal ding` and `vertical ding`.
    pub(crate) ding: [f32; 2],
}

impl Curvature {
    /// A flat 1280 by 720 screen, for globals without one.
    pub(crate) fn flat() -> Self {
        let mut points = [[0.0; 2]; 9];
        for (index, point) in points.iter_mut().enumerate() {
            *point = [(index / 3) as f32 - 1.0, (index % 3) as f32 - 1.0];
        }
        Self {
            modes: 0,
            points,
            virtual_size: [1280.0, 720.0],
            safe_frame: [1.0, 1.0],
            ding: [0.0, 0.0],
        }
    }
}

/// The parts of `chud_globals_definition` the preview reads.
#[derive(Debug, Clone, Default)]
pub(crate) struct HudGlobals {
    /// Each shader type's source file (`chud_meter`), from the pixel
    /// shader its `shaders` element names.
    pub(crate) shader_files: Vec<Option<String>>,
    /// The default skin's curvature infos.
    pub(crate) curvatures: Vec<Curvature>,
    /// The default skin's colours, by field name (`"crosshair normal"`).
    pub(crate) colors: Vec<(String, [f32; 4])>,
}

impl HudGlobals {
    /// The curvature for `mode`: the first that covers it, else the first.
    pub(crate) fn curvature(&self, mode: ScreenMode) -> Curvature {
        self.curvatures
            .iter()
            .find(|curvature| curvature.modes & mode.bit() != 0)
            .or_else(|| self.curvatures.first())
            .cloned()
            .unwrap_or_else(Curvature::flat)
    }

    /// The skin colour a colour output names, if the globals have one.
    pub(crate) fn color(&self, name: &str) -> Option<[f32; 4]> {
        // Reach spells one of its fields `crosshair enemy)`.
        self.colors
            .iter()
            .find(|(field, _)| field.trim_end_matches(')') == name.trim_end_matches(')'))
            .map(|(_, color)| *color)
    }
}

/// A name with its `{alias}`, `#comment` and other marks cut, as the
/// editors show it.
fn plain(name: &str) -> String {
    blam_tags::field_name::option_display_name(name).into_owned()
}

fn enum_name(holder: TagStruct<'_>, field: &str) -> String {
    holder.read_enum_name(field).map(|name| plain(&name)).unwrap_or_default()
}

fn enum_index(holder: TagStruct<'_>, field: &str) -> usize {
    holder
        .read_int_any(field)
        .and_then(|value| usize::try_from(value).ok())
        .unwrap_or(0)
}

fn has_flag(holder: TagStruct<'_>, field: &str, flag: &str) -> bool {
    holder
        .read_flag_names(field)
        .is_some_and(|names| names.iter().any(|(_, name)| plain(name) == flag))
}

fn flag_bits(holder: TagStruct<'_>, field: &str) -> u32 {
    holder
        .read_int_any(field)
        .and_then(|value| u32::try_from(value).ok())
        .unwrap_or(0)
}

fn point(holder: TagStruct<'_>, field: &str) -> [f32; 2] {
    let point = holder.read_point2d(field);
    [point.x, point.y]
}

/// The block `name` of `data`, or of the template tag `data`'s
/// `<name> template` names when it names one that loads. The template's
/// tag is returned too, for the elements to borrow from.
fn data_block<'a>(
    reader: &TagReader,
    data: TagStruct<'a>,
    name: &str,
    extension: &str,
    group: [u8; 4],
) -> (Option<Arc<TagFile>>, Vec<TagStruct<'a>>) {
    let template = ref_path(data, &format!("{name} template"))
        .and_then(|path| reader.load(&path, extension, group).ok());
    (template, elements(data, name))
}

fn state_tree(holder: TagStruct<'_>, block: &str) -> StateTree {
    elements(holder, block)
        .into_iter()
        .map(|and| {
            elements(and, "OR")
                .into_iter()
                .map(|or| Condition {
                    name: enum_name(or, "condition"),
                    invert: has_flag(or, "flags", "Invert condition"),
                })
                .collect()
        })
        .collect()
}

fn read_states_element(element: TagStruct<'_>) -> States {
    States {
        active: state_tree(element, "Active State"),
        flash: state_tree(element, "Flash State"),
        hidden: state_tree(element, "Hidden State"),
    }
}

fn read_placement(element: TagStruct<'_>) -> Placement {
    Placement {
        modes: flag_bits(element, "window state"),
        anchor: enum_name(element, "anchor type"),
        origin: point(element, "widget origin"),
        offset: point(element, "origin offset"),
        scale: point(element, "widget scale"),
    }
}

fn read_render(element: TagStruct<'_>) -> Render {
    let letters = ["A", "B", "C", "D", "E", "F"];
    Render {
        shader_type: enum_index(element, "shader type"),
        custom_colors: std::array::from_fn(|index| argb(element, &format!("custom color {}", letters[index]))),
        custom_scalars: std::array::from_fn(|index| {
            element.read_real(&format!("custom scalar {}", letters[index])).unwrap_or(0.0)
        }),
        color_outputs: std::array::from_fn(|index| enum_name(element, &format!("color output {}", letters[index]))),
        scalar_outputs: std::array::from_fn(|index| enum_name(element, &format!("scalar output {}", letters[index]))),
        blend: enum_name(element, "alpha blend mode"),
    }
}

/// The first element of a `<name> data` struct's block, its own or its
/// template's, read by `read`.
fn first_of<T>(
    reader: &TagReader,
    base: TagStruct<'_>,
    name: &str,
    extension: &str,
    group: [u8; 4],
    read: impl Fn(TagStruct<'_>) -> T,
) -> Option<T> {
    let data = base.field(&format!("{name} data"))?.as_struct()?;
    let (template, own) = data_block(reader, data, &format!("{name} data"), extension, group);
    if let Some(template) = template {
        return elements(template.root(), &format!("{name} data")).first().map(|element| read(*element));
    }
    own.first().map(|element| read(*element))
}

/// The field of `holder` whose shown name is `name`, for fields stored with
/// a unit or other mark after it (`time offset:milliseconds`).
fn field_named<'a>(holder: TagStruct<'a>, name: &str) -> Option<blam_tags::TagField<'a>> {
    holder.fields().find(|field| plain(field.name()) == name)
}

/// The keyframes of `animation`'s first `track`, each read by `value`.
fn track<T>(animation: TagStruct<'_>, name: &str, value: impl Fn(TagStruct<'_>) -> Option<T>) -> Track<T> {
    let Some(track) = elements(animation, name).into_iter().next() else {
        return Vec::new();
    };
    elements(track, "keyframes")
        .into_iter()
        .filter_map(|keyframe| {
            let time = keyframe
                .field("base")
                .and_then(|field| field.as_struct())
                .and_then(|base| match field_named(base, "time offset")?.value()? {
                    blam_tags::TagFieldData::Real(time) => Some(time),
                    _ => None,
                })
                .unwrap_or(0.0);
            Some((time, value(keyframe)?))
        })
        .collect()
}

fn read_animation(path: &str, input: String, reader: &TagReader) -> Option<Animation> {
    let tag = reader.load(path, "chud_animation_definition", *b"chad").ok()?;
    let root = tag.root();
    Some(Animation {
        input,
        position: track(root, "position", |keyframe| {
            let point = keyframe.read_point3d("position");
            Some([point.x, point.y])
        }),
        rotation: track(root, "rotation", |keyframe| match keyframe.field("angles")?.value()? {
            blam_tags::TagFieldData::RealEulerAngles3d(angles) => Some(angles.yaw),
            _ => None,
        }),
        scale: track(root, "scale", |keyframe| match keyframe.field("scale")?.value()? {
            blam_tags::TagFieldData::RealVector2d(scale) => Some([scale.i, scale.j]),
            _ => None,
        }),
        alpha: track(root, "alpha", |keyframe| keyframe.read_real("scalar value")),
    })
}

/// The widget's `active` animation, from its animation data or template.
fn read_active_animation(element: TagStruct<'_>, reader: &TagReader) -> Option<Animation> {
    let active = element.field("active")?.as_struct()?;
    let path = ref_path(active, "animation")?;
    read_animation(&path, enum_name(active, "input type"), reader)
}

fn read_base(reader: &TagReader, holder: TagStruct<'_>) -> Base {
    let Some(base) = holder.field("base").and_then(|field| field.as_struct()) else {
        return Base::default();
    };
    let placements = base
        .field("placement data")
        .and_then(|field| field.as_struct())
        .map(|data| {
            let (template, own) =
                data_block(reader, data, "placement data", "chud_widget_placement_data_template", *b"wpdt");
            match template {
                Some(template) => elements(template.root(), "placement data")
                    .into_iter()
                    .map(read_placement)
                    .collect(),
                None => own.into_iter().map(read_placement).collect(),
            }
        })
        .unwrap_or_default();
    Base {
        name: base.read_string_id("artist name").unwrap_or_default(),
        sort_layer: base.read_int_any("sort layer").and_then(|value| i32::try_from(value).ok()).unwrap_or(0),
        inherit_sort_layer: has_flag(base, "base flags", "inherit sort layer"),
        flat: has_flag(base, "base flags", "no curvature (and on top)"),
        states: first_of(reader, base, "state", "chud_widget_state_data_template", *b"wsdt", read_states_element)
            .unwrap_or_default(),
        placements,
        render: first_of(reader, base, "render", "chud_widget_render_data_template", *b"wrdt", read_render),
        external_inputs: [enum_name(base, "external input A"), enum_name(base, "external input B")],
        active_animation: first_of(
            reader,
            base,
            "animation",
            "chud_widget_animation_data_template",
            *b"wadt",
            |element| read_active_animation(element, reader),
        )
        .flatten(),
    }
}

/// `tag`, a Reach `chud_definition`, with its templates read through `reader`.
pub(crate) fn read_hud_definition(reader: &TagReader, tag: &TagFile) -> HudDefinition {
    let collections = elements(tag.root(), "widget collections")
        .into_iter()
        .map(|collection| {
            let bitmaps = elements(collection, "bitmap widgets")
                .into_iter()
                .map(|widget| Widget {
                    base: read_base(reader, widget),
                    kind: WidgetKind::Bitmap {
                        bitmap: ref_path(widget, "bitmap"),
                        sequence: enum_index(widget, "sequence index"),
                        mirror_horizontal: has_flag(widget, "flags", "mirror horizontal"),
                        mirror_vertical: has_flag(widget, "flags", "mirror vertical"),
                    },
                });
            let texts = elements(collection, "text widgets")
                .into_iter()
                .map(|widget| Widget {
                    base: read_base(reader, widget),
                    kind: WidgetKind::Text,
                });
            Collection {
                base: read_base(reader, collection),
                widgets: bitmaps.chain(texts).collect(),
            }
        })
        .collect();
    HudDefinition { collections }
}

/// The kit's HUD globals, or flat defaults when they do not load.
pub(crate) fn read_hud_globals(reader: &TagReader) -> HudGlobals {
    let Ok(tag) = reader.load(GLOBALS_PATH, "chud_globals_definition", *b"chgd") else {
        return HudGlobals::default();
    };
    let root = tag.root();
    let shader_files = elements(root, "shaders")
        .into_iter()
        .map(|shader| {
            let path = ref_path(shader, "pixel shader")?;
            Some(path.rsplit('\\').next().unwrap_or(&path).to_owned())
        })
        .collect();
    let skin = elements(root, "skins").into_iter().next();
    let curvatures = skin
        .map(|skin| {
            elements(skin, "curvature infos")
                .into_iter()
                .map(|info| {
                    let names = ["TL", "CL", "BL", "TM", "CM", "BM", "TR", "CR", "BR"];
                    let points = std::array::from_fn(|index| {
                        info.fields()
                            .find(|field| plain(field.name()).starts_with(&format!("curvature point {}", names[index])))
                            .and_then(|field| match field.value() {
                                Some(blam_tags::TagFieldData::RealPoint2d(point)) => Some([point.x, point.y]),
                                _ => None,
                            })
                            .unwrap_or([(index / 3) as f32 - 1.0, (index % 3) as f32 - 1.0])
                    });
                    let integer = |field: &str| info.read_int_any(field).map_or(0.0, |value| value as f32);
                    Curvature {
                        modes: flag_bits(info, "res flags"),
                        points,
                        virtual_size: [integer("virtual width"), integer("virtual height")],
                        safe_frame: [
                            info.read_real("global safe frame horiz.").unwrap_or(1.0),
                            info.read_real("global safe frame vert.").unwrap_or(1.0),
                        ],
                        ding: [
                            info.read_real("safe frame horizontal ding").unwrap_or(0.0),
                            info.read_real("safe frame vertical ding").unwrap_or(0.0),
                        ],
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    let colors = skin
        .map(|skin| {
            skin.fields()
                .filter_map(|field| match field.value() {
                    Some(blam_tags::TagFieldData::RealArgbColor(color)) => Some((
                        plain(field.name()),
                        [color.red, color.green, color.blue, color.alpha],
                    )),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();
    HudGlobals {
        shader_files,
        curvatures,
        colors,
    }
}
