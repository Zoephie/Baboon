//! Halo 2's dynamic lights in a level (W9d): the scenario's `light volumes`
//! and the `light` attachments of placed objects (the engine's
//! `object_attachments_halo2`), drawn on what they reach by `render_lights`
//! (`render_scene` step 9, right after self-illumination).
//!
//! The game (MCC `halo2_tag_test.exe`, M addresses):
//!
//! - **Which lights** (`sub_6BBFE0`): on (`sub_8ED2A0`: size above 0, a
//!   colour not black), not first-person only, in a cluster.
//! - **What they reach** (`render_lights` M `0x6BB660`): per light its own
//!   visibility collection (1) of sections, structure clusters, instances
//!   and objects, each also in the camera's collection. Here: the
//!   structure copies and objects whose bounds meet the light's sphere,
//!   each drawn again as a receiver instance listed in its source's cluster
//!   buckets (so the camera's walk keeps it only where it keeps its source).
//! - **How** (`rasterizer_render_light` M `0x6B9840`): render layer 14
//!   (`lightaccum albedo`, into the texaccum target), then 12 (`lightaccum
//!   diffuse`, the template's `diffuse` layer of the light's `diffuse
//!   contrast`, a sphere's implementation 1). Layer 13 (specular) never
//!   draws for a sphere outside a cinematic: `rasterizer_light_begin` (M
//!   `0x947870`) zeroes the specular colour, and the layer needs it above
//!   0.01. The pass reads the light's position and radius (the stage's
//!   `to_light × −0.5/radius + 0.5` into `LIGHT falloff`, texture extern 9:
//!   `globals.rasterizer data.distance attenuation`, M `0x917510` case 9)
//!   and `LIGHT diffuse color` (the colour × brightness).
//!
//! Every light's diffuse passes go in one `h2 light diffuse` stage: the
//! passes add (their own blend), so the per-light order does not change the
//! sum. Not composed (labelled): layer 14 (each light's albedo into the
//! texaccum target), frustum lights (their gel passes, layer 12
//! implementation 3), the light shadows (layers 10 and 11), lights made by
//! effects, and the light's own projected-size cut (`render_lights` drops
//! a light whose projected size is at most 0.07: not applied).

use std::sync::Arc;

use blam_sim::objects::object_attachments_halo2::{Halo2LightDefinition, Halo2LightShine, Halo2LightSource};
use blam_sim::scenario::scenario_constants::BspIndex;

use super::level::H2DrawLight;
use crate::app::model_preview::data::RenderModelPreviewMarker;
use crate::app::model_preview::functions::FunctionValues;
use crate::app::model_preview::next::gpu::{Filter, SamplerState};
use crate::app::model_preview::next::scene::bounds::Aabb;
use crate::app::model_preview::next::scene::{DrawableTags, EntryName};
use crate::app::model_preview::next::stages::desc::TargetRef;
use crate::app::model_preview::next::stages::{DrawOrder, FrameDesc, PassFilter, Select, StageDesc, StageKind, TargetSet};

/// The diffuse light layer's entry and stage.
pub const LIGHT_DIFFUSE: EntryName = EntryName("h2 light diffuse");
pub const LIGHT_STAGE: &str = "h2 light diffuse";
/// The receivers: drawn only by the light stage.
pub const LIGHT_RECEIVER: DrawableTags = DrawableTags::LIGHT_VOLUME;
/// Their pick kind (as Halo 3's and Halo CE's light receivers).
pub const LIGHT_PICK_KIND: u8 = 12;

/// The `LIGHT falloff` volume's sampler: clamped, bilinear `[inferred: the
/// stage's sampler state was not read]`; past the radius the coordinate
/// leaves 0..1 and reads the volume's edge.
pub fn falloff_sampler() -> SamplerState {
    SamplerState { address: [wgpu::AddressMode::ClampToEdge; 3], filter: Filter::Bilinear, anisotropy: 1, border: None }
}

/// One dynamic light placed in the level.
#[derive(Debug, Clone)]
pub struct H2DynamicLight {
    pub source: Halo2LightSource,
    pub definition: Arc<Halo2LightDefinition>,
    pub position: [f32; 3],
    pub forward: [f32; 3],
    /// The value its colours and size interpolate by (1 for a scenario
    /// light).
    pub value: f32,
    pub shine: Halo2LightShine,
    pub cluster: (BspIndex, u16),
}

impl H2DynamicLight {
    /// What its passes read (`rasterizer_light_begin`).
    pub fn draw_light(&self) -> H2DrawLight {
        H2DrawLight { position: self.position, radius: self.shine.radius, diffuse: self.shine.diffuse, specular: self.shine.specular }
    }

    /// Whether it leaves object `object` unlit (`ignore parent object`:
    /// "don't illuminate or shadow the single object we are attached to").
    pub fn ignores_object(&self, object: usize) -> bool {
        use blam_sim::objects::object_attachments_halo2::light_flags;
        matches!(self.source, Halo2LightSource::Object { object: own, .. } if own == object) && self.definition.has(light_flags::IGNORE_PARENT_OBJECT)
    }
}

/// What an attachment's `primary scale` reads (the GL preview's
/// `attachment_value`): 1 with none named, the object's value, else the idle
/// object's input (`functions::object_input`).
pub fn attachment_value(name: Option<&str>, values: Option<&FunctionValues>) -> f32 {
    let Some(name) = name.filter(|n| !n.is_empty()) else { return 1.0 };
    values.and_then(|v| v.get(name)).copied().unwrap_or_else(|| crate::app::model_preview::functions::object_input(name))
}

/// The marker an attachment light hangs on (`object_get_markers_by_string_id`
/// taking the first, the GL preview's `h2_markers`): the first called
/// `name`, letter case aside; the origin for an empty name; none for a name
/// the model lacks.
pub fn attachment_marker(markers: &[RenderModelPreviewMarker], name: &str) -> Option<([f32; 3], [f32; 3])> {
    if name.is_empty() {
        return Some(([0.0; 3], [1.0, 0.0, 0.0]));
    }
    markers.iter().find(|m| m.name.eq_ignore_ascii_case(name)).map(|m| (m.position, m.axes[0]))
}

/// Whether the sphere at `center` of `radius` meets `bounds` placed by
/// `transform` (the placed box's closest point).
pub fn light_reaches(center: [f32; 3], radius: f32, bounds: &Aabb, transform: &[f32; 12]) -> bool {
    if bounds.is_empty() {
        return false;
    }
    let placed = bounds.transformed(transform);
    let mut d2 = 0.0;
    for k in 0..3 {
        let d = if center[k] < placed.min[k] {
            placed.min[k] - center[k]
        } else if center[k] > placed.max[k] {
            center[k] - placed.max[k]
        } else {
            0.0
        };
        d2 += d * d;
    }
    d2 <= radius * radius
}

/// `render_lights` (step 9): the `h2 light diffuse` stage right after the
/// self-illumination stage (step 8), drawing the receivers' light parts,
/// opaque, back to front. `false` when the frame has no self-illumination
/// stage (no world) or there is no receiver.
pub fn light_stage_at(frame: &mut FrameDesc, receivers: usize) -> bool {
    let Some(at) = frame.stages.iter().position(|stage| stage.name == "h2 self-illumination") else { return false };
    if receivers == 0 {
        return false;
    }
    frame.stages.insert(at + 1, StageDesc {
        name: LIGHT_STAGE,
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![TargetRef::Ldr], depth: Some(TargetRef::Depth), inputs: Vec::new() },
        select: Select { tags: LIGHT_RECEIVER, pass: PassFilter::Opaque },
        entry: LIGHT_DIFFUSE,
        order: DrawOrder::BackToFront,
        ..StageDesc::default()
    });
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sphere meets a box it touches; the control: past its reach it does
    /// not; the box is placed by the transform first.
    #[test]
    fn spheres_meet_placed_boxes() {
        let unit = Aabb { min: [0.0; 3], max: [1.0; 3] };
        let identity = crate::app::model_preview::next::scene::bounds::IDENTITY_TRANSFORM;
        assert!(light_reaches([2.0, 0.5, 0.5], 1.5, &unit, &identity));
        assert!(!light_reaches([3.0, 0.5, 0.5], 1.5, &unit, &identity), "the control: out of reach");
        let moved = crate::app::model_preview::next::scene::bounds::translation([10.0, 0.0, 0.0]);
        assert!(light_reaches([11.0, 0.5, 0.5], 0.1, &unit, &moved));
        assert!(!light_reaches([11.0, 0.5, 0.5], 0.1, &unit, &identity));
    }

    /// No name is 1; a value the object gives wins; an idle input (power)
    /// reads 1 and an unknown one 0 (the control).
    #[test]
    fn attachment_values_follow_the_object() {
        let values: FunctionValues = [("boost".to_owned(), 0.25)].into_iter().collect();
        assert_eq!(attachment_value(None, Some(&values)), 1.0);
        assert_eq!(attachment_value(Some("boost"), Some(&values)), 0.25);
        assert_eq!(attachment_value(Some("power"), None), 1.0);
        assert_eq!(attachment_value(Some("boost"), None), 0.0);
    }

    /// The first marker of the name, letter case aside; the origin for none;
    /// nothing for a name the model lacks (the control).
    #[test]
    fn markers_are_found_by_name() {
        let marker = |name: &str, x: f32| RenderModelPreviewMarker {
            name: name.to_owned(),
            node_index: 0,
            position: [x, 0.0, 0.0],
            axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            scale: 1.0,
            only_under: None,
        };
        let markers = [marker("Driver_Enter", 1.0), marker("driver_enter", 2.0)];
        assert_eq!(attachment_marker(&markers, "driver_enter").map(|m| m.0[0]), Some(1.0));
        assert_eq!(attachment_marker(&markers, "").map(|m| m.0), Some([0.0; 3]));
        assert!(attachment_marker(&markers, "exhaust").is_none());
    }

    /// The stage goes right after self-illumination; the control: with no
    /// receiver nothing is staged.
    #[test]
    fn the_light_stage_follows_self_illumination() {
        use super::super::level_frame::{H2LevelOptions, h2_level_frame, z_target_stage};
        let view = crate::app::model_preview::next::camera::FreeCamera::default().view([64, 64]);
        let options = H2LevelOptions { world: true, ..H2LevelOptions::default() };
        let mut frame = h2_level_frame(&view, 0, [0.0; 3], options, z_target_stage(0.01, 1024.0, 0.01));
        let selfillum = frame.stages.iter().position(|s| s.name == "h2 self-illumination").expect("self-illumination");
        assert!(light_stage_at(&mut frame, 3));
        assert_eq!(frame.stages[selfillum + 1].name, LIGHT_STAGE);
        assert_eq!(frame.stages[selfillum + 1].select.tags, LIGHT_RECEIVER);
        let mut empty = h2_level_frame(&view, 0, [0.0; 3], options, z_target_stage(0.01, 1024.0, 0.01));
        assert!(!light_stage_at(&mut empty, 0));
        assert!(!empty.stages.iter().any(|s| s.name == LIGHT_STAGE));
    }
}
