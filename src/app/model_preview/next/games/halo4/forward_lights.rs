//! Halo 4's forward spot lights on the wgpu renderer: the Dynamic `stli`
//! spots stage 13 does not draw screen-space, re-drawn over what they reach
//! with each material's own `midnight_spotlight` technique, added into the
//! light (W1c).
//!
//! # Which lights draw forward (`MidnightLightParfait::RenderIndex` X `0x83ADE708`)
//!
//! Types 0 (point) and 3 (area) take `RenderPointLight` (screen space);
//! type 1 (spot) takes `RenderSpotlight` (X `0x83ADEC20`), which draws the
//! screen-space pass (`RenderSSLightInternal`) when the light is
//! `Screenspace Light` (+93) or its lighting mode (+72, the definition's
//! `Lighting Mode`) is not 1 (`Artistic`, `midnight_lighting_mode_definition`'s
//! second option), and otherwise the forward pass `RenderSpotlightInternal`
//! (X `0x83AE0488`): [`draws_forward`]. Of the kit's `stli` Dynamic
//! instances (every `levels/**` lighting info, each instance through its
//! `Light Definition Index`), one is such a spot: `ca_rattler` instance 783
//! (notes-f-h4.md; the 287 of notes-w1c.md were not the Dynamic
//! instances' own definitions: `ca_redoubt`'s Dynamic spots are all
//! `Screenspace Light`). H4-A's `screen_space` (`Point` or `Screenspace
//! Light`) agrees on every one, since no kit spot is physically correct.
//!
//! # The pass (`RenderSpotlightInternal`)
//!
//! `setup_targets_dynamic_light`, z mode 5 (tested, not written), stencil
//! off, colour writes RGB, the blend `SetBlendReturnColor` picks (added for a
//! light of positive colour); `c_structure_renderer::render_lights(5, ..)`
//! and, unless the definition says `Ignore Dynamic Objects` (+94),
//! `c_object_renderer::render_lights(5, ..)`: pass 5, the materials'
//! `midnight_spotlight` technique (`entrypoints\dynamic_lighting.fxh`), whose
//! pixel stage reads the G-buffer at its own pixel (`SampleDeferredBuffers`)
//! and adds one spot (`add_spotlight_to_light_data`), then the exposure. The
//! spot's clip planes (`SetupClipPlanes`) bound the draw to its frustum; the
//! shader's falloff is zero outside it (distance past the end, angle past the
//! cone), so drawing every reached part unclipped gives the same picture.
//!
//! `ps_dynamic_lights[5]` (`SetLightPixelShaderConstants` X `0x83AE0C80` →
//! `…Internal` X `0x83AE0E00`, read on the 360 build; the registers by the
//! shader's `LIGHT_DATA` macros): `[0]` the position; `[1]` −forward and the
//! specular contribution; `[2]` the colour and the diffuse contribution / π;
//! `[3]` cos(outer / 2), 1 / (cos(inner / 2) − cos(outer / 2)) (`FLT_MAX`
//! when that is ≤ 1e-4) and the angle falloff power (+112, 2.0 from
//! `MidnightLightFromDefinition` X `0x83AE3488`); `[4]` end², the
//! attenuation end and, for an artistic light, 1 / max(end − start, ε)
//! (ε `[inferred]` 1e-4, the GL preview's). The inner angle is clamped to the
//! outer and the start to the end (`MidnightLightFromDefinition`). No shadow
//! map: `ps_dynamic_light_shadowing` is 0 `[deviation, named]`.
//! `ApplyThrottles` fades the colour by the camera distance (the
//! definition's camera fade, at a throttle of 1), per view.
//!
//! A spot naming a gobo (`RenderSpotlight`'s forward branch, X
//! `0x83ADEC20`) binds image 0 (the frame is 0 on this branch) at sampler 11
//! (`ps_dynamic_light_texture`, `setup_gobo_sampler` X `0x83AE3158`: the
//! screen-space lights' tile rule), sets `ps_dynamic_light_gobo`, and passes
//! `BuildGoboRotationMatrix`'s three rows (the screen-space rows,
//! [`super::lights::gobo_rows`]) as `ps_dynamic_light_gobo_rotation`
//! (`SetLightPixelShaderConstantsInternal` c23–c25, a `float4x3` packed by
//! column: register `j` is column `j`), which `add_spotlight_to_light_data`
//! reads as `mul(float4(light→pixel, 1), rotation)`, sampled at `.yx / .z`.
//! A gobo whose bitmap does not load is none.
//!
//! # How a draw knows its light
//!
//! Each reached scene instance is placed again once per spot
//! ([`h4_forward_layer`]): the same mesh, transform, cluster and lighting,
//! its tags kept (the executor takes the vertex kind from them) plus
//! [`FORWARD_SELECT`] and [`DrawableTags::SHADOW_VOLUME`] (a rig bit: never
//! culled into the frame's set, never picked), its pick the spot
//! ([`FORWARD_PICK_KIND`]). [`H4ForwardGlobals`] answers the spot's
//! constants for such a draw and hands every other name, and every other
//! draw, to the level's globals.

use std::sync::Arc;

use blam_sim::structures::structure_lighting_info_halo4::{Halo4DynamicLight, Halo4GoboTile, Halo4LightType};

use super::materials::{H4LevelGlobals, SPOTLIGHT};
use blam_sim::render_methods::render_method_types::Gen3Value;
use blam_sim::render::render_view::View;
use blam_sim::math::bounds::BoundingSphere;
use blam_sim::math::bounds::SphereTest;
use blam_sim::math::bounds::sphere_test;
use blam_render::render::render_picking::Picked;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render::render_instance::DrawableTags;
use blam_render::render::render_instance::Instance;
use blam_render::render::render_instance::PickId;
use blam_render::render::render_scene::Scene;
use blam_render::render_methods::render_method_submit::VertexKind;
use blam_render::render::render_visibility::VisibleSet;
use blam_render::render::render_stages::TargetRef;
use blam_render::render::PassFilter;
use blam_render::render::Select;
use blam_render::render::StageDesc;
use blam_render::render::StageKind;
use blam_render::render::StageView;
use blam_render::render::TargetSet;

/// The duplicates' own bit: only the forward stage selects it.
pub const FORWARD_SELECT: DrawableTags = DrawableTags::H4_FORWARD_LIGHT;

/// The duplicates' tags beyond their original's.
pub const FORWARD_TAGS: DrawableTags = FORWARD_SELECT.union(DrawableTags::SHADOW_VOLUME);

/// The pick kind a duplicate carries, its index the spot's. A kind is four
/// bits (`PickId::new` takes 1..=15): the old 19 kept only its low bits and
/// decoded as kind 3, so no duplicate found its spot. Free in a Halo 4
/// scene (1 instance, 2 object, 4 decal, 9 water, 11 shadow boxes, 13 cones,
/// 14 sky, 15 decorators).
pub const FORWARD_PICK_KIND: u8 = 12;
const _: () = assert!(FORWARD_PICK_KIND != 0 && FORWARD_PICK_KIND < 16);

/// The angle falloff power (`MidnightLightFromDefinition` +112).
pub const ANGLE_FALLOFF_POWER: f32 = 2.0;

/// The smallest ramp a distance or cone falloff divides by `[inferred]`.
const SMALLEST: f32 = 1e-4;

/// Whether a Dynamic light draws forward (module doc): a spot, not
/// screen-space, artistic.
pub fn draws_forward(light: &Halo4DynamicLight) -> bool {
    light.light_type == Halo4LightType::Spot && !light.definition.screenspace && light.definition.artistic
}

/// One forward spot as its pass reads it.
#[derive(Debug, Clone, PartialEq)]
pub struct H4ForwardSpot {
    pub position: [f32; 3],
    /// Unit, the way the spot points.
    pub forward: [f32; 3],
    /// Colour × intensity.
    pub colour: [f32; 3],
    pub start: f32,
    pub end: f32,
    /// Whole cone angles, radians; the inner no wider than the outer.
    pub inner: f32,
    pub outer: f32,
    pub specular: f32,
    pub diffuse: f32,
    /// The camera fade's start and end (`ApplyThrottles`).
    pub camera_fade: (f32, f32),
    pub ignore_objects: bool,
    /// The stli instance, for notes.
    pub instance: u32,
    /// The gobo it projects (the compose clears it when the bitmap does not
    /// load).
    pub gobo: Option<H4ForwardGobo>,
}

/// A forward spot's gobo: its bitmap, tile behaviour and rows.
#[derive(Debug, Clone, PartialEq)]
pub struct H4ForwardGobo {
    pub path: String,
    pub tile: Halo4GoboTile,
    pub rows: [[f32; 4]; 3],
}

impl H4ForwardGobo {
    /// `ps_dynamic_light_gobo_rotation` as the block's `float4x3` holds it:
    /// its four HLSL rows, row `i` = `(rows[0][i], rows[1][i], rows[2][i])`
    /// (the registers are its columns).
    pub fn rotation(&self) -> Vec<[f32; 4]> {
        (0..4).map(|i| [self.rows[0][i], self.rows[1][i], self.rows[2][i], 0.0]).collect()
    }
}

impl H4ForwardSpot {
    /// The spot of `light`, or `None` when it does not draw forward, adds no
    /// light (too dark, `light_color_too_dark`), or takes light away
    /// (`SetBlendReturnColor`'s subtract, not drawn here: no kit forward
    /// spot is negative).
    pub fn of(light: &Halo4DynamicLight) -> Option<Self> {
        if !draws_forward(light) || light.colour.iter().map(|c| c.abs()).sum::<f32>() <= SMALLEST || light.colour.iter().any(|c| *c < 0.0) {
            return None;
        }
        let d = &light.definition;
        let end = d.attenuation_end;
        let outer = d.outer_cone.to_radians();
        if end <= SMALLEST || outer <= SMALLEST {
            return None;
        }
        Some(Self {
            position: light.position,
            forward: light.forward,
            colour: light.colour,
            start: d.attenuation_start.min(end),
            end,
            inner: d.inner_cone.to_radians().min(outer),
            outer,
            specular: if d.specular { 1.0 } else { 0.0 },
            diffuse: if d.diffuse { 1.0 } else { 0.0 },
            camera_fade: d.camera_fade,
            ignore_objects: d.ignore_dynamic_objects,
            instance: light.instance,
            gobo: d.gobo.as_ref().map(|gobo| H4ForwardGobo { path: gobo.path.clone(), tile: d.gobo_placement.tile, rows: super::lights::gobo_rows(light) }),
        })
    }

    /// The light's reach: its position and attenuation end.
    pub fn sphere(&self) -> BoundingSphere {
        BoundingSphere { center: self.position, radius: self.end }
    }

    /// `ApplyThrottles`' camera fade from `eye`: 1 inside the start, 0 at
    /// or past a non-zero end, linear between.
    pub fn camera_fade(&self, eye: [f32; 3]) -> f32 {
        let (start, end) = self.camera_fade;
        let distance = (0..3).map(|k| (self.position[k] - eye[k]).powi(2)).sum::<f32>().sqrt();
        if end != 0.0 && distance >= end {
            return 0.0;
        }
        if distance > start && end > start { 1.0 - (distance - start) / (end - start) } else { 1.0 }
    }

    /// `ps_dynamic_lights[5]` (module doc), the colour scaled by `fade`.
    pub fn registers(&self, fade: f32) -> [[f32; 4]; 5] {
        let [x, y, z] = self.position;
        let [fx, fy, fz] = self.forward;
        let [r, g, b] = self.colour.map(|c| c * fade);
        let cutoff = (self.outer * 0.5).cos();
        let spread = (self.inner * 0.5).cos() - cutoff;
        let angle_ratio = if spread <= SMALLEST { f32::MAX } else { 1.0 / spread };
        let far_ratio = 1.0 / (self.end - self.start).max(SMALLEST);
        [
            [x, y, z, 0.0],
            [-fx, -fy, -fz, self.specular],
            [r, g, b, self.diffuse / std::f32::consts::PI],
            [cutoff, angle_ratio, ANGLE_FALLOFF_POWER, 0.0],
            [self.end * self.end, self.end, far_ratio, 0.0],
        ]
    }

    /// Whether a sphere can take this spot's light: it meets the reach and
    /// the cone widened by the sphere's angular size.
    pub fn reaches(&self, sphere: &BoundingSphere) -> bool {
        let d: [f32; 3] = std::array::from_fn(|k| sphere.center[k] - self.position[k]);
        let distance = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        if distance > self.end + sphere.radius {
            return false;
        }
        if distance <= sphere.radius {
            return true;
        }
        let along = (d[0] * self.forward[0] + d[1] * self.forward[1] + d[2] * self.forward[2]) / distance;
        let widened = (self.outer * 0.5 + (sphere.radius / distance).clamp(-1.0, 1.0).asin()).min(std::f32::consts::PI);
        along >= widened.cos()
    }
}

/// The level's forward spots and the instances each re-draws.
#[derive(Debug, Clone, Default)]
pub struct H4ForwardLights {
    pub spots: Arc<[H4ForwardSpot]>,
    /// Per spot, its duplicates' scene indices.
    pub reached: Vec<Vec<u32>>,
}

impl H4ForwardLights {
    /// Duplicates placed, over every spot.
    pub fn duplicates(&self) -> usize {
        self.reached.iter().map(Vec::len).sum()
    }

    /// `view`'s forward stage: the duplicates of every spot whose reach is
    /// in view and whose camera fade lets light through; `None` when no
    /// spot shows.
    pub fn stage(&self, view: View) -> Option<StageDesc> {
        let frustum = view.frustum();
        let mut instances = Vec::new();
        for (spot, reached) in self.spots.iter().zip(&self.reached) {
            if reached.is_empty() || spot.camera_fade(view.position) <= 0.0 || sphere_test(&frustum, &spot.sphere()) == SphereTest::Outside {
                continue;
            }
            instances.extend(reached.iter().map(|&i| (i, 1.0)));
        }
        (!instances.is_empty()).then(|| forward_stage(view, instances))
    }
}

/// The forward stage from `view` over `instances`: the duplicates' opaque
/// parts on [`SPOTLIGHT`], into the light, depth tested read-only.
pub fn forward_stage(view: View, instances: Vec<(u32, f32)>) -> StageDesc {
    StageDesc {
        name: "forward lights",
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![TargetRef::Hdr], depth: Some(TargetRef::Depth), inputs: Vec::new() },
        select: Select { tags: FORWARD_SELECT, pass: PassFilter::Opaque },
        entry: SPOTLIGHT,
        depth_read_only: true,
        view: Some(Arc::new(StageView { view, visible: Some(VisibleSet { instances, objects: Vec::new() }), viewport: None })),
        ..StageDesc::default()
    }
}

/// The spots among `lights` that draw forward, with what was left out and
/// why (one note per light).
pub fn h4_forward_spots<'a>(lights: impl IntoIterator<Item = &'a Halo4DynamicLight>, notes: &mut Vec<String>) -> Vec<H4ForwardSpot> {
    let mut spots = Vec::new();
    for light in lights {
        if !draws_forward(light) {
            continue;
        }
        match H4ForwardSpot::of(light) {
            Some(spot) => spots.push(spot),
            None => notes.push(format!("forward spot {} left out: no light, no reach, or negative", light.instance)),
        }
    }
    spots
}

/// What a scene instance is to the forward pass: a candidate when it is
/// structure, instanced geometry or (unless the spot ignores them) an
/// object, with an opaque part whose material has the spotlight pass.
fn candidate(scene: &Scene, instance: &Instance) -> bool {
    if instance.tags.intersects(DrawableTags::RIG.union(DrawableTags::SKY).union(FORWARD_SELECT)) {
        return false;
    }
    if !instance.tags.intersects(DrawableTags::STRUCTURE.union(DrawableTags::INSTANCE).union(DrawableTags::OBJECT)) {
        return false;
    }
    let Some(mesh) = scene.meshes.get(instance.mesh.0 as usize) else { return false };
    mesh.desc.parts.iter().any(|part| {
        part.kind == blam_render::render::render_mesh::PartKind::Opaque
            && scene.materials.get(part.material.0 as usize).is_some_and(|m| m.passes.pass(SPOTLIGHT, VertexKind::World).is_some())
    })
}

/// Every instance of `scene` each spot reaches, placed again for it (module
/// doc). The duplicates are appended; the caller names them.
pub fn h4_forward_layer(scene: &mut Scene, spots: &[H4ForwardSpot]) -> H4ForwardLights {
    let candidates: Vec<(u32, BoundingSphere)> = scene
        .instances
        .iter()
        .enumerate()
        .filter(|(_, instance)| candidate(scene, instance))
        .filter_map(|(i, instance)| {
            let mesh = scene.meshes.get(instance.mesh.0 as usize)?;
            Some((i as u32, mesh.desc.bounds.transformed(&instance.transform).sphere()))
        })
        .collect();
    let mut reached = Vec::with_capacity(spots.len());
    for (k, spot) in spots.iter().enumerate() {
        let mut mine = Vec::new();
        for (index, sphere) in &candidates {
            let original = scene.instances[*index as usize].clone();
            if spot.ignore_objects && original.tags.intersects(DrawableTags::OBJECT) {
                continue;
            }
            if !spot.reaches(sphere) {
                continue;
            }
            mine.push(scene.instances.len() as u32);
            scene.instances.push(Instance { tags: original.tags.union(FORWARD_TAGS), pick: PickId::new(FORWARD_PICK_KIND, k as u32), ..original });
        }
        reached.push(mine);
    }
    H4ForwardLights { spots: Arc::from(spots), reached }
}

/// The spot a draw's instance stands for, if it is a duplicate.
pub fn spot_of(instance: Option<&Instance>) -> Option<usize> {
    let instance = instance?;
    if !instance.tags.intersects(FORWARD_SELECT) {
        return None;
    }
    match instance.pick.decode() {
        Picked::Other(kind, index) if kind == FORWARD_PICK_KIND => Some(index as usize),
        _ => None,
    }
}

/// A level's globals with the forward spots' constants for their duplicates
/// (module doc).
pub struct H4ForwardGlobals {
    pub inner: Arc<dyn H4LevelGlobals>,
    pub spots: Arc<[H4ForwardSpot]>,
    /// Per spot, its gobo's texture (`ps_dynamic_light_texture`).
    pub gobos: Arc<[Option<MaterialTexture>]>,
}

impl H4ForwardGlobals {
    /// `inner` wrapped when the level has spots, else `inner` itself.
    #[cfg(test)]
    pub fn wrap(inner: Arc<dyn H4LevelGlobals>, spots: &Arc<[H4ForwardSpot]>) -> Arc<dyn H4LevelGlobals> {
        Self::wrap_with_gobos(inner, spots, &Arc::from(Vec::new()))
    }

    /// [`Self::wrap`] with each spot's gobo texture ([`forward_gobo_textures`]).
    pub fn wrap_with_gobos(inner: Arc<dyn H4LevelGlobals>, spots: &Arc<[H4ForwardSpot]>, gobos: &Arc<[Option<MaterialTexture>]>) -> Arc<dyn H4LevelGlobals> {
        if spots.is_empty() { inner } else { Arc::new(Self { inner, spots: Arc::clone(spots), gobos: Arc::clone(gobos) }) }
    }
}

/// The sampler `setup_gobo_sampler` (X `0x83AE3158`) gives a gobo:
/// `Tile Behavior` Clamp → clamp, Repeat → wrap, Mirror → mirror; filter
/// trilinear.
pub fn gobo_sampler(tile: Halo4GoboTile) -> blam_render::rasterizer::SamplerState {
    let address = match tile {
        Halo4GoboTile::Clamp => wgpu::AddressMode::ClampToEdge,
        Halo4GoboTile::Repeat => wgpu::AddressMode::Repeat,
        Halo4GoboTile::Mirror => wgpu::AddressMode::MirrorRepeat,
    };
    blam_render::rasterizer::SamplerState { address: [address; 3], filter: blam_render::rasterizer::Filter::Trilinear, anisotropy: 1, border: None, lod: [None; 2] }
}

/// The spots with each gobo whose bitmap does not load (`exists` false)
/// cleared, and each remaining gobo's texture (image 0), by spot.
pub fn forward_gobo_textures(
    spots: &[H4ForwardSpot],
    source: &crate::core::source::TagSource,
    exists: impl Fn(&str) -> bool,
) -> (Vec<H4ForwardSpot>, Vec<Option<MaterialTexture>>) {
    use super::level_frame::H4Bitmap;
    use crate::app::model_preview::next::games::halo3::level_frame::BitmapSource;
    let mut kept = spots.to_vec();
    let mut textures = Vec::with_capacity(spots.len());
    for spot in &mut kept {
        if spot.gobo.as_ref().is_some_and(|gobo| !exists(gobo.path.as_str())) {
            spot.gobo = None;
        }
        textures.push(spot.gobo.as_ref().map(|gobo| {
            let bitmap = BitmapSource { source: source.clone(), path: gobo.path.clone(), image: 0, kind: blam_shade::interface::TextureKind::D2 };
            H4Bitmap(bitmap).texture(gobo_sampler(gobo.tile))
        }));
    }
    (kept, textures)
}

/// A spot's own names (module doc); `None` for any other.
pub fn spot_value(spot: &H4ForwardSpot, name: &str, eye: [f32; 3]) -> Option<Gen3Value> {
    match name {
        "ps_dynamic_lights" => Some(Gen3Value::FloatArray(spot.registers(spot.camera_fade(eye)).to_vec())),
        "ps_dynamic_light_shadowing" => Some(Gen3Value::Integer(0)),
        "ps_dynamic_light_gobo" => Some(Gen3Value::Integer(i32::from(spot.gobo.is_some()))),
        "ps_dynamic_light_gobo_rotation" => spot.gobo.as_ref().map(|gobo| Gen3Value::FloatArray(gobo.rotation())),
        _ => None,
    }
}

impl H4LevelGlobals for H4ForwardGlobals {
    fn global(&self, name: &str, view: &View, instance: Option<&Instance>) -> Option<Gen3Value> {
        if let Some(spot) = spot_of(instance).and_then(|k| self.spots.get(k))
            && let Some(value) = spot_value(spot, name, view.position)
        {
            return Some(value);
        }
        self.inner.global(name, view, instance)
    }

    fn texture(&self, name: &str, instance: Option<&Instance>) -> Option<MaterialTexture> {
        if name == "ps_dynamic_light_texture"
            && let Some(texture) = spot_of(instance).and_then(|k| self.gobos.get(k)).and_then(Option::as_ref)
        {
            return Some(texture.clone());
        }
        self.inner.texture(name, instance)
    }

    fn object_change_colors(&self, instance: Option<&Instance>) -> Option<([[f32; 3]; 4], u8)> {
        self.inner.object_change_colors(instance)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::structures::structure_lighting_info_halo4::Halo4LightDefinition;

    fn light(light_type: Halo4LightType, screenspace: bool, artistic: bool) -> Halo4DynamicLight {
        Halo4DynamicLight {
            bsp: 0,
            instance: 3,
            position: [1.0, 2.0, 3.0],
            forward: [0.0, 0.0, -1.0],
            up: [1.0, 0.0, 0.0],
            light_type,
            definition: Halo4LightDefinition {
                light_type,
                screenspace,
                artistic,
                attenuation_start: 2.0,
                attenuation_end: 10.0,
                inner_cone: 30.0,
                outer_cone: 60.0,
                specular: true,
                diffuse: true,
                ..Halo4LightDefinition::default()
            },
            colour: [2.0, 1.0, 0.5],
            screen_space: light_type == Halo4LightType::Point || screenspace,
        }
    }

    /// `RenderSpotlight`'s branch: an artistic spot that is not screen-space
    /// draws forward; the controls (a point light, a screen-space spot, a
    /// physically correct spot) do not.
    #[test]
    fn only_artistic_non_screen_spots_draw_forward() {
        assert!(draws_forward(&light(Halo4LightType::Spot, false, true)));
        assert!(!draws_forward(&light(Halo4LightType::Point, false, true)));
        assert!(!draws_forward(&light(Halo4LightType::Spot, true, true)));
        assert!(!draws_forward(&light(Halo4LightType::Spot, false, false)), "physically correct spots take the screen-space pass");
    }

    /// The five registers: position, −forward with the specular, colour
    /// with diffuse / π, the cone terms, the reach. The control: a closed
    /// cone (inner = outer) divides by nothing and takes `FLT_MAX`.
    #[test]
    fn the_registers_follow_set_light_pixel_shader_constants() {
        let spot = H4ForwardSpot::of(&light(Halo4LightType::Spot, false, true)).expect("a forward spot");
        let r = spot.registers(1.0);
        assert_eq!(r[0], [1.0, 2.0, 3.0, 0.0]);
        assert_eq!(r[1], [0.0, 0.0, 1.0, 1.0]);
        assert_eq!(&r[2][..3], &[2.0, 1.0, 0.5]);
        assert!((r[2][3] - 1.0 / std::f32::consts::PI).abs() < 1e-6);
        let cutoff = 30f32.to_radians().cos();
        assert!((r[3][0] - cutoff).abs() < 1e-6);
        assert!((r[3][1] - 1.0 / (15f32.to_radians().cos() - cutoff)).abs() < 1e-3);
        assert_eq!(r[3][2], ANGLE_FALLOFF_POWER);
        assert_eq!(r[4], [100.0, 10.0, 1.0 / 8.0, 0.0]);
        let closed = H4ForwardSpot { inner: spot.outer, ..spot.clone() };
        assert_eq!(closed.registers(1.0)[3][1], f32::MAX);
        assert_eq!(spot.registers(0.5)[2][0], 1.0, "the camera fade scales the colour");
    }

    /// A sphere under the cone and inside the reach is lit; the controls,
    /// one behind the spot and one past its end, are not.
    #[test]
    fn the_reach_is_the_cone_and_the_end() {
        let spot = H4ForwardSpot::of(&light(Halo4LightType::Spot, false, true)).expect("a forward spot");
        let at = |center: [f32; 3], radius| BoundingSphere { center, radius };
        assert!(spot.reaches(&at([1.0, 2.0, -3.0], 0.5)), "below the spot, in the cone");
        assert!(!spot.reaches(&at([1.0, 2.0, 9.0], 0.5)), "behind it");
        assert!(!spot.reaches(&at([1.0, 2.0, -20.0], 0.5)), "past its end");
        assert!(spot.reaches(&at([1.0, 2.0, 3.0], 0.1)), "around the light itself");
    }

    /// The camera fade: whole inside the start, half way at the middle, none
    /// at the end; a zero end never fades (the control).
    #[test]
    fn the_camera_fade_follows_apply_throttles() {
        let spot = H4ForwardSpot { camera_fade: (10.0, 20.0), ..H4ForwardSpot::of(&light(Halo4LightType::Spot, false, true)).expect("a spot") };
        let eye = |d: f32| [1.0 + d, 2.0, 3.0];
        assert_eq!(spot.camera_fade(eye(5.0)), 1.0);
        assert!((spot.camera_fade(eye(15.0)) - 0.5).abs() < 1e-6);
        assert_eq!(spot.camera_fade(eye(20.0)), 0.0);
        let never = H4ForwardSpot { camera_fade: (0.0, 0.0), ..spot };
        assert_eq!(never.camera_fade(eye(500.0)), 1.0);
    }

    /// A spot naming a gobo sets `ps_dynamic_light_gobo` and hands its rows
    /// to the `float4x3` by column (HLSL row `i` holds element `i` of each
    /// row); one whose bitmap does not load is cleared (the control), and
    /// so reads no gobo.
    #[test]
    fn a_forward_gobo_sets_its_bit_and_rotation() {
        let mut lit = light(Halo4LightType::Spot, false, true);
        lit.definition.gobo = Some(blam_sim::tag_files::TagRef { group: "bitmap".into(), path: "levels\\g".into() });
        let spot = H4ForwardSpot::of(&lit).expect("a spot");
        let gobo = spot.gobo.clone().expect("the gobo is read");
        assert_eq!(gobo.rows, super::super::lights::gobo_rows(&lit));
        let rotation = gobo.rotation();
        assert_eq!(rotation.len(), 4);
        assert_eq!(rotation[3], [gobo.rows[0][3], gobo.rows[1][3], gobo.rows[2][3], 0.0]);
        assert_eq!(rotation[0][2], gobo.rows[2][0]);
        assert_eq!(spot_value(&spot, "ps_dynamic_light_gobo", [0.0; 3]), Some(Gen3Value::Integer(1)));
        assert!(matches!(spot_value(&spot, "ps_dynamic_light_gobo_rotation", [0.0; 3]), Some(Gen3Value::FloatArray(rows)) if rows.len() == 4));
        let source = crate::core::source::TagSource::SingleFile { path: std::path::PathBuf::from("/nowhere") };
        let (kept, textures) = forward_gobo_textures(std::slice::from_ref(&spot), &source, |_| false);
        assert!(kept[0].gobo.is_none() && textures[0].is_none());
        assert_eq!(spot_value(&kept[0], "ps_dynamic_light_gobo", [0.0; 3]), Some(Gen3Value::Integer(0)));
        assert_eq!(spot_value(&kept[0], "ps_dynamic_light_gobo_rotation", [0.0; 3]), None);
        let (kept, textures) = forward_gobo_textures(std::slice::from_ref(&spot), &source, |_| true);
        assert!(kept[0].gobo.is_some() && textures[0].is_some());
    }

    /// A duplicate answers its spot's constants; the original instance (the
    /// control) is handed to the level's globals.
    #[test]
    fn a_duplicate_reads_its_spot() {
        struct Level;
        impl H4LevelGlobals for Level {
            fn global(&self, name: &str, _: &View, _: Option<&Instance>) -> Option<Gen3Value> {
                (name == "ps_dynamic_lights").then_some(Gen3Value::Integer(7))
            }
        }
        let spot = H4ForwardSpot::of(&light(Halo4LightType::Spot, false, true)).expect("a spot");
        let spots: Arc<[H4ForwardSpot]> = Arc::from(vec![spot.clone(), spot]);
        let globals = H4ForwardGlobals::wrap(Arc::new(Level), &spots);
        let original = Instance {
            mesh: blam_render::render::render_mesh::MeshId(0),
            transform: blam_sim::math::bounds::IDENTITY_TRANSFORM,
            lighting: blam_render::render::render_instance::InstanceLighting::None,
            cubemap: None,
            fade: Default::default(),
            cluster: None,
            tags: DrawableTags::INSTANCE,
            pick: PickId(4),
        };
        let duplicate = Instance { tags: original.tags.union(FORWARD_TAGS), pick: PickId::new(FORWARD_PICK_KIND, 1), ..original };
        let view = View::default();
        assert!(matches!(globals.global("ps_dynamic_lights", &view, Some(&duplicate)), Some(Gen3Value::FloatArray(rows)) if rows.len() == 5));
        assert_eq!(globals.global("ps_dynamic_light_shadowing", &view, Some(&duplicate)), Some(Gen3Value::Integer(0)));
        assert_eq!(globals.global("ps_dynamic_light_gobo", &view, Some(&duplicate)), Some(Gen3Value::Integer(0)), "no gobo named");
        assert_eq!(globals.global("ps_dynamic_lights", &view, Some(&original)), Some(Gen3Value::Integer(7)), "the original reads the level's");
        assert_eq!(spot_of(Some(&duplicate)), Some(1));
        assert_eq!(spot_of(Some(&original)), None);
        assert!(FORWARD_TAGS.intersects(DrawableTags::RIG), "duplicates are never culled into the frame's set");
        assert_eq!(DrawableTags::NAMED.iter().filter(|t| t.intersects(FORWARD_SELECT)).count(), 1, "the forward bit is its own");
    }
}
