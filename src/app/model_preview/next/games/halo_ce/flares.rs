//! Halo CE's lens flares in a level (pass 23, `rasterizer_lens_flares_draw`
//! MCC `0x839E40`; 1-ce §9.1, 2-ce §6.3): the visible sky's lights (queued
//! by `render_sky` MCC `0x831FC0` through `lights_queue_lens_flare`) and the
//! structure's baked markers (`rasterizer_lens_flare_submit_for_cluster`
//! MCC `0x839B60`), each a run of camera-facing sprites along the line
//! through the flare and the screen's centre.
//!
//! The rules, read from MCC (`haloce_mcc_tag_test.exe`):
//!
//! - **Sources.** A sky light with a `lens flare` sits at `eye + direction ×
//!   1023.875`, facing the eye, white, at function value 1 (`v6[35] = 255`)
//!   and scale 1. A structure marker sits at its `position`, facing its
//!   direction bytes ÷ 127, white (`0xFFFFFFFF`), value 0, scale 1, its flare
//!   `lens flares[marker.lens flare index]`.
//! - **Submit** (`rasterizer_lens_flare_submit` MCC `0x839890`): dropped by
//!   `only render in first person` in this third-person view, or when `far
//!   fade distance` is set and not beyond the flare's view depth.
//! - **Draw.** Per flare: brightness = occlusion × distance fade
//!   `clamp((d − far) / (near − far))` × the colour's alpha (`d` the view
//!   depth); the three angle scales from the runtime falloff and cutoff
//!   cosines; the corona's turn (`sub_839370`); then per reflection its
//!   brightness `lerp(bounds, value) × scale[brightness scaled by] ×` the
//!   running brightness, which the first reflection replaces with its own;
//!   radius `lerp(bounds, value) × scale`, times the occlusion's `(o + 1)/2`
//!   (`radius scaled by occlusion factor`) and the view depth (`radius NOT
//!   scaled by distance`); rotation `rotation offset` (+ the corona's on the
//!   first, + the screen angle with `align rotation with screen center`);
//!   the first reflection stretched by the flare's horizontal and vertical
//!   scale; colour the source's with a tint factor 1 when the reflection's
//!   tint and bounds are all zero, else its tint (times its animated colour)
//!   with the tint's alpha as the factor.
//! - **Sprite** (`rasterizer_dx9_widgets.c`, `sub_8620E0` type 5 and
//!   `sub_862470`): its centre and radius projected to pixels, the corners
//!   rotated in pixel space then stretched; `fx/widget_sprite.psh`
//!   `main_T0_P0` (`rgb = t⁶ · tint + D0 · t`, `a = D0.a · t.a`), blend
//!   `SRCALPHA, ONE`, colour RGB, no depth test (`ZENABLE = a2 & 1`, 0 for
//!   the draw on a device with occlusion queries).
//! - **Occlusion** (`rasterizer_lens_flares_submit_occlusion_tests` MCC
//!   `0x83A9A0`): a camera-facing square of the flare's `occlusion radius`
//!   at the flare (moved toward the viewer by the radius, along the marker's
//!   forward by √2 × the radius, or not, by `occlusion offset direction`),
//!   depth tested `GE`; the game counts its pixels with a query and filters
//!   the share into a history byte (`sub_83AD70`, not read). Here the share
//!   is measured in the vertex stage: 8 × 8 taps of the square against the
//!   depth buffer through G-FL's shared loop (`effects::flare_occlusion`).
//! - **Expected count** (G-CE3, read in MCC): the test (`sub_834B30` →
//!   `rasterizer_widget_submit_occlusion_test` `0x862CB0`) projects the
//!   square (`sub_863450`; none behind the eye: count 0), clamps its half
//!   extents to at least a pixel, and returns its whole rectangle's area,
//!   `(x₁ − x₀)(y₁ − y₀)` on floored pixel corners, **not clipped to the
//!   window** (the hardware clips the drawn quad, so off-screen pixels never
//!   pass). The history (`sub_83AD70`) takes `(count/2 + 255 · passed) /
//!   count`, raising its byte by a quarter and lowering it by a half of the
//!   gap a frame: its steady state is that share. So CE's rule is Halo 3's
//!   and Halo 2's: passed taps over every tap (`flare_occlusion_visible`),
//!   the off-screen part of a square counting as hidden, a square wholly
//!   off screen drawing nothing. `no occlusion test` takes 1.
//! - **Lights** (G-CE3, `lights_preprocess_scene` MCC `0x7FB590`, HCEX
//!   `0x836F94E8`): every light datum in the rendered clusters (the `light`
//!   attachments of objects, dynamic or not: `light_new` makes one for a
//!   light with a lens flare or `dynamic`) whose definition has a `lens
//!   flare` and whose colour this frame is not black submits one flare at
//!   each instance of its attachment's marker (`object_get_marker_by_name`,
//!   up to 8; no name is the object's origin, a name the model lacks
//!   submits none): colour the light's (`rgb_colors_interpolate_and_scale`
//!   of its bounds by its value and change colour), bytes `(int)(c · 255)`,
//!   alpha `1 − camouflage` (1 at rest); value `(int)(v · 255)` of the
//!   object's output its `primary scale` names (`sub_837F80`); scale the
//!   marker's under the flare's `scale by marker` (`+48` bit 6), else 1.
//!   A light black at rest (an output at 0 over black lower bounds) submits
//!   nothing, as the game: lights off at rest stay off.
//!
//! The sun glow (`sub_850360`, for `sun` flares and occlusion radius 50,
//! drawn after the flares) is `sun_glow`. Not done: first-person flares (no
//! first person in a level view: the held weapon's markers and the
//! first-person depth range `0.967` of the window byte's top bit), lights
//! made by effects (unattached, with a lifetime; the effect simulations do
//! not hand their lights here), and the 128-light cap of
//! `structure_visibility_find_objects` (every light flare in front of the
//! eye is a candidate here; the occlusion taps hide what walls hide).

use std::sync::Arc;

use blam_sim::scenario::scenario_level_assembly_halo1::{Halo1LevelAssembly, SKY_LIGHT_FLARE_DISTANCE};

use blam_sim::objects::object_attachments_halo1::Halo1Attachment;

use super::dynamic_lights::{CeDynamicLight, CeLightLooks};
use super::materials::{CeObjectFunctionState, image_texture, solid};
use blam_sim::objects::object_markers_halo1::CeObjectMarkers;
use blam_sim::tag_files::tag_options_halo1::CeOption;
use blam_sim::tag_files::tag_options_halo1::PeriodicFunction;
use blam_sim::math::periodic_functions_halo1::periodic_evaluate;
use blam_sim::math::color_math::RgbInterpolation;
use blam_sim::math::color_math::rgb_colors_interpolate;
use blam_sim::tag_files::tag_fields::argb;
use blam_sim::tag_files::tag_fields::elements;
use blam_sim::tag_files::tag_fields::has_flag;
use blam_sim::tag_files::tag_fields::has_flag_in_any;
use blam_sim::bitmaps::bitmap_images::Image;
use crate::app::model_preview::load::TagReader;
use crate::app::model_preview::materials::decode_image;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_render::rasterizer::rasterizer_shader_definitions::StageSource;
use blam_sim::render::render_view::View;
use crate::app::model_preview::next::effects::flare_occlusion::flare_taps_wgsl;
#[cfg(test)]
use crate::app::model_preview::next::effects::flare_occlusion::{OcclusionPatch, project};
#[cfg(test)]
use crate::app::model_preview::next::effects::flare_occlusion::flare_taps;
use crate::app::model_preview::next::games::reach::screen_fog::screen_quad_layout;
use blam_render::rasterizer::rasterizer_states::BlendKey;
use blam_render::rasterizer::rasterizer_states::CompareKey;
use blam_render::rasterizer::rasterizer_states::CullKey;
use blam_render::rasterizer::PassState;
use blam_render::rasterizer::SamplerState;
use blam_render::rasterizer::ShaderId;
use blam_sim::math::bounds::Aabb;
use blam_sim::math::bounds::IDENTITY_TRANSFORM;
use blam_sim::math::bounds::transform_point;
use blam_sim::math::bounds::transform_vector;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render::render_mesh::MeshDesc;
use blam_render::render::render_mesh::MeshPart;
use blam_render::render_methods::render_method_submit::DrawContext;
use blam_render::render::render_instance::DrawableTags;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_sim::visibility::visibility_collection::FadeRange;
use blam_render::render::render_instance::Instance;
use blam_render::render::render_instance::InstanceLighting;
use blam_render::render_methods::render_method_submit::MaterialEntry;
use blam_render::render_methods::render_method_submit::MaterialId;
use blam_render::render_methods::render_method_submit::MaterialPasses;
use blam_render::render::render_mesh::MeshEntry;
use blam_render::render::render_mesh::MeshId;
use blam_render::render::render_mesh::PartKind;
use blam_render::render_methods::render_method_submit::PassRef;
use blam_render::render::render_instance::PickId;
use blam_render::render::render_scene::Scene;
use blam_render::render_methods::render_method_submit::VertexKind;
use blam_render::render::render_visibility::VisibleSet;
use blam_render::render::StageDesc;
use blam_render::render::render_stages::PassFilter;
use blam_render::render::render_stages::Select;
use blam_render::render::render_stages::StageKind;
use blam_render::render::render_stages::StageView;
use blam_render::render::render_stages::TargetRef;
use blam_render::render::render_stages::TargetSet;
use blam_tags::bitmap::SamplerKind;
use blam_sim::math::real_math::cross;
use blam_sim::math::real_math::dot;
use blam_sim::math::real_math::lerp;
use blam_sim::math::real_math::minus as sub;

/// The lens flare stage's entry.
pub const LENS_FLARE: EntryName = EntryName("ce lens flare");
/// What a flare instance is tagged.
pub const FLARE_TAGS: DrawableTags = DrawableTags::FLARE;
/// The pick kind of flare instances.
pub const FLARE_PICK_KIND: u8 = 11;
/// Taps a side of the occlusion square.
#[cfg(test)]
pub const OCCLUSION_TAPS: u32 = 8;

fn normalize(v: [f32; 3]) -> [f32; 3] {
    let length = dot(v, v).sqrt();
    if length < 0.0001 { v } else { v.map(|c| c / length) }
}

/// `rotation function` (`sub_839370`'s switch, 0–4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CeCoronaRotation {
    #[default]
    None,
    RotationA,
    RotationB,
    RotationTranslation,
    Translation,
}

/// `occlusion offset direction` (`sub_83A9A0`'s switch, 0–2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CeOcclusionOffset {
    #[default]
    TowardViewer,
    MarkerForward,
    None,
}

/// One `reflections` element (128 bytes).
#[derive(Debug, Clone, PartialEq)]
pub struct CeFlareReflection {
    /// Flags bit 0.
    pub align_with_screen_center: bool,
    /// Bit 1: radius times the view depth.
    pub radius_by_depth: bool,
    /// Bit 2.
    pub radius_by_occlusion: bool,
    /// Which of [`CeFlareTag::images`].
    pub image: Option<usize>,
    /// +28.
    pub position: f32,
    /// +32, degrees.
    pub rotation_offset: f32,
    pub radius: [f32; 2],
    pub brightness: [f32; 2],
    /// +60: which of the four scales.
    pub brightness_scaled_by: usize,
    /// +64, `(r, g, b, a)`.
    pub tint: [f32; 4],
    pub lower: [f32; 4],
    pub upper: [f32; 4],
    pub interpolation: RgbInterpolation,
    pub(in crate::app::model_preview) animation_function: PeriodicFunction,
    pub animation_period: f32,
    pub animation_phase: f32,
}

/// A `lens_flare` tag as the draw reads it.
#[derive(Debug, Clone)]
pub struct CeFlareTag {
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    pub path: String,
    /// +8, +12: the runtime cosines.
    pub cos_falloff: f32,
    pub cos_cutoff: f32,
    /// +16.
    pub occlusion_radius: f32,
    pub occlusion_offset: CeOcclusionOffset,
    /// +24, +28.
    pub near_fade: f32,
    pub far_fade: f32,
    /// Flags bit 1.
    pub no_occlusion_test: bool,
    /// Bit 2.
    pub first_person_only: bool,
    /// Bit 0: draws the sun glow (`sun_glow`), as `occlusion radius` 50
    /// does.
    pub sun: bool,
    /// Bit 6 (`+48 & 0x40`): a light's flare takes its marker's scale
    /// (`lights_preprocess_scene`).
    pub scale_by_marker: bool,
    pub rotation_function: CeCoronaRotation,
    /// +132: radians a whole turn (0 and 360 read as 2π, as the GL preview's
    /// reader takes the tool's postprocess).
    pub rotation_scale: f32,
    /// +160, +164.
    pub corona_scale: [f32; 2],
    pub reflections: Vec<CeFlareReflection>,
    pub images: Vec<Arc<Image>>,
}

/// `path`'s flare tag, its reflections' images decoded.
pub fn read_ce_flare(reader: &TagReader, path: &str) -> Result<CeFlareTag, String> {
    let tag = reader.load(path, "lens_flare", *b"lens").map_err(|error| error.to_string())?;
    let root = tag.root();
    let bitmap = root.read_tag_ref_path("bitmap").filter(|bitmap| !bitmap.is_empty());
    let mut images: Vec<Arc<Image>> = Vec::new();
    let mut decoded: Vec<usize> = Vec::new();
    let mut reflections = Vec::new();
    for reflection in elements(root, "reflections") {
        let index = reflection.read_int_any("bitmap index").unwrap_or(0).max(0) as usize;
        let image = bitmap.as_ref().and_then(|bitmap| {
            decoded.iter().position(|&known| known == index).or_else(|| {
                let image = decode_image(reader, bitmap, SamplerKind::Texture2D, index)?;
                images.push(Arc::new(image));
                decoded.push(index);
                Some(images.len() - 1)
            })
        });
        let radius = reflection.read_real_bounds("radius");
        let brightness = reflection.read_fraction_bounds("brightness");
        let scaled_by = match reflection.read_enum_option("brightness scaled by").as_deref() {
            Some("rotation") => 1,
            Some("rotation and strafing") => 2,
            Some("distance from center") => 3,
            _ => 0,
        };
        reflections.push(CeFlareReflection {
            align_with_screen_center: has_flag(reflection, "flags", "align rotation with screen center"),
            radius_by_depth: has_flag(reflection, "flags", "radius NOT scaled by distance"),
            radius_by_occlusion: has_flag(reflection, "flags", "radius scaled by occlusion factor"),
            image,
            position: reflection.read_real("position").unwrap_or(0.0),
            rotation_offset: reflection.read_real("rotation offset").unwrap_or(0.0),
            radius: [radius.lower, radius.upper],
            brightness: [brightness.lower, brightness.upper],
            brightness_scaled_by: scaled_by,
            tint: argb(reflection, "tint color"),
            lower: argb(reflection, "color lower bound"),
            upper: argb(reflection, "color upper bound"),
            interpolation: RgbInterpolation { hsv: has_flag_in_any(reflection, "flags", "interpolate color in hsv"), long_way: has_flag_in_any(reflection, "flags", "...more colors") },
            animation_function: PeriodicFunction::read(reflection, "animation function").unwrap_or_default(),
            animation_period: reflection.read_real("animation period").unwrap_or(0.0),
            animation_phase: reflection.read_real("animation phase").unwrap_or(0.0),
        });
    }
    let angle = |name: &str| root.read_real(name).unwrap_or(0.0).cos();
    let rotation_function = match root.read_enum_option("rotation function").as_deref() {
        Some("rotation A") => CeCoronaRotation::RotationA,
        Some("rotation B") => CeCoronaRotation::RotationB,
        Some("rotation-translation") => CeCoronaRotation::RotationTranslation,
        Some("translation") => CeCoronaRotation::Translation,
        _ => CeCoronaRotation::None,
    };
    let occlusion_offset = match root.read_enum_option("occlusion offset direction").as_deref() {
        Some("marker forward") => CeOcclusionOffset::MarkerForward,
        Some("none") => CeOcclusionOffset::None,
        _ => CeOcclusionOffset::TowardViewer,
    };
    let positive_or_one = |name: &str| root.read_real(name).filter(|scale| *scale != 0.0).unwrap_or(1.0);
    Ok(CeFlareTag {
        path: path.to_owned(),
        cos_falloff: angle("falloff angle"),
        cos_cutoff: angle("cutoff angle"),
        occlusion_radius: root.read_real("occlusion radius").unwrap_or(0.0),
        occlusion_offset,
        near_fade: root.read_real("near fade distance").unwrap_or(0.0),
        far_fade: root.read_real("far fade distance").unwrap_or(0.0),
        no_occlusion_test: has_flag(root, "flags", "no occlusion test"),
        first_person_only: has_flag(root, "flags", "only render in first person"),
        sun: has_flag(root, "flags", "sun"),
        scale_by_marker: has_flag(root, "flags", "scale by marker"),
        rotation_function,
        rotation_scale: match root.read_real("rotation function scale").unwrap_or(0.0) {
            scale if scale == 0.0 || scale == 360.0 => std::f32::consts::TAU,
            scale => scale,
        },
        corona_scale: [positive_or_one("horizontal scale"), positive_or_one("vertical scale")],
        reflections,
        images,
    })
}

/// Where a flare sits.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FlarePlace {
    /// At `eye + direction × 1023.875`, facing the eye.
    Sky { direction: [f32; 3] },
    /// A structure marker.
    Marker { position: [f32; 3], forward: [f32; 3] },
    /// An object's light at one instance of its marker: `FlareTable::lights`
    /// index `light` gives its colour, value and scale at the draw's time.
    Light { position: [f32; 3], forward: [f32; 3], light: u32 },
}

/// One submitted flare (the 48-byte parameters).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FlareSource {
    pub place: FlarePlace,
    /// A [`CeFlares::tags`] index.
    pub tag: usize,
    /// `(r, g, b, a)` (+24).
    pub color: [f32; 4],
    /// The function value (+35 ÷ 255).
    pub value: f32,
    /// +40.
    pub scale: f32,
    /// For a sky light: which scenario sky.
    pub sky: Option<u16>,
}

impl FlareSource {
    /// Position and forward from `eye`.
    pub fn at(&self, eye: [f32; 3]) -> ([f32; 3], [f32; 3]) {
        match self.place {
            FlarePlace::Sky { direction } => (std::array::from_fn(|k| eye[k] + direction[k] * SKY_LIGHT_FLARE_DISTANCE), direction.map(|c| -c)),
            FlarePlace::Marker { position, forward } | FlarePlace::Light { position, forward, .. } => (position, forward),
        }
    }
}

/// The camera as the draw reads it (`global_window_parameters.render_camera`
/// and the frustum's view-to-world axes): eye, forward, right, up, back.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FlareCamera {
    pub eye: [f32; 3],
    pub forward: [f32; 3],
    pub right: [f32; 3],
    pub up: [f32; 3],
    pub back: [f32; 3],
}

impl FlareCamera {
    pub fn of(view: &View) -> Self {
        let [right, up, back] = super::materials::view_axes(view);
        Self { eye: view.position, forward: normalize(view.forward), right, up, back }
    }
}

/// `sub_839370`: the corona's turn, in turns.
pub fn corona_turn(function: CeCoronaRotation, forward: [f32; 3], to_flare: [f32; 3], camera: &FlareCamera) -> f32 {
    let along = cross(cross(forward, camera.right), forward);
    let (sine, cosine) = match function {
        CeCoronaRotation::None => return 0.0,
        CeCoronaRotation::RotationA => (dot(along, camera.forward), -dot(forward, camera.forward)),
        CeCoronaRotation::RotationB => (-dot(camera.right, forward), dot(camera.back, forward)),
        CeCoronaRotation::RotationTranslation => (dot(along, to_flare), -dot(forward, to_flare)),
        CeCoronaRotation::Translation => (dot(to_flare, camera.right), -dot(to_flare, camera.back)),
    };
    if sine == 0.0 { 0.0 } else { sine.atan2(cosine) / std::f32::consts::TAU }
}

/// One reflection's sprite before occlusion.
#[derive(Debug, Clone, PartialEq)]
pub struct CeFlareSprite {
    pub reflection: usize,
    /// Its centre in the game's pixels (y down) and its clip `w`.
    pub center: [f32; 2],
    /// The four corners' offsets in pixels, by texcoord `(0,0) (1,0) (0,1)
    /// (1,1)`.
    pub corners: [[f32; 2]; 4],
    /// Its alpha with the occlusion share taken as 1 (the share multiplies
    /// it, linearly through the first reflection's dimming).
    pub alpha: f32,
    pub color: [f32; 3],
    /// D1: the tint factor.
    pub tint: f32,
    /// The radius takes the occlusion's `(o + 1)/2`.
    pub by_occlusion: bool,
    pub image: Option<usize>,
}

/// `p` in the game's pixels (y down) and its clip `w`; `None` behind the
/// eye (`sub_863450` refuses a point at or behind the eye plane).
pub fn to_pixels(view: &View, p: [f32; 3]) -> Option<([f32; 2], f32)> {
    let c = view.clip(p);
    if c[3] <= 0.0 {
        return None;
    }
    let [w, h] = view.size.map(|side| side.max(1) as f32);
    Some(([(c[0] / c[3] + 1.0) * 0.5 * w, (1.0 - c[1] / c[3]) * 0.5 * h], c[3]))
}

/// `rasterizer_lens_flares_draw` for one source: its reflections' sprites
/// (the occlusion share applied on the GPU), empty when the flare is
/// dropped.
pub fn ce_flare_sprites(tag: &CeFlareTag, source: &FlareSource, view: &View, time: f32) -> Vec<CeFlareSprite> {
    if tag.first_person_only {
        return Vec::new();
    }
    let camera = FlareCamera::of(view);
    let (position, forward) = source.at(camera.eye);
    let to_flare = sub(position, camera.eye);
    let depth = dot(to_flare, camera.forward);
    // The submit's far fade drop.
    if tag.far_fade != 0.0 && tag.far_fade <= depth {
        return Vec::new();
    }
    if source.color[3] <= 0.0 {
        return Vec::new();
    }
    let mirror: [f32; 3] = std::array::from_fn(|k| 2.0 * (camera.forward[k] * depth - to_flare[k]));
    let fade = if tag.far_fade <= 0.0 { 1.0 } else { ((depth - tag.far_fade) / (tag.near_fade - tag.far_fade)).clamp(0.0, 1.0) };
    let base = source.color[3] * fade;
    let corona = corona_turn(tag.rotation_function, forward, to_flare, &camera) * tag.rotation_scale;
    let screen_angle = dot(to_flare, camera.right).atan2(dot(to_flare, camera.up));
    let toward = normalize(to_flare);
    let span = tag.cos_falloff - tag.cos_cutoff;
    let slope = if span != 0.0 { 1.0 / span } else { 0.0 };
    let offset = -(tag.cos_cutoff * slope);
    let scales = [
        1.0,
        (offset - dot(camera.forward, forward) * slope).clamp(0.0, 1.0),
        (offset - dot(forward, toward) * slope).clamp(0.0, 1.0),
        (dot(camera.forward, toward) * slope + offset).clamp(0.0, 1.0),
    ];
    if base <= 0.0 {
        return Vec::new();
    }
    let p00 = view.projection[0][0].abs();
    let p11 = view.projection[1][1].abs();
    let [w, h] = view.size.map(|side| side.max(1) as f32);
    let mut running = base;
    let mut sprites = Vec::new();
    for (k, reflection) in tag.reflections.iter().enumerate() {
        let scale = scales[reflection.brightness_scaled_by.min(3)];
        let mut alpha = lerp(reflection.brightness[0], reflection.brightness[1], source.value) * scale * running;
        if k == 0 {
            running = alpha;
        }
        if alpha <= 0.0 {
            continue;
        }
        let mut radius = lerp(reflection.radius[0], reflection.radius[1], source.value) * source.scale;
        let mut rotation = reflection.rotation_offset.to_radians();
        let mut stretch = [1.0f32, 1.0];
        if k == 0 {
            stretch = tag.corona_scale;
            rotation += corona;
        }
        if reflection.align_with_screen_center {
            rotation += screen_angle;
        }
        if reflection.radius_by_depth {
            radius *= depth;
        }
        // The colour: the source's (tint factor 1) or the reflection's own.
        let none = [0.0f32; 4];
        let (color, tint) = if reflection.tint == none && reflection.lower == none && reflection.upper == none {
            ([source.color[0], source.color[1], source.color[2]], 1.0)
        } else {
            let [r, g, b, a] = reflection.tint;
            let mut color = [r, g, b];
            if !reflection.animation_function.is_constant() && reflection.animation_period != 0.0 {
                let u = periodic_evaluate(reflection.animation_function, (reflection.animation_phase + time) / reflection.animation_period);
                let rgb = rgb_colors_interpolate(reflection.interpolation, [reflection.lower[0], reflection.lower[1], reflection.lower[2]], [reflection.upper[0], reflection.upper[1], reflection.upper[2]], u);
                alpha *= lerp(reflection.lower[3], reflection.upper[3], u);
                color = std::array::from_fn(|c| color[c] * rgb[c]);
            }
            (color, a)
        };
        let at: [f32; 3] = std::array::from_fn(|c| position[c] + mirror[c] * reflection.position);
        let Some((center, clip_w)) = to_pixels(view, at) else { continue };
        if radius <= 0.0 {
            continue;
        }
        let ex = radius * p00 * 0.5 * w / clip_w;
        let ey = radius * p11 * 0.5 * h / clip_w;
        let (sin, cos) = if rotation == 0.0 { (0.0, 1.0) } else { rotation.sin_cos() };
        let (a36, a35) = if rotation == 0.0 { (ex, ey) } else { (ex * cos - ey * sin, ex * sin + ey * cos) };
        let [sx, sy] = stretch;
        sprites.push(CeFlareSprite {
            reflection: k,
            center,
            corners: [[-sx * a36, -sy * a35], [sx * a35, -sy * a36], [-sx * a35, sy * a36], [sx * a36, sy * a35]],
            alpha,
            color: color.map(|c| c.clamp(0.0, 1.0)),
            tint: tint.clamp(0.0, 1.0),
            by_occlusion: reflection.radius_by_occlusion,
            image: reflection.image,
        });
    }
    sprites
}

/// The occlusion square of a source (`sub_83A9A0`): its centre and radius.
pub fn occlusion_square(tag: &CeFlareTag, source: &FlareSource, camera: &FlareCamera) -> ([f32; 3], f32) {
    let (position, forward) = source.at(camera.eye);
    let r = tag.occlusion_radius;
    let centre = match tag.occlusion_offset {
        CeOcclusionOffset::TowardViewer => std::array::from_fn(|k| position[k] - camera.forward[k] * r),
        CeOcclusionOffset::MarkerForward => std::array::from_fn(|k| position[k] + forward[k] * r * std::f32::consts::SQRT_2),
        CeOcclusionOffset::None => position,
    };
    (centre, r)
}

/// The occlusion share the vertex stage measures, on the CPU (the tests'
/// reference): the square's 8 × 8 taps against `depth_at` (a texel of a
/// `view.size` target), half extents at least a pixel, passed over every
/// tap (`0x862CB0`'s unclipped count, module doc); `None` behind the eye.
#[cfg(test)]
pub fn ce_occlusion_share(tag: &CeFlareTag, source: &FlareSource, view: &View, depth_at: impl Fn([i32; 2]) -> f32) -> Option<f32> {
    let (centre, r) = occlusion_square(tag, source, &FlareCamera::of(view));
    let w = view.clip(centre)[3];
    let (pixel, depth) = project(view, centre)?;
    let [width, height] = view.size.map(|side| side as f32);
    let half = [(r * view.projection[0][0].abs() / w * width * 0.5).max(1.0), (r * view.projection[1][1].abs() / w * height * 0.5).max(1.0)];
    Some(flare_taps(depth_at, view.size, &OcclusionPatch { center: pixel, half, depth }, OCCLUSION_TAPS).visible())
}

/// The flare stages: the sprite's corners from the block, the occlusion
/// share from the depth taps in the vertex stage, `widget_sprite.psh` in the
/// fragment stage.
pub const FLARE_WGSL: &str = r#"
struct Draw {
    view_proj: mat4x4<f32>,
    eye: vec4<f32>,
    params: vec4<f32>,
    // The sprite's centre (view ndc xy), z 1 when drawn, w its alpha before
    // the occlusion share.
    center: vec4<f32>,
    // The corners' ndc offsets: (0,0) and (1,0), then (0,1) and (1,1).
    corners01: vec4<f32>,
    corners23: vec4<f32>,
    color: vec4<f32>,
    // tint factor, 1 = radius by occlusion, 1 = no occlusion test.
    tint: vec4<f32>,
    // The occlusion square's centre (view clip) and its ndc half extents.
    occlusion_square: vec4<f32>,
    square_extent: vec4<f32>,
};
@group(0) @binding(0) var<uniform> draw: Draw;
@group(1) @binding(0) var map: texture_2d<f32>;
@group(1) @binding(1) var map_sampler: sampler;
@group(1) @binding(2) var scene_depth: texture_2d<f32>;

struct VsIn {
    @location(0) corner: vec2<f32>,
};

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) @interpolate(flat) tint: f32,
};

// The share of the square's taps the depth does not hide (the square's
// depth at least the scene's: reversed depth, GE), an off-screen tap hidden;
// -1 when the square is behind the eye (the game's count 0).
fn occlusion_share() -> f32 {
    let p = draw.occlusion_square;
    if (p.w <= 0.0) {
        return -1.0;
    }
    var z = p.z / p.w;
    if (draw.params.x > 0.5) {
        z = (z + 1.0) * 0.5;
    }
    // The shared taps (effects::flare_occlusion), 8 x 8, over the square's
    // pixels, its half extents at least a pixel (0x862CB0); passed over
    // every tap, as the game's expected count is the unclipped rectangle
    // (off-screen taps hidden; a square wholly off screen gives 0).
    let size = vec2<f32>(textureDimensions(scene_depth));
    let centre = (p.xy / p.w + vec2<f32>(1.0)) * 0.5 * size;
    let half = max(draw.square_extent.xy * 0.5 * size, vec2<f32>(1.0));
    return flare_occlusion_visible(flare_occlusion_taps(centre, half, z, 8u));
}

@vertex
fn vs_flare(v: VsIn) -> VsOut {
    var out: VsOut;
    var share = occlusion_share();
    let drawn = draw.center.z > 0.5 && share >= 0.0;
    if (draw.tint.z > 0.5) {
        share = 1.0;
    }
    share = max(share, 0.0);
    var grow = 1.0;
    if (draw.tint.y > 0.5) {
        grow = clamp(share * 0.5 + 0.5, 0.0, 1.0);
    }
    let index = u32(v.corner.x + 0.5) + 2u * u32(v.corner.y + 0.5);
    var offset = draw.corners01.xy;
    if (index == 1u) {
        offset = draw.corners01.zw;
    } else if (index == 2u) {
        offset = draw.corners23.xy;
    } else if (index == 3u) {
        offset = draw.corners23.zw;
    }
    let ndc = draw.center.xy + offset * grow;
    var w = 1.0;
    if (!drawn) {
        w = 0.0;
    }
    out.clip = vec4<f32>(ndc.x * w, -ndc.y * w, 0.0, w);
    out.uv = v.corner;
    out.color = vec4<f32>(draw.color.rgb, clamp(draw.center.w * share, 0.0, 1.0));
    out.tint = draw.tint.x;
    return out;
}

// fx/widget_sprite.psh, main_T0_P0.
@fragment
fn fs_flare(i: VsOut) -> @location(0) vec4<f32> {
    let t = textureSample(map, map_sampler, i.uv);
    let square = t * t;
    let sixth = square * square * square;
    let rgb = sixth.rgb * i.tint + i.color.rgb * t.rgb;
    return vec4<f32>(rgb, i.color.a * t.a);
}
"#;

/// [`FLARE_WGSL`] with the shared occlusion taps it calls
/// (`effects::flare_occlusion`).
pub fn flare_wgsl() -> String {
    format!("{FLARE_WGSL}{}", flare_taps_wgsl("scene_depth", false))
}

fn flare_stage_source(entry: &str) -> ShaderStage {
    ShaderStage { label: "ce lens flare", source: StageSource::Wgsl(Arc::from(flare_wgsl())), entry: entry.to_owned() }
}

/// The widget sprite state: `SRCALPHA, ONE` into colour, no cull, no depth
/// test (the depth attached read-only for the taps).
pub fn flare_pass_state() -> PassState {
    let add = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::SrcAlpha, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add };
    let keep = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add };
    PassState {
        blend: [BlendKey::new(Some(wgpu::BlendState { color: add, alpha: keep })); 4],
        depth_write: false,
        depth_compare: CompareKey::new(wgpu::CompareFunction::Always),
        cull: CullKey::NONE,
        write_mask: [wgpu::ColorWrites::COLOR.bits() as u8; 4],
        ..PassState::default()
    }
}

/// What every flare material shares: the tags and the submitted sources,
/// by instance.
pub struct FlareTable {
    pub tags: Vec<CeFlareTag>,
    pub sources: Vec<FlareSource>,
    /// The scene instance of `sources[0]`.
    pub first_instance: u32,
    /// The object lights `FlarePlace::Light` sources read.
    pub(in crate::app::model_preview) lights: Vec<CeLightFlare>,
}

impl FlareTable {
    /// `sources[index]` as submitted at scene time `time`: a light's colour,
    /// value and scale read now (`CeLightFlare::submit`); the others as
    /// placed.
    pub fn source_at(&self, index: usize, time: f32) -> Option<FlareSource> {
        let source = *self.sources.get(index)?;
        let FlarePlace::Light { light, .. } = source.place else { return Some(source) };
        let light = self.lights.get(light as usize)?;
        let (color, value, scale) = light.submit(self.tags.get(source.tag)?, time);
        Some(FlareSource { color, value, scale, ..source })
    }
}

/// One instance of an object light's marker that submits a lens flare
/// (`lights_preprocess_scene`, module doc): the light (its position and
/// forward the marker's) and the marker's scale.
#[derive(Debug, Clone)]
pub(in crate::app::model_preview) struct CeLightFlare {
    pub light: CeDynamicLight,
    pub marker_scale: f32,
}

/// `(int)(c × 255)` as the submit packs a byte, read back over 255.
fn byte(c: f32) -> f32 {
    (c.clamp(0.0, 1.0) * 255.0).trunc() / 255.0
}

impl CeLightFlare {
    /// What `lights_preprocess_scene` submits at `time` for flare `tag`:
    /// colour `(r, g, b, a)` (alpha 0, nothing drawn, when the light is
    /// black: the game skips it), value and scale.
    pub fn submit(&self, tag: &CeFlareTag, time: f32) -> ([f32; 4], f32, f32) {
        let rgb = self.light.color(time);
        let alpha = if rgb == [0.0; 3] { 0.0 } else { 1.0 };
        let scale = if tag.scale_by_marker { self.marker_scale } else { 1.0 };
        ([byte(rgb[0]), byte(rgb[1]), byte(rgb[2]), alpha], byte(self.light.value(time)), scale)
    }
}

/// The lens flares the `light` attachments of object `object` submit,
/// placed by its `transform` at its `markers` (`lights_preprocess_scene`,
/// module doc): each attachment whose light CE-E read and has a `lens
/// flare`, at every instance of its marker found (up to 8).
#[allow(clippy::too_many_arguments)]
pub(in crate::app::model_preview) fn ce_object_light_flares(
    object: usize,
    attachments: &[Halo1Attachment],
    assembly: &Halo1LevelAssembly,
    markers: &CeObjectMarkers,
    transform: &[f32; 12],
    change_colors: [[f32; 3]; 4],
    functions: Option<&Arc<CeObjectFunctionState>>,
    reader: &TagReader,
    looks: &mut CeLightLooks,
) -> Vec<CeLightFlare> {
    /// `object_get_marker_by_name`'s array in `lights_preprocess_scene`.
    const MOST_MARKERS: usize = 8;
    let mut out = Vec::new();
    for attachment in attachments.iter().filter(|a| a.tag.group == "light") {
        let Some(definition) = assembly.lights.iter().find(|l| l.tag.path.eq_ignore_ascii_case(&attachment.tag.path)) else { continue };
        if definition.lens_flare.as_ref().is_none_or(|flare| flare.path.is_empty()) {
            continue;
        }
        for at in markers.get(&attachment.marker, MOST_MARKERS).found() {
            out.push(CeLightFlare {
                light: CeDynamicLight {
                    object,
                    definition: definition.clone(),
                    look: looks.get(reader, &attachment.tag.path),
                    position: transform_point(transform, at.position),
                    forward: normalize(transform_vector(transform, at.axes[0])),
                    up: normalize(transform_vector(transform, at.axes[2])),
                    primary: attachment.primary_scale,
                    change_color: attachment.change_color,
                    change_colors,
                    functions: functions.cloned(),
                    fixed: None,
                    live: None,
                },
                // A placed object has no scale of its own in Halo CE: the
                // marker's world scale is its own.
                marker_scale: at.scale,
            });
        }
    }
    out
}

/// One flare tag's material: a part per reflection.
pub struct CeFlareMaterial {
    tag: usize,
    table: Arc<FlareTable>,
    pass: PassRef,
    vertex: ShaderStage,
    fragment: ShaderStage,
}

fn put_floats(bytes: &mut Vec<u8>, values: &[f32]) {
    for value in values {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
}

/// The block after the header for reflection `part` of `source` (112
/// bytes; not drawn when the reflection makes no sprite).
pub fn flare_block(tag: &CeFlareTag, source: &FlareSource, part: usize, view: &View, time: f32) -> Vec<u8> {
    let sprite = ce_flare_sprites(tag, source, view, time).into_iter().find(|sprite| sprite.reflection == part);
    let [w, h] = view.size.map(|side| side.max(1) as f32);
    let to_ndc = |p: [f32; 2]| [p[0] / w * 2.0 - 1.0, 1.0 - p[1] / h * 2.0];
    let offset_ndc = |d: [f32; 2]| [d[0] / w * 2.0, -d[1] / h * 2.0];
    let mut bytes = Vec::with_capacity(112);
    match &sprite {
        Some(sprite) => {
            let [x, y] = to_ndc(sprite.center);
            put_floats(&mut bytes, &[x, y, 1.0, sprite.alpha]);
            let c = sprite.corners.map(offset_ndc);
            put_floats(&mut bytes, &[c[0][0], c[0][1], c[1][0], c[1][1]]);
            put_floats(&mut bytes, &[c[2][0], c[2][1], c[3][0], c[3][1]]);
            let [r, g, b] = sprite.color;
            put_floats(&mut bytes, &[r, g, b, 1.0]);
            put_floats(&mut bytes, &[sprite.tint, if sprite.by_occlusion { 1.0 } else { 0.0 }, if tag.no_occlusion_test { 1.0 } else { 0.0 }, 0.0]);
        }
        None => put_floats(&mut bytes, &[0.0; 20]),
    }
    let camera = FlareCamera::of(view);
    let (centre, r) = occlusion_square(tag, source, &camera);
    let clip = view.clip(centre);
    put_floats(&mut bytes, &clip);
    let (ex, ey) = if clip[3] > 0.0 { (r * view.projection[0][0].abs() / clip[3], r * view.projection[1][1].abs() / clip[3]) } else { (0.0, 0.0) };
    put_floats(&mut bytes, &[ex, ey, 0.0, 0.0]);
    bytes
}

impl CeFlareMaterial {
    fn source(&self, instance: u32, time: f32) -> Option<FlareSource> {
        let index = instance.checked_sub(self.table.first_instance)? as usize;
        self.table.source_at(index, time).filter(|source| source.tag == self.tag)
    }
}

impl MaterialPasses for CeFlareMaterial {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        (entry == LENS_FLARE).then(|| self.pass.clone())
    }

    fn merges_instances(&self, entry: EntryName) -> bool {
        let _ = entry;
        false
    }

    fn draw_textures(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        if entry != LENS_FLARE {
            return Vec::new();
        }
        let tag = &self.table.tags[self.tag];
        let image = tag.reflections.get(draw.part as usize).and_then(|r| r.image).and_then(|i| tag.images.get(i));
        let map = match image {
            Some(image) => {
                // Sampler 0 of type 5 (`sub_8620E0`): address 4, D3D9's
                // BORDER (black), linear. Clamped to the edge here: a flare
                // map's edge texels are black, so the two agree.
                let mut texture = image_texture(image);
                texture.sampler.address = [wgpu::AddressMode::ClampToEdge; 3];
                texture
            }
            None => solid(blam_shade::interface::TextureKind::D2, Some([0, 0, 0, 0])),
        };
        vec![map, MaterialTexture::frame(TargetRef::Depth, SamplerState::point_clamp())]
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        if entry != LENS_FLARE {
            return Vec::new();
        }
        let tag = &self.table.tags[self.tag];
        let time = draw.scene.constants.view.time;
        match self.source(draw.instance, time) {
            Some(source) => flare_block(tag, &source, draw.part as usize, draw.view, time),
            None => vec![0u8; 112],
        }
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        [&self.vertex, &self.fragment].into_iter().find(|stage| stage.id() == id).cloned()
    }
}

/// A level's flares as placed.
#[derive(Default)]
pub struct CeFlares {
    pub table: Option<Arc<FlareTable>>,
    /// The scene instances of the sources (`first..first + sources`).
    pub instances: std::ops::Range<u32>,
    pub notes: Vec<String>,
}

impl CeFlares {
    /// The instances a view draws: the sky lights of the sky the camera's
    /// cluster sees, and every structure marker of the active BSPs and
    /// object light in front of the eye and inside its flare's far fade (the
    /// occlusion taps hide what walls hide; the game submits only the
    /// rendered clusters').
    pub fn visible(&self, view: &View, sky: Option<u16>) -> Vec<u32> {
        let Some(table) = &self.table else { return Vec::new() };
        let camera = FlareCamera::of(view);
        table
            .sources
            .iter()
            .enumerate()
            .filter(|(_, source)| match source.place {
                FlarePlace::Sky { .. } => source.sky.is_some() && source.sky == sky,
                FlarePlace::Marker { position, .. } | FlarePlace::Light { position, .. } => {
                    let depth = dot(sub(position, camera.eye), camera.forward);
                    let far = table.tags[source.tag].far_fade;
                    depth > 0.0 && (far == 0.0 || depth < far)
                }
            })
            .map(|(i, _)| table.first_instance + i as u32)
            .collect()
    }
}

/// The flares of `assembly` and of the objects' `lights` placed into
/// `scene`: one material and one mesh (a quad a reflection) per flare tag,
/// one instance per source.
pub(in crate::app::model_preview) fn ce_place_flares(reader: &TagReader, assembly: &Halo1LevelAssembly, lights: Vec<CeLightFlare>, scene: &mut Scene) -> CeFlares {
    let mut out = CeFlares::default();
    let mut tags: Vec<CeFlareTag> = Vec::new();
    let mut by_path: std::collections::HashMap<String, Option<usize>> = std::collections::HashMap::new();
    let mut tag_of = |path: &str, notes: &mut Vec<String>| -> Option<usize> {
        *by_path.entry(path.to_ascii_lowercase()).or_insert_with(|| match read_ce_flare(reader, path) {
            Ok(tag) if !tag.reflections.is_empty() => {
                tags.push(tag);
                Some(tags.len() - 1)
            }
            Ok(_) => None,
            Err(why) => {
                notes.push(format!("lens flare {path}: {why}"));
                None
            }
        })
    };
    let mut sources = Vec::new();
    for (index, sky) in assembly.skies.iter().enumerate() {
        let Some(sky) = sky else { continue };
        for light in &sky.lights {
            let Some(flare) = light.lens_flare.as_ref() else { continue };
            if !light.lens_flare_marker_name.is_empty() {
                out.notes.push(format!("{}: a light at marker `{}` (the sky model's markers are not read); placed by its direction", sky.tag.path, light.lens_flare_marker_name));
            }
            let Some(tag) = tag_of(&flare.path, &mut out.notes) else { continue };
            sources.push(FlareSource { place: FlarePlace::Sky { direction: light.direction }, tag, color: [1.0; 4], value: 1.0, scale: 1.0, sky: Some(index as u16) });
        }
    }
    for bsp in &assembly.bsps {
        for marker in &bsp.lens_flare_markers {
            let Some(Some(flare)) = bsp.lens_flares.get(usize::from(marker.lens_flare)) else { continue };
            let Some(tag) = tag_of(&flare.path, &mut out.notes) else { continue };
            sources.push(FlareSource { place: FlarePlace::Marker { position: marker.position, forward: marker.direction }, tag, color: [1.0; 4], value: 0.0, scale: 1.0, sky: None });
        }
    }
    // The objects' lights (`lights_preprocess_scene`): colour, value and
    // scale read at the draw's time (`FlareTable::source_at`).
    let mut kept_lights = Vec::new();
    for light in lights {
        let Some(flare) = light.light.definition.lens_flare.as_ref() else { continue };
        let Some(tag) = tag_of(&flare.path, &mut out.notes) else { continue };
        let place = FlarePlace::Light { position: light.light.position, forward: light.light.forward, light: kept_lights.len() as u32 };
        sources.push(FlareSource { place, tag, color: [1.0; 4], value: 0.0, scale: 1.0, sky: None });
        kept_lights.push(light);
    }
    if !kept_lights.is_empty() {
        let lit = kept_lights.iter().filter(|l| l.light.color(0.0) != [0.0; 3]).count();
        out.notes.push(format!("lens flares: {} object light flares ({lit} lit at rest)", kept_lights.len()));
    }
    if sources.is_empty() {
        return out;
    }
    let first = scene.instances.len() as u32;
    let table = Arc::new(FlareTable { tags, sources, first_instance: first, lights: kept_lights });
    let vertex = flare_stage_source("vs_flare");
    let fragment = flare_stage_source("fs_flare");
    let pass = PassRef { vertex: vertex.id(), fragment: Some(fragment.id()), layout: screen_quad_layout().id(), interface: None, state: flare_pass_state() };
    let mut meshes = Vec::with_capacity(table.tags.len());
    for (index, tag) in table.tags.iter().enumerate() {
        let material = MaterialId(scene.materials.len() as u32);
        scene.materials.push(MaterialEntry {
            passes: Arc::new(CeFlareMaterial { tag: index, table: Arc::clone(&table), pass: pass.clone(), vertex: vertex.clone(), fragment: fragment.clone() }),
        });
        // A quad a reflection: corners (0,0) (1,0) (0,1) (1,1), two
        // triangles.
        let mut vertices: Vec<u8> = Vec::new();
        let mut indices: Vec<u32> = Vec::new();
        let mut parts = Vec::new();
        for k in 0..tag.reflections.len() as u32 {
            for corner in [[0.0f32, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0]] {
                vertices.extend(corner.iter().flat_map(|v| v.to_le_bytes()));
            }
            let base = 4 * k;
            let start = indices.len() as u32;
            indices.extend([base, base + 1, base + 2, base + 2, base + 1, base + 3]);
            parts.push(MeshPart { index_start: start, index_count: 6, material, kind: PartKind::Transparent, sort: None });
        }
        let mesh = MeshId(scene.meshes.len() as u32);
        scene.meshes.push(MeshEntry {
            desc: MeshDesc { layout: screen_quad_layout(), vertices: Arc::from(vertices), indices: Arc::from(indices), parts, streams: Vec::new(), bounds: Aabb { min: [-1.0; 3], max: [1.0; 3] } },
        });
        meshes.push(mesh);
    }
    for (i, source) in table.sources.iter().enumerate() {
        let mut transform = IDENTITY_TRANSFORM;
        if let FlarePlace::Marker { position, .. } | FlarePlace::Light { position, .. } = source.place {
            transform[9..12].copy_from_slice(&position);
        }
        scene.instances.push(Instance {
            mesh: meshes[source.tag],
            transform,
            lighting: InstanceLighting::None,
            cubemap: None,
            fade: FadeRange::default(),
            cluster: None,
            tags: FLARE_TAGS,
            pick: PickId::new(FLARE_PICK_KIND, i as u32),
        });
    }
    out.instances = first..scene.instances.len() as u32;
    out.table = Some(table);
    out
}

/// The lens flare stage of `view` (pass 23, last): `instances` drawn, the
/// depth read-only for the occlusion taps.
pub fn ce_flare_stage(view: View, instances: Vec<u32>) -> StageDesc {
    StageDesc {
        name: "lens flares",
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![TargetRef::Ldr], depth: Some(TargetRef::Depth), inputs: Vec::new() },
        select: Select { tags: FLARE_TAGS, pass: PassFilter::All },
        entry: LENS_FLARE,
        depth_read_only: true,
        view: Some(Arc::new(StageView { view, visible: Some(VisibleSet { instances: instances.into_iter().map(|i| (i, 1.0)).collect(), objects: Vec::new() }), viewport: None })),
        ..StageDesc::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::render::render_view::{DepthConvention, look_along, reversed_infinite_projection};

    fn view(forward: [f32; 3]) -> View {
        View {
            position: [0.0; 3],
            view: look_along([0.0; 3], forward, [0.0, 0.0, 1.0]),
            projection: reversed_infinite_projection(1.2, 640.0 / 480.0, 0.05),
            size: [640, 480],
            forward,
            depth: DepthConvention::Direct,
        }
    }

    fn reflection(position: f32, brightness: [f32; 2], scaled_by: usize) -> CeFlareReflection {
        CeFlareReflection {
            align_with_screen_center: false,
            radius_by_depth: false,
            radius_by_occlusion: false,
            image: None,
            position,
            rotation_offset: 0.0,
            radius: [1.0, 2.0],
            brightness,
            brightness_scaled_by: scaled_by,
            tint: [0.0; 4],
            lower: [0.0; 4],
            upper: [0.0; 4],
            interpolation: RgbInterpolation { hsv: false, long_way: false },
            animation_function: PeriodicFunction::One,
            animation_period: 0.0,
            animation_phase: 0.0,
        }
    }

    fn tag(reflections: Vec<CeFlareReflection>) -> CeFlareTag {
        CeFlareTag {
            path: "test".to_owned(),
            cos_falloff: 1.0,
            cos_cutoff: 0.0,
            occlusion_radius: 0.5,
            occlusion_offset: CeOcclusionOffset::TowardViewer,
            near_fade: 0.0,
            far_fade: 0.0,
            no_occlusion_test: false,
            first_person_only: false,
            sun: false,
            scale_by_marker: false,
            rotation_function: CeCoronaRotation::None,
            rotation_scale: std::f32::consts::TAU,
            corona_scale: [1.0, 1.0],
            reflections,
            images: Vec::new(),
        }
    }

    /// An object light at `[10, 0, 0]` facing the eye: black lower bound,
    /// upper `(1, 0.5, 0.25)`; `primary` its `primary scale` slot (with no
    /// functions an output reads 0).
    fn light_flare(primary: Option<u8>, marker_scale: f32) -> CeLightFlare {
        use super::super::dynamic_lights::CeLightLook;
        use blam_sim::scenario::scenario_level_assembly_halo1::Halo1LightDefinition;
        CeLightFlare {
            light: CeDynamicLight {
                object: 0,
                definition: Halo1LightDefinition { color_lower: [0.0; 4], color_upper: [0.0, 1.0, 0.5, 0.25], ..Halo1LightDefinition::default() },
                look: Arc::new(CeLightLook::default()),
                position: [10.0, 0.0, 0.0],
                forward: [-1.0, 0.0, 0.0],
                up: [0.0, 0.0, 1.0],
                primary,
                change_color: None,
                change_colors: [[1.0; 3]; 4],
                functions: None,
                fixed: None,
                live: None,
            },
            marker_scale,
        }
    }

    fn light_table(light: CeLightFlare, t: CeFlareTag) -> FlareTable {
        let source = FlareSource { place: FlarePlace::Light { position: light.light.position, forward: light.light.forward, light: 0 }, tag: 0, color: [1.0; 4], value: 0.0, scale: 1.0, sky: None };
        FlareTable { tags: vec![t], sources: vec![source], first_instance: 0, lights: vec![light] }
    }

    /// `lights_preprocess_scene`: a light with no `primary scale` submits
    /// its upper colour as bytes, value 1 (255), alpha 1, scale 1 (or the
    /// marker's under `scale by marker`) and draws; the control, the same
    /// light reading an output at 0 (black lower bound), is black, submits
    /// alpha 0 and draws nothing: a light off at rest stays off.
    #[test]
    fn an_object_light_submits_its_colour_and_a_black_one_nothing() {
        let v = view([1.0, 0.0, 0.0]);
        let mut t = tag(vec![reflection(0.0, [1.0, 1.0], 0)]);
        let on = light_table(light_flare(None, 2.0), t.clone());
        let source = on.source_at(0, 0.0).expect("a source");
        assert_eq!(source.color, [1.0, 127.0 / 255.0, 63.0 / 255.0, 1.0], "(int)(c × 255) bytes");
        assert_eq!((source.value, source.scale), (1.0, 1.0));
        assert_eq!(ce_flare_sprites(&on.tags[0], &source, &v, 0.0).len(), 1, "a lit light's flare draws");
        assert_eq!(on.source_at(0, 0.0).map(|s| s.place), Some(on.sources[0].place), "placed where the marker is");
        t.scale_by_marker = true;
        let scaled = light_table(light_flare(None, 2.0), t.clone());
        let source2 = scaled.source_at(0, 0.0).expect("a source");
        assert_eq!(source2.scale, 2.0, "scale by marker takes the marker's");
        let one = ce_flare_sprites(&on.tags[0], &source, &v, 0.0);
        let two = ce_flare_sprites(&scaled.tags[0], &source2, &v, 0.0);
        assert!((two[0].corners[3][1] - 2.0 * one[0].corners[3][1]).abs() < 1e-3, "twice the radius");
        // The control: the output it reads is 0, its colour black.
        let off = light_table(light_flare(Some(0), 1.0), t);
        let dark = off.source_at(0, 0.0).expect("a source");
        assert_eq!((dark.color[3], dark.value), (0.0, 0.0));
        assert!(ce_flare_sprites(&off.tags[0], &dark, &v, 0.0).is_empty(), "a black light submits nothing");
    }

    /// CE's occlusion share is the gen3 games' (passed over every tap, the
    /// expected count the unclipped rectangle, 0x862CB0): open, 1; behind a
    /// nearer wall, 0; a square centred on the screen's right edge, half
    /// its taps off screen, 0.5, where the old on-screen share said 1 (the
    /// control that the two rules differ).
    #[test]
    fn the_occlusion_share_counts_the_whole_square() {
        use crate::app::model_preview::next::effects::flare_occlusion::camera_facing_patch;
        let v = view([1.0, 0.0, 0.0]);
        let t = tag(Vec::new());
        let at = |p: [f32; 3]| FlareSource { place: FlarePlace::Marker { position: p, forward: [-1.0, 0.0, 0.0] }, tag: 0, color: [1.0; 4], value: 0.0, scale: 1.0, sky: None };
        let open = |_: [i32; 2]| 0.0f32;
        let wall = |_: [i32; 2]| 1.0f32;
        assert_eq!(ce_occlusion_share(&t, &at([10.5, 0.0, 0.0]), &v, open), Some(1.0));
        assert_eq!(ce_occlusion_share(&t, &at([10.5, 0.0, 0.0]), &v, wall), Some(0.0), "behind a wall");
        assert_eq!(ce_occlusion_share(&t, &at([-10.0, 0.0, 0.0]), &v, open), None, "behind the eye");
        // The square (moved 0.5 toward the viewer to x = 10) centred on the
        // right edge: the side whose centre lands at 640 pixels.
        let reach = 10.0 * (0.6f32).tan() * 640.0 / 480.0;
        let edge = [reach, -reach]
            .into_iter()
            .map(|y| at([10.5, y, 0.0]))
            .find(|s| camera_facing_patch(&v, occlusion_square(&t, s, &FlareCamera::of(&v)).0, 0.5).is_some_and(|p| (p.center[0] - 640.0).abs() < 0.01))
            .expect("one side's square is centred on the right edge");
        let share = ce_occlusion_share(&t, &edge, &v, open).expect("in front");
        assert!((share - 0.5).abs() < 1e-6, "half the taps off screen count hidden: {share}");
        let patch = camera_facing_patch(&v, occlusion_square(&t, &edge, &FlareCamera::of(&v)).0, 0.5).expect("in front");
        let taps = flare_taps(open, v.size, &patch, OCCLUSION_TAPS);
        assert_eq!(taps.visible_on_screen(), Some(1.0), "the on-screen share disagrees");
    }

    /// A sky flare straight ahead sits at the screen's centre, its
    /// reflections all there too (the axis through the centre has no
    /// length); the value 1 takes the bounds' upper ends; the first
    /// reflection's brightness dims the second.
    #[test]
    fn a_sky_flare_ahead_draws_at_the_centre_with_upper_bounds() {
        let v = view([1.0, 0.0, 0.0]);
        let t = tag(vec![reflection(0.0, [0.2, 0.5], 0), reflection(1.0, [0.4, 0.8], 0)]);
        let source = FlareSource { place: FlarePlace::Sky { direction: [1.0, 0.0, 0.0] }, tag: 0, color: [1.0; 4], value: 1.0, scale: 1.0, sky: Some(0) };
        let sprites = ce_flare_sprites(&t, &source, &v, 0.0);
        assert_eq!(sprites.len(), 2);
        for sprite in &sprites {
            assert!((sprite.center[0] - 320.0).abs() < 1e-2 && (sprite.center[1] - 240.0).abs() < 1e-2, "{:?}", sprite.center);
        }
        assert!((sprites[0].alpha - 0.5).abs() < 1e-6, "{}", sprites[0].alpha);
        assert!((sprites[1].alpha - 0.4).abs() < 1e-6, "0.8 × the first's 0.5: {}", sprites[1].alpha);
        // Radius 2 at 1023.875: 2 × f/2 × 480 / 1023.875 pixels tall.
        let f = 1.0 / 0.6f32.tan();
        let ey = 2.0 * f * 0.5 * 480.0 / 1023.875;
        assert!((sprites[0].corners[3][1] - ey).abs() < 1e-3, "{:?} vs {ey}", sprites[0].corners);
        // The control: value 0 takes the lower ends.
        let lower = ce_flare_sprites(&t, &FlareSource { value: 0.0, ..source }, &v, 0.0);
        assert!((lower[0].alpha - 0.2).abs() < 1e-6);
    }

    /// A flare off to the side: the second reflection mirrors through the
    /// centre; the angle scale 3 (`distance from center`) dims it away from
    /// the view axis; a flare behind the eye, or past its far fade, draws
    /// nothing.
    #[test]
    fn reflections_mirror_through_the_centre_and_scales_fade() {
        let v = view([1.0, 0.0, 0.0]);
        let mut t = tag(vec![reflection(0.0, [1.0, 1.0], 0), reflection(1.0, [1.0, 1.0], 0), reflection(0.0, [1.0, 1.0], 3)]);
        t.cos_falloff = 1.0;
        t.cos_cutoff = 0.9;
        let source = FlareSource { place: FlarePlace::Marker { position: [10.0, 2.0, 1.0], forward: [-1.0, 0.0, 0.0] }, tag: 0, color: [1.0; 4], value: 0.0, scale: 1.0, sky: None };
        let sprites = ce_flare_sprites(&t, &source, &v, 0.0);
        assert_eq!(sprites.len(), 3);
        let [a, b] = [sprites[0].center, sprites[1].center];
        assert!(((a[0] + b[0]) * 0.5 - 320.0).abs() < 1e-2 && ((a[1] + b[1]) * 0.5 - 240.0).abs() < 1e-2, "{a:?} {b:?}");
        let cosine = 10.0 / (10.0f32 * 10.0 + 4.0 + 1.0).sqrt();
        let expect = ((cosine - 0.9) / 0.1).clamp(0.0, 1.0);
        assert!((sprites[2].alpha - expect).abs() < 1e-4, "{} vs {expect}", sprites[2].alpha);
        let behind = FlareSource { place: FlarePlace::Marker { position: [-10.0, 0.0, 0.0], forward: [1.0, 0.0, 0.0] }, ..source };
        assert!(ce_flare_sprites(&t, &behind, &v, 0.0).is_empty());
        let mut far = t;
        far.far_fade = 5.0;
        assert!(ce_flare_sprites(&far, &source, &v, 0.0).is_empty(), "past the far fade");
        far.far_fade = 20.0;
        far.near_fade = 0.0;
        let faded = ce_flare_sprites(&far, &source, &v, 0.0);
        assert!((faded[0].alpha - 0.5).abs() < 1e-4, "half way from far (20) to near (0): {}", faded[0].alpha);
    }

    /// The colour: the source's with tint factor 1 when the reflection has
    /// no tint; its tint and the tint's alpha as the factor otherwise.
    #[test]
    fn a_tinted_reflection_takes_its_own_colour() {
        let v = view([1.0, 0.0, 0.0]);
        let mut tinted = reflection(0.0, [1.0, 1.0], 0);
        tinted.tint = [0.2, 0.4, 0.6, 0.3];
        let t = tag(vec![reflection(0.0, [1.0, 1.0], 0), tinted]);
        let source = FlareSource { place: FlarePlace::Sky { direction: [1.0, 0.0, 0.0] }, tag: 0, color: [1.0, 0.5, 0.25, 1.0], value: 1.0, scale: 1.0, sky: Some(0) };
        let sprites = ce_flare_sprites(&t, &source, &v, 0.0);
        assert_eq!((sprites[0].color, sprites[0].tint), ([1.0, 0.5, 0.25], 1.0));
        assert_eq!((sprites[1].color, sprites[1].tint), ([0.2, 0.4, 0.6], 0.3));
        let block = flare_block(&t, &source, 1, &v, 0.0);
        assert_eq!(block.len(), 112);
        let source = flare_wgsl();
        let module = naga::front::wgsl::parse_str(&source).expect("the flare WGSL parses");
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(&module).expect("the flare WGSL validates");
    }

    /// The occlusion square moves toward the viewer by its radius, or along
    /// the marker's forward by √2 × it.
    #[test]
    fn the_occlusion_square_moves_by_its_offset() {
        let camera = FlareCamera::of(&view([1.0, 0.0, 0.0]));
        let source = FlareSource { place: FlarePlace::Marker { position: [10.0, 0.0, 0.0], forward: [0.0, 0.0, 1.0] }, tag: 0, color: [1.0; 4], value: 0.0, scale: 1.0, sky: None };
        let mut t = tag(Vec::new());
        assert_eq!(occlusion_square(&t, &source, &camera).0, [9.5, 0.0, 0.0]);
        t.occlusion_offset = CeOcclusionOffset::MarkerForward;
        let (centre, _) = occlusion_square(&t, &source, &camera);
        assert!((centre[2] - 0.5 * std::f32::consts::SQRT_2).abs() < 1e-6);
    }
}
