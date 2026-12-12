//! Halo 3's, ODST's and Reach's lens flares: a `lens_flare` tag's first
//! reflection, read onto a marker, a light or an effect, and how
//! `lens_flare_render_internal` occludes and colors it. Halo 4 shares the
//! occlusion offset and rotation function readers.

use crate::app::model_preview::common::attached::{ObjectAttachment, object_attachments};
use std::sync::Arc;

use blam_tags::{TagFile, TagFunction, TagStruct};

use crate::app::model_preview::common::fields::{elements, has_flag};
use crate::app::model_preview::common::view::{PartFollow, ViewFrame};
use crate::app::model_preview::effects::{
    EffectTimes, for_each_attached_part, part_frame, part_markers,
    read_part_placement,
};
use crate::app::model_preview::functions::FunctionValues;
use crate::app::model_preview::common::flares::{
    CoronaRotation, FlareColorCurve, FlareSprite, OcclusionOffset, bitmap_aspect, block_function,
    corona_rotation, occlusion_inner_scale,
};
use crate::app::model_preview::common::marker::MarkerFrame;
use blam_tags::tag_function::transition_function_evaluate;

use crate::app::model_preview::common::named_function::tag_function_at;
use crate::app::model_preview::gen3::materials::{Gen3Bitmap, read_gen3_bitmap};
use crate::app::model_preview::{data::RenderModelPreviewMarker, load::TagReader};
use crate::app::model_preview::gen3::pipeline::H3_RENDER_EXPOSURE;
use crate::app::model_preview::common::attached::attached;
use crate::app::model_preview::common::math::{SMALLEST, dot, unit_by_reciprocal};
use crate::core::shader_translate::SamplerKind;

/// A `lens_flare`'s first reflection, the only one H3 draws.
#[derive(Debug, Clone)]
pub(crate) struct Gen3Flare {
    cones: [f32; 2],
    near_fade: [f32; 2],
    far_fade: [f32; 2],
    tests_occlusion: bool,
    /// `falloff function`, a transition's table index as it stands: the tag
    /// labels its enum in reverse, so 4 reads "very early" and is very late.
    falloff: u8,
    occlusion_offset: f32,
    occlusion_offset_direction: OcclusionOffset,
    inner: FlareInner,
    /// Reach's reflection curves; none for Halo 3's bounds.
    curves: Option<ScaleFlareCurves>,
    rotation_offset: f32,
    radius: [f32; 2],
    brightness: [f32; 2],
    color: [f32; 3],
    modulation: f32,
    tint_power: f32,
    aspect: [f32; 2],
    time_brightness: Option<Arc<TagFunction>>,
    age_brightness: Option<Arc<TagFunction>>,
    time_rotation: Option<Arc<TagFunction>>,
    age_rotation: Option<Arc<TagFunction>>,
    time_color: Option<FlareColorCurve>,
    age_color: Option<FlareColorCurve>,
    /// `lens_flares_evaluate_corona_rotation_function`'s, and its scale in radians.
    rotation_function: CoronaRotation,
    rotation_scale: f32,
    rotates_from_center: bool,
    radius_by_distance: bool,
    radius_by_occlusion: bool,
    /// `ignore external color`: a light's color does not tint it.
    ignores_external_color: bool,
    bitmap: Gen3Bitmap,
}

/// How much of a flare its occlusion patch covers.
#[derive(Debug, Clone, Copy, PartialEq)]
enum FlareInner {
    /// Halo 3's `occlusion inner radius scale`: an enum, the radius halved
    /// up to six times, held as the share it leaves.
    Halved(f32),
    /// Reach's: the fraction of the corona to occlude against, which
    /// `lens_flare_render_internal` (the 360's 0x826a8ce0) eases back toward
    /// the whole corona as it shrinks on screen.
    Fraction(f32),
}

impl FlareInner {
    /// The patch's share of `radius`, for a flare `pixels` wide plus high.
    fn share(self, pixels: f32) -> f32 {
        match self {
            Self::Halved(share) => share,
            Self::Fraction(inner) => {
                let size = (pixels / INNER_OCCLUSION_PIXELS).clamp(0.0, 1.0);
                inner + (1.0 - inner) * (1.0 - size)
            }
        }
    }
}

/// What `lens_flare_evaluate_parameters` works out for a pass.
struct FlareParameters {
    to_flare: [f32; 3],
    brightness: f32,
    /// Before the occlusion factor, which each pass takes its own way.
    radius: f32,
    age: f32,
}

/// The width plus height, in pixels, at which a Reach flare occludes against
/// its inner fraction alone.
const INNER_OCCLUSION_PIXELS: f32 = 600.0;

/// Reach's reflection `radius curve` and `brightness curve`: each a function
/// of the flare's scale, where Halo 3 took the scale across bounds
/// (`lens_flare_evaluate_parameters`, the 360's 0x826a9978).
#[derive(Debug, Clone)]
struct ScaleFlareCurves {
    radius: Arc<TagFunction>,
    brightness: Arc<TagFunction>,
}

/// A flare at a marker of the object it is attached to.
#[derive(Debug, Clone)]
pub(crate) struct Gen3FlareAt {
    pub(crate) object: u8,
    node: usize,
    position: [f32; 3],
    forward: [f32; 3],
    only_under: Option<(String, String)>,
    scale_by: String,
    /// The attachment's `secondary scale`, which multiplies the primary
    /// (Halo 3's every flare, the others' Reach-style flares).
    secondary_by: String,
    /// Set for a flare an attached effect draws.
    by_effect: Option<Gen3EffectScale>,
    /// When its effect's event runs, for a flare an attached effect draws.
    event: Option<(Arc<EffectTimes>, usize)>,
    flare: Arc<Gen3Flare>,
    /// A light's own flare: the light, whose state colors and scales it.
    light: Option<Arc<dyn FlareLight>>,
    /// How it follows its node: `use parent position but world orientation`
    /// keeps its forward still, as its light's is ([`PartFollow`]).
    follow: PartFollow,
}

/// What an attached effect's part gives a flare it draws.
struct FlarePart {
    scale: Gen3EffectScale,
    times: Arc<EffectTimes>,
    event: usize,
}

/// A light with a flare of its own (`light_submit_lens_flares`), which its
/// state colors and scales and puts out with it.
pub(crate) trait FlareLight: std::fmt::Debug + Send + Sync {
    /// `light_update`'s `state.color` and `state.current_scale` this frame,
    /// or none while the light is out.
    fn state(
        &self,
        values: Option<&FunctionValues>,
        change_colors: &[[f32; 3]; 4],
        time: f32,
        onset: f32,
    ) -> Option<([f32; 3], f32)>;

    /// Whether the light changes with time alone (comes on, goes out or
    /// pulses), so its flare keeps the preview drawing as it does.
    fn moves(&self) -> bool {
        false
    }
}

/// Where a light with a flare hangs: its object, node and place on it, the
/// region and permutation it shows under, and its function.
pub(in crate::app::model_preview) struct FlareLightAt {
    pub(in crate::app::model_preview) object: u8,
    pub(in crate::app::model_preview) node: usize,
    pub(in crate::app::model_preview) position: [f32; 3],
    pub(in crate::app::model_preview) forward: [f32; 3],
    pub(in crate::app::model_preview) only_under: Option<(String, String)>,
    pub(in crate::app::model_preview) scale_by: String,
    /// The light's `use parent position but world orientation`.
    pub(in crate::app::model_preview) world_oriented: bool,
}

/// `effect_generate_lens_flares`' use of the attachment's scale.
#[derive(Debug, Clone, Copy)]
pub(in crate::app::model_preview) struct Gen3EffectScale {
    /// The part's `A scales values` takes in its type's scale, as otherwise the
    /// flare burns at full while the effect runs.
    pub(in crate::app::model_preview) scaled: bool,
}

/// `rotation function`, which `lens_flares_evaluate_corona_rotation_function`
/// switches on.
pub(in crate::app::model_preview) fn rotation_function(root: TagStruct<'_>) -> CoronaRotation {
    CoronaRotation::read(root)
}

pub(in crate::app::model_preview) fn read_h3_flare(
    reader: &TagReader,
    path: &str,
) -> Option<Gen3Flare> {
    let tag = reader.load(path, "lens_flare", *b"lens").ok()?;
    let root = tag.root();
    if has_flag(root, "flags", "only render in first person") {
        return None;
    }
    let reflection = *elements(root, "reflections").first()?;
    let reflected = |wanted: &str| has_flag(reflection, "flags", wanted);
    let bitmap = root
        .read_tag_ref_path("bitmap")
        .filter(|bitmap| !bitmap.is_empty());
    let override_map = reflection
        .read_tag_ref_path("bitmapOverride")
        .filter(|bitmap| !bitmap.is_empty());
    let bitmap = override_map.or(bitmap)?;
    let index = reflection.read_int_any("bitmap index").unwrap_or(0).max(0) as usize;
    let bitmap = read_gen3_bitmap(reader, &bitmap, index as i16, SamplerKind::Texture2D)?;
    let aspect = bitmap_aspect(&bitmap.0);
    let radius = reflection.read_real_bounds("radius");
    let brightness = reflection.read_fraction_bounds("brightness");
    let curve = |name: &str| {
        reflection
            .descend(name)
            .and_then(|curve| tag_function_at(&curve, "function"))
            .map(Arc::new)
    };
    let curves = curve("radius curve")
        .zip(curve("brightness curve"))
        .map(|(radius, brightness)| ScaleFlareCurves { radius, brightness });
    // Reach's inner scale is a real fraction; Halo 3's an enum, which Ares
    // `render_lens_flares.cpp` divides the radius by 2^n with. Halo 3 MCC
    // flares carry Reach-style curves too, so the field's own type decides,
    // not the curves.
    let inner = match root.read_enum_option("occlusion inner radius scale") {
        Some(_) => FlareInner::Halved(occlusion_inner_scale(root).unwrap_or(1.0)),
        None => FlareInner::Fraction(
            root.read_real("occlusion inner radius scale")
                .unwrap_or(1.0),
        ),
    };
    let color = reflection.read_rgb("color");
    let fade = |name: &str| root.read_real(name).unwrap_or(0.0);
    Some(Gen3Flare {
        cones: [fade("falloff angle"), fade("cutoff angle")],
        near_fade: [
            fade("near fade begin distance"),
            fade("near fade end distance"),
        ],
        far_fade: [fade("near fade distance"), fade("far fade distance")],
        tests_occlusion: !has_flag(root, "flags", "no occlusion test"),
        falloff: root
            .read_int_any("falloff function")
            .and_then(|index| u8::try_from(index).ok())
            .unwrap_or(0),
        occlusion_offset: fade("occlusion offset distance"),
        occlusion_offset_direction: OcclusionOffset::read(root, OcclusionOffset::TowardViewer),
        inner,
        curves,
        rotation_offset: reflection
            .read_real("rotation offset")
            .unwrap_or(0.0)
            .to_radians(),
        radius: [radius.lower, radius.upper],
        brightness: [brightness.lower, brightness.upper],
        color: [color.red, color.green, color.blue],
        modulation: reflection.read_real("modulation factor").unwrap_or(0.0),
        tint_power: reflection
            .read_real("tint power")
            .filter(|power| *power > SMALLEST)
            .unwrap_or(4.0),
        aspect,
        time_brightness: block_function(root, "time brightness"),
        age_brightness: block_function(root, "age brightness"),
        time_rotation: block_function(root, "time rotation"),
        age_rotation: block_function(root, "age rotation"),
        time_color: FlareColorCurve::read(root, "time color"),
        age_color: FlareColorCurve::read(root, "age color"),
        rotation_function: rotation_function(root),
        rotation_scale: root.read_real("rotation function scale").unwrap_or(0.0),
        rotates_from_center: reflected("rotate from center of screen"),
        radius_by_distance: reflected("radius scaled by distance"),
        radius_by_occlusion: reflected("radius scaled by occlusion factor"),
        ignores_external_color: reflected("ignore external color"),
        bitmap,
    })
}

/// An object's attached `lens_flare`s, at every marker of each name.
pub(in crate::app::model_preview) fn read_h3_flares(
    reader: &TagReader,
    object: &TagFile,
    owner: u8,
    markers: &[RenderModelPreviewMarker],
    frame: impl Fn(&RenderModelPreviewMarker) -> (MarkerFrame, usize),
) -> Vec<Gen3FlareAt> {
    let mut flares = Vec::new();
    // An object with no attachments block reads no attached effects either.
    if crate::app::model_preview::common::fields::object_block(object, "attachments").is_none() {
        return flares;
    }
    let flare_group = u32::from_be_bytes(*b"lens");
    // Halo 3's `render_object` (Ares `render_objects.cpp:1819-1823`)
    // multiplies every flare by its secondary scale; the others keep it for
    // Reach-style flares alone.
    let halo3_secondary = matches!(
        reader.source.game(),
        Some(crate::core::game::GameId::Halo3 | crate::core::game::GameId::Halo3Odst)
    );
    let mut place_flare =
        |path: &str,
         found: Vec<RenderModelPreviewMarker>,
         scale_by: String,
         secondary_by: String,
         part: Option<FlarePart>,
         placed: &dyn Fn(MarkerFrame, usize) -> (MarkerFrame, usize, PartFollow)| {
            let Some(flare) = read_h3_flare(reader, path).map(Arc::new) else {
                return;
            };
            for marker in &found {
                let (place, node) = frame(marker);
                let (place, node, follow) = placed(place, node);
                flares.push(Gen3FlareAt {
                    object: owner,
                    node,
                    position: place.position,
                    forward: place.axes[0],
                    only_under: marker.only_under.clone(),
                    scale_by: scale_by.clone(),
                    secondary_by: if halo3_secondary || flare.curves.is_some() {
                        secondary_by.clone()
                    } else {
                        String::new()
                    },
                    by_effect: part.as_ref().map(|part| part.scale),
                    event: part.as_ref().map(|part| (Arc::clone(&part.times), part.event)),
                    follow,
                    flare: Arc::clone(&flare),
                    light: None,
                });
            }
        };
    let root_on_node_zero = reader.rules().gen3.root_flare_on_node_zero;
    // `object_attachments` names an empty marker `root`.
    for ObjectAttachment {
        path,
        marker: name,
        scale_by,
        secondary_by,
        ..
    } in object_attachments(object, &[flare_group])
    {
        // Reach's `render_object_attachments` (0x8274f128) scales by both.
        place_flare(
            &path,
            flare_attachment_markers(markers, &name, root_on_node_zero),
            scale_by,
            secondary_by,
            None,
            &|place, node| (place, node, PartFollow::Turned),
        );
    }
    for_each_attached_part(reader, object, |part| {
        if part.group == flare_group {
            let effect_part = Some(FlarePart {
                scale: Gen3EffectScale {
                    scaled: part.scaled,
                },
                times: Arc::clone(&part.times),
                event: part.event,
            });
            // The part's own offset and turn, as every other part reader
            // places it (`effect_get_part_to_node`).
            let (offset, yaw, pitch) = read_part_placement(part.part);
            let placed = |place, node| {
                let (place, node, follow) = part.placed(place, node);
                (part_frame(&place, offset, yaw, pitch), node, follow)
            };
            let scale_by = part.effect.scale_by.clone();
            let found = part.effect.locations(markers, &part.marker, &frame);
            place_flare(
                &part.path,
                found,
                scale_by,
                String::new(),
                effect_part,
                &placed,
            );
        }
    });
    flares
}

/// Where a lens flare attachment on `name` hangs. With `root_on_node_zero`
/// (Halo 3's and ODST's `submit_object_attachments`, Ares
/// `render_objects.cpp` 1793-1801), `root` (an empty name, as
/// `object_attachments` reads it) is one placement at node 0's origin and
/// axes, never a marker named `root`; any other name is each of its markers,
/// at most 16, as `object_get_markers_by_string_id` finds them.
fn flare_attachment_markers(
    markers: &[RenderModelPreviewMarker],
    name: &str,
    root_on_node_zero: bool,
) -> Vec<RenderModelPreviewMarker> {
    if root_on_node_zero && name.eq_ignore_ascii_case("root") {
        return vec![RenderModelPreviewMarker {
            name: name.to_owned(),
            node_index: 0,
            position: [0.0; 3],
            axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            scale: 1.0,
            only_under: None,
        }];
    }
    part_markers(markers, name, false)
}

/// `light_submit_lens_flares`: a light's `Lens Flare`, drawn where the
/// light is, by the light's color and scale.
pub(in crate::app::model_preview) fn light_flare(
    at: FlareLightAt,
    flare: Arc<Gen3Flare>,
    light: Arc<dyn FlareLight>,
) -> Gen3FlareAt {
    Gen3FlareAt {
        object: at.object,
        node: at.node,
        position: at.position,
        forward: at.forward,
        only_under: at.only_under,
        scale_by: at.scale_by,
        secondary_by: String::new(),
        by_effect: None,
        event: None,
        flare,
        light: Some(light),
        follow: PartFollow::of(at.world_oriented),
    }
}

/// `k_minimum_visible_lens_flare`.
const MINIMUM_VISIBLE: f32 = 0.05;

/// What `lens_flares_render` and `sub_180296A74` make of the share of a flare's
/// patch that passed: too little draws nothing, the rest takes the falloff.
fn occlusion_fraction(falloff: u8, tested: bool, visible: f32) -> f32 {
    if tested && visible <= MINIMUM_VISIBLE {
        return 0.0;
    }
    transition_function_evaluate(falloff, visible)
}

impl Gen3EffectScale {
    /// `attachments_update` runs the effect only while the function is on.
    pub(in crate::app::model_preview) fn of(self, value: f32) -> f32 {
        match (value > 0.0, self.scaled) {
            (false, _) => 0.0,
            (true, true) => value,
            (true, false) => 1.0,
        }
    }
}

/// What a flare is drawn and tested from this frame: its light's `state`
/// for a light's own flare, its object's function values and bones, the
/// view, and the flare's event time.
#[derive(Clone, Copy)]
pub(crate) struct Gen3FlareFrame<'a> {
    pub(crate) light: Option<([f32; 3], f32)>,
    pub(crate) values: Option<&'a FunctionValues>,
    pub(crate) bones: Option<&'a [[f32; 4]]>,
    pub(crate) view: &'a ViewFrame,
    pub(crate) time: f32,
}

impl Gen3FlareAt {
    /// Where it is and which way it faces, posed: a world-oriented flare
    /// keeps its forward as its light does.
    fn posed(&self, bones: Option<&[[f32; 4]]>) -> ([f32; 3], [f32; 3]) {
        self.follow.pose(self.node, self.position, self.forward, bones)
    }

    /// Whether it hangs on its object as an attachment of its own
    /// (`attachment_type == 2`), not as a light's or an effect's flare: only
    /// such a flare's colour curves read the object's functions.
    fn object_attached(&self) -> bool {
        self.light.is_none() && self.event.is_none()
    }

    pub(crate) fn scale_name(&self) -> &str {
        &self.scale_by
    }

    /// Every attachment value its scale reads: the primary, and Reach's
    /// secondary, which multiplies it and reads 0 when the frame lacks it.
    pub(crate) fn scale_names(&self) -> [&str; 2] {
        [&self.scale_by, &self.secondary_by]
    }

    /// For a light's own flare, the light.
    pub(crate) fn light(&self) -> Option<&dyn FlareLight> {
        self.light.as_deref()
    }

    /// What it burns by, and the color tinting it: for a light's own flare,
    /// the light's `state` (its scale, and its color brought down to at most 1
    /// with the excess taken into the scale, as `lens_flares_create_internal`
    /// does); for any other, its scale and white.
    fn scale_and_tint(
        &self,
        light: Option<([f32; 3], f32)>,
        values: Option<&FunctionValues>,
        time: f32,
    ) -> (f32, [f32; 3]) {
        let Some((color, scale)) = light else {
            return (self.scale(values, time), [1.0; 3]);
        };
        let most = color.into_iter().fold(0.0, f32::max);
        if most > 1.0 {
            (scale * most, color.map(|channel| channel / most))
        } else {
            (scale, color)
        }
    }

    /// Whether its event's clock runs from when `scale_name` came on.
    pub(crate) fn event_time(&self, time: f32, onset: f32) -> f32 {
        if self.event.is_some() {
            time - onset
        } else {
            time
        }
    }

    pub(crate) fn bitmap(&self) -> &Gen3Bitmap {
        &self.flare.bitmap
    }

    pub(crate) fn animates(&self) -> bool {
        let moving = |function: &Option<Arc<TagFunction>>| {
            function
                .as_ref()
                .is_some_and(|function| function.as_constant().is_none())
        };
        // A time color runs on the clock too, unless an object function
        // drives it.
        let object_attached = self.object_attached();
        let tinting = self
            .flare
            .time_color
            .as_ref()
            .is_some_and(|color| color.runs_on_the_clock(object_attached));
        moving(&self.flare.time_brightness)
            || moving(&self.flare.time_rotation)
            || tinting
            || self.event.as_ref().is_some_and(|(times, _)| times.moves())
            || self.light.as_ref().is_some_and(|light| light.moves())
    }

    /// The object's `primary scale`, which also runs the flare's bounds.
    fn scale(&self, values: Option<&FunctionValues>, time: f32) -> f32 {
        // `effect_generate_lens_flares`: out with its event, fading as it ages.
        let aged = match &self.event {
            Some((times, event)) => match times.age(*event, time) {
                Some(age) => 1.0 - transition_function_evaluate(self.flare.falloff, age),
                None => return 0.0,
            },
            None => 1.0,
        };
        let named = |name: &str| {
            values
                .and_then(|values| values.get(name))
                .copied()
                .unwrap_or(0.0)
        };
        let secondary = if self.secondary_by.is_empty() {
            1.0
        } else {
            named(&self.secondary_by)
        };
        if self.scale_by.is_empty() {
            return aged * secondary;
        }
        let value = named(&self.scale_by);
        aged * self.by_effect.map_or(value, |scale| scale.of(value)) * secondary
    }

    fn radius(&self, scale: f32) -> f32 {
        // Reach: the marker's matrix scale (the object's, 1) times the curve.
        if let Some(curves) = &self.flare.curves {
            return curves.radius.evaluate(scale, 0.0);
        }
        let [lower, upper] = self.flare.radius;
        // `lens_flares_create` takes the marker matrix's scale, which is the
        // object's. The marker's own `scale` is its `radius`, and many are 0.
        (upper - lower) * scale + lower
    }

    /// `lens_flare_evaluate_parameters` (halo3.dll 0x1806B09F0; Ares
    /// `render/render_lens_flares.cpp` 831-866), which both of
    /// `lens_flare_render_internal`'s passes run: the brightness, from
    /// `corona` (the occlusion fraction) through the fades, cone and
    /// curves, and the radius before the occlusion factor, scaled by the
    /// distance where the flare asks. None behind the eye.
    fn parameters(
        &self,
        scale: f32,
        position: [f32; 3],
        forward: [f32; 3],
        view: &ViewFrame,
        time: f32,
        mut corona: f32,
    ) -> Option<FlareParameters> {
        let flare = &*self.flare;
        let to_flare: [f32; 3] = std::array::from_fn(|axis| position[axis] - view.eye[axis]);
        let distance = dot(view.forward, to_flare);
        if distance <= 0.0 {
            return None;
        }
        let [far_begin, far_end] = flare.far_fade;
        if far_begin != far_end {
            corona *= ((distance - far_end) / (far_begin - far_end)).clamp(0.0, 1.0);
        }
        let [near_begin, near_end] = flare.near_fade;
        if near_begin != near_end && distance < near_end {
            corona *= ((distance - near_begin) / (near_end - near_begin)).clamp(0.0, 1.0);
        }
        let [falloff, cutoff] = flare.cones;
        if falloff != cutoff {
            let length = dot(to_flare, to_flare).sqrt().max(SMALLEST);
            let to_eye = to_flare.map(|axis| -axis / length);
            let angle = dot(forward, to_eye).clamp(-1.0, 1.0).acos();
            if angle > falloff {
                corona *= 1.0 - ((angle - falloff) / (cutoff - falloff)).clamp(0.0, 1.0);
            }
        }
        let age = self
            .event
            .as_ref()
            .and_then(|(times, event)| times.age(*event, time))
            .unwrap_or(0.0);
        if let Some(function) = &flare.time_brightness {
            corona *= function.evaluate(time, 0.0);
        }
        if let Some(function) = &flare.age_brightness {
            corona *= function.evaluate(age, 0.0);
        }
        let brightness = match &flare.curves {
            Some(curves) => curves.brightness.evaluate(scale, 0.0) * corona,
            None => {
                let [lower, upper] = flare.brightness;
                ((upper - lower) * scale + lower).clamp(0.0, 1.0) * corona
            }
        };
        let mut radius = self.radius(scale);
        if flare.radius_by_distance {
            radius *= distance;
        }
        Some(FlareParameters {
            to_flare,
            brightness,
            radius,
            age,
        })
    }

    /// `lens_flare_render_occlusion`'s patch, or none for a flare without one.
    /// `light` is its light's `state`, for a light's own flare. `pixels` is
    /// how many pixels wide plus high a flare of a radius is at a point.
    pub(crate) fn occlusion_patch(
        &self,
        at: Gen3FlareFrame<'_>,
        pixels: &dyn Fn([f32; 3], [f32; 2]) -> f32,
    ) -> Option<FlareSprite> {
        let Gen3FlareFrame {
            light,
            values,
            bones,
            view,
            time,
        } = at;
        let flare = &*self.flare;
        let (scale, _) = self.scale_and_tint(light, values, time);
        if !flare.tests_occlusion || scale <= 0.0 {
            return None;
        }
        let (position, forward) = self.posed(bones);
        let offset = match flare.occlusion_offset_direction {
            OcclusionOffset::TowardViewer => {
                unit_by_reciprocal(std::array::from_fn(|axis| view.eye[axis] - position[axis]))
            }
            OcclusionOffset::MarkerForward => forward,
            OcclusionOffset::None => [0.0; 3],
        };
        let radius = if flare.curves.is_none() {
            // Halo 3's `lens_flare_render_occlusion` (halo3.dll
            // 0x1806AFC60) runs the drawn flare's parameters at an opacity
            // of 1, so the patch is the drawn radius (distance included),
            // and a flare faded, cut off or behind the eye tests none.
            let fraction = transition_function_evaluate(flare.falloff, 1.0);
            let drawn = self.parameters(scale, position, forward, view, time, fraction)?;
            let mut radius = drawn.radius;
            if flare.radius_by_occlusion {
                radius *= ((1.0 + fraction) * 0.5).clamp(0.0, 1.0);
            }
            if drawn.brightness <= 0.0 || radius <= 0.0 {
                return None;
            }
            radius
        } else {
            self.radius(scale)
        };
        let across = pixels(
            position,
            [radius * flare.aspect[0], radius * flare.aspect[1]],
        );
        let radius = radius * flare.inner.share(across);
        Some(FlareSprite {
            center: std::array::from_fn(|axis| {
                position[axis] + offset[axis] * flare.occlusion_offset
            }),
            extent: [radius; 2],
            rotation: 0.0,
            color: [0.0; 3],
            alpha: 0.0,
            image: 0,
            highlight: None,
            tint: None,
            depth_tested: false,
        })
    }

    /// `lens_flare_evaluate_parameters` and the screen-facing half of
    /// `lens_flare_render_internal`. Only reflection 0 ever draws. `light` is
    /// its light's `state`, for a light's own flare.
    pub(crate) fn sprite(
        &self,
        at: Gen3FlareFrame<'_>,
        occlusion: f32,
        image: usize,
    ) -> Option<FlareSprite> {
        let Gen3FlareFrame {
            light,
            values,
            bones,
            view,
            time,
        } = at;
        let flare = &*self.flare;
        let (scale, tint) = self.scale_and_tint(light, values, time);
        if scale <= 0.0 || occlusion <= 0.0 {
            return None;
        }
        let (position, forward) = self.posed(bones);
        let fraction = occlusion_fraction(flare.falloff, flare.tests_occlusion, occlusion);
        let FlareParameters {
            to_flare,
            brightness,
            mut radius,
            age,
        } = self.parameters(scale, position, forward, view, time, fraction)?;
        if flare.radius_by_occlusion {
            radius *= if flare.curves.is_none() {
                // Halo 3 scales by the transitioned fraction in
                // `lens_flare_evaluate_parameters`, then the screen-facing
                // pass by the fraction once more (Ares
                // `render_lens_flares.cpp` 441-446).
                ((1.0 + fraction) * 0.5).clamp(0.0, 1.0) * fraction
            } else {
                ((1.0 + occlusion) * 0.5).clamp(0.0, 1.0)
            };
        }
        if brightness <= 0.0 || radius <= 0.0 {
            return None;
        }
        let spin = |function: &Option<Arc<TagFunction>>, input: f32| {
            function.as_ref().map_or(0.0, |function| {
                std::f32::consts::PI * function.evaluate(input, 0.0)
            })
        };
        let mut rotation = flare.rotation_offset
            + corona_rotation(
                flare.rotation_function,
                flare.rotation_scale,
                position,
                forward,
                view,
            )
            + spin(&flare.time_rotation, time)
            + spin(&flare.age_rotation, age);
        if flare.rotates_from_center {
            let left = view.right.map(|axis| -axis);
            rotation += dot(to_flare, view.forward).atan2(dot(to_flare, left));
        }
        let mut color = flare.color;
        if !flare.ignores_external_color {
            (0..3).for_each(|channel| color[channel] *= tint[channel]);
        }
        let curves = [(&flare.time_color, time), (&flare.age_color, age)];
        let object_attached = self.object_attached();
        for (curve, input) in curves {
            if let Some(curve) = curve {
                let tint = curve.at(input, object_attached, values);
                (0..3).for_each(|channel| color[channel] *= tint[channel]);
            }
        }
        Some(FlareSprite {
            center: position,
            extent: [radius * flare.aspect[0], radius * flare.aspect[1]],
            rotation,
            color,
            // `lens_flare.hlsl` lights itself by `ILLUM_EXPOSURE`.
            alpha: brightness * H3_RENDER_EXPOSURE,
            image,
            highlight: None,
            tint: Some([flare.modulation, flare.tint_power]),
            depth_tested: false,
        })
    }
}

attached!(Gen3FlareAt);

#[cfg(test)]
mod tests {
    use super::*;

    /// WP16a-30: Halo 3 hangs a `root` (or unnamed) flare once on node 0,
    /// even beside a marker named `root`; Reach takes the marker.
    #[test]
    fn a_halo_3_root_flare_hangs_on_node_zero_not_on_a_root_marker() {
        let root_marker = RenderModelPreviewMarker {
            name: "root".to_owned(),
            node_index: 3,
            position: [1.0, 2.0, 3.0],
            axes: [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
            scale: 1.0,
            only_under: Some(("body".to_owned(), "base".to_owned())),
        };
        let markers = [root_marker];
        let halo3 = flare_attachment_markers(&markers, "root", true);
        assert_eq!(halo3.len(), 1);
        assert_eq!(halo3[0].node_index, 0);
        assert_eq!(halo3[0].position, [0.0; 3]);
        assert!(halo3[0].only_under.is_none());
        let reach = flare_attachment_markers(&markers, "root", false);
        assert_eq!(reach.len(), 1);
        assert_eq!(reach[0].node_index, 3, "Reach keeps the marker");
        assert_eq!(
            flare_attachment_markers(&[], "root", true).len(),
            1,
            "no markers at all still hangs on node 0"
        );
        assert!(flare_attachment_markers(&markers, "light", true).is_empty());
    }

    #[test]
    fn a_half_hidden_flare_follows_its_falloff_table() {
        // `0x1808A0E70`'s row 4 in `halo3.dll`: 10 of 255 at entry 460.
        let hidden = occlusion_fraction(4, true, 460.0 / 1023.0);
        assert!((hidden - 10.0 / 255.0).abs() < 0.01, "{hidden}");
        assert_eq!(occlusion_fraction(4, true, 1.0), 1.0);
        assert_eq!(
            occlusion_fraction(0, true, 0.5),
            0.5,
            "linear takes no table"
        );
        assert_eq!(
            occlusion_fraction(0, true, MINIMUM_VISIBLE),
            0.0,
            "too little to draw"
        );
        assert_eq!(
            occlusion_fraction(0, false, 0.02),
            0.02,
            "only a tested share has a floor"
        );
    }

    #[test]
    fn a_reach_flare_occludes_against_its_inner_share_only_once_it_is_large() {
        let reach = FlareInner::Fraction(0.25);
        assert_eq!(reach.share(0.0), 1.0, "a speck tests its whole self");
        assert_eq!(reach.share(300.0), 0.625);
        assert_eq!(reach.share(600.0), 0.25);
        assert_eq!(reach.share(5000.0), 0.25);
        assert_eq!(
            FlareInner::Halved(0.25).share(5000.0),
            0.25,
            "Halo 3's ignores its size"
        );
        assert_eq!(FlareInner::Halved(0.25).share(0.0), 0.25);
    }

    /// `BLAM_TEST_HREK` and `BLAM_TEST_H3EK`: the kits' tags folders.
    #[test]
    fn reach_flares_read_their_curves_and_halo_3s_their_bounds() {
        use crate::app::model_preview::harness::kit::kit_source;
        if let Some(reach) = kit_source(crate::core::game::GameId::HaloReach) {
            let path = "objects\\props\\human\\unsc\\light_fixture_telescoping\\fx\\wide_flare";
            let flare = read_h3_flare(
                &crate::app::model_preview::load::TagReader::new(&reach),
                path,
            )
            .unwrap();
            assert!(flare.curves.is_some());
            assert!(
                matches!(flare.inner, FlareInner::Fraction(_)),
                "{:?}",
                flare.inner
            );
        }
        if let Some(halo3) = kit_source(crate::core::game::GameId::Halo3) {
            let path = "objects\\vehicles\\warthog\\fx\\running\\headlights";
            let flare = read_h3_flare(
                &crate::app::model_preview::load::TagReader::new(&halo3),
                path,
            )
            .unwrap();
            assert!(flare.curves.is_none());
            assert!(
                matches!(flare.inner, FlareInner::Halved(_)),
                "{:?}",
                flare.inner
            );
            // A Halo 3 flare with Reach-style curves still halves: the
            // field is an enum there (the sentinel constructor's eye).
            let curved = "objects\\characters\\sentinel_constructor\\fx\\eyelight";
            let flare = read_h3_flare(
                &crate::app::model_preview::load::TagReader::new(&halo3),
                curved,
            )
            .unwrap();
            println!("{curved}: curves {}", flare.curves.is_some());
            assert!(matches!(flare.inner, FlareInner::Halved(_)), "{:?}", flare.inner);
        }
    }

    /// `BLAM_TEST_H3EK` and `BLAM_TEST_HREK`: each `occlusion offset
    /// direction` reads by its option's name, as `lens_flare_render_internal`
    /// uses it: toward the viewer, along the marker, or not moved. 0 is toward
    /// the viewer.
    #[test]
    fn flares_read_their_occlusion_offset_direction() {
        use crate::core::game::GameId;
        let kits = [
            (
                GameId::Halo3,
                [
                    "fx\\cinematics\\010la_jungle_intro\\01\\hatch",
                    "levels\\multi\\s3d_sky_bridgenew\\shaders\\lighting\\flare_projector_illum",
                    "levels\\multi\\s3d_avalanche\\sky\\shaders\\flare_sun_ava_01",
                ],
            ),
            (
                GameId::HaloReach,
                [
                    "cinematics\\070lk_credits\\fx\\slipspace_anamorphic",
                    "objects\\vehicles\\human\\warthog\\fx\\running\\headlights",
                    "levels\\dlc\\cex_beaver_creek\\fx\\ca_beaver_rainbow",
                ],
            ),
        ];
        let directions = [
            OcclusionOffset::TowardViewer,
            OcclusionOffset::MarkerForward,
            OcclusionOffset::None,
        ];
        for (game, paths) in kits {
            let Some(source) = crate::app::model_preview::harness::kit::kit_source(game) else {
                continue;
            };
            for (path, direction) in paths.into_iter().zip(directions) {
                let flare = read_h3_flare(
                    &crate::app::model_preview::load::TagReader::new(&source),
                    path,
                )
                .unwrap_or_else(|| panic!("{path}"));
                assert_eq!(flare.occlusion_offset_direction, direction, "{path}");
            }
        }
    }

    /// A Halo 3 flare at 10 units ahead of the eye, scaled by distance,
    /// radius 0.5 whatever its scale.
    fn distant_flare(far_fade: [f32; 2]) -> Gen3FlareAt {
        use crate::app::model_preview::common::image::{Image, ImageTexels};
        use crate::app::model_preview::materials::TextureImage;
        let image = Arc::new(Image::Flat(TextureImage {
            rgba: Arc::new(vec![0; 4].into()),
            width: 1,
            height: 1,
            repeat_x: true,
            repeat_y: true,
            scale: [1.0, 1.0],
        }));
        let flare = Gen3Flare {
            cones: [0.0, 0.0],
            near_fade: [0.0, 0.0],
            far_fade,
            tests_occlusion: true,
            falloff: 0,
            occlusion_offset: 0.0,
            occlusion_offset_direction: OcclusionOffset::None,
            inner: FlareInner::Halved(1.0),
            curves: None,
            rotation_offset: 0.0,
            radius: [0.5, 0.5],
            brightness: [1.0, 1.0],
            color: [1.0; 3],
            modulation: 0.0,
            tint_power: 0.0,
            aspect: [1.0, 1.0],
            time_brightness: None,
            age_brightness: None,
            time_rotation: None,
            age_rotation: None,
            time_color: None,
            age_color: None,
            rotation_function: CoronaRotation::None,
            rotation_scale: 0.0,
            rotates_from_center: false,
            radius_by_distance: true,
            radius_by_occlusion: false,
            ignores_external_color: false,
            bitmap: (image, ImageTexels::Linear, None),
        };
        Gen3FlareAt {
            object: 0,
            node: 0,
            position: [0.0, 10.0, 0.0],
            forward: [0.0, -1.0, 0.0],
            only_under: None,
            scale_by: String::new(),
            secondary_by: String::new(),
            by_effect: None,
            event: None,
            flare: Arc::new(flare),
            light: None,
            follow: PartFollow::Turned,
        }
    }

    const AHEAD: ViewFrame = ViewFrame {
        eye: [0.0; 3],
        forward: [0.0, 1.0, 0.0],
        right: [1.0, 0.0, 0.0],
        up: [0.0, 0.0, 1.0],
    };

    /// No light, values or bones, seen from [`AHEAD`] at time 0.
    fn ahead() -> Gen3FlareFrame<'static> {
        Gen3FlareFrame {
            light: None,
            values: None,
            bones: None,
            view: &AHEAD,
            time: 0.0,
        }
    }

    #[test]
    fn a_halo_3_occlusion_patch_is_as_wide_as_the_flare_it_gates() {
        let at = distant_flare([0.0, 0.0]);
        let patch = at
            .occlusion_patch(ahead(), &|_, _| 0.0)
            .expect("a patch");
        let drawn = at
            .sprite(ahead(), 1.0, 0)
            .expect("a sprite");
        assert_eq!(patch.extent, [5.0, 5.0], "the radius times the distance");
        assert_eq!(patch.extent, drawn.extent);
    }

    /// A light's own flare keeps the preview drawing while its light comes
    /// on and goes out, though nothing of the flare's own moves.
    #[test]
    fn a_flare_moves_with_a_light_that_moves() {
        #[derive(Debug)]
        struct Light(bool);
        impl FlareLight for Light {
            fn state(
                &self,
                _: Option<&FunctionValues>,
                _: &[[f32; 3]; 4],
                _: f32,
                _: f32,
            ) -> Option<([f32; 3], f32)> {
                Some(([1.0; 3], 1.0))
            }
            fn moves(&self) -> bool {
                self.0
            }
        }
        let with = |moving: bool| Gen3FlareAt {
            light: Some(Arc::new(Light(moving))),
            ..distant_flare([0.0, 0.0])
        };
        assert!(with(true).animates());
        assert!(!with(false).animates());
    }

    #[test]
    fn a_flare_faded_out_tests_no_patch() {
        // Past its far fade's end at 10 units: nothing drawn, nothing tested.
        let at = distant_flare([2.0, 5.0]);
        assert!(at.sprite(ahead(), 1.0, 0).is_none());
        assert!(
            at.occlusion_patch(ahead(), &|_, _| 0.0)
                .is_none()
        );
    }

    #[test]
    fn an_effects_flare_burns_whole_while_its_function_is_on() {
        let whole = Gen3EffectScale { scaled: false };
        assert_eq!(whole.of(0.0), 0.0);
        assert_eq!(whole.of(0.25), 1.0);
        let scaled = Gen3EffectScale { scaled: true };
        assert_eq!(scaled.of(0.0), 0.0);
        assert_eq!(scaled.of(0.25), 0.25);
    }
}
