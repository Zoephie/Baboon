//! Reading a light volume definition, and the volumes on an object's markers.

use crate::app::model_preview::{data::RenderModelPreviewMarker, load::TagReader};
use super::lod::{DistanceVolumeLod, max_profile_count, precompiles};
use super::property::{Gen3VolumeProperty, Gen3VolumeState, SEEDS, VolumeProperties, volume_seeds};
use super::{
    EffectTimes, Extension, FIXED_EXPOSURE, Gen3Bitmap, Gen3Blend, MarkerFrame, PartFollow, Sampler,
    SamplerKind, elements, for_each_attached_part, has_flag, inline_real, part_frame,
    read_gen3_bitmap, read_h3_definition, read_part_placement, resolve_embedded_method,
    stops_alt_exposure,
};
use blam_tags::TagStruct;
use std::sync::Arc;

/// What a volume's row can hold, whatever its tag says; also the most
/// Reach's postprocess bakes.
pub(super) const MOST_PROFILES: i32 = 128;

/// Reach's postprocess (tool 0x140DD0FA0): an `LOD out distance` of none
/// is this far.
pub(super) const DEFAULT_LOD_OUT: f32 = 20.0;

/// One of a `light_volume_system`'s `light_volumes`.
#[derive(Debug)]
pub(crate) struct Gen3VolumeDefinition {
    pub(super) length: Gen3VolumeProperty,
    pub(super) offset: Gen3VolumeProperty,
    pub(super) density: Gen3VolumeProperty,
    pub(super) profile_length: Gen3VolumeProperty,
    pub(in crate::app::model_preview) thickness: Gen3VolumeProperty,
    pub(in crate::app::model_preview) color: Gen3VolumeProperty,
    pub(in crate::app::model_preview) alpha: Gen3VolumeProperty,
    pub(in crate::app::model_preview) intensity: Gen3VolumeProperty,
    pub(in crate::app::model_preview) brightness_ratio: f32,
    pub(super) blend: Gen3Blend,
    /// None for Reach's `circular`, which samples no map.
    pub(super) bitmap: Option<Gen3Bitmap>,
    pub(super) sampler: Option<Sampler>,
    pub(super) sort_layer: crate::app::model_preview::common::sprites::GlobalSortLayer,
    /// Reach's and Halo 4's: its own colour, exposure and level of detail.
    pub(super) own_terms: bool,
    /// Reach's `albedo` `circular`: `center_offset` and `falloff`.
    pub(super) circular: Option<[f32; 2]>,
    /// Reach's `depth_fade` `on`: `depth_fade_range`.
    pub(super) depth_fade: Option<f32>,
    pub(super) lod: Option<DistanceVolumeLod>,
    /// Reach's precompiled rows (`s_light_volume_pre_vertex`), at
    /// `max profile count`: each profile's colour times its intensity
    /// squared times its alpha, and its thickness.
    pub(super) precompiled: Option<Vec<([f32; 3], f32)>>,
    /// Halo 4's: the `actual material` it draws through, and its
    /// `appearance flags`.
    pub(in crate::app::model_preview) effect_material: Option<(Box<dyn Extension>, u32)>,
}

impl Gen3VolumeDefinition {
    /// The baked rows: profile `i` at `i / (max − 0.5)` with every other
    /// state 0 (a fresh `c_light_volume_states`), unclamped.
    pub(super) fn bake(&self, most: usize) -> Vec<([f32; 3], f32)> {
        let place = |index: usize| index as f32 / ((most as f32 + 0.5) - 1.0);
        (0..most)
            .map(|index| {
                let state = Gen3VolumeState {
                    percentile: place(index),
                    ..Default::default()
                };
                let intensity = self.intensity.scalar(&state);
                let factor = intensity * intensity * self.alpha.scalar(&state);
                (
                    self.color.color(&state).map(|channel| channel * factor),
                    self.thickness.scalar(&state),
                )
            })
            .collect()
    }

    /// `light_volume.hlsl`'s profile colour, before the map: Halo 3's colour
    /// at its exposure with alpha unscaled by intensity; Reach's
    /// (`lights__light_volume.hlsl`) with alpha by intensity too and its
    /// colour at `V_ILLUM_EXPOSURE` unless it multiplies, or a baked row's,
    /// which carries both and an alpha and intensity of 1. Alpha goes by the
    /// brightness `ratio` over the `overdraw`.
    pub(super) fn profile_color(
        &self,
        state: &Gen3VolumeState,
        baked: Option<[f32; 3]>,
        [ratio, overdraw]: [f32; 2],
        stops: f32,
    ) -> [f32; 4] {
        if !self.own_terms {
            // `light_volume_fx.hlsl`'s `STATE.m_color * STATE.m_intensity` is a
            // float4, so intensity scales alpha too (Halo 3 and ODST alike).
            let color = self
                .color
                .color(state)
                .map(|channel| channel.clamp(0.0, 1.0));
            let intensity = self.intensity.scalar(state);
            let [red, green, blue] = color.map(|channel| channel * intensity * FIXED_EXPOSURE);
            let alpha = self.alpha.scalar(state).clamp(0.0, 1.0) * intensity;
            return [red, green, blue, alpha * ratio / overdraw];
        }
        let exposure = if self.blend == Gen3Blend::Multiply {
            1.0
        } else {
            stops_alt_exposure(stops)[1]
        };
        // TODO(reach-effects spec §3.4): Reach premultiplies and writes an
        // alpha of 1, which the flare program's `(rgb, a)` under SRC_ALPHA,
        // ONE matches; an alpha-blended volume (none in the kit) would not.
        let ([red, green, blue], alpha) = match baked {
            Some(baked) => (baked, 1.0),
            None => {
                let intensity = self.intensity.scalar(state);
                let color = self
                    .color
                    .color(state)
                    .map(|channel| channel.clamp(0.0, 1.0) * intensity);
                (color, self.alpha.scalar(state).clamp(0.0, 1.0) * intensity)
            }
        };
        [
            red * exposure,
            green * exposure,
            blue * exposure,
            alpha * ratio / overdraw,
        ]
    }
}

/// A volume at a marker of the object it is attached to.
#[derive(Debug, Clone)]
pub(crate) struct Gen3LightVolumeAt {
    pub(crate) object: u8,
    pub(super) node: usize,
    pub(super) position: [f32; 3],
    pub(super) forward: [f32; 3],
    /// How it follows its node: `use parent position but world orientation`
    /// keeps its forward still ([`PartFollow`]).
    pub(super) follow: PartFollow,
    pub(super) only_under: Option<(String, String)>,
    pub(super) scale_by: String,
    /// `secondary scale`, the effect's `b`.
    pub(super) secondary_by: String,
    /// Its attachment's `force always on` (Reach, Halo 4): the effect runs
    /// whatever its primary scale reads ([`forced_effects`]).
    pub(super) force_on: bool,
    pub(super) seeds: [f32; SEEDS],
    pub(super) times: Arc<EffectTimes>,
    pub(super) event: usize,
    pub(crate) definition: Arc<Gen3VolumeDefinition>,
}

/// The effect attachments of `object` flagged `force always on`, each its
/// path and primary scale. Reach's `attachments_update` (360 tag_debug
/// 0x82B64898) makes an attachment's effect when the definition's
/// `force always on` bit is set, or its primary scale is empty, or
/// `object_get_function_value` answers for it; the scale's value only
/// decides when neither of the first two holds. (Halo 3's, Ares
/// `attachments_update` 0x1807E3350, has no such flag: a Halo 3 tag reads
/// none here.)
pub(in crate::app::model_preview) fn forced_effects(object: &blam_tags::TagFile) -> Vec<(String, String)> {
    crate::app::model_preview::common::attached::object_attachments(object, &[u32::from_be_bytes(*b"effe")])
        .into_iter()
        .filter(|attachment| attachment.force_on)
        .map(|attachment| (attachment.path, attachment.scale_by))
        .collect()
}

pub(in crate::app::model_preview) fn read_definition(
    reader: &TagReader,
    element: TagStruct<'_>,
) -> Option<Gen3VolumeDefinition> {
    let rules = reader.rules().gen3;
    if let Some(read) = rules.light_volume_reader {
        return read(reader, element);
    }
    let own_terms = rules.light_volume_terms;
    let shader = element.descend("actual shader?")?;
    let definition = shader
        .read_tag_ref_path("definition")
        .filter(|path| !path.is_empty())?;
    let definition = read_h3_definition(reader, &definition)?;
    let options: Vec<usize> = elements(shader, "options")
        .iter()
        .map(|option| option.read_int_any("short").unwrap_or(0).max(0) as usize)
        .collect();
    let chosen = |category: &str| {
        definition
            .chosen(category, &options)
            .unwrap_or_default()
            .to_owned()
    };
    let resolved = resolve_embedded_method(reader, shader);
    let resolved_real =
        |name: &str, default: f32| inline_real(resolved.as_ref(), name).unwrap_or(default);
    // `lights__light_volume.hlsl` l.288–296; `albedo_circular.render_method_option`'s defaults.
    let circular = (own_terms && chosen("albedo") == "circular").then(|| {
        [
            resolved_real("center_offset", 1.1),
            resolved_real("falloff", 2.0),
        ]
    });
    let (bitmap, sampler) = if circular.is_some() {
        (None, None)
    } else {
        // The resolved method first: it also holds a map the shader leaves
        // at its option's default, which its own parameters don't list.
        let baked = resolved.as_ref().and_then(|resolved| {
            crate::app::model_preview::gen3::materials::read_resolved_map(
                reader, resolved, "base_map",
            )
        });
        match baked {
            Some((bitmap, sampler)) => (Some(bitmap), Some(sampler)),
            None => {
                let parameters = elements(shader, "parameters");
                let base = parameters.iter().find(|parameter| {
                    parameter.read_string_id("parameter name").as_deref() == Some("base_map")
                })?;
                let map = base
                    .read_tag_ref_path("bitmap")
                    .filter(|path| !path.is_empty())?;
                (
                    Some(read_gen3_bitmap(reader, &map, 0, SamplerKind::Texture2D)?),
                    None,
                )
            }
        }
    };
    let blend = definition.blend(&options);
    // `depth_fade_on.render_method_option`'s range. `biased`'s option tag is
    // not in the kit, and no volume uses it.
    let depth_fade = (own_terms && chosen("depth_fade") == "on" && blend != Gen3Blend::Opaque)
        .then(|| resolved_real("depth_fade_range", 0.1).max(1e-4));
    let flagged = |wanted: &str| has_flag(element, "flags", wanted);
    let lod = if own_terms {
        DistanceVolumeLod::read(element, flagged)
    } else {
        None
    };
    let properties = VolumeProperties::read(element)?;
    // The postprocess tests what the properties read before it narrows the
    // per-volume four's inputs.
    let most = max_profile_count(&properties.density, &properties.length);
    let precompiled = own_terms && precompiles(flagged, &properties.all(), most);
    let mut volume = properties.postprocessed(element, |properties| Gen3VolumeDefinition {
        blend,
        sampler,
        bitmap,
        sort_layer: crate::app::model_preview::particles::gen3_sort_layer(shader),
        own_terms,
        circular,
        depth_fade,
        lod,
        precompiled: None,
        effect_material: None,
        ..properties
    });
    if precompiled {
        volume.precompiled = Some(volume.bake(most));
    }
    Some(volume)
}

/// A volume drawn through an effect material rather than a render method:
/// Reach's terms with no precompiled rows, sorted in `sort_layer`. The
/// game's reader resolves the material, which only its drawing reads.
pub(in crate::app::model_preview) fn read_material_definition(
    element: TagStruct<'_>,
    sort_layer: crate::app::model_preview::common::sprites::GlobalSortLayer,
    material: (Box<dyn Extension>, u32),
) -> Option<Gen3VolumeDefinition> {
    let flagged = |wanted: &str| has_flag(element, "flags", wanted);
    let lod = DistanceVolumeLod::read(element, flagged);
    let properties = VolumeProperties::read(element)?;
    Some(
        properties.postprocessed(element, |properties| Gen3VolumeDefinition {
            // The material blends; this only sorts.
            blend: Gen3Blend::Additive,
            sampler: None,
            bitmap: None,
            sort_layer,
            own_terms: true,
            circular: None,
            depth_fade: None,
            lod,
            precompiled: None,
            effect_material: Some(material),
            ..properties
        }),
    )
}

/// The volumes an object's attached effects run, one at each marker of a
/// location.
pub(in crate::app::model_preview) fn read_h3_light_volumes(
    reader: &TagReader,
    object: &blam_tags::TagFile,
    owner: u8,
    markers: &[RenderModelPreviewMarker],
    frame: impl Fn(&RenderModelPreviewMarker) -> (MarkerFrame, usize),
) -> Vec<Gen3LightVolumeAt> {
    let mut volumes = Vec::new();
    let volume_group = u32::from_be_bytes(*b"ltvl");
    let forced = forced_effects(object);
    for_each_attached_part(reader, object, |part| {
        if part.group != volume_group {
            return;
        }
        let force_on = forced.iter().any(|(path, scale)| *path == part.effect.path && *scale == part.effect.scale_by);
        let Ok(tag) = reader.load(&part.path, "light_volume_system", *b"ltvl") else {
            return;
        };
        let (offset, yaw, pitch) = read_part_placement(part.part);
        for element in elements(tag.root(), "light_volumes") {
            let Some(definition) = read_definition(reader, element).map(Arc::new) else {
                continue;
            };
            for marker in &part.effect.locations(markers, &part.marker, &frame) {
                let (place, node) = frame(marker);
                let (place, node, follow) = part.placed(place, node);
                let place = part_frame(&place, offset, yaw, pitch);
                volumes.push(Gen3LightVolumeAt {
                    object: owner,
                    node,
                    position: place.position,
                    forward: place.axes[0],
                    follow,
                    only_under: marker.only_under.clone(),
                    scale_by: part.effect.scale_by.clone(),
                    secondary_by: part.effect.secondary_by.clone(),
                    force_on,
                    seeds: volume_seeds(volumes.len()),
                    times: Arc::clone(&part.times),
                    event: part.event,
                    definition: Arc::clone(&definition),
                });
            }
        }
    });
    volumes
}
