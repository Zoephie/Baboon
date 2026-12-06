//! A light's lens flare and how it is read.

use crate::app::model_preview::load::TagReader;
use super::light::CeReflection;
use super::{
    Image, OcclusionOffset, argb, elements, has_flag, has_flag_in_any, RgbInterpolation,
};
use crate::app::model_preview::ce::options::{CeOption, PeriodicFunction, ce_options};
use std::sync::Arc;

ce_options! {
    /// A lens flare's `rotation function`, which
    /// `lens_flare_evaluate_corona_rotation_function` turns its corona by.
    pub(in crate::app::model_preview) enum CoronaRotation {
        None = "none",
        RotationA = "rotation A",
        RotationB = "rotation B",
        RotationTranslation = "rotation-translation",
        Translation = "translation",
    }
}

ce_options! {
    /// A reflection's `brightness scaled by` (the `radius scaled by` list):
    /// its number picks the scale `rasterizer_lens_flares_draw` works out.
    pub(in crate::app::model_preview) enum BrightnessScale {
        None = "none",
        Rotation = "rotation",
        RotationAndStrafing = "rotation and strafing",
        DistanceFromCenter = "distance from center",
    }
}

/// A `lens_flare` tag.
#[derive(Debug, Clone)]
pub(crate) struct CeFlare {
    /// `runtime cosine falloff angle` and `cutoff`.
    pub(super) cones: [f32; 2],
    pub(super) fade: [f32; 2],
    pub(super) corona_scale: [f32; 2],
    /// `rotation function`, and its scale in radians.
    pub(super) rotation_function: CoronaRotation,
    pub(super) rotation_scale: f32,
    /// How big a patch `rasterizer_lens_flares_submit_occlusion_tests` tests.
    pub(crate) occlusion_radius: f32,
    pub(super) occlusion_offset: OcclusionOffset,
    pub(super) reflections: Vec<CeReflection>,
    pub(crate) images: Vec<Arc<Image>>,
    /// `no occlusion test`: MCC's draw (tag_test `sub_839E40`) takes the
    /// flare as wholly seen.
    pub(crate) no_occlusion_test: bool,
    /// `only render in first person`: MCC's submit (tag_test `sub_839890`)
    /// drops it from a third-person view, which the preview always is.
    pub(super) first_person_only: bool,
    /// `scale by marker`: every reflection's radius times the marker's scale
    /// (set by the light code, tag_test `sub_7FB590`).
    pub(super) scale_by_marker: bool,
}

pub(super) fn read_flare(reader: &TagReader, path: &str) -> Option<CeFlare> {
    let tag = reader.load(path, "lens_flare", *b"lens").ok()?;
    let root = tag.root();
    let bitmap = root
        .read_tag_ref_path("bitmap")
        .filter(|bitmap| !bitmap.is_empty())?;
    let mut images = crate::app::model_preview::common::flares::FlareImages::default();
    let mut reflections = Vec::new();
    for reflection in elements(root, "reflections") {
        let index = reflection.read_int_any("bitmap index").unwrap_or(0).max(0) as usize;
        // A reflection whose image won't decode is left out, not the whole
        // flare with it: the others still draw.
        let Some(image) = images.slot(reader, &bitmap, index) else {
            continue;
        };
        let radius = reflection.read_real_bounds("radius");
        let brightness = reflection.read_fraction_bounds("brightness");
        reflections.push(CeReflection {
            align_with_screen_center: has_flag(
                reflection,
                "flags",
                "align rotation with screen center",
            ),
            radius_not_scaled_by_distance: has_flag(
                reflection,
                "flags",
                "radius NOT scaled by distance",
            ),
            radius_scaled_by_occlusion: has_flag(
                reflection,
                "flags",
                "radius scaled by occlusion factor",
            ),
            image,
            position: reflection.read_real("position").unwrap_or(0.0),
            rotation: reflection.read_real("rotation offset").unwrap_or(0.0),
            radius: [radius.lower, radius.upper],
            brightness: [brightness.lower, brightness.upper],
            brightness_scaled_by: BrightnessScale::read(reflection, "brightness scaled by")
                .unwrap_or_default(),
            tint: argb(reflection, "tint color"),
            lower: argb(reflection, "color lower bound"),
            upper: argb(reflection, "color upper bound"),
            // Its second `flags` field holds these.
            interpolation: RgbInterpolation {
                hsv: has_flag_in_any(reflection, "flags", "interpolate color in hsv"),
                long_way: has_flag_in_any(reflection, "flags", "...more colors"),
            },
            animation_function: PeriodicFunction::read(reflection, "animation function")
                .unwrap_or_default(),
            animation_period: reflection.read_real("animation period").unwrap_or(0.0),
            animation_phase: reflection.read_real("animation phase").unwrap_or(0.0),
        });
    }
    let angle = |name: &str| root.read_real(name).unwrap_or(0.0).cos();
    Some(CeFlare {
        cones: [angle("falloff angle"), angle("cutoff angle")],
        fade: [
            root.read_real("near fade distance").unwrap_or(0.0),
            root.read_real("far fade distance").unwrap_or(0.0),
        ],
        corona_scale: [
            root.read_real("horizontal scale")
                .filter(|scale| *scale != 0.0)
                .unwrap_or(1.0),
            root.read_real("vertical scale")
                .filter(|scale| *scale != 0.0)
                .unwrap_or(1.0),
        ],
        rotation_function: CoronaRotation::read(root, "rotation function").unwrap_or_default(),
        // Tool's postprocess takes nothing, or a whole turn in degrees, for one.
        rotation_scale: match root.read_real("rotation function scale").unwrap_or(0.0) {
            scale if scale == 0.0 || scale == 360.0 => std::f32::consts::TAU,
            scale => scale,
        },
        occlusion_radius: root.read_real("occlusion radius").unwrap_or(0.0),
        occlusion_offset: OcclusionOffset::read(root, OcclusionOffset::None),
        reflections,
        images: images.images,
        no_occlusion_test: has_flag(root, "flags", "no occlusion test"),
        first_person_only: has_flag(root, "flags", "only render in first person"),
        scale_by_marker: has_flag(root, "flags", "scale by marker"),
    })
}
