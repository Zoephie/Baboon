//! Halo 3's area screen effects: what an effect does to the whole picture while
//! the camera is near it. `screen_effect_sample` folds all of them into one set
//! of settings, which the final composite applies before the tone curve.

use std::sync::Arc;

use crate::app::model_preview::common::math::{Rows, rows4_scaling, rows_product};

use blam_tags::{TagFile, TagFunction, TagStruct};

use crate::app::model_preview::common::fields::{elements, has_flag, has_flag_labelled};
use crate::app::model_preview::common::named_function::tag_function_at;
use crate::app::model_preview::common::view::{PartFollow, ViewFrame};
use crate::app::model_preview::effects::{
    EffectOnsets, EffectTimes, for_each_attached_part, part_frame, read_part_placement,
};
use crate::app::model_preview::functions::FunctionValues;
use crate::app::model_preview::{
    data::{RenderModelPreview, RenderModelPreviewMarker, RenderModelPreviewMaterial},
    load::TagReader,
};
use crate::app::model_preview::common::marker::MarkerFrame;

/// `build_saturation_matrix`'s weights.
const LUMINANCE: [f32; 3] = [0.212_656, 0.715_158, 0.072_185_6];
/// `set_hue_saturaton_and_color_filters`' `scale`.
const CONTRAST_SCALE: f32 = 10.0;

/// `render_postprocess_blur`'s `flt`s, as ODST has them.
const BLUR_OFFSET: f32 = -0.5;
const BLUR_FLOOR: f32 = 0.35;
const BLUR_BLEND: f32 = 300.0;
/// `shader_count`'s limit in `s_screen_effect_shader_sample_result`.
const MOST_SCREEN_SHADERS: usize = 8;

/// What `evaluate_falloff` gives a function for its range.
const FALLOFF_RANGE: f32 = 0.5;
/// `k_real_epsilon` (halo3.dll's `0.000099999997` in `screen_effect_sample`).
const REAL_EPSILON: f32 = 1.0e-4;

type Matrix = Rows<4>;

/// `s_screen_effect_settings`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Gen3ScreenSettings {
    exposure_boost: f32,
    /// Reach's `exposure deboost`, stops taken off as `boost` adds them.
    exposure_deboost: f32,
    hue_left: f32,
    hue_right: f32,
    saturate: f32,
    desaturate: f32,
    contrast_enhance: f32,
    gamma_enhance: f32,
    gamma_reduce: f32,
    /// Reach's `bright noise` and `dark noise`, for the final composite.
    bright_noise: f32,
    dark_noise: f32,
    color_filter: [f32; 3],
    color_floor: [f32; 3],
    /// ODST's `horizontal blur` and `vertical blur`.
    blur: [f32; 2],
    /// ODST's `fov in` and `fov out`, in stops of the view's tangent.
    fov: [f32; 2],
    /// ODST's `vision mode`.
    vision: f32,
    /// ODST's `motion suck`: on a definition its amount, and on what is sampled
    /// the way the view seems to have moved.
    suck: f32,
    suck_toward: [f32; 3],
}

impl Default for Gen3ScreenSettings {
    /// `set_defaults`.
    fn default() -> Self {
        Self {
            exposure_boost: 0.0,
            exposure_deboost: 0.0,
            hue_left: 0.0,
            hue_right: 0.0,
            saturate: 0.0,
            desaturate: 0.0,
            contrast_enhance: 0.0,
            gamma_enhance: 0.0,
            gamma_reduce: 0.0,
            bright_noise: 0.0,
            dark_noise: 0.0,
            color_filter: [1.0; 3],
            color_floor: [0.0; 3],
            blur: [0.0; 2],
            fov: [0.0; 2],
            vision: 0.0,
            suck: 0.0,
            suck_toward: [0.0; 3],
        }
    }
}

impl Gen3ScreenSettings {
    /// `accumulate_settings`: the strongest of each, not their sum.
    pub(crate) fn accumulate(&mut self, other: &Self, falloff: f32, toward: [f32; 3]) {
        let falloff = falloff.clamp(0.0, 1.0);
        let most = |mine: &mut f32, theirs: f32| *mine = mine.max(falloff * theirs);
        most(&mut self.exposure_boost, other.exposure_boost);
        most(&mut self.exposure_deboost, other.exposure_deboost);
        most(&mut self.hue_left, other.hue_left);
        most(&mut self.hue_right, other.hue_right);
        most(&mut self.saturate, other.saturate);
        most(&mut self.desaturate, other.desaturate);
        most(&mut self.contrast_enhance, other.contrast_enhance);
        most(&mut self.gamma_enhance, other.gamma_enhance);
        most(&mut self.gamma_reduce, other.gamma_reduce);
        most(&mut self.bright_noise, other.bright_noise);
        most(&mut self.dark_noise, other.dark_noise);
        for channel in 0..3 {
            let toward = falloff * other.color_filter[channel] + (1.0 - falloff);
            self.color_filter[channel] = self.color_filter[channel].min(toward);
            most(&mut self.color_floor[channel], other.color_floor[channel]);
        }
        for axis in 0..2 {
            most(&mut self.blur[axis], other.blur[axis]);
            most(&mut self.fov[axis], other.fov[axis]);
        }
        most(&mut self.vision, other.vision);
        // Unlike all the rest, this one adds up.
        let length = toward.iter().map(|axis| axis * axis).sum::<f32>().sqrt();
        let unit = if length >= 0.0001 {
            toward.map(|axis| axis / length)
        } else {
            toward
        };
        for axis in 0..3 {
            self.suck_toward[axis] += unit[axis] * other.suck * falloff;
        }
    }

    /// `other`, sampled apart (another placement's effects), folded in as
    /// `screen_effect_sample` folds each effect: the strongest of each, the
    /// filter's lowest, the motion suck's sum. Order does not matter.
    pub(crate) fn merge(&mut self, other: &Self) {
        // A sampled settings' own `suck` is 0, so this adds no suck.
        self.accumulate(other, 1.0, [0.0; 3]);
        for axis in 0..3 {
            self.suck_toward[axis] += other.suck_toward[axis];
        }
    }

    /// ODST's vision mode, which draws VISR above 0.
    pub(crate) fn vision(&self) -> f32 {
        self.vision
    }

    /// `distortion_apply`'s motion, if any.
    pub(crate) fn suck(&self) -> Option<[f32; 3]> {
        (self.suck_toward != [0.0; 3]).then_some(self.suck_toward)
    }

    /// `c_player_view::render_postprocess_blur`: the blurred copy's spread by
    /// axis, and how much of it covers the picture. None with neither blur on.
    pub(crate) fn blur(&self) -> Option<([f32; 2], f32)> {
        let [horizontal, vertical] = self.blur;
        if horizontal <= 0.0 && vertical <= 0.0 {
            return None;
        }
        let spread = self.blur.map(|blur| (blur + BLUR_OFFSET).max(BLUR_FLOOR));
        Some((
            spread,
            (horizontal.max(vertical) * BLUR_BLEND / 255.0).clamp(0.0, 1.0),
        ))
    }

    /// How much wider the view is than the preview's lens, by
    /// `screen_effect_apply_field_of_view_scale`.
    pub(crate) fn view_scale(&self, half_lens: f32) -> f32 {
        let [fov_in, fov_out] = self.fov;
        if (fov_out - fov_in).abs() <= 0.0001 {
            return 1.0;
        }
        let half = (2f32.powf(fov_out - fov_in) * half_lens.tan()).atan();
        let whole = (half * 2.0).clamp(1f32.to_radians(), 150f32.to_radians());
        (whole * 0.5).tan() / half_lens.tan()
    }

    /// `set_hue_saturaton_and_color_filters`, for a color on the left of it.
    pub(crate) fn color_matrix(&self) -> Matrix {
        if *self == Self::default() {
            return identity();
        }
        let hue = (self.hue_right - self.hue_left).rem_euclid(360.0);
        let saturation = (self.saturate - self.desaturate + 1.0).clamp(-10.0, 10.0);
        let contrast = self.contrast_enhance * self.contrast_enhance;
        let [red, green, blue] = self.color_filter;
        let gain = 1.0 + CONTRAST_SCALE * contrast;
        let mut filters = rows4_scaling([red * gain, green * gain, blue * gain]);
        filters[3] = [
            -self.color_floor[0] - contrast,
            -self.color_floor[1] - contrast,
            -self.color_floor[2] - contrast,
            1.0,
        ];
        rows_product(
            rows_product(saturation_matrix(saturation), filters),
            hue_matrix(hue),
        )
    }

    /// `postprocess_player_view`'s contrast.
    pub(crate) fn gamma(&self) -> f32 {
        (1.0 + self.gamma_enhance - self.gamma_reduce).clamp(0.01, 10.0)
    }

    /// How much the picture brightens, by stops of exposure.
    pub(crate) fn exposure(&self) -> f32 {
        2f32.powf(self.exposure_boost)
    }

    /// Reach's `c_player_view::render`: the stops it hands
    /// `setup_camera_fx_parameters`, boost less deboost.
    pub(crate) fn stops(&self) -> f32 {
        self.exposure_boost - self.exposure_deboost
    }

    /// Reach's bright and dark noise, for `apply_noise`.
    pub(crate) fn noise(&self) -> [f32; 2] {
        [self.bright_noise, self.dark_noise]
    }
}

/// Halo 4's `s_single_screen_effect_definition` camera settings (its +108,
/// what `screen_effect_sample` hands `accumulate_settings`, MCC
/// halo4_tag_test 0x1403BCC70): Reach's terms, its `motion suck` the sum of
/// `motion suck` and `bloom buffer motion suck` (0x1403BCC70 adds both
/// along the way to the effect). Its `fov in` / `fov out` are the update
/// thread's (0x1403BE440), not this sample's, so they stay 0; the colour
/// replace, `tron` and the grading lookup have no field here.
pub(crate) fn read_h4_screen_settings(element: TagStruct<'_>) -> Gen3ScreenSettings {
    let real = |name: &str| element.read_real(name).unwrap_or(0.0);
    let color = |name: &str| {
        let color = element.read_rgb(name);
        [color.red, color.green, color.blue]
    };
    Gen3ScreenSettings {
        exposure_boost: real("exposure boost"),
        exposure_deboost: real("exposure deboost"),
        hue_left: real("hue left"),
        hue_right: real("hue right"),
        saturate: real("saturation"),
        desaturate: real("desaturation"),
        contrast_enhance: real("contrast enhance"),
        gamma_enhance: real("gamma enhance"),
        gamma_reduce: real("gamma reduce"),
        bright_noise: real("bright noise"),
        dark_noise: real("dark noise"),
        color_filter: color("color filter"),
        color_floor: color("color floor"),
        blur: [real("horizontal blur"), real("vertical blur")],
        fov: [0.0; 2],
        vision: real("vision mode"),
        suck: real("motion suck") + real("bloom buffer motion suck"),
        suck_toward: [0.0; 3],
    }
}

fn identity() -> Matrix {
    rows4_scaling([1.0; 3])
}

/// `build_saturation_matrix`.
fn saturation_matrix(saturation: f32) -> Matrix {
    let rest = 1.0 - saturation;
    let [red, green, blue] = LUMINANCE.map(|weight| rest * weight);
    [
        [red + saturation, red, red, 0.0],
        [green, green + saturation, green, 0.0],
        [blue, blue, blue + saturation, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

fn x_rotation(sin: f32, cos: f32) -> Matrix {
    [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, cos, sin, 0.0],
        [0.0, -sin, cos, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

fn y_rotation(sin: f32, cos: f32) -> Matrix {
    [
        [cos, 0.0, -sin, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [sin, 0.0, cos, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

fn z_rotation(sin: f32, cos: f32) -> Matrix {
    [
        [cos, sin, 0.0, 0.0],
        [-sin, cos, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

fn z_shear(x: f32, y: f32) -> Matrix {
    [
        [1.0, 0.0, x, 0.0],
        [0.0, 1.0, y, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

/// `build_hue_matrix`: a turn about the grey axis that keeps luminance.
fn hue_matrix(hue: f32) -> Matrix {
    let root = 2f32.sqrt().recip();
    let (y_sin, y_cos) = (-(3f32.sqrt().recip()), 2f32.sqrt() / 3f32.sqrt());
    let tilted = rows_product(x_rotation(root, root), y_rotation(y_sin, y_cos));
    let [x, y, z]: [f32; 3] =
        std::array::from_fn(|axis| (0..3).map(|at| LUMINANCE[at] * tilted[at][axis]).sum());
    let (shear_x, shear_y) = (x / z, y / z);
    let (sin, cos) = hue.to_radians().sin_cos();
    let mut result = rows_product(tilted, z_shear(shear_x, shear_y));
    result = rows_product(result, z_rotation(sin, cos));
    result = rows_product(result, z_shear(-shear_x, -shear_y));
    result = rows_product(result, y_rotation(-y_sin, y_cos));
    rows_product(result, x_rotation(-root, root))
}

/// `s_single_screen_effect_definition`.
#[derive(Debug, Clone)]
struct Gen3ScreenDefinition {
    settings: Gen3ScreenSettings,
    radius: f32,
    /// ODST's. `postprocess` has it follow the last when they play in turn.
    delay: f32,
    /// Reach's `screen_effect_is_visible` waits past even a delay of 0.
    strict_delay: bool,
    lifetime: f32,
    outside_radius: bool,
    /// ODST's `disable camera falloffs`: neither distance nor angle counts.
    no_camera_falloffs: bool,
    distance_falloff: Option<TagFunction>,
    time_falloff: Option<TagFunction>,
    angle_falloff: Option<TagFunction>,
    object_falloff: Option<Gen3ObjectFalloff>,
    /// Its tag was last saved before `object falloff` existed.
    predates_object_falloff: bool,
    /// ODST's `shader effect`, with its `render layer` and `sort order`.
    shader: Option<Gen3ScreenShaderRef>,
}

/// A definition's `shader effect`, as each frame's [`Gen3ScreenShader`] takes
/// it: the path, shared with it, its `render layer` and `sort order`, and the
/// preview material it draws with, which [`add_screen_shader_materials`]
/// records, so a frame never looks the material up by path.
#[derive(Debug, Clone)]
struct Gen3ScreenShaderRef {
    path: Arc<str>,
    layer: ScreenLayer,
    order: i32,
    material: Option<usize>,
}

/// `render layer`: where `render_screen_shaders` draws a `shader_screen`.
/// Pre-UI and post-UI draw last, either side of the UI; Reach's
/// pre-transparents draws in `c_player_view::render`, after the static
/// lighting and before the lights, the transparents and the postprocess (the
/// 360's 0x8302A358 called with layer 2). Its accumulate sorts by `sort order`
/// alone; each draw takes its own layer's, so sorting by layer first keeps
/// each layer's order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum ScreenLayer {
    PreUi,
    PostUi,
    PreTransparents,
}

impl ScreenLayer {
    fn read(root: TagStruct<'_>) -> Self {
        match root.read_enum_option("render layer").as_deref() {
            Some("post-UI") => Self::PostUi,
            Some("pre-transparents") => Self::PreTransparents,
            _ => Self::PreUi,
        }
    }
}

/// A `shader_screen` to draw this frame, at this much of its effect.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Gen3ScreenShader {
    pub(crate) path: Arc<str>,
    /// The preview material it draws with ([`add_screen_shader_materials`]).
    pub(crate) material: Option<usize>,
    pub(crate) alpha: f32,
    layer: ScreenLayer,
    order: i32,
}

impl Gen3ScreenShader {
    /// Drawn at the end of the frame. Nothing the preview loads uses Reach's
    /// pre-transparents layer (only night vision and the sniper's zoom, from
    /// a unit's or weapon's `screen effects`), so it has no pass of its own
    /// and is left out rather than drawn over everything.
    pub(crate) fn at_frame_end(&self) -> bool {
        self.layer != ScreenLayer::PreTransparents
    }
}

/// `s_screen_effect_shader_sample_result::accumulate_settings`: ahead of the
/// first that sorts at or past it, and no more than the game keeps.
fn insert_shader(shaders: &mut Vec<Gen3ScreenShader>, shader: Gen3ScreenShader) {
    if shaders.len() >= MOST_SCREEN_SHADERS {
        return;
    }
    let before = shaders
        .iter()
        .position(|known| (known.layer, known.order) >= (shader.layer, shader.order));
    shaders.insert(before.unwrap_or(shaders.len()), shader);
}

/// ODST's `screen_effect_scalar_object_function_struct`.
#[derive(Debug, Clone)]
struct Gen3ObjectFalloff {
    input: String,
    range: String,
    mapping: TagFunction,
}

impl Gen3ScreenDefinition {
    /// `screen_effect_is_active`, for a viewer of what it hangs on.
    /// Reach's (`is_visible`, the 360's 0x83033AB0) is strict on the delay
    /// with no exception for none.
    fn active(&self, age: f32) -> bool {
        let begun = (self.delay == 0.0 && !self.strict_delay) || age > self.delay;
        self.lifetime <= 0.0 || (begun && age <= self.delay + self.lifetime)
    }

    /// `evaluate_falloff`.
    fn falloff(
        &self,
        distance: f32,
        angle: f32,
        time: f32,
        values: Option<&FunctionValues>,
    ) -> f32 {
        if !self.outside_radius && !self.no_camera_falloffs && distance > self.radius {
            return 0.0;
        }
        let at = |function: &Option<TagFunction>, input: f32| {
            function.as_ref().map_or(1.0, |function| {
                function.evaluate(input.clamp(0.0, 1.0), FALLOFF_RANGE)
            })
        };
        // `evaluate_falloff` (inlined in halo3.dll's `screen_effect_sample`,
        // 0x1801C64E8; Ares `screen_effect.cpp:329-335`): with a lifetime
        // over `k_real_epsilon` the time input is its share of it, clamped;
        // without one it is the raw age in seconds, which the time falloff
        // reads unclamped (a periodic one, 040's lightning, keeps cycling).
        let timed = self.lifetime > REAL_EPSILON;
        let time_input = if timed {
            (time - self.delay) / self.lifetime
        } else {
            time
        };
        let time_falloff = if timed {
            at(&self.time_falloff, time_input)
        } else {
            self.time_falloff.as_ref().map_or(1.0, |function| function.evaluate(time_input, FALLOFF_RANGE))
        };
        let camera = if self.no_camera_falloffs {
            1.0
        } else {
            at(
                &self.distance_falloff,
                distance / self.radius.max(f32::EPSILON),
            ) * at(&self.angle_falloff, angle / std::f32::consts::PI)
        };
        let object = self.object_falloff.as_ref().map_or(1.0, |falloff| {
            let read = |name: &str| {
                values
                    .and_then(|values| values.get(name))
                    .copied()
                    .unwrap_or(0.0)
            };
            // With no input named, it reads how far through its life it is.
            let input = if falloff.input.is_empty() {
                time_input
            } else {
                read(&falloff.input)
            };
            let range = if falloff.range.is_empty() {
                FALLOFF_RANGE
            } else {
                read(&falloff.range)
            };
            falloff.mapping.evaluate(input.clamp(0.0, 1.0), range)
        });
        camera * time_falloff * object
    }
}

/// `flags`' `unattached`, which Halo 3 lacks.
const UNATTACHED: [&str; 1] = ["unattached"];
/// `flags`' `first person`, Halo 3's `first person only`.
const FIRST_PERSON: [&str; 2] = ["first person", "first person only"];
/// `flags`' `third person`, Halo 3's `third person only`.
const THIRD_PERSON: [&str; 2] = ["third person", "third person only"];
/// `flags`' `disable camera falloffs`, which older layouts call `cinematic`.
const NO_CAMERA_FALLOFFS: [&str; 2] = ["disable camera falloffs", "cinematic"];

/// Whether an effect shows to a third person viewing what it hangs on: any
/// of the three narrows it to those it names. `flagged` answers for an
/// option under any of its labels.
fn shows_in_third_person(flagged: impl Fn(&[&str]) -> bool) -> bool {
    !(flagged(&UNATTACHED) || flagged(&FIRST_PERSON) || flagged(&THIRD_PERSON))
        || flagged(&THIRD_PERSON)
}

/// Reach's `is_visible` (the 360's 0x83033AB0) for a viewer who is nobody's
/// unit: `render_object_is_third_person` (0x82752FC0) and its first person
/// twin hold only for the viewer's own unit, so an effect naming a person
/// shows only if it also names `unattached`.
fn shows_to_no_unit(flagged: impl Fn(&[&str]) -> bool) -> bool {
    !(flagged(&UNATTACHED) || flagged(&FIRST_PERSON) || flagged(&THIRD_PERSON))
        || flagged(&UNATTACHED)
}

fn read_screen_shader(
    reader: &TagReader,
    element: TagStruct<'_>,
) -> Option<Gen3ScreenShaderRef> {
    let path = element
        .read_tag_ref_path("shader effect")
        .filter(|path| !path.is_empty())?;
    let tag = reader.load(&path, "shader_screen", *b"rmss").ok()?;
    let root = tag.root();
    let layer = ScreenLayer::read(root);
    let order = i32::try_from(root.read_int_any("sort order").unwrap_or(0)).unwrap_or(0);
    Some(Gen3ScreenShaderRef {
        path: path.into(),
        layer,
        order,
        material: None,
    })
}

fn read_definition(
    reader: &TagReader,
    element: TagStruct<'_>,
    delay: f32,
    global: bool,
) -> Option<Gen3ScreenDefinition> {
    let flagged = |labels: &[&str]| has_flag_labelled(element, "flags", labels);
    let reach = reader.rules().gen3.screen_effect_terms;
    // The preview's camera is a third person's, on nothing.
    let shows = if reach {
        shows_to_no_unit(flagged)
    } else {
        shows_in_third_person(flagged)
    };
    // The scenario's global screen effect takes its first definition whatever
    // its flags say ([`read_global_screen_effect`]).
    if !global && (has_flag(element, "flags", "debug disable") || !shows) {
        return None;
    }
    let real = |name: &str| element.read_real(name).unwrap_or(0.0);
    let reach_real = |name: &str| if reach { real(name) } else { 0.0 };
    let color = |name: &str| {
        let color = element.read_rgb(name);
        [color.red, color.green, color.blue]
    };
    let falloff = |name: &str| {
        element
            .descend(name)
            .and_then(|holder| tag_function_at(&holder, "Mapping"))
    };
    let object_falloff = element.descend("object falloff").and_then(|holder| {
        Some(Gen3ObjectFalloff {
            input: holder.read_string_id("Input Variable").unwrap_or_default(),
            range: holder.read_string_id("Range Variable").unwrap_or_default(),
            mapping: tag_function_at(&holder, "Mapping")?,
        })
    });
    Some(Gen3ScreenDefinition {
        settings: Gen3ScreenSettings {
            exposure_boost: real("exposure boost"),
            exposure_deboost: reach_real("exposure deboost"),
            hue_left: real("hue left"),
            hue_right: real("hue right"),
            saturate: real("saturation"),
            desaturate: real("desaturation"),
            contrast_enhance: real("contrast enhance"),
            gamma_enhance: real("gamma enhance"),
            gamma_reduce: real("gamma reduce"),
            bright_noise: reach_real("bright noise"),
            dark_noise: reach_real("dark noise"),
            color_filter: color("color filter"),
            color_floor: color("color floor"),
            blur: [real("horizontal blur"), real("vertical blur")],
            fov: [real("fov in"), real("fov out")],
            vision: real("vision mode"),
            suck: real("motion suck"),
            suck_toward: [0.0; 3],
        },
        radius: real("maximum distance"),
        delay,
        strict_delay: reach,
        lifetime: real("lifetime"),
        outside_radius: has_flag(element, "flags", "allow effect outside radius"),
        no_camera_falloffs: flagged(&NO_CAMERA_FALLOFFS),
        distance_falloff: falloff("distance falloff"),
        time_falloff: falloff("time falloff"),
        angle_falloff: falloff("angle falloff"),
        object_falloff,
        predates_object_falloff: element.descend("object falloff").is_none(),
        shader: read_screen_shader(reader, element),
    })
}

/// `s_area_screen_effect_definition::postprocess`: played in turn, each starts
/// as the last ends, whatever its own `delay` says.
/// The scenario's `global screen effect` as `screen_effect_sample` starts
/// from it (halo3.dll 0x1801C64E8, Ares `screen_effect.cpp:351-361`): the
/// referenced tag's first definition accumulated at full strength, before
/// any placed effect, every view, wherever the camera is (no falloff, no
/// lifetime, no flag test). None when the scenario names none.
pub(crate) fn read_global_screen_effect(reader: &TagReader, scenario: TagStruct<'_>) -> Option<Gen3ScreenSettings> {
    let path = scenario.read_tag_ref_path("global screen effect").filter(|path| !path.is_empty())?;
    let tag = reader.load(&path, "area_screen_effect", *b"sefc").ok()?;
    let first = elements(tag.root(), "screen effects").into_iter().next()?;
    let definition = read_definition(reader, first, 0.0, true)?;
    let mut settings = Gen3ScreenSettings::default();
    settings.accumulate(&definition.settings, 1.0, [0.0; 3]);
    Some(settings)
}

fn read_definitions(reader: &TagReader, root: TagStruct<'_>) -> Vec<Gen3ScreenDefinition> {
    let in_turn = has_flag(
        root,
        "global flags",
        "play sequentially - ignore delay settings",
    );
    let mut start = 0.0;
    let mut definitions = Vec::new();
    for element in elements(root, "screen effects") {
        let lifetime = element.read_real("lifetime").unwrap_or(0.0);
        let delay = if in_turn {
            start
        } else {
            element.read_real("delay").unwrap_or(0.0)
        };
        start += lifetime;
        definitions.extend(read_definition(reader, element, delay, false));
    }
    definitions
}

/// `screen_effect_evaluate_falloff`: on a live object ODST multiplies by a
/// function that nothing fills in for a tag older than the field, and one with
/// no data is 0. `on_new` only helps elements made since. Halo 3 has no such
/// function, and what is on no object never reads it.
fn shows_on_object(odst: bool, predates_object_falloff: bool, unattached: bool) -> bool {
    !odst || !predates_object_falloff || unattached
}

/// An `area_screen_effect` on an effect of an object.
#[derive(Debug, Clone)]
pub(crate) struct Gen3ScreenEffectAt {
    pub(crate) object: u8,
    node: usize,
    position: [f32; 3],
    /// How its place follows the node ([`PartFollow`]).
    follow: PartFollow,
    scale_by: String,
    times: Arc<EffectTimes>,
    event: usize,
    /// Its effect's `do not re-use parts when looping`: every pass of its
    /// event makes another screen effect, which lives out its own lifetime
    /// beside the next ([`Self::instance_ages`]).
    remade: bool,
    definitions: Arc<Vec<Gen3ScreenDefinition>>,
}

impl Gen3ScreenEffectAt {
    pub(crate) fn scale_name(&self) -> &str {
        &self.scale_by
    }

    /// Whether any of it turns on ODST's VISR.
    pub(crate) fn turns_on_vision(&self) -> bool {
        self.definitions
            .iter()
            .any(|definition| definition.settings.vision > 0.0)
    }

    /// Whether any of it pulls the view with the motion suck.
    pub(crate) fn sucks(&self) -> bool {
        self.definitions
            .iter()
            .any(|definition| definition.settings.suck != 0.0)
    }

    /// Whether any of it adds Reach's bright or dark noise.
    pub(crate) fn adds_noise(&self) -> bool {
        self.definitions.iter().any(|definition| {
            definition
                .settings
                .noise()
                .iter()
                .any(|amount| *amount > 0.0)
        })
    }

    /// The definitions of the `area_screen_effect` at `path` that blur, on
    /// no node at `position` in object 0's space, its one event begun at 0
    /// and running on: the harness's blur scene (`frame_cost_blur_space`),
    /// which no object of the kits plays at rest.
    #[cfg(all(test, target_os = "macos"))]
    pub(crate) fn blurring_at(reader: &TagReader, path: &str, position: [f32; 3]) -> Option<Self> {
        let tag = reader.load(path, "area_screen_effect", *b"sefc").ok()?;
        let mut definitions = read_definitions(reader, tag.root());
        definitions.retain(|definition| definition.settings.blur.iter().any(|blur| *blur > 0.0));
        (!definitions.is_empty()).then(|| Self {
            object: 0,
            node: 0,
            position,
            follow: PartFollow::Turned,
            scale_by: String::new(),
            times: Arc::new(EffectTimes::of_events(&[([0.0; 2], [1000.0; 2])], reader.rules().gen3.screen_effect_terms)),
            event: 0,
            remade: false,
            definitions: Arc::new(definitions),
        })
    }

    /// The definitions of the `area_screen_effect` at `path` that pull the
    /// view with the motion suck, placed as [`Self::blurring_at`] places
    /// its blurring ones.
    #[cfg(all(test, target_os = "macos"))]
    pub(crate) fn sucking_at(reader: &TagReader, path: &str, position: [f32; 3]) -> Option<Self> {
        let tag = reader.load(path, "area_screen_effect", *b"sefc").ok()?;
        let mut definitions = read_definitions(reader, tag.root());
        definitions.retain(|definition| definition.settings.suck != 0.0);
        (!definitions.is_empty()).then(|| Self {
            object: 0,
            node: 0,
            position,
            follow: PartFollow::Turned,
            scale_by: String::new(),
            times: Arc::new(EffectTimes::of_events(&[([0.0; 2], [1000.0; 2])], reader.rules().gen3.screen_effect_terms)),
            event: 0,
            remade: false,
            definitions: Arc::new(definitions),
        })
    }

    /// The same effect in the world of a still object `to_world` places
    /// (a level's placement, unposed): its place carried to the world, so
    /// a world view's distances are the game's (`screen_effect_sample`
    /// measures from the effect's world place, whatever the object's scale).
    pub(crate) fn placed_in_world(&self, to_world: &[f32; 12]) -> Self {
        let place = self.follow.place(self.node, self.position, None);
        Self {
            node: 0,
            position: crate::app::model_preview::next::scene::bounds::transform_point(to_world, place),
            follow: PartFollow::Turned,
            ..self.clone()
        }
    }

    /// Its place unposed, in the space it is placed in.
    #[cfg(test)]
    pub(crate) fn place(&self) -> [f32; 3] {
        self.follow.place(self.node, self.position, None)
    }

    /// The most any of its definitions reaches (`maximum distance`).
    #[cfg(test)]
    pub(crate) fn reach(&self) -> f32 {
        self.definitions.iter().map(|definition| definition.radius).fold(0.0, f32::max)
    }

    /// Its event's age at `time` from an onset of 0 (`since_begun`), each
    /// definition's delay and lifetime, and whether each is active then:
    /// for a test to say why a screen effect shows nothing.
    #[cfg(test)]
    pub(crate) fn timing_at(&self, time: f32) -> (Vec<f32>, Vec<(f32, f32, bool)>) {
        let ages = self.instance_ages(time);
        let definitions = self.definitions.iter().map(|definition| (definition.delay, definition.lifetime, ages.iter().any(|&age| definition.active(age)))).collect();
        (ages, definitions)
    }

    /// The ages at `time` of the screen effects its event has made that may
    /// still be alive, newest first. `event_generate_parts` makes the screen
    /// effect only while the event is not `_event_running_already` (Ares
    /// `effects.cpp:6453`), a bit `effect_start_event` sets after the first
    /// pass unless the effect has `do not re-use parts when looping`
    /// (`effects.cpp:5542`) and `effect_set_event` clears only when the event
    /// moves to another block index ([`EffectTimes::loops_back_to_itself`]).
    /// Each made one then lives its own `lifetime` (`screen_effect_new`), so
    /// a remade one overlaps the next pass's while its lifetime is the longer.
    fn instance_ages(&self, time: f32) -> Vec<f32> {
        let Some(newest) = self.times.since_begun(self.event, time) else {
            return Vec::new();
        };
        if !self.remade && self.times.loops_back_to_itself(self.event) {
            // Made once, on the first pass: its age since then.
            let first = self
                .times
                .first_begins(self.event)
                .and_then(|at| self.times.since_begun(self.event, at).map(|into| at - into));
            return vec![first.map_or(newest, |begun| time - begun)];
        }
        // Remade every pass: the newest, then each earlier pass's while one
        // of its definitions could still be alive (a lifetime of 0 lasts as
        // long as its event, the newest alone).
        let longest = self.definitions.iter().map(|definition| definition.delay + definition.lifetime).fold(0.0, f32::max);
        let lasting = self.definitions.iter().any(|definition| definition.lifetime <= 0.0);
        let mut ages = vec![newest];
        if lasting {
            return ages;
        }
        let mut begun = time - newest;
        for _ in 0..64 {
            // Just before that pass began, the one before it was under way.
            let before = begun - 1.0e-3;
            let Some(into) = self.times.since_begun(self.event, before) else { break };
            let earlier = before - into;
            if earlier >= begun || time - earlier > longest {
                break;
            }
            ages.push(time - earlier);
            begun = earlier;
        }
        ages
    }

    /// The object functions its object falloffs read.
    pub(crate) fn object_inputs(&self) -> impl Iterator<Item = &str> {
        let falloffs = self
            .definitions
            .iter()
            .filter_map(|definition| definition.object_falloff.as_ref());
        falloffs
            .flat_map(|falloff| [falloff.input.as_str(), falloff.range.as_str()])
            .filter(|name| !name.is_empty())
    }
}

pub(in crate::app::model_preview) fn read_h3_screen_effects(
    reader: &TagReader,
    object: &TagFile,
    owner: u8,
    markers: &[RenderModelPreviewMarker],
    frame: impl Fn(&RenderModelPreviewMarker) -> (MarkerFrame, usize),
) -> Vec<Gen3ScreenEffectAt> {
    let mut effects = Vec::new();
    let group = u32::from_be_bytes(*b"sefc");
    for_each_attached_part(reader, object, |part| {
        if part.group != group {
            return;
        }
        let Ok(tag) = reader.load(&part.path, "area_screen_effect", *b"sefc") else {
            return;
        };
        let odst = reader.rules().gen3.screen_object_falloff;
        let mut definitions = read_definitions(reader, tag.root());
        definitions.retain(|definition| {
            shows_on_object(odst, definition.predates_object_falloff, part.unattached)
        });
        let definitions = Arc::new(definitions);
        if definitions.is_empty() {
            return;
        }
        let remade = reader
            .load(&part.effect.path, "effect", *b"effe")
            .is_ok_and(|effect| has_flag_labelled(effect.root(), "flags", &["do not re-use parts when looping"]));
        // Placed as every other part is: `never attached to object` lets go
        // of the node, and the part's own offset moves it.
        let (offset, yaw, pitch) = read_part_placement(part.part);
        for marker in &part.effect.locations(markers, &part.marker, &frame) {
            let (place, node) = frame(marker);
            let (place, node, follow) = part.placed(place, node);
            let place = part_frame(&place, offset, yaw, pitch);
            effects.push(Gen3ScreenEffectAt {
                object: owner,
                node,
                position: place.position,
                follow,
                scale_by: part.effect.scale_by.clone(),
                times: Arc::clone(&part.times),
                event: part.event,
                remade,
                definitions: Arc::clone(&definitions),
            });
        }
    });
    effects
}

/// Every `shader_screen` these can draw, as materials of no batch, which gives
/// them the textures and passes of any other; each definition keeps the index
/// of the one it draws with. The preview's materials only ever grow, so the
/// index stays the one a frame would find by path (WP16a-36).
pub(in crate::app::model_preview) fn add_screen_shader_materials(preview: &mut RenderModelPreview) {
    let group = u32::from_be_bytes(*b"rmss");
    let materials = &mut preview.materials;
    // Effects at several markers share their definitions; each shared list is
    // rebuilt once and shared again.
    let mut rebuilt: Vec<(*const Vec<Gen3ScreenDefinition>, Arc<Vec<Gen3ScreenDefinition>>)> =
        Vec::new();
    for effect in &mut preview.gen3.screen_effects {
        let unrecorded = |definition: &Gen3ScreenDefinition| {
            definition
                .shader
                .as_ref()
                .is_some_and(|shader| shader.material.is_none())
        };
        if !effect.definitions.iter().any(unrecorded) {
            continue;
        }
        let key = Arc::as_ptr(&effect.definitions);
        if let Some((_, done)) = rebuilt.iter().find(|(known, _)| *known == key) {
            effect.definitions = Arc::clone(done);
            continue;
        }
        let mut definitions = (*effect.definitions).clone();
        for shader in definitions.iter_mut().filter_map(|definition| definition.shader.as_mut()) {
            let present = |material: &RenderModelPreviewMaterial| {
                material.shader_group == group && *material.shader_path == *shader.path
            };
            let at = materials.iter().position(present).unwrap_or_else(|| {
                materials.push(RenderModelPreviewMaterial {
                    shader_path: shader.path.to_string(),
                    shader_group: group,
                    ..Default::default()
                });
                materials.len() - 1
            });
            shader.material = Some(at);
        }
        effect.definitions = Arc::new(definitions);
        rebuilt.push((key, Arc::clone(&effect.definitions)));
    }
}

/// `screen_effect_sample`: what every running effect comes to from this camera.
pub(crate) fn gen3_screen_settings<'a>(
    effects: &[Gen3ScreenEffectAt],
    values: impl Fn(u8) -> Option<&'a FunctionValues>,
    onsets: &mut EffectOnsets,
    bones: Option<&[[f32; 4]]>,
    view: &ViewFrame,
    time: f32,
) -> (Gen3ScreenSettings, Vec<Gen3ScreenShader>) {
    let mut settings = Gen3ScreenSettings::default();
    let mut shaders = Vec::new();
    for effect in effects {
        let scope = values(effect.object);
        let on = effect.scale_by.is_empty()
            || scope
                .and_then(|values| values.get(&effect.scale_by))
                .is_some_and(|value| *value > 0.0);
        let onset = onsets.of(effect.object, &effect.scale_by, scope, time);
        if !on {
            continue;
        }
        // It outlives its event: nothing ends it but its own lifetime, and
        // each screen effect the event made counts ([`Gen3ScreenEffectAt::instance_ages`]).
        let ages = effect.instance_ages(time - onset);
        if ages.is_empty() {
            continue;
        }
        let place = effect.follow.place(effect.node, effect.position, bones);
        let to_effect: [f32; 3] = std::array::from_fn(|axis| place[axis] - view.eye[axis]);
        let distance = (0..3)
            .map(|axis| to_effect[axis] * to_effect[axis])
            .sum::<f32>()
            .sqrt();
        let along = (0..3)
            .map(|axis| to_effect[axis] * view.forward[axis])
            .sum::<f32>();
        let angle = (along / distance.max(f32::EPSILON)).clamp(-1.0, 1.0).acos();
        for (definition, &age) in effect.definitions.iter().flat_map(|definition| ages.iter().map(move |age| (definition, age))) {
            if definition.active(age) {
                let falloff = definition.falloff(distance, angle, age, scope);
                if falloff > 0.0 {
                    settings.accumulate(&definition.settings, falloff, to_effect);
                    if let Some(shader) = &definition.shader {
                        let shader = Gen3ScreenShader {
                            path: Arc::clone(&shader.path),
                            material: shader.material,
                            alpha: falloff,
                            layer: shader.layer,
                            order: shader.order,
                        };
                        insert_shader(&mut shaders, shader);
                    }
                }
            }
        }
    }
    (settings, shaders)
}

#[cfg(test)]
mod tests {
    use crate::app::export::load_referenced_tag_from_source;
    use super::*;
    use crate::app::model_preview::harness::kit::kit_source;
    use crate::core::game::GameId;

    #[test]
    fn only_odst_loses_what_is_older_than_object_falloff_and_only_on_an_object() {
        assert!(!shows_on_object(true, true, false));
        assert!(
            shows_on_object(true, true, true),
            "on no object it is never read"
        );
        assert!(
            shows_on_object(true, false, false),
            "a newer tag has its function"
        );
        assert!(
            shows_on_object(false, true, false),
            "Halo 3 has no such function"
        );
    }

    #[test]
    fn motion_suck_adds_up_along_the_way_to_each_effect() {
        let mut settings = Gen3ScreenSettings::default();
        assert_eq!(settings.suck(), None, "nothing moved");
        let sucks = Gen3ScreenSettings {
            suck: 0.5,
            ..Default::default()
        };
        settings.accumulate(&sucks, 0.5, [0.0, 0.0, 4.0]);
        settings.accumulate(&sucks, 1.0, [3.0, 0.0, 0.0]);
        assert_eq!(settings.suck(), Some([0.5, 0.0, 0.25]));
        settings.accumulate(&Gen3ScreenSettings::default(), 1.0, [3.0, 0.0, 0.0]);
        assert_eq!(settings.suck(), Some([0.5, 0.0, 0.25]), "no suck adds none");
    }

    fn apply(matrix: &Matrix, color: [f32; 3]) -> [f32; 3] {
        let color = [color[0], color[1], color[2], 1.0];
        std::array::from_fn(|column| (0..4).map(|row| color[row] * matrix[row][column]).sum())
    }

    fn close(a: [f32; 3], b: [f32; 3]) -> bool {
        (0..3).all(|axis| (a[axis] - b[axis]).abs() < 1e-3)
    }

    fn timed(delay: f32, lifetime: f32) -> Gen3ScreenDefinition {
        Gen3ScreenDefinition {
            settings: Gen3ScreenSettings::default(),
            radius: 1.0,
            delay,
            strict_delay: false,
            lifetime,
            outside_radius: false,
            no_camera_falloffs: false,
            distance_falloff: None,
            time_falloff: None,
            angle_falloff: None,
            object_falloff: None,
            predates_object_falloff: false,
            shader: None,
        }
    }

    /// dlc_invasion's cave tint: a 1 s event looping on itself under `do not
    /// re-use parts when looping` makes a screen effect of 1.1 s lifetime
    /// (Reach: strict on its delay) every pass. At 2 s the pass's new one is
    /// at age 0, not yet showing, and the one made at 1 s, age 1, still is.
    /// Control: an effect that reuses its parts made it once, on the first
    /// pass, and at 2 s it is over (age 2).
    #[test]
    fn each_pass_remakes_a_screen_effect_that_outlives_the_pass() {
        let at = |remade: bool| Gen3ScreenEffectAt {
            object: 0,
            node: 0,
            position: [0.0; 3],
            follow: PartFollow::Turned,
            scale_by: String::new(),
            times: Arc::new(EffectTimes::of_events(&[([0.0; 2], [1.0; 2])], true)),
            event: 0,
            remade,
            definitions: Arc::new(vec![Gen3ScreenDefinition { strict_delay: true, ..timed(0.0, 1.1) }]),
        };
        let ages = at(true).instance_ages(2.0);
        assert!(ages.len() == 2 && ages[0].abs() < 1e-3 && (ages[1] - 1.0).abs() < 1e-3, "{ages:?}");
        let (_, active) = at(true).timing_at(2.0);
        assert!(active[0].2, "the pass before's is still showing");
        let once = at(false).instance_ages(2.0);
        assert!(once.len() == 1 && (once[0] - 2.0).abs() < 1e-3, "control: made once: {once:?}");
        assert!(!at(false).timing_at(2.0).1[0].2, "control: made once, over at 2 s");
    }

    #[test]
    fn a_blur_spreads_by_axis_and_covers_by_the_stronger() {
        assert_eq!(Gen3ScreenSettings::default().blur(), None);
        let (spread, cover) = Gen3ScreenSettings {
            blur: [2.0, 0.0],
            ..Default::default()
        }
        .blur()
        .unwrap();
        assert_eq!(spread, [1.5, BLUR_FLOOR]);
        assert_eq!(cover, 1.0);
        let (_, cover) = Gen3ScreenSettings {
            blur: [0.0, 0.17],
            ..Default::default()
        }
        .blur()
        .unwrap();
        assert!((cover - 0.2).abs() < 1e-5);
    }

    #[test]
    fn the_view_widens_by_stops_up_to_its_limit() {
        let half = 30f32.to_radians();
        assert_eq!(Gen3ScreenSettings::default().view_scale(half), 1.0);
        let one_stop = Gen3ScreenSettings {
            fov: [0.0, 1.0],
            ..Default::default()
        }
        .view_scale(half);
        assert!((one_stop - 2.0).abs() < 1e-4, "{one_stop}");
        let narrower = Gen3ScreenSettings {
            fov: [1.0, 0.0],
            ..Default::default()
        }
        .view_scale(half);
        assert!((narrower - 0.5).abs() < 1e-4, "{narrower}");
        let most = Gen3ScreenSettings {
            fov: [0.0, 9.0],
            ..Default::default()
        }
        .view_scale(half);
        assert!(
            (most - 75f32.to_radians().tan() / half.tan()).abs() < 1e-3,
            "{most}"
        );
    }

    #[test]
    fn screen_shaders_sort_by_layer_then_order_and_stop_at_the_limit() {
        let shader = |name: &str, layer, order| Gen3ScreenShader {
            path: name.into(),
            material: None,
            alpha: 1.0,
            layer,
            order,
        };
        let mut shaders = Vec::new();
        insert_shader(&mut shaders, shader("post", ScreenLayer::PostUi, 0));
        insert_shader(&mut shaders, shader("b", ScreenLayer::PreUi, 5));
        insert_shader(&mut shaders, shader("a", ScreenLayer::PreUi, 2));
        insert_shader(&mut shaders, shader("c", ScreenLayer::PreUi, 5));
        let names: Vec<_> = shaders.iter().map(|shader| &*shader.path).collect();
        assert_eq!(
            names,
            ["a", "c", "b", "post"],
            "the later of equals goes first"
        );
        (0..9).for_each(|at| insert_shader(&mut shaders, shader("more", ScreenLayer::PostUi, at)));
        assert_eq!(shaders.len(), MOST_SCREEN_SHADERS);
    }

    #[test]
    fn a_delayed_effect_runs_for_its_lifetime_after_its_delay() {
        let definition = timed(2.0, 1.0);
        assert!(!definition.active(1.0));
        assert!(!definition.active(2.0));
        assert!(definition.active(2.5));
        assert!(definition.active(3.0));
        assert!(!definition.active(3.5));
        assert!(timed(0.0, 1.0).active(0.0));
        assert!(
            timed(5.0, 0.0).active(0.0),
            "with no lifetime it ignores its delay"
        );
    }

    #[test]
    fn camera_falloffs_can_be_turned_off() {
        let mut definition = timed(0.0, 0.0);
        assert_eq!(definition.falloff(2.0, 0.0, 0.0, None), 0.0);
        definition.no_camera_falloffs = true;
        assert_eq!(definition.falloff(2.0, 0.0, 0.0, None), 1.0);
    }

    /// Whether any of `names`, as a layout stores them, reads as any of the
    /// labels asked for.
    fn stored(names: &'static [&'static str]) -> impl Fn(&[&str]) -> bool {
        move |labels| {
            names
                .iter()
                .any(|name| labels.contains(&blam_tags::option_display_name(name).as_ref()))
        }
    }

    #[test]
    fn a_third_person_sees_what_names_no_person_or_names_them() {
        let with = |names: &'static [&'static str]| shows_in_third_person(stored(names));
        assert!(with(&[]));
        assert!(with(&["allow effect outside radius"]));
        assert!(with(&["third person only"]));
        assert!(with(&["third person{third person only}"]));
        assert!(with(&[
            "first person{first person only}",
            "third person{third person only}"
        ]));
        assert!(!with(&["first person only"]));
        assert!(!with(&["first person{first person only}"]));
        assert!(!with(&["unattached"]));
    }

    /// Reach's viewer is nobody's unit, so a person named shows only with
    /// `unattached`: the Spartans' body damage (0x78) does not; Halo 3's and
    /// ODST's rule keeps it.
    #[test]
    fn a_reach_effect_naming_a_person_shows_to_no_unit_only_unattached() {
        let names = stored;
        let body_damage: &[&str] = &[
            "first person{first person only}",
            "third person{third person only}",
            "disable camera falloffs{cinematic}",
            "only affects attached object",
        ];
        assert!(!shows_to_no_unit(names(body_damage)));
        assert!(
            shows_in_third_person(names(body_damage)),
            "ODST's rule shows it"
        );
        assert!(shows_to_no_unit(names(&[])));
        assert!(shows_to_no_unit(names(&[
            "unattached",
            "third person{third person only}"
        ])));
        assert!(shows_to_no_unit(names(&["unattached"])));
        assert!(
            !shows_in_third_person(names(&["unattached"])),
            "where ODST's does not"
        );
    }

    /// Reach's `is_visible` waits past a delay of 0 too.
    #[test]
    fn a_reach_effect_is_strict_on_its_delay() {
        let reach = Gen3ScreenDefinition {
            strict_delay: true,
            ..timed(0.0, 1.0)
        };
        assert!(!reach.active(0.0));
        assert!(reach.active(0.01));
        assert!(timed(0.0, 1.0).active(0.0), "ODST's starts at once");
        assert!(
            Gen3ScreenDefinition {
                strict_delay: true,
                ..timed(5.0, 0.0)
            }
            .active(0.0),
            "no lifetime ignores it"
        );
    }

    /// `c_player_view::render`'s stops: the strongest boost less the
    /// strongest deboost; the noises take the strongest too.
    #[test]
    fn reachs_stops_are_boost_less_deboost_and_noise_takes_the_strongest() {
        let mut settings = Gen3ScreenSettings::default();
        assert_eq!(settings.stops(), 0.0);
        let boost = Gen3ScreenSettings {
            exposure_boost: 2.0,
            bright_noise: 0.4,
            ..Default::default()
        };
        let deboost = Gen3ScreenSettings {
            exposure_deboost: 3.0,
            dark_noise: 0.8,
            bright_noise: 0.1,
            ..Default::default()
        };
        settings.accumulate(&boost, 1.0, [0.0; 3]);
        settings.accumulate(&deboost, 0.5, [0.0; 3]);
        assert_eq!(settings.stops(), 2.0 - 1.5);
        assert_eq!(settings.noise(), [0.4, 0.4]);
        assert_eq!(
            settings.exposure(),
            4.0,
            "Halo 3's composite reads the boost alone"
        );
    }

    /// With `BLAM_TEST_HREK`: a `render layer` reads by its option's name,
    /// and only a pre-transparents shader stays out of the frame's end.
    #[test]
    fn kit_reach_screen_shaders_read_their_layer() {
        let Some(source) = kit_source(GameId::HaloReach) else {
            return;
        };
        for (path, layer) in [
            (
                "fx\\screen_fx\\camera_fx\\dead_static_overlay",
                ScreenLayer::PostUi,
            ),
            (
                "objects\\characters\\spartans\\fx\\night_vision\\night_vision",
                ScreenLayer::PreTransparents,
            ),
        ] {
            let tag = load_referenced_tag_from_source(&source, path, "shader_screen", *b"rmss")
                .expect(path);
            assert_eq!(ScreenLayer::read(tag.root()), layer, "{path}");
            let shader = Gen3ScreenShader {
                path: (*path).into(),
                material: None,
                alpha: 1.0,
                layer,
                order: 0,
            };
            assert_eq!(
                shader.at_frame_end(),
                layer != ScreenLayer::PreTransparents,
                "{path}"
            );
        }
    }

    /// With `BLAM_TEST_HREK`: the Spartans' body damage effect is not seen
    /// by the preview's camera, and the composite's noise map reads.
    #[test]
    fn kit_reach_hides_body_damage_and_reads_its_noise_map() {
        let Some(source) = kit_source(GameId::HaloReach) else {
            return;
        };
        let path =
            "objects\\characters\\spartans\\fx\\damage_feedback\\body_damage_screen_distortion";
        let tag = load_referenced_tag_from_source(&source, path, "area_screen_effect", *b"sefc")
            .expect(path);
        assert!(!elements(tag.root(), "screen effects").is_empty());
        assert!(
            read_definitions(
                &crate::app::model_preview::load::TagReader::new(&source),
                tag.root()
            )
            .is_empty()
        );
        let (image, ..) = crate::app::model_preview::reach::screen_noise::read_reach_screen_noise(
            &crate::app::model_preview::load::TagReader::new(&source),
        )
        .expect("monochrome_random");
        assert!(image.whole());
    }

    /// 040's lightning (`voi_lightning`: no lifetime; its time falloff a
    /// ranged periodic of the noise rows 9 and 10, amplitudes −15..3 and
    /// −10..4.5, clamped and mapped to 0..0.75) reads its raw age, as
    /// `evaluate_falloff` passes it without a lifetime (halo3.dll
    /// 0x1801C64E8, Ares `screen_effect.cpp:329`). The game's periodic takes
    /// that input unclamped (`sub_18024FA50` type 3: `input × frequency +
    /// phase`), as `TagFunction`'s does: mostly 0, with flashes as the noise
    /// peaks. Sampled every 10 ms over a minute, the falloff is the periodic
    /// at the raw age and both flashes and goes dark. The control: the input
    /// clamped to 1, as before, holds one value at every age.
    #[test]
    fn kit_halo3_lightning_without_a_lifetime_reads_its_raw_age() {
        let Some(source) = kit_source(GameId::Halo3) else {
            return;
        };
        let path = "levels\\solo\\040_voi\\voi_lightning";
        let tag = load_referenced_tag_from_source(&source, path, "area_screen_effect", *b"sefc").expect(path);
        let definitions = read_definitions(&crate::app::model_preview::load::TagReader::new(&source), tag.root());
        let definition = definitions.first().expect("one definition");
        assert!(definition.lifetime <= REAL_EPSILON, "no lifetime");
        let time = definition.time_falloff.as_ref().expect("a time falloff");
        // The camera's share at the effect's centre, looking at it.
        let at_zero = |function: &Option<TagFunction>| function.as_ref().map_or(1.0, |f| f.evaluate(0.0, FALLOFF_RANGE));
        let base = at_zero(&definition.distance_falloff) * at_zero(&definition.angle_falloff);
        assert!(base > 0.0, "the centre sees it: {base}");
        let ages: Vec<f32> = (0..6000).map(|k| 0.01 * k as f32).collect();
        let falloffs: Vec<f32> = ages.iter().map(|&age| definition.falloff(0.0, 0.0, age, None)).collect();
        for (&age, &falloff) in ages.iter().zip(&falloffs) {
            let raw = time.evaluate(age, FALLOFF_RANGE);
            assert!((falloff - raw * base).abs() < 1e-5, "the raw age at {age}: {falloff} vs {}", raw * base);
        }
        let lit = falloffs.iter().filter(|&&f| f > 1e-3).count();
        let most = falloffs.iter().copied().fold(0.0, f32::max);
        println!("lightning: lit {lit} of {} samples, at most {most}, camera share {base}", falloffs.len());
        assert!(lit > 0, "the lightning flashes within a minute");
        assert!(lit < falloffs.len(), "and goes dark between flashes");
        let clamped = time.evaluate(1.0, FALLOFF_RANGE) * base;
        assert!(falloffs.iter().any(|&f| (f - clamped).abs() > 1e-3), "the control: a clamped input holds {clamped} at every age");
    }

    #[test]
    fn nothing_on_leaves_the_picture_alone() {
        let settings = Gen3ScreenSettings::default();
        assert_eq!(settings.color_matrix(), identity());
        assert_eq!(settings.gamma(), 1.0);
        assert_eq!(settings.exposure(), 1.0);
    }

    #[test]
    fn full_desaturation_leaves_only_luminance() {
        let settings = Gen3ScreenSettings {
            desaturate: 1.0,
            ..Default::default()
        };
        let grey = apply(&settings.color_matrix(), [1.0, 0.0, 0.0]);
        assert!(close(grey, [LUMINANCE[0]; 3]), "{grey:?}");
    }

    #[test]
    fn a_turn_of_hue_keeps_grey_and_moves_red() {
        let settings = Gen3ScreenSettings {
            hue_right: 120.0,
            ..Default::default()
        };
        let matrix = settings.color_matrix();
        assert!(close(apply(&matrix, [0.5; 3]), [0.5; 3]));
        assert!(!close(apply(&matrix, [1.0, 0.0, 0.0]), [1.0, 0.0, 0.0]));
    }

    #[test]
    fn a_full_turn_of_hue_comes_back() {
        assert!(close(
            apply(&hue_matrix(0.0), [0.2, 0.5, 0.9]),
            [0.2, 0.5, 0.9]
        ));
    }

    #[test]
    fn the_strongest_wins_and_a_filter_fades_out_with_its_falloff() {
        let mut settings = Gen3ScreenSettings::default();
        let strong = Gen3ScreenSettings {
            desaturate: 0.8,
            color_filter: [0.0, 1.0, 1.0],
            ..Default::default()
        };
        settings.accumulate(&strong, 0.5, [0.0; 3]);
        settings.accumulate(
            &Gen3ScreenSettings {
                desaturate: 0.2,
                ..Default::default()
            },
            1.0,
            [0.0; 3],
        );
        assert_eq!(settings.desaturate, 0.4);
        assert_eq!(settings.color_filter[0], 0.5);
        assert_eq!(settings.color_filter[1], 1.0);
    }

    #[test]
    fn gamma_stays_within_its_limits() {
        assert_eq!(
            Gen3ScreenSettings {
                gamma_reduce: 5.0,
                ..Default::default()
            }
            .gamma(),
            0.01
        );
        assert_eq!(
            Gen3ScreenSettings {
                gamma_enhance: 20.0,
                ..Default::default()
            }
            .gamma(),
            10.0
        );
    }

    /// WP16a-36: the frame end used to find each screen shader's material by
    /// scanning the preview's materials for its path every frame. The index
    /// is recorded once, as the material is added, and is the one that scan
    /// found: a material already there is reused, a new one is appended, and
    /// effects sharing definitions keep sharing them.
    #[test]
    fn a_screen_shader_carries_the_material_it_draws_with() {
        let rmss = u32::from_be_bytes(*b"rmss");
        let screen = |path: &str| Gen3ScreenDefinition {
            shader: Some(Gen3ScreenShaderRef {
                path: path.into(),
                layer: ScreenLayer::PreUi,
                order: 0,
                material: None,
            }),
            ..timed(0.0, 10.0)
        };
        let definitions = Arc::new(vec![screen("fx\\old"), timed(0.0, 10.0), screen("fx\\new")]);
        let effect = Gen3ScreenEffectAt {
            object: 0,
            node: 0,
            position: [0.0; 3],
            follow: PartFollow::Turned,
            scale_by: String::new(),
            times: Arc::new(EffectTimes::of_events(&[([0.0; 2], [10.0; 2])], true)),
            event: 0,
            remade: false,
            definitions: Arc::clone(&definitions),
        };
        let mut preview = RenderModelPreview::default();
        preview.materials.push(RenderModelPreviewMaterial {
            shader_path: "shaders\\body".to_owned(),
            ..Default::default()
        });
        preview.materials.push(RenderModelPreviewMaterial {
            shader_path: "fx\\old".to_owned(),
            shader_group: rmss,
            ..Default::default()
        });
        preview.gen3.screen_effects = vec![effect.clone(), effect];
        add_screen_shader_materials(&mut preview);
        assert_eq!(preview.materials.len(), 3, "fx\\new is added, fx\\old reused");
        assert_eq!(preview.materials[2].shader_path, "fx\\new");
        let [first, second] = &preview.gen3.screen_effects[..] else {
            panic!("two effects");
        };
        assert!(
            Arc::ptr_eq(&first.definitions, &second.definitions),
            "effects that shared their definitions no longer do"
        );
        let found: Vec<_> = first
            .definitions
            .iter()
            .map(|definition| definition.shader.as_ref().map(|shader| shader.material))
            .collect();
        assert_eq!(found, [Some(Some(1)), None, Some(Some(2))]);
        // A second call, as each attached object's read makes, adds nothing.
        add_screen_shader_materials(&mut preview);
        assert_eq!(preview.materials.len(), 3);
        // And each frame's shader carries it.
        let view = ViewFrame {
            eye: [0.0, -0.5, 0.0],
            forward: [0.0, 1.0, 0.0],
            right: [1.0, 0.0, 0.0],
            up: [0.0, 0.0, 1.0],
        };
        let (_, shaders) = gen3_screen_settings(
            &preview.gen3.screen_effects[..1],
            |_| None,
            &mut EffectOnsets::default(),
            None,
            &view,
            1.0,
        );
        let mut materials: Vec<_> = shaders.iter().map(|shader| (&*shader.path, shader.material)).collect();
        materials.sort_by(|a, b| a.0.cmp(b.0));
        assert_eq!(materials, [("fx\\new", Some(2)), ("fx\\old", Some(1))]);
    }

    #[test]
    fn past_its_radius_an_effect_is_gone_unless_it_says_otherwise() {
        let definition = Gen3ScreenDefinition {
            radius: 10.0,
            ..timed(0.0, 0.0)
        };
        assert_eq!(definition.falloff(5.0, 0.0, 0.0, None), 1.0);
        assert_eq!(definition.falloff(11.0, 0.0, 0.0, None), 0.0);
        assert_eq!(
            Gen3ScreenDefinition {
                outside_radius: true,
                ..definition
            }
            .falloff(11.0, 0.0, 0.0, None),
            1.0
        );
    }
}
