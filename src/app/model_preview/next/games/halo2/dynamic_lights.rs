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
//!   each drawn again as a receiver instance. Receivers carry the rig's
//!   `LIGHT_VOLUME` tag, which the frame's cull never keeps (`cull` skips
//!   [`DrawableTags::RIG`]), so the light stage names its own per view
//!   ([`receivers_in_view`]): those of lights whose sphere meets the view's
//!   frustum, each itself in the frustum. `[deviation]` the camera's portal
//!   walk does not reach the frame builder, so a receiver behind a closed
//!   portal is drawn too; the pass's depth test (equal, against the
//!   lightmap stage's depths over the same vertices) keeps it off every
//!   pixel its source does not own.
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
//! Every light's albedo passes go in one `h2 light albedo (lights)` stage
//! (layer 14, template layer `light albedo`, into the texaccum target; G-H2)
//! and every light's diffuse passes in the `h2 light diffuse` stage right
//! after it: the albedo a surface writes does not depend on the light, and
//! the diffuse passes add (their own blend), so the game's per-light order
//! (albedo, diffuse, next light) gives the same targets. Of the kit's
//! templates only `tex_bump_one_change_color` has a `light albedo` layer.
//! - **Effects' lights** (H2-FX-AUDIT, [`H2LevelEffectLight`]): the
//!   started effects' `light` parts on created objects, lit per draw at the
//!   level's clock; a receiver is any surface its largest sphere meets.
//!
//! Not composed (labelled): frustum lights (their gel passes, layer 12
//! implementation 3), the light shadows (layers 10 and 11), and the light's
//! own projected-size cut (`render_lights` drops
//! a light whose projected size is at most 0.07: not applied).

use std::sync::Arc;

use blam_sim::objects::object_attachments_halo2::{Halo2LightDefinition, Halo2LightShine, Halo2LightSource};
use blam_sim::scenario::scenario_constants::BspIndex;

use super::level::H2DrawLight;
use super::materials::TEXACCUM_TARGET;
use crate::app::model_preview::data::RenderModelPreviewMarker;
use crate::app::model_preview::functions::FunctionValues;
use crate::app::model_preview::next::gpu::{Filter, SamplerState};
use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::scene::bounds::{Aabb, BoundingSphere, SphereTest, sphere_test};
use crate::app::model_preview::next::scene::{DrawableTags, EntryName, FadeRange, VisibleSet};
use crate::app::model_preview::next::stages::desc::TargetRef;
use crate::app::model_preview::next::stages::{DrawOrder, FrameDesc, PassFilter, Select, StageDesc, StageKind, StageView, TargetSet};

/// The diffuse light layer's entry and stage.
pub const LIGHT_DIFFUSE: EntryName = EntryName("h2 light diffuse");
pub const LIGHT_STAGE: &str = "h2 light diffuse";
/// Each light's albedo layer (render layer 14): entry and stage (G-H2).
pub const LIGHT_ALBEDO: EntryName = EntryName("h2 light albedo (lights)");
pub const LIGHT_ALBEDO_STAGE: &str = "h2 light albedo (lights)";
/// The receivers: drawn only by the light stage.
pub const LIGHT_RECEIVER: DrawableTags = DrawableTags::LIGHT_VOLUME;

/// The `LIGHT falloff` volume's sampler: clamped, bilinear `[inferred: the
/// stage's sampler state was not read]`; past the radius the coordinate
/// leaves 0..1 and reads the volume's edge.
pub fn falloff_sampler() -> SamplerState {
    SamplerState { address: [wgpu::AddressMode::ClampToEdge; 3], filter: Filter::Bilinear, anisotropy: 1, border: None, lod: [None; 2] }
}

/// One dynamic light placed in the level.
#[derive(Debug, Clone)]
pub struct H2DynamicLight {
    pub source: Halo2LightSource,
    pub definition: Arc<Halo2LightDefinition>,
    pub position: [f32; 3],
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    pub forward: [f32; 3],
    /// The value its colours and size interpolate by (1 for a scenario
    /// light).
    #[allow(dead_code)]
    pub value: f32,
    pub shine: Halo2LightShine,
    #[allow(dead_code)]
    pub cluster: (BspIndex, u16),
    /// An effect's light (H2-FX-AUDIT): lit on the level's clock by its
    /// effect's events ([`H2LevelEffectLight`]); its `shine` then holds only
    /// the largest radius it reaches, for what it is drawn on.
    pub effect: Option<Arc<H2LevelEffectLight>>,
}

/// A light an effect's `light` part makes on a level object
/// (`effect_generate_part` MCC halo2_mcc_tool `0x7CEB90` → `sub_A861F0`):
/// the object preview's reading of it, attached to its object's node unless
/// the part is `never attached to object` or `offset origin away from
/// geometry (lights)` (`sub_7CF420` passes either as unattached), valued
/// on the level's clock by `H2EffectLight::value` (it comes on with its
/// event, falls off over its `duration` and goes out after; with none it
/// stays), at the object's values at rest.
#[derive(Debug, Clone)]
pub struct H2LevelEffectLight {
    pub(in crate::app::model_preview) point: crate::app::model_preview::h2::lights::H2PointLight,
    /// The object's function values at rest (its `primary scale`).
    pub values: Option<Arc<FunctionValues>>,
    /// The object's rest-pose skinning rows.
    pub rows: Option<Arc<[[f32; 4]]>>,
    /// The object's placement.
    pub transform: [f32; 12],
}

impl H2LevelEffectLight {
    /// What its passes read at the level's clock `time`, or none while it
    /// does not exist (`sub_8ED2A0` through the object preview's `lit`).
    pub fn draw_light(&self, time: f32) -> Option<H2DrawLight> {
        use crate::app::model_preview::next::scene::bounds::transform_point;
        let lit = self.point.lit(self.values.as_deref(), self.rows.as_deref(), time, 0.0)?;
        Some(H2DrawLight { position: transform_point(&self.transform, lit.position), radius: lit.radius, diffuse: lit.color, specular: lit.specular })
    }

    /// What a receiver's passes read at `time`: the light, or one that adds
    /// nothing (black, at its place) while it does not exist.
    pub fn draw_light_or_out(&self, time: f32) -> H2DrawLight {
        use crate::app::model_preview::next::scene::bounds::transform_point;
        self.draw_light(time).unwrap_or_else(|| H2DrawLight {
            position: transform_point(&self.transform, self.point.posed_position(self.rows.as_deref())),
            radius: 1.0,
            diffuse: [0.0; 3],
            specular: [0.0; 3],
        })
    }
}

impl H2DynamicLight {
    /// Its sphere: the position and the shine's radius.
    pub fn sphere(&self) -> BoundingSphere {
        BoundingSphere { center: self.position, radius: self.shine.radius }
    }

    /// What its passes read (`rasterizer_light_begin`).
    pub fn draw_light(&self) -> H2DrawLight {
        H2DrawLight { position: self.position, radius: self.shine.radius, diffuse: self.shine.diffuse, specular: self.shine.specular }
    }

    /// Whether it leaves object `object` unlit (`ignore parent object`:
    /// "don't illuminate or shadow the single object we are attached to").
    pub fn ignores_object(&self, object: usize) -> bool {
        use blam_sim::objects::object_attachments_halo2::light_flags;
        let parent = match self.source {
            Halo2LightSource::Object { object: own, .. } => own == object,
            // An unattached effect light has no parent object.
            Halo2LightSource::Effect { object: own, attached, .. } => attached && own == object,
            Halo2LightSource::Scenario(_) => false,
        };
        parent && self.definition.has(light_flags::IGNORE_PARENT_OBJECT)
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

/// One receiver instance: the light it draws (an index into the level's
/// lights), its placed sphere and its source's fade.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct H2LightReceiver {
    pub instance: u32,
    pub light: usize,
    pub sphere: BoundingSphere,
    pub fade: FadeRange,
}

/// The receivers `view` draws, with their fade: those whose light's sphere
/// (`lights[receiver.light]`) meets the view's frustum and which are in it
/// themselves, faded as the cull fades their source (module doc).
pub fn receivers_in_view(lights: &[BoundingSphere], receivers: &[H2LightReceiver], view: &View) -> Vec<(u32, f32)> {
    let frustum = view.frustum();
    let seen = |sphere: &BoundingSphere| sphere_test(&frustum, sphere) != SphereTest::Outside;
    let lit: Vec<bool> = lights.iter().map(seen).collect();
    receivers
        .iter()
        .filter(|r| lit.get(r.light).copied().unwrap_or(false) && seen(&r.sphere))
        .map(|r| (r.instance, r.fade.alpha(view, &r.sphere)))
        .filter(|(_, alpha)| *alpha > 0.0)
        .collect()
}

/// `render_lights` (step 9): right after the self-illumination stage (step
/// 8), the `h2 light albedo (lights)` stage (layer 14 into the texaccum
/// target) then the `h2 light diffuse` stage, both drawing `visible` (the
/// receivers this view draws, [`receivers_in_view`]) seen from `view`: their
/// light parts, opaque, back to front. The stages name their instances
/// themselves, because the frame's culled set never holds a receiver
/// (module doc). `false` when the frame has no self-illumination stage (no
/// world) or the level has no receiver (`visible` `None`).
pub fn light_stage_at(frame: &mut FrameDesc, view: View, visible: Option<Vec<(u32, f32)>>) -> bool {
    let Some(at) = frame.stages.iter().position(|stage| stage.name == "h2 self-illumination") else { return false };
    let Some(instances) = visible else { return false };
    let own = Some(Arc::new(StageView { view, visible: Some(VisibleSet { instances, objects: Vec::new() }), viewport: None }));
    frame.stages.insert(at + 1, StageDesc {
        name: LIGHT_ALBEDO_STAGE,
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![TEXACCUM_TARGET], depth: Some(TargetRef::Depth), inputs: Vec::new() },
        select: Select { tags: LIGHT_RECEIVER, pass: PassFilter::Opaque },
        entry: LIGHT_ALBEDO,
        order: DrawOrder::BackToFront,
        view: own.clone(),
        ..StageDesc::default()
    });
    frame.stages.insert(at + 2, StageDesc {
        name: LIGHT_STAGE,
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![TargetRef::Ldr], depth: Some(TargetRef::Depth), inputs: Vec::new() },
        select: Select { tags: LIGHT_RECEIVER, pass: PassFilter::Opaque },
        entry: LIGHT_DIFFUSE,
        order: DrawOrder::BackToFront,
        view: own,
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

    /// The albedo stage goes right after self-illumination, into the
    /// texaccum target, and the diffuse stage right after it, both naming
    /// the receivers they were given; the control: with no receiver nothing
    /// is staged.
    #[test]
    fn the_light_stage_follows_self_illumination() {
        use super::super::level_frame::{H2LevelOptions, h2_level_frame, z_target_stage};
        let view = crate::app::model_preview::next::camera::FreeCamera::default().view([64, 64]);
        let options = H2LevelOptions { world: true, ..H2LevelOptions::default() };
        let mut frame = h2_level_frame(&view, 0, [0.0; 3], options, z_target_stage(0.01, 1024.0, 0.01));
        let selfillum = frame.stages.iter().position(|s| s.name == "h2 self-illumination").expect("self-illumination");
        assert!(light_stage_at(&mut frame, view, Some(vec![(7, 1.0)])));
        let albedo = &frame.stages[selfillum + 1];
        assert_eq!((albedo.name, albedo.entry, albedo.targets.color.as_slice()), (LIGHT_ALBEDO_STAGE, LIGHT_ALBEDO, &[TEXACCUM_TARGET][..]));
        let named = albedo.view.as_ref().and_then(|v| v.visible.as_ref()).map(|v| v.instances.clone());
        assert_eq!(named, Some(vec![(7, 1.0)]));
        let stage = &frame.stages[selfillum + 2];
        assert_eq!(stage.name, LIGHT_STAGE);
        assert_eq!(stage.select.tags, LIGHT_RECEIVER);
        let named = stage.view.as_ref().and_then(|v| v.visible.as_ref()).map(|v| v.instances.clone());
        assert_eq!(named, Some(vec![(7, 1.0)]), "the stage names its receivers (the cull never keeps one)");
        let mut empty = h2_level_frame(&view, 0, [0.0; 3], options, z_target_stage(0.01, 1024.0, 0.01));
        assert!(!light_stage_at(&mut empty, view, None));
        assert!(!empty.stages.iter().any(|s| s.name == LIGHT_STAGE || s.name == LIGHT_ALBEDO_STAGE));
    }

    /// A receiver in view of a light in view is drawn; the controls: one
    /// behind the camera, and one in view whose light is behind it, are not.
    #[test]
    fn receivers_in_view_need_their_light_in_view() {
        // The default free camera looks along +x.
        let view = crate::app::model_preview::next::camera::FreeCamera::default().view([64, 64]);
        let at = |x: f32| BoundingSphere { center: [x, 0.0, 0.0], radius: 1.0 };
        let lights = [at(10.0), at(-10.0)];
        let receiver = |instance, light, x| H2LightReceiver { instance, light, sphere: at(x), fade: FadeRange::default() };
        let receivers = [receiver(1, 0, 10.0), receiver(2, 0, -10.0), receiver(3, 1, 10.0)];
        assert_eq!(receivers_in_view(&lights, &receivers, &view), vec![(1, 1.0)]);
    }
}
