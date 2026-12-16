//! Halo 2's object frame on the wgpu renderer (H2-B): the GL preview's dx9
//! drawing of an object (`dx9::pipeline::draw_dx9_passes` with Halo 2's
//! hooks) as a [`FrameDesc`], and the object preview's model built into a
//! [`Scene`] of [`H2PassMaterial`]s, so the GL preview is its pixel oracle
//! (as B-5's Halo 3 and R-B's Reach object frames).
//!
//! The stages, in `draw_dx9_passes`' order, all on the scene's depth:
//!
//! 1. **clear**: the LDR target to the background (alpha 1, `begin_scene`)
//!    and depth.
//! 2. **frame copy** (`copy_dx9_frame`, `sub_6BD480`): what lies behind the
//!    model, before any of it draws, into [`FRAME_COPY_TARGET`].
//! 3. **texaccum**, **light albedo** (`fill_dx9_texaccum`): into
//!    [`TEXACCUM_TARGET`], cleared to opaque black, its colour only.
//! 4. the lightmap layer (`Lightmap` with the default lights, else the
//!    object path's `ObjectLightmap`), PRT when on; without the default
//!    lights and with Self Shadow, the self shadow (below); environment,
//!    self-illumination, overlay; with the default lights each light's
//!    diffuse and specular (light 0 outside the self shadow when it is on);
//!    then the object's own sphere lights (`render_lights`, the GL preview's
//!    `draw_h2_point_lights`), each light's diffuse layer then its
//!    specular, as many times as `overbrighten` says; then its gel lights
//!    (`draw_h2_gel_lights`); then the hologram layer.
//! 5. **transparent**: far to near by the GL preview's sort points
//!    (`draw_order`).
//! 6. **shields** (`sub_6C18F0`'s shield shaders, the GL preview's
//!    `H2Game::shields`): the model's `shield damaged shader` while
//!    `current_shield_damage` is above nothing, then its `overshield shader`
//!    while `object_overshield_amount` is, each over every material of the
//!    object (`share_object_layers`), far to near as the transparents.
//! 6. **sprites** (SW-SP, `draw_dx9_sprites` with `H2Game`'s hooks, before
//!    the bloom): the object's light volumes, liquids, contrails and lens
//!    flares, in that order, the depth read for the flares' occlusion
//!    ([`object_sprites`](super::object_sprites)).
//! 7. **bloom** (`draw_h2_bloom`, with Bloom on and the kit's DXBC library):
//!    alpha cleared to 0, the bloom layer (`selfibloomination`) and, while
//!    its control is up, the hologram bloom layer, far to near; then the
//!    game's bloom chain ([`object_screen`](super::object_screen)).
//!
//! With Active Camo on and some material ready for it (`dx9_camo_on`), the
//! camo layer (render layer 13, `ActiveCamo`, reading the frame copy)
//! replaces steps 3 and 4: the frame copies what is behind the model, draws
//! the camo passes, then the transparents and shields, every pass the camo
//! hides (`hidden_by_camo`) left out; a material then replaces the slots
//! when its transparent or camo passes are ready.
//!
//! **Self shadow** (SW-H2b, `draw_dx9_shadow` with `ShadowStyle::dx9`): the
//! casters' depth from the light (`ShadowCaster`, the GL preview's
//! orthographic box around the model, `shadow_matrix`) into
//! [`SHADOW_MAP_TARGET`] (2048², cleared far); then the model in view marks
//! the stencil where the map says the light cannot reach (`ShadowMask`,
//! stencil replace 1); then, without the default lights, the lightmap and
//! PRT layers again under `SHADOWED_LIGHT` where the stencil is 1; with
//! them, light 0's passes only where it is 0.
//!
//! **Gel lights** (SW-H2b, `draw_h2_gel_lights`), up to [`MAX_GEL_LIGHTS`]:
//! each lit one (shown, on: `H2GelLight::lit`, `overbrighten`) draws, when
//! its light has a specular colour, the gel mask (its gel's blue into the
//! picture's alpha) then its `LightFrustum` layer, else its `LightGel`
//! layer, as many times as `overbrighten` says, under its light and its
//! frustum's rows (`u_gel_rows`), its gel on the `Gel` unit; after any
//! masked light the picture's alpha is filled with 1 again.
//!
//! PRT draws through the GL preview's own PRT stages with the model's
//! cluster stream bound beside the vertex
//! ([`h2_prt_stream`](super::materials::h2_prt_stream)); every pass of a
//! scene with the stream names that layout.
//!
//! The scene's own lights, shields and bloom change with the frame:
//! [`H2ObjectScene::bake`] moves each light's materials to where it shines
//! this frame and gives the bloom its values; [`H2ObjectScene::frame_desc_sized`]
//! draws the lights that are on, the shields whose values are above nothing
//! and the bloom. Active Camo, Default Lights, PRT, Self Shadow, Bloom and
//! Render Backfaces change the parts: [`H2ObjectScene::built_for`] says
//! whether a frame needs another build.
//!
//! Every part is one (batch, layer, pass) with that pass's material, in the
//! GL preview's order: batches as the frame lists them, a batch's passes in
//! turn. Each stage draws back to front over parts that tie (one point for
//! every opaque part), so ties keep that order; transparent parts sort from
//! their batch's posed point, ties in submission order, as `draw_order`'s
//! stable sort.
//!
//! What draws follows `dx9_replaces_slots_when`: a material draws its layers
//! when its passes replace the preview's slots (a transparent pass, a
//! lightmap or PRT layer whose passes all build, or with no lightmap passes
//! an overlay, or a self-illumination with no base map); a layer draws only
//! when all its passes build (`dx9_material_ready`).
//!
//! **Particle systems** (SW-H2CE, `draw_dx9_particles`, first in the
//! sprite pass): the shown, non-distortion systems as one particle set at
//! the identity (the shared effects layer, `next::effects`), stepped at each
//! bake, drawn by the particle stage after the shields and before the
//! sprites. **Antennas** (`draw_antennas`) are among the sprites, after the
//! contrails and before the flares ([`object_sprites`](super::object_sprites)).
//!
//! **The slots' own draw** (F3-H2CE, `Dx9Pipeline::shade` →
//! `draw_slot_batches`): a visible batch whose material's passes do not
//! replace the slots draws first, after the clear and before the frame copy,
//! through the shared program (SW-2's plain look, `stages::plain_object`,
//! its `SHADED` entry on a plain scene of those batches alone, merged in).
//!
//! Not ported (each noted where it applies): sphere lights past
//! [`MAX_POINT_LIGHTS`] and gel lights past [`MAX_GEL_LIGHTS`], and
//! decorators.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use crate::app::model_preview::next::effects::cloth::ClothPatch;
use crate::app::model_preview::next::games::halo3::materials::SKINNED_STRIDE;
use super::materials::{
    FRAME_COPY_TARGET, H2_TARGET_FORMAT, H2PassMaterial, SHADOW_MAP_FORMAT, SHADOW_MAP_SIDE, SHADOW_MAP_TARGET, TEXACCUM_TARGET, h2_prt_stream, h2_skinned_layout,
    h2_vertices, object_pass_stages, stencil_equal, stencil_mark,
};
use super::object_screen::{ALPHA_CLEAR, ALPHA_FILL, H2AlphaFill, H2ObjectBloom, bloom_chain_stages, bloom_targets, kit_library, screen_pass};
use super::object_sprites::{H2SpriteSlots, add_h2_sprite_slots, h2_sprite_stage, has_object_sprites};
use super::screen::{screen_instance, screen_quad};
use crate::app::model_preview::common::camera::eye_position;
use blam_sim::models::model_features::paths;
use blam_sim::render::render_view::camera_view_frame;
use blam_sim::bitmaps::bitmap_images::Image;
use blam_sim::models::render_models::VertexStreamKind;
use crate::app::model_preview::dx9::sort::{posed_sort_point, sort_points};
use blam_sim::render::render_lights_dx9::DEFAULT_LIGHTS;
use blam_sim::render::render_layers_dx9::Dx9Layer;
use blam_sim::render::render_lights_dx9::Dx9Light;
use blam_sim::render::render_lights_dx9::SHADOWED_LIGHT;
use blam_sim::effects::effects::EffectOnsets;
use blam_render::render::render::ModelGpuFrame;
use crate::app::model_preview::gen3::probe::gen3_lighting_constants;
use blam_sim::objects::lights_halo2::has_specular;
use blam_sim::objects::lights_halo2::overbrighten;
use crate::app::model_preview::load::has_vertex_stream;
use crate::app::model_preview::materials::TextureSlot;
use blam_sim::render::render_view::View;
use crate::app::model_preview::next::effects::layer::{EffectsLayer, particle_stage};
use crate::app::model_preview::next::effects::systems::ParticleSet;
use blam_render::rasterizer::DEPTH_CLEAR;
use blam_render::rasterizer::rasterizer_states::StencilKey;
use blam_sim::math::bounds::Aabb;
use blam_sim::math::bounds::IDENTITY_TRANSFORM;
use blam_render::render::render_mesh::StreamDesc;
use blam_render::render::render_mesh::layout_id_with;
use blam_render::render::render_instance::DrawableTags;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_sim::visibility::visibility_collection::FadeRange;
use blam_render::render::render_instance::Instance;
use blam_render::render::render_instance::InstanceLighting;
use blam_render::render_methods::render_method_submit::MaterialEntry;
use blam_render::render_methods::render_method_submit::MaterialId;
use blam_render::render_methods::render_method_submit::MaterialPasses;
use blam_render::render::render_mesh::MeshDesc;
use blam_render::render::render_mesh::MeshEntry;
use blam_render::render::render_mesh::MeshId;
use blam_render::render::render_mesh::MeshPart;
use blam_render::render::render_mesh::PartKind;
use blam_render::render::render_instance::PickId;
use blam_render::render::render_scene::Scene;
use blam_render::render::render_mesh::SortPoint;
use blam_render::render::render_visibility::VisibleSet;
use blam_render::render::render_stages::TargetRef;
use blam_render::render::render_plain_object::PLAIN_MODEL;
use blam_render::render::render_plain_object::PlainObjectScene;
use blam_render::render::render_plain_object::SHADED;
use blam_render::render::render_plain_object::plain_object_scene;
use blam_render::render::ClearValues;
use blam_render::render::DrawOrder;
use blam_render::render::FrameDesc;
use blam_render::render::PassFilter;
use blam_render::render::Select;
use blam_render::render::StageDesc;
use blam_render::render::StageKind;
use blam_render::render::TargetDesc;
use blam_render::render::TargetSet;
use crate::core::source::TagSource;

/// The gate's objects: what the GL preview's Halo 2 snapshot shoots, and the
/// warthog.
#[cfg(test)]
#[cfg_attr(target_os = "linux", allow(dead_code, reason = "used only by the macOS and Windows tests"))]
pub const GATE_OBJECTS: [(&str, &str); 2] =
    [("objects\\characters\\masterchief\\masterchief", "biped"), ("objects\\vehicles\\warthog\\warthog", "vehicle")];

/// Each drawn layer's entry.
const LAYER_ENTRIES: [(Dx9Layer, &str); 10] = [
    (Dx9Layer::Texaccum, "h2 texaccum"),
    (Dx9Layer::LightAlbedo, "h2 light albedo"),
    (Dx9Layer::Lightmap, "h2 lightmap"),
    (Dx9Layer::ObjectLightmap, "h2 object lightmap"),
    (Dx9Layer::Prt, "h2 prt"),
    (Dx9Layer::Environment, "h2 environment"),
    (Dx9Layer::SelfIllumination, "h2 self-illumination"),
    (Dx9Layer::Overlay, "h2 overlay"),
    (Dx9Layer::Hologram, "h2 hologram"),
    (Dx9Layer::Transparent, "h2 transparent"),
];

/// Each default light's diffuse and specular entries.
const LIGHT_ENTRIES: [[&str; 2]; DEFAULT_LIGHTS.len()] = [["h2 light 0 diffuse", "h2 light 0 specular"], ["h2 light 1 diffuse", "h2 light 1 specular"]];

/// The entry `layer` draws for (with default light `light` for the light
/// layers); `None` for a layer this frame does not draw.
pub fn layer_entry(layer: Dx9Layer, light: Option<usize>) -> Option<EntryName> {
    match (layer, light) {
        (Dx9Layer::LightDiffuse, Some(light)) => LIGHT_ENTRIES.get(light).map(|names| EntryName(names[0])),
        (Dx9Layer::LightSpecular, Some(light)) => LIGHT_ENTRIES.get(light).map(|names| EntryName(names[1])),
        (_, Some(_)) => None,
        (layer, None) => LAYER_ENTRIES.iter().find(|(known, _)| *known == layer).map(|(_, name)| EntryName(name)),
    }
}

/// The camo layer's entry (render layer 13, `ActiveCamo`).
pub const ACTIVE_CAMO: EntryName = EntryName("h2 active camo");

/// The self shadow's caster (`ShadowCaster`, into the map).
pub const SHADOW_CASTER: EntryName = EntryName("h2 shadow caster");
/// The self shadow's stencil marking (`ShadowMask`).
pub const SHADOW_MASK: EntryName = EntryName("h2 shadow mask");
/// The lightmap layer again under `SHADOWED_LIGHT`, where the stencil is 1.
pub const LIGHTMAP_SHADOWED: EntryName = EntryName("h2 lightmap shadowed");
/// The PRT layer again under `SHADOWED_LIGHT`, where the stencil is 1.
pub const PRT_SHADOWED: EntryName = EntryName("h2 prt shadowed");

/// The bloom layer (`selfibloomination`, template layer `bloom`).
pub const BLOOM_LAYER: EntryName = EntryName("h2 bloom layer");
/// The hologram bloom layer, while the hologram's control is up.
pub const HOLOGRAM_BLOOM: EntryName = EntryName("h2 hologram bloom");

/// The shield layers, in the order `H2Game::shields` draws them: each
/// layer, its entry, and the function whose value above nothing turns it
/// on (`sub_6C18F0`; `object_overshield_amount` is the vitality past 1).
pub const SHIELD_LAYERS: [(Dx9Layer, EntryName, &str); 2] = [
    (Dx9Layer::ShieldDamaged, EntryName("h2 shield damaged"), "current_shield_damage"),
    (Dx9Layer::Overshield, EntryName("h2 overshield"), crate::app::model_preview::gen3::shield_quantities::OVERSHIELD),
];

/// The object's own sphere lights the frame draws, at most: each has its
/// own two entries (its passes take its place and colour). Past these a
/// light is left out, and noted.
pub const MAX_POINT_LIGHTS: usize = 8;

/// Each object sphere light's diffuse and specular entries.
const POINT_LIGHT_ENTRIES: [[&str; 2]; MAX_POINT_LIGHTS] = [
    ["h2 point light 0 diffuse", "h2 point light 0 specular"],
    ["h2 point light 1 diffuse", "h2 point light 1 specular"],
    ["h2 point light 2 diffuse", "h2 point light 2 specular"],
    ["h2 point light 3 diffuse", "h2 point light 3 specular"],
    ["h2 point light 4 diffuse", "h2 point light 4 specular"],
    ["h2 point light 5 diffuse", "h2 point light 5 specular"],
    ["h2 point light 6 diffuse", "h2 point light 6 specular"],
    ["h2 point light 7 diffuse", "h2 point light 7 specular"],
];

/// Object sphere light `slot`'s diffuse (or `specular`) entry.
pub fn point_light_entry(slot: usize, specular: bool) -> Option<EntryName> {
    POINT_LIGHT_ENTRIES.get(slot).map(|names| EntryName(names[usize::from(specular)]))
}

/// The object's own gel lights the frame draws, at most (SW-H2b): each has
/// its own three entries. Past these a light is left out, and noted.
pub const MAX_GEL_LIGHTS: usize = 4;

/// What one gel light draws: its mask, its `LightGel` layer (no specular)
/// and its `LightFrustum` layer (with).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GelRole {
    Mask,
    Gel,
    Frustum,
}

impl GelRole {
    const ALL: [Self; 3] = [Self::Mask, Self::Gel, Self::Frustum];

    fn layer(self) -> Dx9Layer {
        match self {
            Self::Mask => Dx9Layer::GelMask,
            Self::Gel => Dx9Layer::LightGel,
            Self::Frustum => Dx9Layer::LightFrustum,
        }
    }
}

/// Each gel light's mask, gel and frustum entries.
const GEL_LIGHT_ENTRIES: [[&str; 3]; MAX_GEL_LIGHTS] = [
    ["h2 gel light 0 mask", "h2 gel light 0 gel", "h2 gel light 0 frustum"],
    ["h2 gel light 1 mask", "h2 gel light 1 gel", "h2 gel light 1 frustum"],
    ["h2 gel light 2 mask", "h2 gel light 2 gel", "h2 gel light 2 frustum"],
    ["h2 gel light 3 mask", "h2 gel light 3 gel", "h2 gel light 3 frustum"],
];

/// Gel light `slot`'s entry for `role`.
pub fn gel_light_entry(slot: usize, role: GelRole) -> Option<EntryName> {
    GEL_LIGHT_ENTRIES.get(slot).map(|names| EntryName(names[role as usize]))
}

/// One gel light on this frame (SW-H2b).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct H2GelOn {
    pub slot: usize,
    /// How many times its layer draws (`overbrighten`).
    pub draws: usize,
    /// Its light has a specular colour (`has_specular`): the mask, then
    /// the frustum layer; else the gel layer.
    pub specular: bool,
}

/// The screen quad's place, for the full-screen stages: its instance, and
/// the view its stages draw from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct H2ScreenOn {
    pub instance: u32,
    pub view: View,
}

/// The bloom on this frame (SW-H2b).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct H2BloomOn {
    /// The picture's size: the bloom targets' sizes follow it.
    pub size: [u32; 2],
    /// The hologram bloom layer draws (its control is up).
    pub hologram: bool,
}

/// What one frame draws beside its layers: what changes from frame to
/// frame without another build of the scene.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct H2FrameFeatures {
    /// Active Camo on and some material ready for it: the camo layer
    /// replaces the texaccum and lit layers (`dx9_camo_on`).
    pub camouflaged: bool,
    /// Each of [`SHIELD_LAYERS`] whose value is above nothing.
    pub shields: [bool; 2],
    /// Each object sphere light on this frame: its slot, and how many times
    /// its passes draw (`overbrighten`).
    pub point_lights: Vec<(usize, usize)>,
    /// Each gel light on this frame.
    pub gel_lights: Vec<H2GelOn>,
    /// The screen quad, where the scene has one: the alpha fills and the
    /// bloom chain draw on it (none, they are left out).
    pub screen: Option<H2ScreenOn>,
    /// The bloom, when on.
    pub bloom: Option<H2BloomOn>,
    /// The sprites' stage draws (the scene has their slots, SW-SP).
    pub sprites: bool,
    /// The particle stage draws (the scene has particle parts, SW-H2CE).
    pub particles: bool,
    /// The slots' own draw comes first (the scene has batches whose passes
    /// do not replace the slots, F3-H2CE).
    pub slots: bool,
}

/// What the frame draws beyond its fixed layers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct H2FrameOptions {
    /// The preview's Default Lights: the fallback lightmap layer and the two
    /// default lights' passes.
    pub default_lights: bool,
    /// PRT on, and the model has its stream.
    pub prt: bool,
    /// Self Shadow on (SW-H2b): the shadow map, the stencil marking, then
    /// the shadowed lightmap and PRT layers (no default lights) or light 0
    /// outside the shadow (default lights).
    pub self_shadow: bool,
}

impl H2FrameOptions {
    pub(in crate::app::model_preview) fn of(frame: &ModelGpuFrame) -> Self {
        Self { default_lights: frame.default_lights, prt: frame.prt && has_vertex_stream(&frame.preview, VertexStreamKind::Dx9Prt), self_shadow: frame.self_shadow }
    }
}

/// The layers drawn, in `draw_dx9_passes`' order, each with its default
/// light where it is a light's.
pub fn h2_object_layers(options: H2FrameOptions) -> Vec<(Dx9Layer, Option<usize>)> {
    let lightmap = if options.default_lights { Dx9Layer::Lightmap } else { Dx9Layer::ObjectLightmap };
    let mut layers = vec![(Dx9Layer::Texaccum, None), (Dx9Layer::LightAlbedo, None), (lightmap, None)];
    if options.prt {
        layers.push((Dx9Layer::Prt, None));
    }
    layers.extend([(Dx9Layer::Environment, None), (Dx9Layer::SelfIllumination, None), (Dx9Layer::Overlay, None)]);
    if options.default_lights {
        for light in 0..DEFAULT_LIGHTS.len() {
            layers.extend([(Dx9Layer::LightDiffuse, Some(light)), (Dx9Layer::LightSpecular, Some(light))]);
        }
    }
    layers.extend([(Dx9Layer::Hologram, None), (Dx9Layer::Transparent, None)]);
    layers
}

/// The frame's own targets: the texaccum target and the frame copy.
pub fn h2_object_targets() -> Vec<TargetDesc> {
    vec![
        TargetDesc { name: "texaccum", format: H2_TARGET_FORMAT, size: None },
        TargetDesc { name: "frame copy", format: H2_TARGET_FORMAT, size: None },
    ]
}

/// The frame's targets with the self shadow's map at place 2 (else, with
/// the bloom, a placeholder there) and the bloom's at places 3 to 7.
pub fn h2_object_targets_with(self_shadow: bool, bloom: Option<[u32; 2]>) -> Vec<TargetDesc> {
    let mut targets = h2_object_targets();
    if self_shadow {
        targets.push(TargetDesc { name: "shadow map", format: SHADOW_MAP_FORMAT, size: Some([SHADOW_MAP_SIDE; 2]) });
    } else if bloom.is_some() {
        targets.push(TargetDesc { name: "unused", format: H2_TARGET_FORMAT, size: Some([1, 1]) });
    }
    if let Some(size) = bloom {
        targets.extend(bloom_targets(size));
    }
    targets
}

/// Halo 2's object frame (see the module doc) over `background`, with no
/// camo, shield or object light.
#[cfg(test)]
pub fn h2_object_frame(background: [f32; 3], options: H2FrameOptions) -> FrameDesc {
    h2_object_frame_with(background, options, &H2FrameFeatures::default())
}

/// One drawing stage of the object frame: `entry`'s parts of `filter`,
/// back to front, into `target`.
fn object_stage(entry: EntryName, target: TargetRef, filter: PassFilter) -> StageDesc {
    StageDesc {
        name: entry.0,
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![target], depth: Some(TargetRef::Depth), inputs: Vec::new() },
        select: Select { tags: DrawableTags::OBJECT, pass: filter },
        entry,
        order: DrawOrder::BackToFront,
        ..StageDesc::default()
    }
}

/// `draw_dx9_shadow`'s two stages: the casters into the cleared map from
/// the light, then the model in view marking the stencil with 1.
fn shadow_stages() -> [StageDesc; 2] {
    let caster = StageDesc {
        targets: TargetSet { color: Vec::new(), depth: Some(SHADOW_MAP_TARGET), inputs: Vec::new() },
        clear: Some(ClearValues { color: None, depth: Some(DEPTH_CLEAR), stencil: None }),
        ..object_stage(SHADOW_CASTER, TargetRef::Ldr, PassFilter::Opaque)
    };
    let mask = StageDesc { stencil_reference: 1, ..object_stage(SHADOW_MASK, TargetRef::Ldr, PassFilter::Opaque) };
    [caster, mask]
}

/// The slots' own draw (F3-H2CE, `draw_slot_batches`): the batches whose
/// passes do not replace the slots, through the shared program (the plain
/// look's [`SHADED`] entry on their [`PLAIN_MODEL`] instance), depth tested
/// and written into the picture.
pub fn slots_stage() -> StageDesc {
    StageDesc {
        name: "h2 slots",
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![TargetRef::Ldr], depth: Some(TargetRef::Depth), inputs: Vec::new() },
        select: Select { tags: PLAIN_MODEL, pass: PassFilter::All },
        entry: SHADED,
        order: DrawOrder::StateSorted,
        ..StageDesc::default()
    }
}

/// Halo 2's object frame (see the module doc) over `background`, drawing
/// what `features` turns on this frame.
pub fn h2_object_frame_with(background: [f32; 3], options: H2FrameOptions, features: &H2FrameFeatures) -> FrameDesc {
    let [r, g, b] = background.map(f64::from);
    let mut stages = vec![StageDesc {
        name: "clear",
        kind: StageKind::Clear,
        targets: TargetSet { color: vec![TargetRef::Ldr], depth: Some(TargetRef::Depth), inputs: Vec::new() },
        clear: Some(ClearValues { color: Some([r, g, b, 1.0]), depth: Some(DEPTH_CLEAR), stencil: Some(0) }),
        ..StageDesc::default()
    }];
    if features.slots {
        // `Dx9Pipeline::shade`: `draw_slot_batches` before
        // `draw_dx9_passes`, whose `copy_dx9_frame` keeps what they drew.
        stages.push(slots_stage());
    }
    stages.push(StageDesc { name: "frame copy", kind: StageKind::Copy { from: TargetRef::Ldr.index(), to: FRAME_COPY_TARGET.index() }, ..StageDesc::default() });
    let mut shadowed = false;
    if features.camouflaged {
        // `draw_dx9_passes` with camo on: the camo layer alone, then the
        // transparents.
        stages.push(object_stage(ACTIVE_CAMO, TargetRef::Ldr, PassFilter::Opaque));
        let transparent = layer_entry(Dx9Layer::Transparent, None).expect("the transparent layer has an entry");
        stages.push(object_stage(transparent, TargetRef::Ldr, PassFilter::Transparent));
    } else {
        for (layer, light) in h2_object_layers(options) {
            let Some(entry) = layer_entry(layer, light) else { continue };
            if layer == Dx9Layer::Environment && options.self_shadow && !options.default_lights {
                // The self shadow after the lightmap and PRT layers, then
                // both again under the shadowed light where it is marked.
                stages.extend(shadow_stages());
                stages.push(StageDesc { stencil_reference: 1, ..object_stage(LIGHTMAP_SHADOWED, TargetRef::Ldr, PassFilter::Opaque) });
                if options.prt {
                    stages.push(StageDesc { stencil_reference: 1, ..object_stage(PRT_SHADOWED, TargetRef::Ldr, PassFilter::Opaque) });
                }
                shadowed = true;
            }
            if layer == Dx9Layer::LightDiffuse && light == Some(0) && options.self_shadow && options.default_lights {
                // The shadow before the default lights; light 0's
                // materials test the stencil for 0 (the stage's reference).
                stages.extend(shadow_stages());
                shadowed = true;
            }
            if layer == Dx9Layer::Hologram {
                // `render_lights`: the object's own lights after the default
                // lights, each diffuse then specular, again per `overbrighten` draw.
                for &(slot, draws) in &features.point_lights {
                    let (Some(diffuse), Some(specular)) = (point_light_entry(slot, false), point_light_entry(slot, true)) else { continue };
                    for _ in 0..draws {
                        stages.push(object_stage(diffuse, TargetRef::Ldr, PassFilter::Opaque));
                        stages.push(object_stage(specular, TargetRef::Ldr, PassFilter::Opaque));
                    }
                }
                // `draw_h2_gel_lights`: a specular light masks first, its
                // frustum layer after; then the mask's alpha filled again.
                let mut masked = false;
                for gel in &features.gel_lights {
                    let role = if gel.specular { GelRole::Frustum } else { GelRole::Gel };
                    let (Some(mask), Some(entry)) = (gel_light_entry(gel.slot, GelRole::Mask), gel_light_entry(gel.slot, role)) else { continue };
                    if gel.specular {
                        stages.push(object_stage(mask, TargetRef::Ldr, PassFilter::Opaque));
                        masked = true;
                    }
                    for _ in 0..gel.draws {
                        stages.push(object_stage(entry, TargetRef::Ldr, PassFilter::Opaque));
                    }
                }
                if let (true, Some(screen)) = (masked, features.screen) {
                    stages.push(screen_pass("h2 gel alpha fill", ALPHA_FILL, TargetRef::Ldr, &screen.view, screen.instance));
                }
            }
            let texaccum = matches!(layer, Dx9Layer::Texaccum | Dx9Layer::LightAlbedo);
            let filter = if layer == Dx9Layer::Transparent { PassFilter::Transparent } else { PassFilter::Opaque };
            stages.push(StageDesc {
                clear: (layer == Dx9Layer::Texaccum).then_some(ClearValues { color: Some([0.0, 0.0, 0.0, 1.0]), depth: None, stencil: None }),
                ..object_stage(entry, if texaccum { TEXACCUM_TARGET } else { TargetRef::Ldr }, filter)
            });
        }
    }
    for ((_, entry, _), on) in SHIELD_LAYERS.iter().zip(features.shields) {
        if on {
            stages.push(object_stage(*entry, TargetRef::Ldr, PassFilter::Transparent));
        }
    }
    if features.particles {
        // `draw_dx9_sprites` → `draw_dx9_particles` (SW-H2CE): the particle
        // systems first, far to near within their sort layers, into the
        // picture, the depth tested and read only (no soft fade: the GL
        // gives Halo 2 no depth copy).
        stages.push(particle_stage(TargetRef::Ldr, TargetRef::Depth));
    }
    if features.sprites {
        // `Dx9Pipeline::finish`: the sprites after everything the passes
        // draw, before the bloom.
        stages.push(h2_sprite_stage());
    }
    let bloom = features.bloom.zip(features.screen);
    if let Some((bloom, screen)) = bloom {
        // `draw_h2_bloom`: alpha to 0, the bloom layers write the mask, then
        // the chain blooms the picture.
        stages.push(screen_pass("h2 bloom alpha clear", ALPHA_CLEAR, TargetRef::Ldr, &screen.view, screen.instance));
        stages.push(object_stage(BLOOM_LAYER, TargetRef::Ldr, PassFilter::Transparent));
        if bloom.hologram {
            stages.push(object_stage(HOLOGRAM_BLOOM, TargetRef::Ldr, PassFilter::Transparent));
        }
        stages.extend(bloom_chain_stages(&screen.view, screen.instance));
    }
    FrameDesc { targets: h2_object_targets_with(shadowed, bloom.map(|(bloom, _)| bloom.size)), stages, shaders: Vec::new() }
}

/// An object preview's model as a scene of Halo 2 pass materials.
pub struct H2ObjectScene {
    pub scene: Scene,
    /// Each scene material, with the preview material it draws a pass of
    /// (the screen quad's materials follow them in the scene).
    pub materials: Vec<(usize, Arc<H2PassMaterial>)>,
    pub options: H2FrameOptions,
    pub notes: Vec<String>,
    /// Active Camo replaced the lit layers when it was built.
    pub camouflaged: bool,
    /// What the build read beside the options: Active Camo asked for,
    /// Render Backfaces and Bloom ([`Self::built_for`]).
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    built: (bool, bool, bool),
    /// Each object sphere light slot.
    point_lights: Vec<PointLightSlot>,
    /// Each gel light slot (SW-H2b).
    gel_lights: Vec<GelLightSlot>,
    /// The screen quad's instance, when the scene has one.
    screen: Option<u32>,
    /// The bloom chain, when Bloom is on and the kit has its shaders.
    bloom: Option<H2ObjectBloom>,
    /// Whether any part draws the bloom layer, and the hologram bloom layer.
    bloom_parts: (bool, bool),
    /// Why the last bake could not give the bloom its values, if it could not.
    bloom_error: Mutex<Option<String>>,
    /// When each light's function last came on (`attachments_update`), as
    /// the GL preview's slot keeps them.
    onsets: Mutex<EffectOnsets>,
    /// The sprites' slots and simulations, when the object has sprites
    /// (SW-SP).
    pub sprites: Option<H2SpriteSlots>,
    /// The object's particle systems attached to the scene (SW-H2CE), when
    /// some are shown and draw.
    pub particles: Option<EffectsLayer>,
    /// Which of the preview's particle systems the build took (not a
    /// distortion, while the frame draws sprites), in the set's order; each
    /// bake hides those on a permutation not shown ([`h2_shown_systems`]).
    particle_systems: Vec<bool>,
    /// The batches the slots draw themselves (F3-H2CE), when there are any.
    slots: Option<H2SlotBatches>,
    /// The object's cloth in the mesh, stepped each bake (`effects::cloth`:
    /// `H2Game::prepare`'s `cloth_update`).
    pub(in crate::app::model_preview) cloth: Option<ClothPatch>,
}

/// The slots' own draw (F3-H2CE): a plain scene of the batches whose passes
/// do not replace the slots, its model merged into the Halo 2 scene at
/// `instance`; kept to bake its pose and backfaces each frame.
struct H2SlotBatches {
    plain: PlainObjectScene,
    instance: u32,
}

/// `batches` (visible batches the slots draw themselves) as a plain scene
/// of `frame` with no overlay or highlight, its model's mesh, materials and
/// instance added to `scene` (its grid left out: the frame draws none).
/// `None` when none of them has triangles to draw.
fn add_h2_slot_batches(scene: &mut Scene, frame: &ModelGpuFrame, batches: Vec<usize>, notes: &mut Vec<String>) -> Option<H2SlotBatches> {
    let mut only = frame.clone();
    only.visible_batches = batches;
    only.overlay_batches.clear();
    only.highlight.clear();
    let plain = plain_object_scene(&only);
    notes.extend(plain.notes.iter().map(|note| format!("slots: {note}")));
    let model = plain.scene.instances.iter().find(|instance| instance.tags == PLAIN_MODEL)?.clone();
    let material_base = scene.materials.len() as u32;
    scene.materials.extend(plain.scene.materials.iter().map(|entry| MaterialEntry { passes: Arc::clone(&entry.passes) }));
    let mut desc = plain.scene.meshes.get(model.mesh.0 as usize)?.desc.clone();
    for part in &mut desc.parts {
        part.material = MaterialId(part.material.0 + material_base);
    }
    scene.meshes.push(MeshEntry { desc });
    scene.instances.push(Instance { mesh: MeshId(scene.meshes.len() as u32 - 1), ..model });
    Some(H2SlotBatches { plain, instance: scene.instances.len() as u32 - 1 })
}

/// One object sphere light's place in the scene: the light (its index in
/// the preview's `h2.point_lights`), and its diffuse and specular
/// materials (indices in [`H2ObjectScene::materials`]).
struct PointLightSlot {
    light: usize,
    diffuse: Vec<usize>,
    specular: Vec<usize>,
}

/// One gel light's place in the scene: the light (its index in the
/// preview's `h2.gel_lights`) and every material of its three layers.
struct GelLightSlot {
    light: usize,
    materials: Vec<usize>,
}

/// One layer's materials for one preview material: one per pass, `None`
/// where a pass did not build (the layer then draws nothing, as
/// `dx9_material_ready`).
type LayerMaterials = Option<Vec<MaterialId>>;

/// Which light a drawn layer's passes draw under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LayerLight {
    None,
    /// Default light `n`.
    Default(usize),
    /// Object sphere light slot `slot`'s diffuse or specular.
    Point { slot: usize, specular: bool },
    /// Gel light slot `slot`'s.
    Gel { slot: usize },
    /// The self shadow's `SHADOWED_LIGHT`.
    Shadowed,
}

/// How a drawn layer's parts draw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LayerKind {
    /// Opaque, in submission order, only where the passes replace the slots.
    Lit,
    /// Sorted far to near, whatever replaces the slots.
    Transparent,
    /// Sorted far to near, only where the passes replace the slots (the
    /// shields and the bloom layers).
    Shield,
}

/// One layer the scene builds parts for.
#[derive(Debug, Clone, Copy)]
struct DrawnLayer {
    layer: Dx9Layer,
    entry: EntryName,
    light: LayerLight,
    kind: LayerKind,
    /// The stencil its passes draw under (the self shadow's).
    stencil: StencilKey,
}

impl DrawnLayer {
    fn new(layer: Dx9Layer, entry: EntryName, light: LayerLight, kind: LayerKind) -> Self {
        Self { layer, entry, light, kind, stencil: StencilKey::NONE }
    }

    /// The light its materials are built under: a default light's, or a
    /// stand-in an object light's [`H2ObjectScene::bake`] replaces.
    fn initial_light(&self) -> Option<Dx9Light> {
        match self.light {
            LayerLight::None => None,
            LayerLight::Default(at) => DEFAULT_LIGHTS.get(at).copied(),
            LayerLight::Point { .. } | LayerLight::Gel { .. } | LayerLight::Shadowed => Some(SHADOWED_LIGHT),
        }
    }
}

/// What the scene builds parts for beside the frame's layers.
#[derive(Debug, Clone, Copy, Default)]
struct DrawnExtras<'a> {
    /// Each sphere light slot's diffuse layer.
    point_lights: &'a [(usize, Dx9Layer)],
    /// How many gel light slots.
    gel_lights: usize,
    /// The bloom layers.
    bloom: bool,
}

/// The layers a scene builds parts for (see the module doc): with camo the
/// camo layer and the transparents, else the frame's layers, the self
/// shadow's, each object sphere light's two and each gel light's three; the
/// shields and the bloom layers either way.
fn drawn_layers(options: H2FrameOptions, camouflaged: bool, extras: DrawnExtras<'_>) -> Vec<DrawnLayer> {
    let transparent = layer_entry(Dx9Layer::Transparent, None).expect("the transparent layer has an entry");
    let mut drawn = Vec::new();
    if camouflaged {
        drawn.push(DrawnLayer::new(Dx9Layer::ActiveCamo, ACTIVE_CAMO, LayerLight::None, LayerKind::Lit));
        drawn.push(DrawnLayer::new(Dx9Layer::Transparent, transparent, LayerLight::None, LayerKind::Transparent));
    } else {
        for (layer, light) in h2_object_layers(options) {
            let entry = layer_entry(layer, light).expect("every drawn layer has an entry");
            let kind = if layer == Dx9Layer::Transparent { LayerKind::Transparent } else { LayerKind::Lit };
            let mut at = DrawnLayer::new(layer, entry, light.map_or(LayerLight::None, LayerLight::Default), kind);
            if options.self_shadow && options.default_lights && light == Some(0) {
                // Light 0 only outside the shadow (stencil 0).
                at.stencil = stencil_equal();
            }
            drawn.push(at);
        }
        if options.self_shadow {
            drawn.push(DrawnLayer::new(Dx9Layer::ShadowCaster, SHADOW_CASTER, LayerLight::None, LayerKind::Lit));
            drawn.push(DrawnLayer { stencil: stencil_mark(), ..DrawnLayer::new(Dx9Layer::ShadowMask, SHADOW_MASK, LayerLight::None, LayerKind::Lit) });
            if !options.default_lights {
                drawn.push(DrawnLayer { stencil: stencil_equal(), ..DrawnLayer::new(Dx9Layer::ObjectLightmap, LIGHTMAP_SHADOWED, LayerLight::Shadowed, LayerKind::Lit) });
                if options.prt {
                    drawn.push(DrawnLayer { stencil: stencil_equal(), ..DrawnLayer::new(Dx9Layer::Prt, PRT_SHADOWED, LayerLight::Shadowed, LayerKind::Lit) });
                }
            }
        }
        for (slot, &(_, diffuse)) in extras.point_lights.iter().enumerate() {
            for (layer, specular) in [(diffuse, false), (Dx9Layer::LightSpecular, true)] {
                let Some(entry) = point_light_entry(slot, specular) else { continue };
                drawn.push(DrawnLayer::new(layer, entry, LayerLight::Point { slot, specular }, LayerKind::Lit));
            }
        }
        for slot in 0..extras.gel_lights.min(MAX_GEL_LIGHTS) {
            for role in GelRole::ALL {
                let Some(entry) = gel_light_entry(slot, role) else { continue };
                drawn.push(DrawnLayer::new(role.layer(), entry, LayerLight::Gel { slot }, LayerKind::Lit));
            }
        }
    }
    for (layer, entry, _) in SHIELD_LAYERS {
        drawn.push(DrawnLayer::new(layer, entry, LayerLight::None, LayerKind::Shield));
    }
    if extras.bloom {
        drawn.push(DrawnLayer::new(Dx9Layer::Bloom, BLOOM_LAYER, LayerLight::None, LayerKind::Shield));
        drawn.push(DrawnLayer::new(Dx9Layer::HologramBloom, HOLOGRAM_BLOOM, LayerLight::None, LayerKind::Shield));
    }
    drawn
}

/// The model `frame` shows as one skinned mesh placed once, tagged `OBJECT`
/// (see the module doc), with no bloom chain (no kit library).
#[cfg(test)]
#[cfg_attr(target_os = "linux", allow(dead_code, reason = "used only by the macOS and Windows tests"))]
pub(in crate::app::model_preview) fn h2_object_scene(frame: &ModelGpuFrame) -> Result<H2ObjectScene, String> {
    h2_object_scene_with(frame, None)
}

/// [`h2_object_scene`] with the kit `source` the bloom chain's shaders come
/// from (its `halo2_tag_test.exe`, SW-H2b).
pub(in crate::app::model_preview) fn h2_object_scene_with(frame: &ModelGpuFrame, source: Option<&TagSource>) -> Result<H2ObjectScene, String> {
    if !frame.game_shaders {
        return Err("Game Shaders are off: the GL preview draws the slots".to_owned());
    }
    let textures = frame.textures.as_ref().ok_or("the preview's materials are not resolved")?;
    let options = H2FrameOptions::of(frame);
    let mut notes = Vec::new();
    // `dx9_camo_on`: some material's camo passes all ready.
    let camouflaged = frame.active_camo
        && textures.iter().any(|material| {
            let passes = &material.dx9_layers[Dx9Layer::ActiveCamo as usize];
            !passes.is_empty() && passes.iter().all(|pass| object_pass_stages(pass).is_ok())
        });
    if frame.active_camo && !camouflaged {
        notes.push("active camo: no material is ready for it; the lit layers draw, as the GL preview's".to_owned());
    }
    let h2 = &frame.preview.h2;
    // The object's own sphere lights, each with its diffuse layer, and its
    // gel lights.
    let mut lights: Vec<(usize, Dx9Layer)> = Vec::new();
    let mut gels = 0;
    if !camouflaged {
        lights.extend(h2.point_lights.iter().enumerate().take(MAX_POINT_LIGHTS).map(|(at, point)| (at, point.diffuse_layer())));
        if h2.point_lights.len() > MAX_POINT_LIGHTS {
            notes.push(format!("{} sphere lights past the first {MAX_POINT_LIGHTS}: left out", h2.point_lights.len() - MAX_POINT_LIGHTS));
        }
        gels = h2.gel_lights.len().min(MAX_GEL_LIGHTS);
        if h2.gel_lights.len() > MAX_GEL_LIGHTS {
            notes.push(format!("{} gel lights past the first {MAX_GEL_LIGHTS}: left out", h2.gel_lights.len() - MAX_GEL_LIGHTS));
        }
    }
    // The bloom chain, from the kit's DXBC.
    let bloom = if frame.bloom {
        match source.and_then(kit_library) {
            Some(library) => match H2ObjectBloom::new(&library) {
                Ok(bloom) => Some(bloom),
                Err(why) => {
                    notes.push(format!("bloom: {why}"));
                    None
                }
            },
            None => {
                notes.push("bloom: no halo2_tag_test.exe beside the kit's tags: no bloom chain".to_owned());
                None
            }
        }
    } else {
        None
    };
    // The PRT stream, bound beside the vertex while PRT draws.
    let streams: Vec<StreamDesc> =
        h2.prt.as_ref().filter(|_| options.prt).map(|prt| h2_prt_stream(&prt.vertices, frame.preview.vertices.len())).into_iter().collect();
    let layout = layout_id_with(&h2_skinned_layout(), &streams);
    let drawn = drawn_layers(options, camouflaged, DrawnExtras { point_lights: &lights, gel_lights: gels, bloom: bloom.is_some() });
    let mut point_lights: Vec<PointLightSlot> = lights.iter().map(|&(light, _)| PointLightSlot { light, diffuse: Vec::new(), specular: Vec::new() }).collect();
    let mut gel_lights: Vec<GelLightSlot> = (0..gels).map(|light| GelLightSlot { light, materials: Vec::new() }).collect();
    let gel_images: Vec<Option<&Arc<Image>>> = h2.gel_lights.iter().take(gels).map(|gel| gel.gel()).collect();
    let mut materials: Vec<(usize, Arc<H2PassMaterial>)> = Vec::new();
    let mut failures: HashMap<String, usize> = HashMap::new();
    // By preview material, then by place in `drawn`.
    let mut ready: Vec<Vec<LayerMaterials>> = Vec::with_capacity(textures.len());
    for (index, material) in textures.iter().enumerate() {
        let mut per_layer = Vec::with_capacity(drawn.len());
        for at in &drawn {
            let passes = &material.dx9_layers[at.layer as usize];
            if passes.is_empty() {
                per_layer.push(None);
                continue;
            }
            let gel = match at.light {
                LayerLight::Gel { slot } => gel_images.get(slot).copied().flatten(),
                _ => None,
            };
            let mut ids = Vec::with_capacity(passes.len());
            for pass in passes {
                match H2PassMaterial::with_gel(pass, index, at.entry, at.initial_light(), frame.show_backfaces, layout, gel) {
                    Ok(built) => {
                        match at.light {
                            LayerLight::Point { slot, specular } => {
                                let owner = &mut point_lights[slot];
                                let list = if specular { &mut owner.specular } else { &mut owner.diffuse };
                                list.push(materials.len());
                            }
                            LayerLight::Gel { slot } => gel_lights[slot].materials.push(materials.len()),
                            _ => {}
                        }
                        let built = if at.stencil == StencilKey::NONE { built } else { built.with_stencil(at.stencil) };
                        ids.push(MaterialId(materials.len() as u32));
                        materials.push((index, Arc::new(built)));
                    }
                    Err(why) => *failures.entry(format!("{:?}: {why}", at.layer)).or_default() += 1,
                }
            }
            per_layer.push((ids.len() == passes.len()).then_some(ids));
        }
        ready.push(per_layer);
    }
    for (why, count) in &failures {
        notes.push(format!("{count} passes left out: {why}"));
    }
    let lightmap_layer = if options.default_lights { Dx9Layer::Lightmap } else { Dx9Layer::ObjectLightmap };
    let place = |layer: Dx9Layer| drawn.iter().position(|known| known.layer == layer && known.light == LayerLight::None);
    let is_ready = |material: usize, layer: Dx9Layer| place(layer).is_some_and(|at| ready[material][at].is_some());
    // `dx9_replaces_slots_when`.
    let replaces = |material: usize| {
        if camouflaged {
            return is_ready(material, Dx9Layer::Transparent) || is_ready(material, Dx9Layer::ActiveCamo);
        }
        let has_passes = |layer: Dx9Layer| !textures[material].dx9_layers[layer as usize].is_empty();
        is_ready(material, Dx9Layer::Transparent)
            || is_ready(material, lightmap_layer)
            || is_ready(material, Dx9Layer::Prt)
            || (!has_passes(lightmap_layer)
                && (is_ready(material, Dx9Layer::Overlay)
                    || (textures[material].get(TextureSlot::Base).is_none() && is_ready(material, Dx9Layer::SelfIllumination))))
    };
    let points = sort_points(&frame.preview);
    let bones = frame.bones.as_ref().map(|bones| bones.as_slice());
    let mut parts = Vec::new();
    let mut slot_batches = Vec::new();
    let mut bloom_parts = (false, false);
    for &batch_index in &frame.visible_batches {
        let Some(batch) = frame.preview.batches.get(batch_index) else { continue };
        let material = usize::from(batch.material_index);
        let end = u64::from(batch.index_start) + u64::from(batch.index_count);
        if batch.index_count == 0 || end > frame.preview.indices.len() as u64 {
            continue;
        }
        // `draw_slot_batches`: what the passes do not replace (a material
        // past the resolved ones has none) the slots draw.
        let replaced = material < textures.len() && replaces(material);
        if !replaced {
            slot_batches.push(batch_index);
        }
        if material >= textures.len() {
            continue;
        }
        let point = points.get(batch_index).map_or([0.0; 3], |&point| posed_sort_point(point, bones));
        for (at, layer) in drawn.iter().enumerate() {
            if layer.kind != LayerKind::Transparent && !replaced {
                continue;
            }
            let Some(ids) = &ready[material][at] else { continue };
            let sorted = layer.kind != LayerKind::Lit;
            let passes = &textures[material].dx9_layers[layer.layer as usize];
            for (pass, id) in passes.iter().zip(ids) {
                if camouflaged && pass.hidden_by_camo {
                    continue;
                }
                if pass.numeric.as_ref().is_some_and(|numeric| !numeric.shows(&frame.outputs_of(material))) {
                    continue;
                }
                bloom_parts.0 |= layer.entry == BLOOM_LAYER;
                bloom_parts.1 |= layer.entry == HOLOGRAM_BLOOM;
                parts.push(MeshPart {
                    index_start: batch.index_start,
                    index_count: batch.index_count,
                    material: *id,
                    kind: if sorted { PartKind::Transparent } else { PartKind::Opaque },
                    sort: Some(SortPoint { position: if sorted { point } else { [0.0; 3] }, farther: 0.0, plane: None }),
                });
            }
        }
    }
    if !slot_batches.is_empty() {
        notes.push(format!("{} visible batches draw through the slots (their passes do not replace them): the plain look's draw, first", slot_batches.len()));
    }
    let bounds = Aabb { min: frame.preview.bounds_min, max: frame.preview.bounds_max };
    let mesh = MeshDesc {
        layout: h2_skinned_layout(),
        vertices: Arc::from(h2_vertices(&frame.preview.vertices)),
        indices: Arc::from(frame.preview.indices.as_slice()),
        parts,
        streams,
        bounds,
    };
    let mut scene_materials: Vec<MaterialEntry> = materials.iter().map(|(_, material)| MaterialEntry { passes: material.clone() }).collect();
    let mut meshes = vec![MeshEntry { desc: mesh }];
    let mut instances = vec![Instance {
        mesh: MeshId(0),
        transform: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0],
        lighting: InstanceLighting::None,
        cubemap: None,
        fade: FadeRange::default(),
        cluster: None,
        tags: DrawableTags::OBJECT,
        pick: PickId::object(0),
    }];
    // The screen quad: the alpha fills (the gel lights' and the bloom's)
    // and the bloom chain, one part each.
    let mut screen = None;
    if gels > 0 || bloom.is_some() {
        let mut screens: Vec<Arc<dyn MaterialPasses>> = Vec::new();
        for (entry, alpha) in [(ALPHA_FILL, 1.0), (ALPHA_CLEAR, 0.0)] {
            match H2AlphaFill::new(entry, alpha) {
                Ok(fill) => screens.push(Arc::new(fill)),
                Err(why) => notes.push(format!("{}: {why}", entry.0)),
            }
        }
        if let Some(bloom) = &bloom {
            screens.extend(bloom.materials.iter().map(|material| material.clone() as Arc<dyn MaterialPasses>));
        }
        let first = scene_materials.len() as u32;
        let ids: Vec<MaterialId> = (first..first + screens.len() as u32).map(MaterialId).collect();
        scene_materials.extend(screens.into_iter().map(|passes| MaterialEntry { passes }));
        meshes.push(MeshEntry { desc: screen_quad(&ids) });
        instances.push(screen_instance(MeshId(1)));
        screen = Some(1);
    }
    let mut scene = Scene { meshes, instances, objects: Vec::new(), materials: scene_materials, constants: Default::default(), bounds, moving: Default::default() };
    // The sprites' slots after the model and the screen quad.
    let sprites = has_object_sprites(frame).then(|| add_h2_sprite_slots(&mut scene));
    // The particle systems after them (SW-H2CE), sorted from the frame's
    // camera at a nominal size (a set's quads follow the view's frame, not
    // its size), with no depth copy for the soft fade (Halo 2's GL draw has
    // none: `ParticleTargets::depth_copy`).
    let particle_systems = h2_particle_systems(frame);
    let particles = h2_object_particles(frame, &particle_systems).map(|mut set| {
        set.set_shown(&h2_shown_systems(frame, &particle_systems));
        let view = View::of_orbit(&frame.camera, PARTICLE_VIEW_SIZE);
        EffectsLayer::attach(vec![set], &mut scene, &view, None)
    });
    if let Some(layer) = &particles {
        notes.extend(layer.notes.iter().cloned());
    }
    // The slots' own draw last in the scene (its stage draws it first).
    let slots = if slot_batches.is_empty() { None } else { add_h2_slot_batches(&mut scene, frame, slot_batches, &mut notes) };
    Ok(H2ObjectScene {
        scene,
        materials,
        options,
        notes,
        camouflaged,
        built: (frame.active_camo, frame.show_backfaces, frame.bloom),
        point_lights,
        gel_lights,
        screen,
        bloom,
        bloom_parts,
        bloom_error: Mutex::new(None),
        onsets: Mutex::new(EffectOnsets::default()),
        sprites,
        particles,
        particle_systems,
        slots,
        cloth: ClothPatch::new(frame, None, u64::from(SKINNED_STRIDE), Box::new(|vertices, _| Ok(h2_vertices(vertices)))),
    })
}

/// The view size the particle set is attached at (as the host's Halo 3
/// draw attaches its own).
const PARTICLE_VIEW_SIZE: [u32; 2] = [1024, 768];

/// Which of `frame`'s particle systems the GL preview's
/// `draw_dx9_particles` can draw: not a distortion ("what bends the scene
/// draws only into gen3's distortion target, so none of it here"). Whether
/// each is shown (`paths::PARTICLES`) is decided each bake
/// ([`h2_shown_systems`]), so a permutation picked in the panel needs no
/// build.
fn h2_particle_systems(frame: &ModelGpuFrame) -> Vec<bool> {
    // `finish` draws the sprite pass only when the frame draws sprites.
    let sprites = crate::app::model_preview::next::games::halo_ce::object_sprites::draws_object_sprites(frame);
    frame.preview.particles.iter().map(|system| sprites && system.look.shader.distortion.is_none()).collect()
}

/// For each system the set took (`taken`, by the preview's index), whether
/// `frame` shows it (`paths::PARTICLES`): the set's own order.
fn h2_shown_systems(frame: &ModelGpuFrame, taken: &[bool]) -> Vec<bool> {
    taken.iter().enumerate().filter(|(_, taken)| **taken).map(|(index, _)| frame.shown.is(paths::PARTICLES, index)).collect()
}

/// The object's drawn particle systems (`taken`) as one set at the
/// identity, run as the GL preview runs them for `frame`
/// (`advance_sprite_simulations` → `draw_particle_system`): its owners'
/// function values, pose, ground, lighting constants and load, advanced to
/// its time from its eye (Halo 3's `halo3_object_particles`, the shared
/// field). `None` when none is taken.
fn h2_object_particles(frame: &ModelGpuFrame, taken: &[bool]) -> Option<ParticleSet> {
    let systems: Vec<_> = frame.preview.particles.iter().zip(taken).filter(|(_, taken)| **taken).map(|(system, _)| Arc::clone(system)).collect();
    if systems.is_empty() {
        return None;
    }
    let values = systems.iter().filter_map(|system| frame.function_values_of_object(system.object).map(|values| (system.object, values.clone()))).collect();
    let mut set = ParticleSet::new("halo 2 object".to_owned(), systems, IDENTITY_TRANSFORM);
    set.values = values;
    set.ground = blam_sim::effects::particles::particle_ground(&frame.preview);
    set.lighting = gen3_lighting_constants(frame);
    set.bones.clone_from(&frame.bones);
    set.load = frame.geometry_id;
    set.advance_to(frame.time, camera_view_frame(&frame.camera).eye);
    Some(set)
}

/// A shown gel light: the light, its gel's projection, its gel slot and
/// whether it has a specular colour.
type LitGelLight = (Dx9Light, [[f32; 4]; 4], usize, bool);

impl H2ObjectScene {
    /// The model, and the sprites' slots when the scene has them (the
    /// screen quad's stages name their own instance).
    pub fn visible(&self) -> VisibleSet {
        let sprites = self.sprites.iter().map(|sprites| (sprites.slots.instance, 1.0));
        let particles = self.particles.iter().flat_map(EffectsLayer::instances);
        let slots = self.slots.iter().map(|slots| (slots.instance, 1.0));
        VisibleSet { instances: std::iter::once((0, 1.0)).chain(sprites).chain(particles).chain(slots).collect(), objects: Vec::new() }
    }

    /// Each object sphere light slot's light this frame and its draws
    /// (`draw_h2_point_lights`: shown, on, then `overbrighten`); `None`
    /// where it is out.
    fn lit_point_lights(&self, frame: &ModelGpuFrame) -> Vec<Option<(Dx9Light, usize)>> {
        let bones = frame.bones.as_ref().map(|bones| bones.as_slice());
        let mut onsets = self.onsets.lock().unwrap_or_else(PoisonError::into_inner);
        self.point_lights
            .iter()
            .map(|slot| {
                let point = frame.preview.h2.point_lights.get(slot.light)?;
                if !frame.shown.is(paths::H2_POINT_LIGHTS, slot.light) {
                    return None;
                }
                let values = frame.function_values_of_object(point.object);
                let onset = onsets.of(point.object, point.scale_name(), values, frame.time);
                let light = point.lit(values, bones, frame.time, onset)?;
                Some(overbrighten(&light))
            })
            .collect()
    }

    /// Each gel light slot's light this frame, its frustum's rows, its draws
    /// and whether it has a specular colour (`draw_h2_gel_lights`: shown,
    /// on, `has_specular` before `overbrighten`); `None` where it is out.
    fn lit_gel_lights(&self, frame: &ModelGpuFrame) -> Vec<Option<LitGelLight>> {
        let bones = frame.bones.as_ref().map(|bones| bones.as_slice());
        let mut onsets = self.onsets.lock().unwrap_or_else(PoisonError::into_inner);
        self.gel_lights
            .iter()
            .map(|slot| {
                let gel = frame.preview.h2.gel_lights.get(slot.light)?;
                if !frame.shown.is(paths::H2_GEL_LIGHTS, slot.light) {
                    return None;
                }
                let values = frame.function_values_of_object(gel.object);
                let onset = onsets.of(gel.object, gel.scale_name(), values, frame.time);
                let (light, rows) = gel.lit(values, bones, frame.time, onset)?;
                let specular = has_specular(&light);
                let (light, draws) = overbrighten(&light);
                Some((light, rows.rows, draws, specular))
            })
            .collect()
    }

    /// Whether the hologram's control is up (`sub_6C18F0`, `draw_h2_bloom`).
    fn hologram_on(frame: &ModelGpuFrame) -> bool {
        frame.preview.h2.hologram_control.as_deref().is_some_and(|name| {
            frame.function_values.as_ref().and_then(|values| values.get(name)).is_some_and(|value| *value > 0.0)
        })
    }

    /// What `frame` turns on beside the layers (see [`H2FrameFeatures`]),
    /// the bloom not among it (it needs the picture's size:
    /// [`Self::features_sized`]); the screen quad's stages drawn from a 1×1
    /// view (they read none of it).
    #[cfg(test)]
    #[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "used only by the macOS-only tests"))]
    pub(in crate::app::model_preview) fn features(&self, frame: &ModelGpuFrame) -> H2FrameFeatures {
        self.features_at(frame, None)
    }

    /// [`Self::features`] for a picture of `size`, the bloom among it.
    pub(in crate::app::model_preview) fn features_sized(&self, frame: &ModelGpuFrame, size: [u32; 2]) -> H2FrameFeatures {
        self.features_at(frame, Some(size))
    }

    fn features_at(&self, frame: &ModelGpuFrame, size: Option<[u32; 2]>) -> H2FrameFeatures {
        let value = |name: &str| frame.function_values.as_ref().and_then(|values| values.get(name)).copied().unwrap_or(0.0);
        let (point_lights, gel_lights) = if self.camouflaged {
            (Vec::new(), Vec::new())
        } else {
            let points = self.lit_point_lights(frame).into_iter().enumerate().filter_map(|(slot, lit)| lit.map(|(_, draws)| (slot, draws))).collect();
            let gels =
                self.lit_gel_lights(frame).into_iter().enumerate().filter_map(|(slot, lit)| lit.map(|(_, _, draws, specular)| H2GelOn { slot, draws, specular })).collect();
            (points, gels)
        };
        let view = View::of_orbit(&frame.camera, size.unwrap_or([1, 1]));
        let screen = self.screen.map(|instance| H2ScreenOn { instance, view });
        let bloom = size.filter(|_| self.bloom.is_some()).map(|size| H2BloomOn { size, hologram: Self::hologram_on(frame) });
        let shields = SHIELD_LAYERS.map(|(_, _, name)| value(name) > 0.0);
        let particles = self.particles.as_ref().is_some_and(|layer| !layer.instances().is_empty());
        let slots = self.slots.is_some();
        H2FrameFeatures { camouflaged: self.camouflaged, shields, point_lights, gel_lights, screen, bloom, sprites: self.sprites.is_some(), particles, slots }
    }

    /// Every pass's block for `frame` drawn at `size`, each object light's
    /// materials first moved to where it shines; the bloom's values; the
    /// sprites' quads for the frame.
    pub(in crate::app::model_preview) fn bake(&self, frame: &ModelGpuFrame, size: [u32; 2]) {
        if let Some(sprites) = &self.sprites {
            sprites.feed.bake(frame);
        }
        // The slots' draw: the pose, Render Backfaces and the background.
        if let Some(slots) = &self.slots {
            slots.plain.bake(frame);
        }
        // The particle set stepped to the frame (the host's Halo 3 draw
        // does the same with its own).
        if let Some(layer) = &self.particles {
            let eye = eye_position(&frame.camera);
            for feed in &layer.feeds {
                feed.with_set(|set| {
                    // The frame's values (a play's pulse, a slider) and the
                    // shown permutations, as the GL slot read them each frame.
                    set.take_values(frame);
                    set.set_shown(&h2_shown_systems(frame, &self.particle_systems));
                    set.bones.clone_from(&frame.bones);
                });
                // Through the feed, which drops the quads it kept for the last
                // view: a still camera would otherwise keep the first frame's.
                feed.advance_to(frame.time, eye);
            }
        }
        for (slot, lit) in self.point_lights.iter().zip(self.lit_point_lights(frame)) {
            let Some((light, _)) = lit else { continue };
            // `draw_h2_point_lights`: the specular layer under the light's
            // specular colour.
            let specular = Dx9Light { color: light.specular, ..light };
            for (indices, under) in [(&slot.diffuse, light), (&slot.specular, specular)] {
                for &index in indices {
                    if let Some((_, material)) = self.materials.get(index) {
                        material.set_light(under);
                    }
                }
            }
        }
        // `draw_h2_gel_lights`: every layer of a gel under its light and
        // its frustum's rows (`gel_now`).
        for (slot, lit) in self.gel_lights.iter().zip(self.lit_gel_lights(frame)) {
            let Some((light, rows, _, _)) = lit else { continue };
            for &index in &slot.materials {
                if let Some((_, material)) = self.materials.get(index) {
                    material.set_light(light);
                    material.set_gel_rows(rows);
                }
            }
        }
        for (_, material) in &self.materials {
            material.bake(frame, size);
        }
        if let Some(bloom) = &self.bloom {
            // `F`: a bloom layer began this scene.
            let selfibloomination = self.bloom_parts.0 || (self.bloom_parts.1 && Self::hologram_on(frame));
            *self.bloom_error.lock().unwrap_or_else(PoisonError::into_inner) = bloom.update(size, selfibloomination).err();
        }
    }

    /// Why the last [`Self::bake`] could not set the bloom's values (its
    /// stages then draw with the last it could), if so.
    #[cfg(test)]
    #[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "used only by the macOS-only tests"))]
    pub fn bloom_error(&self) -> Option<String> {
        self.bloom_error.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// The frame this scene draws `frame` in, with no bloom (it needs the
    /// picture's size: [`Self::frame_desc_sized`]).
    #[cfg(test)]
    #[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "used only by the macOS-only tests"))]
    pub(in crate::app::model_preview) fn frame_desc(&self, frame: &ModelGpuFrame) -> FrameDesc {
        h2_object_frame_with(frame.background, self.options, &self.features(frame))
    }

    /// The frame this scene draws `frame` in at `size`, the bloom included.
    pub(in crate::app::model_preview) fn frame_desc_sized(&self, frame: &ModelGpuFrame, size: [u32; 2]) -> FrameDesc {
        h2_object_frame_with(frame.background, self.options, &self.features_sized(frame, size))
    }
}


#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// The layers in `draw_dx9_passes`' order: texaccum first, the object
    /// path's lightmap without the default lights, both lights' diffuse
    /// then specular with them, hologram and transparent last; PRT only
    /// when on.
    #[test]
    fn layers_follow_the_gl_previews_order() {
        let plain = h2_object_layers(H2FrameOptions { default_lights: false, prt: false, self_shadow: false });
        let names: Vec<Dx9Layer> = plain.iter().map(|(layer, _)| *layer).collect();
        assert_eq!(
            names,
            [
                Dx9Layer::Texaccum,
                Dx9Layer::LightAlbedo,
                Dx9Layer::ObjectLightmap,
                Dx9Layer::Environment,
                Dx9Layer::SelfIllumination,
                Dx9Layer::Overlay,
                Dx9Layer::Hologram,
                Dx9Layer::Transparent
            ]
        );
        let lit = h2_object_layers(H2FrameOptions { default_lights: true, prt: true, self_shadow: false });
        assert_eq!(lit[2], (Dx9Layer::Lightmap, None));
        assert_eq!(lit[3], (Dx9Layer::Prt, None));
        assert_eq!(&lit[7..11], &[(Dx9Layer::LightDiffuse, Some(0)), (Dx9Layer::LightSpecular, Some(0)), (Dx9Layer::LightDiffuse, Some(1)), (Dx9Layer::LightSpecular, Some(1))]);
        // Every layer drawn has an entry of its own.
        let entries: std::collections::HashSet<_> = lit.iter().chain(&plain).map(|(layer, light)| layer_entry(*layer, *light).unwrap()).collect();
        assert_eq!(entries.len(), 14);
        assert_eq!(layer_entry(Dx9Layer::Bloom, None), None);
    }

    /// The frame clears, copies what is behind the model, fills the texaccum
    /// target (cleared opaque black, colour only), then draws the lit layers
    /// onto the picture and the transparents last, each back to front.
    #[test]
    fn the_frame_fills_texaccum_before_the_lit_layers() {
        let frame = h2_object_frame([0.1, 0.2, 0.3], H2FrameOptions { default_lights: false, prt: false, self_shadow: false });
        let names: Vec<&str> = frame.stages.iter().map(|stage| stage.name).collect();
        assert_eq!(names[..4], ["clear", "frame copy", "h2 texaccum", "h2 light albedo"]);
        assert_eq!(*names.last().unwrap(), "h2 transparent");
        let texaccum = &frame.stages[2];
        assert_eq!(texaccum.targets.color, [TEXACCUM_TARGET]);
        let clear = texaccum.clear.unwrap();
        assert_eq!((clear.color, clear.depth), (Some([0.0, 0.0, 0.0, 1.0]), None), "the scene's depth is kept");
        assert!(frame.stages[3].clear.is_none());
        assert!(matches!(frame.stages[1].kind, StageKind::Copy { from: 1, to } if to == FRAME_COPY_TARGET.index()));
        let lit = &frame.stages[4];
        assert_eq!((lit.targets.color.as_slice(), lit.entry), (&[TargetRef::Ldr][..], EntryName("h2 object lightmap")));
        assert!(frame.stages[2..].iter().all(|stage| stage.order == DrawOrder::BackToFront));
        assert_eq!(frame.stages.last().unwrap().select.pass, PassFilter::Transparent);
        assert_eq!(frame.targets.len(), 2);
        assert_eq!(frame.target_named("frame copy"), Some(FRAME_COPY_TARGET));
    }

    /// With camo (SW-H2, `draw_dx9_passes`' camo branch) the frame copies
    /// what is behind the model, draws the camo layer and the transparents,
    /// and nothing of the texaccum, lit layers or lights. The control: the
    /// same options without camo fill the texaccum.
    #[test]
    fn camo_replaces_the_texaccum_and_lit_layers() {
        let options = H2FrameOptions { default_lights: true, prt: false, self_shadow: false };
        let camo = H2FrameFeatures { camouflaged: true, point_lights: vec![(0, 1)], ..H2FrameFeatures::default() };
        let frame = h2_object_frame_with([0.0; 3], options, &camo);
        let names: Vec<&str> = frame.stages.iter().map(|stage| stage.name).collect();
        assert_eq!(names, ["clear", "frame copy", "h2 active camo", "h2 transparent"], "a camouflaged object draws no light");
        assert_eq!(frame.stages[2].select.pass, PassFilter::Opaque);
        assert_eq!(frame.stages[2].targets.color, [TargetRef::Ldr]);
        let plain = h2_object_frame_with([0.0; 3], options, &H2FrameFeatures::default());
        assert!(plain.stages.iter().any(|stage| stage.name == "h2 texaccum") && !plain.stages.iter().any(|stage| stage.entry == ACTIVE_CAMO));
    }

    /// The shields draw last, after the transparents, damage before
    /// overshield, each only while its value is above nothing, far to near
    /// (`H2Game::shields`); with camo too.
    #[test]
    fn shields_draw_after_the_transparents_while_on() {
        let options = H2FrameOptions { default_lights: false, prt: false, self_shadow: false };
        let both = h2_object_frame_with([0.0; 3], options, &H2FrameFeatures { shields: [true, true], ..H2FrameFeatures::default() });
        let names: Vec<&str> = both.stages.iter().map(|stage| stage.name).collect();
        assert_eq!(names[names.len() - 3..], ["h2 transparent", "h2 shield damaged", "h2 overshield"]);
        assert!(both.stages[names.len() - 2..].iter().all(|stage| stage.select.pass == PassFilter::Transparent && stage.order == DrawOrder::BackToFront));
        let over = h2_object_frame_with([0.0; 3], options, &H2FrameFeatures { shields: [false, true], ..H2FrameFeatures::default() });
        assert_eq!(over.stages.last().unwrap().entry, SHIELD_LAYERS[1].1);
        assert_eq!(over.stages.len(), both.stages.len() - 1);
        let camo = h2_object_frame_with([0.0; 3], options, &H2FrameFeatures { camouflaged: true, shields: [true, false], ..H2FrameFeatures::default() });
        assert_eq!(camo.stages.last().unwrap().entry, SHIELD_LAYERS[0].1);
        // The control: off, no shield stage.
        let off = h2_object_frame([0.0; 3], options);
        assert!(!off.stages.iter().any(|stage| SHIELD_LAYERS.iter().any(|(_, entry, _)| *entry == stage.entry)));
    }

    /// The object's sphere lights draw after the default lights and before
    /// the hologram layer, each diffuse then specular, again for each
    /// `overbrighten` draw; a slot past the table draws nothing.
    #[test]
    fn object_lights_draw_before_the_hologram_layer() {
        let options = H2FrameOptions { default_lights: true, prt: false, self_shadow: false };
        let features = H2FrameFeatures { point_lights: vec![(0, 2), (3, 1), (MAX_POINT_LIGHTS, 1)], ..H2FrameFeatures::default() };
        let frame = h2_object_frame_with([0.0; 3], options, &features);
        let names: Vec<&str> = frame.stages.iter().map(|stage| stage.name).collect();
        let first = names.iter().position(|name| *name == "h2 point light 0 diffuse").unwrap();
        assert_eq!(names[first - 1], "h2 light 1 specular", "after the default lights");
        assert_eq!(
            names[first..first + 7],
            [
                "h2 point light 0 diffuse",
                "h2 point light 0 specular",
                "h2 point light 0 diffuse",
                "h2 point light 0 specular",
                "h2 point light 3 diffuse",
                "h2 point light 3 specular",
                "h2 hologram"
            ]
        );
        assert_eq!(point_light_entry(MAX_POINT_LIGHTS, false), None);
        let entries: std::collections::HashSet<_> = (0..MAX_POINT_LIGHTS).flat_map(|slot| [point_light_entry(slot, false), point_light_entry(slot, true)]).collect();
        assert_eq!(entries.len(), 2 * MAX_POINT_LIGHTS, "every slot's entries are its own");
        // The control: no light on, no light stage.
        let none = h2_object_frame_with([0.0; 3], options, &H2FrameFeatures::default());
        assert!(!none.stages.iter().any(|stage| stage.name.starts_with("h2 point light")));
    }

    /// The scene's layers: with camo the camo layer, the transparents and
    /// the shields; without, the frame's layers, each sphere light's diffuse
    /// layer (its own contrast's) and specular, then the shields, sorted
    /// only where the GL preview sorts.
    #[test]
    fn the_scene_builds_parts_for_the_layers_it_may_draw() {
        let options = H2FrameOptions { default_lights: false, prt: false, self_shadow: false };
        let lights = DrawnExtras { point_lights: &[(0, Dx9Layer::LightDiffuseLow)], ..DrawnExtras::default() };
        let camo = drawn_layers(options, true, lights);
        let layers: Vec<Dx9Layer> = camo.iter().map(|at| at.layer).collect();
        assert_eq!(layers, [Dx9Layer::ActiveCamo, Dx9Layer::Transparent, Dx9Layer::ShieldDamaged, Dx9Layer::Overshield]);
        assert_eq!(camo.iter().map(|at| at.kind).collect::<Vec<_>>(), [LayerKind::Lit, LayerKind::Transparent, LayerKind::Shield, LayerKind::Shield]);
        let lit = drawn_layers(options, false, lights);
        let light: Vec<&DrawnLayer> = lit.iter().filter(|at| matches!(at.light, LayerLight::Point { .. })).collect();
        assert_eq!(light.len(), 2);
        assert_eq!((light[0].layer, light[0].entry), (Dx9Layer::LightDiffuseLow, EntryName("h2 point light 0 diffuse")));
        assert_eq!((light[1].layer, light[1].entry), (Dx9Layer::LightSpecular, EntryName("h2 point light 0 specular")));
        assert_eq!(light[0].initial_light(), Some(SHADOWED_LIGHT), "a stand-in until the first bake");
        assert!(!lit.iter().any(|at| at.layer == Dx9Layer::ActiveCamo));
        assert_eq!(lit.len(), h2_object_layers(options).len() + 2 + SHIELD_LAYERS.len());
    }

    /// The self shadow (SW-H2b, `draw_dx9_passes`): without the default
    /// lights, after the lightmap and PRT layers, the caster into the map
    /// (depth only, cleared far), the mask (reference 1), then the lightmap
    /// and PRT layers again where the stencil is 1, before the environment;
    /// the map is target 2. With the default lights, the caster and mask
    /// just before light 0, nothing drawn again. The control: off, no
    /// shadow stage and no map.
    #[test]
    fn the_self_shadow_marks_then_relights() {
        let options = H2FrameOptions { default_lights: false, prt: true, self_shadow: true };
        let frame = h2_object_frame([0.0; 3], options);
        let names: Vec<&str> = frame.stages.iter().map(|stage| stage.name).collect();
        let at = |name: &str| names.iter().position(|known| *known == name).unwrap_or_else(|| panic!("no {name} in {names:?}"));
        let caster = at("h2 shadow caster");
        assert!(at("h2 prt") < caster);
        assert_eq!(names[caster..caster + 5], ["h2 shadow caster", "h2 shadow mask", "h2 lightmap shadowed", "h2 prt shadowed", "h2 environment"]);
        let stage = &frame.stages[caster];
        assert!(stage.targets.color.is_empty());
        assert_eq!(stage.targets.depth, Some(SHADOW_MAP_TARGET));
        assert_eq!(stage.clear.unwrap().depth, Some(DEPTH_CLEAR));
        assert!(frame.stages[caster + 1..caster + 4].iter().all(|stage| stage.stencil_reference == 1));
        assert_eq!(frame.target_named("shadow map"), Some(SHADOW_MAP_TARGET));
        assert_eq!(frame.targets[2].format, SHADOW_MAP_FORMAT);
        let lit = h2_object_frame([0.0; 3], H2FrameOptions { default_lights: true, prt: false, self_shadow: true });
        let names: Vec<&str> = lit.stages.iter().map(|stage| stage.name).collect();
        let mask = names.iter().position(|name| *name == "h2 shadow mask").unwrap();
        assert_eq!(names[mask + 1], "h2 light 0 diffuse");
        assert_eq!(lit.stages[mask + 1].stencil_reference, 0, "light 0 where the stencil is 0");
        assert!(!names.contains(&"h2 lightmap shadowed"));
        let off = h2_object_frame([0.0; 3], H2FrameOptions { self_shadow: false, ..options });
        assert!(!off.stages.iter().any(|stage| stage.entry == SHADOW_CASTER || stage.entry == SHADOW_MASK));
        assert_eq!(off.targets.len(), 2);
        // Camouflaged, no shadow either.
        let camo = h2_object_frame_with([0.0; 3], options, &H2FrameFeatures { camouflaged: true, ..H2FrameFeatures::default() });
        assert!(!camo.stages.iter().any(|stage| stage.entry == SHADOW_CASTER) && camo.targets.len() == 2);
    }

    /// The gel lights (SW-H2b, `draw_h2_gel_lights`) draw after the sphere
    /// lights and before the hologram layer: a specular one its mask then
    /// its frustum layer, per `overbrighten` draw; a plain one its gel
    /// layer; then the alpha filled again after a mask. The controls: no
    /// masked light, or no screen quad, no fill; no gel light, no stage.
    #[test]
    fn gel_lights_mask_then_light_before_the_hologram() {
        let options = H2FrameOptions { default_lights: false, prt: false, self_shadow: false };
        let screen = Some(H2ScreenOn { instance: 1, view: View { size: [64, 64], ..View::default() } });
        let gels = vec![H2GelOn { slot: 0, draws: 2, specular: true }, H2GelOn { slot: 1, draws: 1, specular: false }];
        let features = H2FrameFeatures { point_lights: vec![(0, 1)], gel_lights: gels.clone(), screen, ..H2FrameFeatures::default() };
        let frame = h2_object_frame_with([0.0; 3], options, &features);
        let names: Vec<&str> = frame.stages.iter().map(|stage| stage.name).collect();
        let first = names.iter().position(|name| *name == "h2 gel light 0 mask").unwrap();
        assert_eq!(names[first - 1], "h2 point light 0 specular", "after the sphere lights");
        assert_eq!(
            names[first..first + 6],
            ["h2 gel light 0 mask", "h2 gel light 0 frustum", "h2 gel light 0 frustum", "h2 gel light 1 gel", "h2 gel alpha fill", "h2 hologram"]
        );
        let fill = &frame.stages[first + 4];
        assert_eq!((fill.entry, fill.select.tags, fill.targets.depth), (ALPHA_FILL, super::super::screen::H2_SCREEN, None));
        assert_eq!(fill.view.as_ref().and_then(|own| own.visible.as_ref()).map(|visible| visible.instances.clone()), Some(vec![(1, 1.0)]));
        let plain_only = H2FrameFeatures { gel_lights: vec![gels[1]], screen, ..H2FrameFeatures::default() };
        assert!(!h2_object_frame_with([0.0; 3], options, &plain_only).stages.iter().any(|stage| stage.entry == ALPHA_FILL));
        let no_quad = H2FrameFeatures { gel_lights: gels, ..H2FrameFeatures::default() };
        assert!(!h2_object_frame_with([0.0; 3], options, &no_quad).stages.iter().any(|stage| stage.entry == ALPHA_FILL));
        assert!(!h2_object_frame([0.0; 3], options).stages.iter().any(|stage| stage.name.starts_with("h2 gel")));
        let entries: std::collections::HashSet<_> = (0..MAX_GEL_LIGHTS).flat_map(|slot| GelRole::ALL.map(|role| gel_light_entry(slot, role))).collect();
        assert_eq!(entries.len(), 3 * MAX_GEL_LIGHTS, "every slot's entries are its own");
        assert_eq!(gel_light_entry(MAX_GEL_LIGHTS, GelRole::Mask), None);
    }

    /// F3-H2CE: the slots' own draw (`Dx9Pipeline::shade` →
    /// `draw_slot_batches`) comes right after the clear and before the frame
    /// copy (`copy_dx9_frame` keeps what it drew), on the plain look's model
    /// through its shaded entry, and nowhere else. The control: with no
    /// slot batches there is no such stage and the copy follows the clear.
    #[test]
    fn the_slots_draw_before_the_frame_copy() {
        let options = H2FrameOptions { default_lights: false, prt: false, self_shadow: false };
        let with = h2_object_frame_with([0.0; 3], options, &H2FrameFeatures { slots: true, ..H2FrameFeatures::default() });
        let names: Vec<&str> = with.stages.iter().map(|stage| stage.name).collect();
        assert_eq!(names[..3], ["clear", "h2 slots", "frame copy"]);
        assert_eq!((with.stages[1].select.tags, with.stages[1].entry), (PLAIN_MODEL, SHADED));
        assert_eq!(with.stages.iter().filter(|stage| stage.select.tags == PLAIN_MODEL).count(), 1);
        let without = h2_object_frame([0.0; 3], options);
        let names: Vec<&str> = without.stages.iter().map(|stage| stage.name).collect();
        assert_eq!(names[..2], ["clear", "frame copy"]);
        assert!(!names.contains(&"h2 slots"));
    }

    /// The bloom (SW-H2b, `draw_h2_bloom`) comes last: alpha cleared to 0
    /// on the screen quad, the bloom layer, the hologram bloom layer while
    /// on, then the chain (resolve, threshold, copies, blurs, composite);
    /// the bloom's targets at places 3 to 7 behind a placeholder at 2. The
    /// controls: no bloom, or no screen quad, no bloom stage.
    #[test]
    fn the_bloom_follows_the_shields() {
        let options = H2FrameOptions { default_lights: false, prt: false, self_shadow: false };
        let screen = Some(H2ScreenOn { instance: 1, view: View { size: [640, 480], ..View::default() } });
        let bloom = Some(H2BloomOn { size: [640, 480], hologram: true });
        let frame = h2_object_frame_with([0.0; 3], options, &H2FrameFeatures { shields: [true, false], screen, bloom, ..H2FrameFeatures::default() });
        let names: Vec<&str> = frame.stages.iter().map(|stage| stage.name).collect();
        let clear = names.iter().position(|name| *name == "h2 bloom alpha clear").unwrap();
        assert_eq!(names[clear - 1], "h2 shield damaged");
        assert_eq!(names[clear + 1..clear + 4], ["h2 bloom layer", "h2 hologram bloom", "resolve"]);
        let chain: Vec<&str> = super::super::object_screen::BLOOM_PASSES.iter().map(|(entry, ..)| entry.0).collect();
        assert_eq!(names[clear + 4..], chain[..]);
        assert_eq!(frame.stages[clear + 1].select.pass, PassFilter::Transparent);
        assert_eq!(frame.targets.len(), 8);
        assert_eq!(frame.targets[2].name, "unused");
        assert_eq!(frame.target_named("bloom primary"), Some(TargetRef::Frame(6)));
        let held = h2_object_frame_with([0.0; 3], options, &H2FrameFeatures { screen, bloom: Some(H2BloomOn { size: [640, 480], hologram: false }), ..H2FrameFeatures::default() });
        assert!(!held.stages.iter().any(|stage| stage.entry == HOLOGRAM_BLOOM));
        let no_quad = h2_object_frame_with([0.0; 3], options, &H2FrameFeatures { bloom, ..H2FrameFeatures::default() });
        assert!(!no_quad.stages.iter().any(|stage| stage.entry == BLOOM_LAYER) && no_quad.targets.len() == 2);
        assert!(!h2_object_frame([0.0; 3], options).stages.iter().any(|stage| stage.name == "resolve"));
    }

    /// The sprites (SW-SP) draw after the shields and before the bloom's
    /// alpha clear, the depth read-only; the control: a frame without them
    /// has no sprite stage.
    #[test]
    fn the_sprites_draw_between_the_shields_and_the_bloom() {
        use super::super::object_sprites::H2_OBJECT_SPRITES;
        let options = H2FrameOptions { default_lights: false, prt: false, self_shadow: false };
        let screen = Some(H2ScreenOn { instance: 1, view: View { size: [640, 480], ..View::default() } });
        let bloom = Some(H2BloomOn { size: [640, 480], hologram: false });
        let features = H2FrameFeatures { shields: [true, false], screen, bloom, sprites: true, ..H2FrameFeatures::default() };
        let frame = h2_object_frame_with([0.0; 3], options, &features);
        let names: Vec<&str> = frame.stages.iter().map(|stage| stage.name).collect();
        let at = frame.stages.iter().position(|stage| stage.entry == H2_OBJECT_SPRITES).expect("a sprite stage");
        assert_eq!((names[at - 1], names[at + 1]), ("h2 shield damaged", "h2 bloom alpha clear"));
        assert!(frame.stages[at].depth_read_only);
        let without = h2_object_frame_with([0.0; 3], options, &H2FrameFeatures { sprites: false, ..features });
        assert!(!without.stages.iter().any(|stage| stage.entry == H2_OBJECT_SPRITES));
    }

    /// SW-H2CE: the particle systems draw first in the sprite pass
    /// (`draw_dx9_particles` before `draw_before_antennas`): after the
    /// shields, before the sprites, into the picture, the depth read only;
    /// the control: a frame without them has no particle stage.
    #[test]
    fn the_particles_draw_before_the_sprites() {
        use super::super::object_sprites::H2_OBJECT_SPRITES;
        use crate::app::model_preview::next::effects::layer::PARTICLES;
        let options = H2FrameOptions { default_lights: false, prt: false, self_shadow: false };
        let features = H2FrameFeatures { shields: [false, true], sprites: true, particles: true, ..H2FrameFeatures::default() };
        let frame = h2_object_frame_with([0.0; 3], options, &features);
        let names: Vec<&str> = frame.stages.iter().map(|stage| stage.name).collect();
        let at = names.iter().position(|name| *name == "particles").expect("a particle stage");
        assert_eq!(names[at - 1], "h2 overshield");
        assert_eq!(frame.stages[at + 1].entry, H2_OBJECT_SPRITES);
        let stage = &frame.stages[at];
        assert_eq!((stage.targets.color.as_slice(), stage.targets.depth, stage.select.tags, stage.depth_read_only), (&[TargetRef::Ldr][..], Some(TargetRef::Depth), PARTICLES, true));
        let without = h2_object_frame_with([0.0; 3], options, &H2FrameFeatures { particles: false, ..features });
        assert!(!without.stages.iter().any(|stage| stage.name == "particles"));
    }

    /// The scene's extra layers (SW-H2b): the self shadow's (the mask
    /// marking, the lightmap and PRT again testing, under the shadowed
    /// light), light 0 testing under the default lights, each gel light's
    /// three under a stand-in light, the bloom layers sorted where they
    /// replace the slots. The controls: none of them without their option.
    #[test]
    fn the_scene_builds_the_shadow_gel_and_bloom_layers() {
        let options = H2FrameOptions { default_lights: false, prt: true, self_shadow: true };
        let drawn = drawn_layers(options, false, DrawnExtras { gel_lights: 2, bloom: true, ..DrawnExtras::default() });
        let find = |entry: EntryName| *drawn.iter().find(|at| at.entry == entry).unwrap_or_else(|| panic!("no {entry:?}"));
        assert_eq!(find(SHADOW_MASK).stencil, stencil_mark());
        assert_eq!(find(SHADOW_CASTER).stencil, StencilKey::NONE);
        let relit = find(LIGHTMAP_SHADOWED);
        assert_eq!((relit.layer, relit.light, relit.stencil), (Dx9Layer::ObjectLightmap, LayerLight::Shadowed, stencil_equal()));
        assert_eq!(relit.initial_light(), Some(SHADOWED_LIGHT));
        assert_eq!(find(PRT_SHADOWED).layer, Dx9Layer::Prt);
        let gel = find(gel_light_entry(1, GelRole::Frustum).unwrap());
        assert_eq!((gel.layer, gel.light, gel.initial_light()), (Dx9Layer::LightFrustum, LayerLight::Gel { slot: 1 }, Some(SHADOWED_LIGHT)));
        assert_eq!(find(gel_light_entry(0, GelRole::Mask).unwrap()).layer, Dx9Layer::GelMask);
        assert_eq!((find(BLOOM_LAYER).kind, find(HOLOGRAM_BLOOM).layer), (LayerKind::Shield, Dx9Layer::HologramBloom));
        // The shadowed relighting is a replacing layer's twin, never its
        // stand-in: the readiness lookups find only the plain layer.
        assert_eq!(drawn.iter().filter(|at| at.layer == Dx9Layer::ObjectLightmap && at.light == LayerLight::None).count(), 1);
        let lit = drawn_layers(H2FrameOptions { default_lights: true, ..options }, false, DrawnExtras::default());
        let light = |entry: &'static str| lit.iter().find(|at| at.entry == EntryName(entry)).unwrap().stencil;
        assert_eq!((light("h2 light 0 diffuse"), light("h2 light 0 specular"), light("h2 light 1 diffuse")), (stencil_equal(), stencil_equal(), StencilKey::NONE));
        assert!(!lit.iter().any(|at| at.entry == LIGHTMAP_SHADOWED));
        let off = drawn_layers(H2FrameOptions { self_shadow: false, ..options }, false, DrawnExtras::default());
        assert!(off.iter().all(|at| at.stencil == StencilKey::NONE && at.entry != SHADOW_CASTER && at.entry != BLOOM_LAYER));
        assert!(!off.iter().any(|at| matches!(at.light, LayerLight::Gel { .. })));
        let camo = drawn_layers(options, true, DrawnExtras { gel_lights: 2, bloom: true, ..DrawnExtras::default() });
        assert!(!camo.iter().any(|at| at.entry == SHADOW_CASTER || matches!(at.light, LayerLight::Gel { .. })), "camo draws no shadow or light");
        assert!(camo.iter().any(|at| at.entry == BLOOM_LAYER), "the bloom blooms a camouflaged object too");
    }

    /// A Halo 2 kit object's frame, as the GL preview's gate shoots it.
    #[cfg(any(target_os = "macos", windows))]
    pub(in crate::app::model_preview) fn kit_frame(source: &crate::core::source::TagSource, model: &str, kind: &str) -> ModelGpuFrame {
        use crate::app::model_preview::harness::shot::shot_frame;
        let (shot, options) = gate::shot(model, kind);
        shot_frame(source, &shot, &options).frame
    }

    /// The kit's objects build: some parts on every gate object, each part's
    /// material answering its own stage's entry and no other, and the
    /// materials of one preview material and layer in pass order.
    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn kit_objects_build_one_part_per_pass() {
        use crate::app::model_preview::harness::kit::kit_source;
        use blam_render::render_methods::render_method_submit::VertexKind;
        use crate::core::game::GameId;
        let Some(source) = kit_source(GameId::Halo2) else {
            eprintln!("kit_objects_build_one_part_per_pass: kit skipped (no Halo 2 kit)");
            return;
        };
        for (model, kind) in GATE_OBJECTS {
            let frame = kit_frame(&source, model, kind);
            let built = h2_object_scene(&frame).unwrap();
            let parts = &built.scene.meshes[0].desc.parts;
            eprintln!("NOTE {model}: {} pass materials, {} parts; {:?}", built.materials.len(), parts.len(), built.notes);
            assert!(!parts.is_empty(), "{model}: no part");
            // Every layer the scene may draw on: camo as built, both
            // shields and every sphere light on.
            // Every gel light both ways: masked with its frustum layer, and
            // with its gel layer.
            let gel_lights = (0..built.gel_lights.len()).flat_map(|slot| [H2GelOn { slot, draws: 1, specular: true }, H2GelOn { slot, draws: 1, specular: false }]).collect();
            let screen = built.screen.map(|instance| H2ScreenOn { instance, view: View { size: [64, 64], ..View::default() } });
            let bloom = built.bloom.as_ref().map(|_| H2BloomOn { size: [64, 64], hologram: true });
            let every = H2FrameFeatures {
                camouflaged: built.camouflaged,
                shields: [true; 2],
                point_lights: (0..built.point_lights.len()).map(|slot| (slot, 1)).collect(),
                gel_lights,
                screen,
                bloom,
                sprites: built.sprites.is_some(),
                particles: built.particles.is_some(),
                slots: built.slots.is_some(),
            };
            let desc = h2_object_frame_with(frame.background, built.options, &every);
            for part in parts {
                let material = &built.scene.materials[part.material.0 as usize].passes;
                let answering: Vec<&str> = desc
                    .stages
                    .iter()
                    .filter(|stage| matches!(stage.kind, StageKind::Draw) && material.pass(stage.entry, VertexKind::Rigid).is_some())
                    .map(|stage| stage.name)
                    .collect();
                assert_eq!(answering.len(), 1, "{model}: a part's material answers {answering:?}");
            }
        }
    }

    /// The gate: Halo 2 objects drawn by the GL preview and by this frame from
    /// the same loaded frame and camera, in the plain look (Game Shaders on,
    /// Default Lights off, PRT off, the object's own lights, flares, light
    /// volumes, contrails, liquids, particles and antennas dropped from both,
    /// no bloom, shadow or camo), compared as R-B's Reach gate compares: a
    /// pixel matches when every channel is within one 8-bit step; over the
    /// pixels either picture draws at least [`DRAWN_MATCH`] must match. The
    /// control, which must fail it, is the frame from a camera turned 0.3
    /// radians.
    #[cfg(any(target_os = "macos", windows))]
    pub(in crate::app::model_preview) mod gate {
        #[cfg_attr(not(target_os = "macos"), allow(unused_imports, reason = "used only by the macOS-only tests"))]
        use super::*;
        #[cfg_attr(not(target_os = "macos"), allow(unused_imports, reason = "used only by the macOS-only tests"))]
        use crate::app::model_preview::harness::shot::{SHOT_SIZE, Shot, ShotOptions};
        use crate::core::game::GameId;

        /// The gate's shot of `model` and its options.
        pub(in crate::app::model_preview) fn shot(model: &str, kind: &str) -> (Shot, ShotOptions) {
            let shot = Shot { model: model.to_owned(), shaders: true, lights: false, yaw: 0.6, pitch: 0.25, kind: Some(kind.to_owned()) };
            let mut options = ShotOptions::new(GameId::Halo2);
            options.no_prt = true;
            options.dropped = ["h2.flares", "h2.point_lights", "h2.gel_lights", "h2.light_volumes", "h2.contrails", "h2.liquids", "particles", "antennas"]
                .map(str::to_owned)
                .to_vec();
            (shot, options)
        }

        #[cfg(target_os = "macos")]
        mod shoot {
            use super::*;
            use crate::app::model_preview::harness::kit::kit_source;
            use crate::app::model_preview::harness::shot::shot_frame;
            use crate::app::model_preview::next::harness::object_goldens::golden_pixels;
            use blam_render::cache::Budget;
            use blam_render::cache::ResourceCaches;
            use blam_sim::render::render_view::View;
            use blam_render::rasterizer::Gpu;
            use blam_render::rasterizer::SceneTargets;
            use blam_render::rasterizer::read_back_rgba8;
            use blam_render::harness::device;
            use blam_render::harness::gates::compare;
            use blam_render::harness::shot::shoot_into;
            use crate::app::model_preview::next::games::halo2::level_frame::{H2Bloom, RESOLVED_TARGET, bloom_size, blur_kernels, entries};
            use crate::app::model_preview::next::games::halo2::object_screen::BLOOM_PASSES;
            use blam_shade::dxbc::Role;
            use blam_render::render::render_plain_object::grid_stage;
            use blam_render::render::render_plain_object::plain_object_scene;
            use blam_render::render::FrameStats;
            use blam_render::render::run_frame;

            const DRAWN_MATCH: f64 = 0.98;
            const TOLERANCE: f32 = 1.5 / 255.0;

            fn draw_scene(gpu: &Gpu, caches: &mut ResourceCaches, desc: &FrameDesc, built: &H2ObjectScene, view: &View) -> (Vec<u8>, FrameStats) {
                draw_in(gpu, caches, desc, &built.scene, &built.visible(), view)
            }

            fn draw_in(gpu: &Gpu, caches: &mut ResourceCaches, desc: &FrameDesc, scene: &Scene, visible: &VisibleSet, view: &View) -> (Vec<u8>, FrameStats) {
                let targets = SceneTargets::new(gpu, SHOT_SIZE);
                let mut last = None;
                for _ in 0..8 {
                    let shot = shoot_into(gpu, &targets, |encoder| run_frame(gpu, desc, scene, visible, caches, view, encoder, &targets));
                    let settled = shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0;
                    last = Some((shot.ldr, shot.stats));
                    if settled {
                        break;
                    }
                    caches.pipelines.wait_idle();
                }
                last.expect("at least one round")
            }

            /// The scene's materials past its pass materials (the screen
            /// quad's), for a scene rebuilt from its parts.
            fn extra_entries(built: &H2ObjectScene) -> impl Iterator<Item = MaterialEntry> + '_ {
                built.scene.materials[built.materials.len()..].iter().map(|entry| MaterialEntry { passes: entry.passes.clone() })
            }

            /// The scene's meshes past the model's (the screen quad).
            fn rest_meshes(built: &H2ObjectScene) -> impl Iterator<Item = MeshEntry> + '_ {
                built.scene.meshes[1..].iter().map(|mesh| MeshEntry { desc: mesh.desc.clone() })
            }

            fn drawn_match(gl: &[u8], wgpu: &[u8], background: [u8; 3]) -> (usize, usize) {
                let drawn = |pixel: &[u8]| pixel[..3].iter().zip(background).any(|(channel, clear)| channel.abs_diff(clear) > 1);
                let (mut union, mut matched) = (0, 0);
                for (a, b) in gl.as_chunks::<4>().0.iter().zip(wgpu.as_chunks::<4>().0.iter()) {
                    if drawn(a) || drawn(b) {
                        union += 1;
                        if a.iter().zip(b).all(|(x, y)| f32::from(x.abs_diff(*y)) / 255.0 <= TOLERANCE) {
                            matched += 1;
                        }
                    }
                }
                (union, matched)
            }

            /// Mean ours − GL per channel, in steps, over every pixel either
            /// picture draws (not only the misses, whose mean is at least a
            /// step by selection).
            fn mean_difference(gl: &[u8], ours: &[u8], background: [u8; 3]) -> [f64; 3] {
                let drawn = |pixel: &[u8]| pixel[..3].iter().zip(background).any(|(channel, clear)| channel.abs_diff(clear) > 1);
                let (mut count, mut sum) = (0usize, [0i64; 3]);
                for (a, b) in gl.as_chunks::<4>().0.iter().zip(ours.as_chunks::<4>().0.iter()) {
                    if drawn(a) || drawn(b) {
                        count += 1;
                        for (c, total) in sum.iter_mut().enumerate() {
                            *total += i64::from(b[c]) - i64::from(a[c]);
                        }
                    }
                }
                sum.map(|total| total as f64 / count.max(1) as f64)
            }

            /// The same frame with the maps' generated chains breaking exact
            /// half ties down and to even (the GL driver's
            /// `glGenerateMipmap` breaks them its own way; ours round up):
            /// if the bias is the chain's, its mean moves with the rule.
            #[allow(clippy::too_many_arguments)]
            fn ties(model: &str, built: &H2ObjectScene, gpu: &Gpu, caches: &mut ResourceCaches, desc: &FrameDesc, view: &View, gl: &[u8], ours: &[u8], background: [u8; 3]) {
                use crate::app::model_preview::next::games::halo2::materials::MipTies;
                let (union, matched) = drawn_match(gl, ours, background);
                eprintln!(
                    "NOTE {model}: mip ties Up (drawn): {:.2}% match, mean ours−GL over drawn {:.3?} steps",
                    100.0 * matched as f64 / union.max(1) as f64,
                    mean_difference(gl, ours, background)
                );
                for rule in [MipTies::Down, MipTies::Even] {
                    let scene = Scene {
                        meshes: built.scene.meshes.iter().map(|mesh| MeshEntry { desc: mesh.desc.clone() }).collect(),
                        instances: built.scene.instances.clone(),
                        objects: Vec::new(),
                        materials: built.materials.iter().map(|(_, material)| MaterialEntry { passes: Arc::new(material.retied(rule)) as Arc<dyn MaterialPasses> }).chain(extra_entries(built)).collect(),
                        constants: Default::default(),
                        bounds: built.scene.bounds,
                        moving: Default::default(),
                    };
                    let (retied, _) = draw_in(gpu, caches, desc, &scene, &built.visible(), view);
                    let (union, matched) = drawn_match(gl, &retied, background);
                    eprintln!(
                        "NOTE {model}: mip ties {rule:?}: {:.2}% match, mean ours−GL over drawn {:.3?} steps",
                        100.0 * matched as f64 / union.max(1) as f64,
                        mean_difference(gl, &retied, background)
                    );
                }
            }

            /// Where the misses are (LV-2, as B-5 broke Halo 3's down): the
            /// pixels only the GL picture draws, only ours draws, and both draw
            /// but differ; then per preview material, the differing pixels that
            /// leaving that material's parts out changes (its shader and the
            /// layers of its passes), largest first.
            #[allow(clippy::too_many_arguments)]
            fn breakdown(model: &str, built: &H2ObjectScene, frame: &ModelGpuFrame, gpu: &Gpu, caches: &mut ResourceCaches, desc: &FrameDesc, view: &View, gl: &[u8], ours: &[u8], background: [u8; 3]) {
                let drawn = |pixel: &[u8]| pixel[..3].iter().zip(background).any(|(channel, clear)| channel.abs_diff(clear) > 1);
                let tolerance = (TOLERANCE * 255.0).floor() as u8;
                let differs = |at: usize| gl[at * 4..at * 4 + 4].iter().zip(&ours[at * 4..at * 4 + 4]).any(|(x, y)| x.abs_diff(*y) > tolerance);
                let (mut gl_only, mut ours_only, mut both) = (0usize, 0usize, 0usize);
                for at in 0..ours.len() / 4 {
                    if !differs(at) {
                        continue;
                    }
                    match (drawn(&gl[at * 4..at * 4 + 4]), drawn(&ours[at * 4..at * 4 + 4])) {
                        (true, false) => gl_only += 1,
                        (false, true) => ours_only += 1,
                        _ => both += 1,
                    }
                }
                eprintln!("NOTE {model}: misses: {gl_only} only the GL preview draws, {ours_only} only ours draws, {both} both draw and differ");
                let mut owners: Vec<usize> = built.materials.iter().map(|(owner, _)| *owner).collect();
                owners.sort_unstable();
                owners.dedup();
                let mut counted = vec![false; ours.len() / 4];
                let mut lines = Vec::new();
                for owner in owners {
                    let desc_mesh = &built.scene.meshes[0].desc;
                    let parts = desc_mesh
                        .parts
                        .iter()
                        .filter(|part| built.materials.get(part.material.0 as usize).is_none_or(|(o, _)| *o != owner))
                        .cloned()
                        .collect();
                    let scene = Scene {
                        meshes: std::iter::once(MeshEntry { desc: MeshDesc { parts, ..desc_mesh.clone() } }).chain(rest_meshes(built)).collect(),
                        instances: built.scene.instances.clone(),
                        objects: Vec::new(),
                        materials: built.materials.iter().map(|(_, material)| MaterialEntry { passes: material.clone() as Arc<dyn MaterialPasses> }).chain(extra_entries(built)).collect(),
                        constants: Default::default(),
                        bounds: built.scene.bounds,
                        moving: Default::default(),
                    };
                    let (missing, _) = draw_in(gpu, caches, desc, &scene, &built.visible(), view);
                    let mut owned = 0;
                    for (at, seen) in counted.iter_mut().enumerate() {
                        if !*seen && ours[at * 4..at * 4 + 4] != missing[at * 4..at * 4 + 4] {
                            *seen = true;
                            owned += usize::from(differs(at));
                        }
                    }
                    if owned > 0 {
                        let path = frame.preview.materials.get(owner).map_or("?", |known| known.shader_path.as_str());
                        let entries: Vec<&str> = built.materials.iter().filter(|(o, _)| *o == owner).map(|(_, m)| m.entry().0).collect();
                        lines.push((owned, format!("{path} {entries:?}")));
                    }
                }
                lines.sort_by_key(|a| std::cmp::Reverse(a.0));
                for (owned, line) in lines.iter().take(12) {
                    eprintln!("NOTE {model}:   {owned} differing pixels: {line}");
                }
                // Per pass, not exclusive (a texaccum pass touches every pixel
                // its material's later layers read): the differing pixels the
                // pass changes, and over them the mean of ours − GL per channel
                // (darker or brighter, and in which hue), with the pass's layer,
                // stage and blend.
                let desc_mesh = &built.scene.meshes[0].desc;
                let mut passes = Vec::new();
                for (index, (owner, material)) in built.materials.iter().enumerate() {
                    let parts = desc_mesh.parts.iter().filter(|part| part.material.0 as usize != index).cloned().collect();
                    let scene = Scene {
                        meshes: std::iter::once(MeshEntry { desc: MeshDesc { parts, ..desc_mesh.clone() } }).chain(rest_meshes(built)).collect(),
                        instances: built.scene.instances.clone(),
                        objects: Vec::new(),
                        materials: built.materials.iter().map(|(_, material)| MaterialEntry { passes: material.clone() as Arc<dyn MaterialPasses> }).chain(extra_entries(built)).collect(),
                        constants: Default::default(),
                        bounds: built.scene.bounds,
                        moving: Default::default(),
                    };
                    let (missing, _) = draw_in(gpu, caches, desc, &scene, &built.visible(), view);
                    let (mut touched, mut wrong, mut sum) = (0usize, 0usize, [0i64; 3]);
                    for at in 0..ours.len() / 4 {
                        if ours[at * 4..at * 4 + 4] == missing[at * 4..at * 4 + 4] {
                            continue;
                        }
                        touched += 1;
                        if differs(at) {
                            wrong += 1;
                            for (c, total) in sum.iter_mut().enumerate() {
                                *total += i64::from(ours[at * 4 + c]) - i64::from(gl[at * 4 + c]);
                            }
                        }
                    }
                    if wrong > 0 {
                        let mean = sum.map(|total| total as f64 / wrong as f64);
                        let path = frame.preview.materials.get(*owner).map_or("?", |known| known.shader_path.as_str());
                        passes.push((wrong, format!("{path} {} {}: touches {touched}, mean ours−GL {mean:.1?}", material.entry().0, material.describe())));
                    }
                }
                passes.sort_by_key(|a| std::cmp::Reverse(a.0));
                for (wrong, line) in passes.iter().take(16) {
                    eprintln!("NOTE {model}:   pass: {wrong} differing: {line}");
                }
            }

            #[test]
            fn halo2_objects_match_the_gl_preview() {
                let Some(source) = kit_source(GameId::Halo2) else {
                    eprintln!("halo2_objects_match_the_gl_preview: kit skipped (no Halo 2 kit)");
                    return;
                };
                let Some(gpu) = device::gpu_for("halo2_objects_match_the_gl_preview") else {
                    return;
                };
                let mut failures = Vec::new();
                for (model, kind) in GATE_OBJECTS {
                    let (shot, options) = shot(model, kind);
                    let loaded = shot_frame(&source, &shot, &options);
                    let frame = &loaded.frame;
                    let built = match h2_object_scene(frame) {
                        Ok(built) => built,
                        Err(why) => {
                            failures.push(format!("{model}: the scene did not build: {why}"));
                            continue;
                        }
                    };
                    for note in &built.notes {
                        eprintln!("NOTE {model}: {note}");
                    }
                    eprintln!("NOTE {model}: {} pass materials, {} parts", built.materials.len(), built.scene.meshes[0].desc.parts.len());
                    built.bake(frame, SHOT_SIZE);
                    let view = View::of_orbit(&frame.camera, SHOT_SIZE);
                    let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
                    let desc = built.frame_desc(frame);
                    let (ours, stats) = draw_scene(gpu, &mut caches, &desc, &built, &view);
                    let gl = golden_pixels("halo2_objects", &shot, &options, &ours);
                    eprintln!(
                        "NOTE {model}: {} draws, {} waiting, {} failed, {} layout mismatches, {} missing textures, {} frame textures, errors {:?}",
                        stats.draws, stats.draws_waiting, stats.pipelines_failed, stats.layout_mismatches, stats.missing_textures, stats.frame_textures, stats.errors
                    );
                    let background = frame.background.map(|channel| (channel * 255.0).round() as u8);
                    let whole = compare(&gl, &ours, TOLERANCE);
                    let (union, matched) = drawn_match(&gl, &ours, background);
                    let drawn = matched as f64 / union.max(1) as f64;
                    eprintln!(
                        "NOTE {model}: {} of {} pixels within {TOLERANCE}, largest {:.4}; drawn: {matched} of {union} ({:.2}%)",
                        whole.pixels - whole.differing,
                        whole.pixels,
                        whole.max,
                        100.0 * drawn
                    );
                    if drawn < DRAWN_MATCH {
                        ties(model, &built, gpu, &mut caches, &desc, &view, &gl, &ours, background);
                        breakdown(model, &built, frame, gpu, &mut caches, &desc, &view, &gl, &ours, background);
                    }
                    let mut turned = frame.clone();
                    turned.camera.yaw += 0.3;
                    built.bake(&turned, SHOT_SIZE);
                    let (control, _) = draw_scene(gpu, &mut caches, &desc, &built, &View::of_orbit(&turned.camera, SHOT_SIZE));
                    let (control_union, control_matched) = drawn_match(&gl, &control, background);
                    let control_drawn = control_matched as f64 / control_union.max(1) as f64;
                    eprintln!("NOTE {model}: control (turned 0.3 rad) drawn match {:.2}%", 100.0 * control_drawn);
                    if stats.draws == 0 {
                        failures.push(format!("{model}: the wgpu picture drew nothing"));
                        continue;
                    }
                    if stats.pipelines_failed > 0 || !stats.errors.is_empty() {
                        failures.push(format!("{model}: {} pipelines failed: {:?}", stats.pipelines_failed, stats.errors));
                    }
                    if union < 1000 {
                        failures.push(format!("{model}: only {union} pixels drawn"));
                    }
                    if drawn < DRAWN_MATCH {
                        failures.push(format!("{model}: {:.2}% of drawn pixels match, under {:.0}%", 100.0 * drawn, 100.0 * DRAWN_MATCH));
                    }
                    if control_drawn >= DRAWN_MATCH {
                        failures.push(format!("{model}: the turned control matched {:.2}%: the gate cannot tell a wrong picture", 100.0 * control_drawn));
                    }
                }
                assert!(failures.is_empty(), "{}", failures.join("\n"));
            }

            /// A feature's shot (SW-H2): the shot and the gate's options
            /// changed by `set` (which name its golden), the frame they
            /// load, and the scene built from that frame.
            struct FeatureShot {
                shot: Shot,
                options: ShotOptions,
                frame: ModelGpuFrame,
                built: H2ObjectScene,
            }

            fn feature_shot(source: &crate::core::source::TagSource, model: &str, kind: &str, set: &dyn Fn(&mut ShotOptions)) -> Result<FeatureShot, String> {
                let (shot, mut options) = shot(model, kind);
                set(&mut options);
                let frame = shot_frame(source, &shot, &options).frame;
                let built = h2_object_scene_with(&frame, Some(source)).map_err(|why| format!("{model}: the scene did not build: {why}"))?;
                for note in &built.notes {
                    eprintln!("NOTE {model}: {note}");
                }
                Ok(FeatureShot { shot, options, frame, built })
            }

            /// What a feature's control draws: another scene and the frame
            /// it draws, or the shot's scene through a frame without the
            /// feature.
            enum Off {
                Scene(Box<H2ObjectScene>, Box<ModelGpuFrame>),
                Desc(Box<FrameDesc>),
            }

            /// The fewest pixels a feature must change for its gate to
            /// judge it: fewer, and the gate would agree with anything.
            const MIN_FEATURE_PIXELS: usize = 200;

            /// What a gate says when it has nothing to judge (too few
            /// pixels changed, or nothing drawn): the callers that sweep
            /// candidates skip such a one, said.
            const CANNOT_SEE: &str = "the gate cannot see it";

            /// `desc` drawn over the ground grid when `frame` shows it (SF-H2CE):
            /// the GL preview lays the grid first, depth tested and written
            /// (`renderer/core.rs`), so the frame copy the camo refracts holds
            /// it. Here the plain scene's grid (SW-2's `grid_stage`, gated
            /// against the GL grid by the plain object gate) is merged into
            /// the scene and drawn right after the clear (before the slots'
            /// own draw, as GL); without the grid, [`draw_scene`]. The plain
            /// scene is built with no batches (F3-H2CE): its model would
            /// answer the slots' stage, which draws the scene's own.
            fn draw_feature(gpu: &Gpu, caches: &mut ResourceCaches, desc: &FrameDesc, built: &H2ObjectScene, frame: &ModelGpuFrame, view: &View) -> (Vec<u8>, FrameStats) {
                if !frame.show_grid {
                    return draw_scene(gpu, caches, desc, built, view);
                }
                let mut grid_only = frame.clone();
                grid_only.visible_batches.clear();
                grid_only.overlay_batches.clear();
                grid_only.highlight.clear();
                let plain = plain_object_scene(&grid_only);
                plain.bake(frame);
                let mut scene = Scene {
                    meshes: built.scene.meshes.iter().map(|mesh| MeshEntry { desc: mesh.desc.clone() }).collect(),
                    instances: built.scene.instances.clone(),
                    objects: Vec::new(),
                    materials: built.scene.materials.iter().map(|entry| MaterialEntry { passes: Arc::clone(&entry.passes) }).collect(),
                    constants: Default::default(),
                    bounds: built.scene.bounds,
                    moving: Default::default(),
                };
                let mut visible = built.visible();
                plain.merge_into(&mut scene, &mut visible);
                let mut gridded = desc.clone();
                let at = gridded.stages.iter().position(|stage| stage.name == "clear").map_or(0, |at| at + 1);
                gridded.stages.insert(at, grid_stage());
                draw_in(gpu, caches, &gridded, &scene, &visible, view)
            }

            /// The share of `pixels` where `ours` is within the tolerance
            /// of `gl`.
            fn match_over(gl: &[u8], ours: &[u8], pixels: &[usize]) -> f64 {
                let within = |at: usize| gl[at * 4..at * 4 + 4].iter().zip(&ours[at * 4..at * 4 + 4]).all(|(x, y)| f32::from(x.abs_diff(*y)) / 255.0 <= TOLERANCE);
                pixels.iter().filter(|&&at| within(at)).count() as f64 / pixels.len().max(1) as f64
            }

            /// A feature's gate (SW-H2), the object gate's bar on the
            /// shot's picture: at least [`DRAWN_MATCH`] of the pixels either
            /// picture draws match the GL preview's; then over the pixels
            /// the feature changes (ours against the control drawn `off`,
            /// at least [`MIN_FEATURE_PIXELS`]) ours must match at least as
            /// well and the control must not, nor the picture from a camera
            /// turned 0.3 radians. Returns what failed.
            fn gate_feature(gpu: &Gpu, name: &str, shot: &FeatureShot, off: Off) -> Vec<String> {
                let mut failures = Vec::new();
                let FeatureShot { shot: look, options, frame, built } = shot;
                let view = View::of_orbit(&frame.camera, SHOT_SIZE);
                let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
                built.bake(frame, SHOT_SIZE);
                let desc = built.frame_desc_sized(frame, SHOT_SIZE);
                if let Some(why) = built.bloom_error() {
                    failures.push(format!("{name}: the bloom's values: {why}"));
                }
                let (ours, stats) = draw_feature(gpu, &mut caches, &desc, built, frame, &view);
                let gl = &golden_pixels("halo2_features", look, options, &ours);
                eprintln!(
                    "NOTE {name}: {} pass materials, {} parts, {} stages; {} draws, {} waiting, {} failed, {} layout mismatches, {} missing textures, errors {:?}",
                    built.materials.len(),
                    built.scene.meshes[0].desc.parts.len(),
                    desc.stages.len(),
                    stats.draws,
                    stats.draws_waiting,
                    stats.pipelines_failed,
                    stats.layout_mismatches,
                    stats.missing_textures,
                    stats.errors
                );
                let (without, _) = match off {
                    Off::Scene(scene, off_frame) => {
                        scene.bake(&off_frame, SHOT_SIZE);
                        let off_desc = scene.frame_desc_sized(&off_frame, SHOT_SIZE);
                        draw_feature(gpu, &mut caches, &off_desc, &scene, &off_frame, &View::of_orbit(&off_frame.camera, SHOT_SIZE))
                    }
                    Off::Desc(off_desc) => draw_feature(gpu, &mut caches, &off_desc, built, frame, &view),
                };
                let background = frame.background.map(|channel| (channel * 255.0).round() as u8);
                let (union, matched) = drawn_match(gl, &ours, background);
                let drawn = matched as f64 / union.max(1) as f64;
                let tolerance = (TOLERANCE * 255.0).floor() as u8;
                let feature: Vec<usize> = (0..ours.len() / 4)
                    .filter(|&at| ours[at * 4..at * 4 + 4].iter().zip(&without[at * 4..at * 4 + 4]).any(|(x, y)| x.abs_diff(*y) > tolerance))
                    .collect();
                let (on_match, off_match) = (match_over(gl, &ours, &feature), match_over(gl, &without, &feature));
                let mut turned = frame.clone();
                turned.camera.yaw += 0.3;
                built.bake(&turned, SHOT_SIZE);
                let (control, _) = draw_feature(gpu, &mut caches, &built.frame_desc_sized(&turned, SHOT_SIZE), built, &turned, &View::of_orbit(&turned.camera, SHOT_SIZE));
                built.bake(frame, SHOT_SIZE);
                let (control_union, control_matched) = drawn_match(gl, &control, background);
                let control_drawn = control_matched as f64 / control_union.max(1) as f64;
                eprintln!(
                    "NOTE {name}: drawn {matched} of {union} ({:.2}%); the feature changes {} pixels: ours {:.2}%, without it {:.2}%; turned control {:.2}%",
                    100.0 * drawn,
                    feature.len(),
                    100.0 * on_match,
                    100.0 * off_match,
                    100.0 * control_drawn
                );
                if stats.draws == 0 {
                    failures.push(format!("{name}: the wgpu picture drew nothing"));
                    return failures;
                }
                if union == 0 {
                    // Both pictures are the bare background: a share of
                    // nothing judges nothing (SF-H2CE: camo over a plain
                    // clear refracts the clear, and reads 0 of 0).
                    failures.push(format!("{name}: neither picture draws anything: {CANNOT_SEE}"));
                    return failures;
                }
                if stats.pipelines_failed > 0 || !stats.errors.is_empty() {
                    failures.push(format!("{name}: {} pipelines failed: {:?}", stats.pipelines_failed, stats.errors));
                }
                if drawn < DRAWN_MATCH {
                    failures.push(format!("{name}: {:.2}% of drawn pixels match, under {:.0}%", 100.0 * drawn, 100.0 * DRAWN_MATCH));
                    if !frame.show_grid {
                        // Where the misses are, for the next round (the
                        // object gate's own breakdown).
                        ties(name, built, gpu, &mut caches, &desc, &view, gl, &ours, background);
                        breakdown(name, built, frame, gpu, &mut caches, &desc, &view, gl, &ours, background);
                    }
                }
                if feature.len() < MIN_FEATURE_PIXELS {
                    failures.push(format!("{name}: the feature changes only {} pixels, under {MIN_FEATURE_PIXELS}: {CANNOT_SEE}", feature.len()));
                } else {
                    if on_match < DRAWN_MATCH {
                        failures.push(format!("{name}: {:.2}% of the pixels the feature changes match, under {:.0}%", 100.0 * on_match, 100.0 * DRAWN_MATCH));
                    }
                    if off_match >= DRAWN_MATCH {
                        failures.push(format!("{name}: without the feature {:.2}% of its pixels match: the gate cannot tell it", 100.0 * off_match));
                    }
                }
                if control_drawn >= DRAWN_MATCH {
                    failures.push(format!("{name}: the turned control matched {:.2}%: the gate cannot tell a wrong picture", 100.0 * control_drawn));
                }
                failures
            }

            /// Active Camo (SW-H2) on the masterchief against the GL
            /// preview's camo branch, over the ground grid (SF-H2CE): Halo 2's
            /// camo only refracts the frame copy, so over the plain clear
            /// both pictures are the bare background (0 of 0 drawn, a gate
            /// that sees nothing); the grid gives the copy lines to bend.
            /// The feature's control: the same frame with camo off, built
            /// again; the turned camera turns the grid too.
            #[test]
            fn halo2_active_camo_matches_the_gl_preview() {
                let Some(source) = kit_source(GameId::Halo2) else {
                    eprintln!("halo2_active_camo_matches_the_gl_preview: kit skipped (no Halo 2 kit)");
                    return;
                };
                let Some(gpu) = device::gpu_for("halo2_active_camo_matches_the_gl_preview") else {
                    return;
                };
                let (model, kind) = GATE_OBJECTS[0];
                let shot = feature_shot(&source, model, kind, &|options| {
                    options.camo = true;
                    options.grid = true;
                })
                .unwrap();
                assert!(shot.frame.show_grid, "{model}: the shot's frame shows no grid: the camo would refract a plain clear");
                assert!(shot.built.camouflaged, "{model}: no material is ready for camo: the gate would see nothing");
                let mut plain = shot.frame.clone();
                plain.active_camo = false;
                let off = h2_object_scene(&plain).unwrap();
                let failures = gate_feature(gpu, &format!("{model} camo"), &shot, Off::Scene(Box::new(off), Box::new(plain)));
                assert!(failures.is_empty(), "{}", failures.join("\n"));
            }

            /// The shield layers (SW-H2) on the masterchief, both values set
            /// above nothing, against the GL preview's `H2Game::shields`.
            /// The feature's control: the same scene without the shield
            /// stages.
            #[test]
            fn halo2_shields_match_the_gl_preview() {
                let Some(source) = kit_source(GameId::Halo2) else {
                    eprintln!("halo2_shields_match_the_gl_preview: kit skipped (no Halo 2 kit)");
                    return;
                };
                let Some(gpu) = device::gpu_for("halo2_shields_match_the_gl_preview") else {
                    return;
                };
                let (model, kind) = GATE_OBJECTS[0];
                let set = |options: &mut ShotOptions| options.functions = SHIELD_LAYERS.iter().map(|(_, _, name)| ((*name).to_owned(), 1.0)).collect();
                let shot = feature_shot(&source, model, kind, &set).unwrap();
                let features = shot.built.features_sized(&shot.frame, SHOT_SIZE);
                let shield_parts = shot.built.scene.meshes[0]
                    .desc
                    .parts
                    .iter()
                    .filter(|part| SHIELD_LAYERS.iter().any(|(_, entry, _)| shot.built.materials[part.material.0 as usize].1.entry() == *entry))
                    .count();
                eprintln!("NOTE {model}: shields on {:?}, {shield_parts} shield parts", features.shields);
                assert!(features.shields.iter().any(|on| *on), "{model}: no shield value above nothing: {:?}", shot.frame.function_values);
                let off = h2_object_frame_with(shot.frame.background, shot.built.options, &H2FrameFeatures { shields: [false; 2], ..features });
                let failures = gate_feature(gpu, &format!("{model} shields"), &shot, Off::Desc(Box::new(off)));
                assert!(failures.is_empty(), "{}", failures.join("\n"));
            }

            /// Kit objects with a `light` attachment (cortana's, the
            /// grenades', the assault bomb's, the elevator's emergency
            /// light): the sphere lights' gate gates every one with a light
            /// on.
            const LIGHT_OBJECTS: [(&str, &str); 5] = [
                ("objects\\characters\\cortana\\cortana", "biped"),
                ("objects\\weapons\\grenade\\plasma_grenade\\plasma_grenade", "equipment"),
                ("objects\\weapons\\grenade\\frag_grenade\\frag_grenade", "equipment"),
                ("objects\\weapons\\multiplayer\\assault_bomb\\assault_bomb", "weapon"),
                ("objects\\cinematics\\human\\ss_elevator\\emergency", "scenery"),
            ];

            /// The object's own sphere lights (SW-H2) against the GL
            /// preview's `draw_h2_point_lights`, on every [`LIGHT_OBJECTS`]
            /// object with one on (none gated is a failure: the gate would
            /// see nothing). The feature's control: the same scene without
            /// the light stages. A candidate whose light changes too few
            /// pixels to judge (SF-H2CE: cortana's materials take no object
            /// light layer; the elevator's emergency light is a marker with
            /// no model, so nothing draws) is said and not gated, its other
            /// failures (the whole picture against the GL preview's, lit)
            /// kept.
            #[test]
            fn halo2_object_sphere_lights_match_the_gl_preview() {
                let Some(source) = kit_source(GameId::Halo2) else {
                    eprintln!("halo2_object_sphere_lights_match_the_gl_preview: kit skipped (no Halo 2 kit)");
                    return;
                };
                let Some(gpu) = device::gpu_for("halo2_object_sphere_lights_match_the_gl_preview") else {
                    return;
                };
                let (mut failures, mut gated) = (Vec::new(), 0);
                for (model, kind) in LIGHT_OBJECTS {
                    let shot = match feature_shot(&source, model, kind, &|options| options.dropped.retain(|path| *path != "h2.point_lights")) {
                        Ok(shot) => shot,
                        Err(why) => {
                            failures.push(why);
                            continue;
                        }
                    };
                    let features = shot.built.features_sized(&shot.frame, SHOT_SIZE);
                    eprintln!("NOTE {model}: {} sphere lights, on {:?}", shot.frame.preview.h2.point_lights.len(), features.point_lights);
                    if features.point_lights.is_empty() {
                        continue;
                    }
                    let off = h2_object_frame_with(shot.frame.background, shot.built.options, &H2FrameFeatures { point_lights: Vec::new(), ..features });
                    let found = gate_feature(gpu, &format!("{model} sphere lights"), &shot, Off::Desc(Box::new(off)));
                    if found.iter().any(|why| why.contains(CANNOT_SEE)) {
                        eprintln!("NOTE {model}: its lit light changes too few pixels to judge: not gated");
                        failures.extend(found.into_iter().filter(|why| !why.contains(CANNOT_SEE)));
                        continue;
                    }
                    gated += 1;
                    failures.extend(found);
                }
                eprintln!("NOTE sphere lights: {gated} of {} objects gated", LIGHT_OBJECTS.len());
                if gated == 0 {
                    failures.push("no candidate object has a sphere light on: the gate saw nothing".to_owned());
                }
                assert!(failures.is_empty(), "{}", failures.join("\n"));
            }

            /// Kit objects the PRT gate looks through for a model with PRT
            /// info, gating the first two. SF-H2CE: none of the kit's
            /// `objects\` render models has a `PRT info` element (the last
            /// round's eight read "no PRT"); these are render models under
            /// `scenarios\objects\` that do (`blam-tag-shell find` of
            /// `PRT info[0]/SH Order` over the kit's tags), with their object
            /// tags beside them.
            const PRT_OBJECTS: [(&str, &str); 6] = [
                ("scenarios\\objects\\multi\\zanzibar\\big_wheel\\big_wheel", "machine"),
                ("scenarios\\objects\\multi\\containment\\base_gate\\base_gate", "machine"),
                ("scenarios\\objects\\covenant\\military\\scarab\\scarab_rear_gun\\scarab_rear_gun", "vehicle"),
                ("scenarios\\objects\\multi\\zanzibar\\flywheel\\flywheel", "machine"),
                ("scenarios\\objects\\solo\\deltatemple\\bridge\\bridge", "machine"),
                ("scenarios\\objects\\multi\\triplicate\\ze_train\\ze_train", "machine"),
            ];

            /// PRT (SW-H2) against the GL preview's `sh prt` layer, on the
            /// first two [`PRT_OBJECTS`] whose model has PRT parts (none is a
            /// failure). The feature's control: the same frame with PRT off,
            /// built again.
            #[test]
            fn halo2_prt_matches_the_gl_preview() {
                let Some(source) = kit_source(GameId::Halo2) else {
                    eprintln!("halo2_prt_matches_the_gl_preview: kit skipped (no Halo 2 kit)");
                    return;
                };
                let Some(gpu) = device::gpu_for("halo2_prt_matches_the_gl_preview") else {
                    return;
                };
                let prt_entry = layer_entry(Dx9Layer::Prt, None).expect("PRT has an entry");
                let (mut failures, mut gated) = (Vec::new(), 0);
                for (model, kind) in PRT_OBJECTS {
                    if gated == 2 {
                        break;
                    }
                    let with_prt = |options: &mut ShotOptions| options.no_prt = false;
                    // Look before shooting: most models have no PRT.
                    let (look, mut options) = shot(model, kind);
                    with_prt(&mut options);
                    if !H2FrameOptions::of(&shot_frame(&source, &look, &options).frame).prt {
                        eprintln!("NOTE {model}: no PRT");
                        continue;
                    }
                    let shot = match feature_shot(&source, model, kind, &with_prt) {
                        Ok(shot) => shot,
                        Err(why) => {
                            failures.push(why);
                            continue;
                        }
                    };
                    let parts = shot.built.scene.meshes[0].desc.parts.iter().filter(|part| shot.built.materials[part.material.0 as usize].1.entry() == prt_entry).count();
                    eprintln!("NOTE {model}: {parts} PRT parts, {} streams", shot.built.scene.meshes[0].desc.streams.len());
                    if parts == 0 {
                        continue;
                    }
                    gated += 1;
                    let mut plain = shot.frame.clone();
                    plain.prt = false;
                    let off = match h2_object_scene(&plain) {
                        Ok(off) => off,
                        Err(why) => {
                            failures.push(format!("{model}: the PRT-off scene did not build: {why}"));
                            continue;
                        }
                    };
                    failures.extend(gate_feature(gpu, &format!("{model} prt"), &shot, Off::Scene(Box::new(off), Box::new(plain))));
                }
                if gated == 0 {
                    failures.push("no candidate object draws PRT: the gate saw nothing".to_owned());
                }
                assert!(failures.is_empty(), "{}", failures.join("\n"));
            }

            /// Self Shadow (SW-H2b) on the masterchief and the warthog
            /// against the GL preview's `draw_dx9_shadow` (no default
            /// lights: the lightmap and PRT layers relit under the shadowed
            /// light where the mask marked). The feature's control: the same
            /// frame with Self Shadow off, built again.
            #[test]
            fn halo2_self_shadow_matches_the_gl_preview() {
                let Some(source) = kit_source(GameId::Halo2) else {
                    eprintln!("halo2_self_shadow_matches_the_gl_preview: kit skipped (no Halo 2 kit)");
                    return;
                };
                let Some(gpu) = device::gpu_for("halo2_self_shadow_matches_the_gl_preview") else {
                    return;
                };
                let mut failures = Vec::new();
                for (model, kind) in GATE_OBJECTS {
                    let shot = match feature_shot(&source, model, kind, &|options| options.shadow = true) {
                        Ok(shot) => shot,
                        Err(why) => {
                            failures.push(why);
                            continue;
                        }
                    };
                    if !shot.built.options.self_shadow {
                        failures.push(format!("{model}: the shot's frame has Self Shadow off: the gate would see nothing"));
                        continue;
                    }
                    let parts = shot.built.scene.meshes[0].desc.parts.iter().filter(|part| shot.built.materials[part.material.0 as usize].1.entry() == SHADOW_MASK).count();
                    eprintln!("NOTE {model}: {parts} shadow mask parts");
                    let mut plain = shot.frame.clone();
                    plain.self_shadow = false;
                    let off = match h2_object_scene_with(&plain, Some(&source)) {
                        Ok(off) => off,
                        Err(why) => {
                            failures.push(format!("{model}: the shadowless scene did not build: {why}"));
                            continue;
                        }
                    };
                    failures.extend(gate_feature(gpu, &format!("{model} self shadow"), &shot, Off::Scene(Box::new(off), Box::new(plain))));
                }
                assert!(failures.is_empty(), "{}", failures.join("\n"));
            }

            /// Kit objects with a gel light (`warthog_headlights`,
            /// `scorpion_headlight`, `mongoose_headlights`: the kit's
            /// object lights with a gel map).
            const GEL_OBJECTS: [(&str, &str); 3] = [
                ("objects\\vehicles\\warthog\\warthog", "vehicle"),
                ("objects\\vehicles\\scorpion\\scorpion", "vehicle"),
                ("objects\\vehicles\\mongoose\\mongoose", "vehicle"),
            ];

            /// The object's gel lights (SW-H2b) against the GL preview's
            /// `draw_h2_gel_lights`, on every [`GEL_OBJECTS`] object with one
            /// on (none on is a failure: the gate would see nothing). The
            /// headlights are out at rest (SF-H2CE: the last round read
            /// `on []` on all three: each light's `primary scale` reads 0
            /// with no input), so each shot forces its gel lights' scale
            /// functions to 1 (`ShotOptions::forced`, over what the
            /// functions make, in both pictures). The feature's control: the
            /// same scene without the gel stages.
            #[test]
            fn halo2_gel_lights_match_the_gl_preview() {
                let Some(source) = kit_source(GameId::Halo2) else {
                    eprintln!("halo2_gel_lights_match_the_gl_preview: kit skipped (no Halo 2 kit)");
                    return;
                };
                let Some(gpu) = device::gpu_for("halo2_gel_lights_match_the_gl_preview") else {
                    return;
                };
                let (mut failures, mut gated) = (Vec::new(), 0);
                for (model, kind) in GEL_OBJECTS {
                    // Look first: the functions that scale its gel lights.
                    let (look, mut looking) = shot(model, kind);
                    looking.dropped.retain(|path| *path != "h2.gel_lights");
                    let probe = shot_frame(&source, &look, &looking).frame;
                    let mut scales: Vec<String> = probe.preview.h2.gel_lights.iter().map(|gel| gel.scale_name().to_owned()).filter(|name| !name.is_empty()).collect();
                    scales.dedup();
                    eprintln!("NOTE {model}: gel lights scaled by {scales:?}");
                    let set = |options: &mut ShotOptions| {
                        options.dropped.retain(|path| *path != "h2.gel_lights");
                        options.forced = scales.iter().map(|name| (name.clone(), 1.0)).collect();
                    };
                    let shot = match feature_shot(&source, model, kind, &set) {
                        Ok(shot) => shot,
                        Err(why) => {
                            failures.push(why);
                            continue;
                        }
                    };
                    let features = shot.built.features_sized(&shot.frame, SHOT_SIZE);
                    eprintln!("NOTE {model}: {} gel lights, on {:?}", shot.frame.preview.h2.gel_lights.len(), features.gel_lights);
                    if features.gel_lights.is_empty() {
                        continue;
                    }
                    gated += 1;
                    let off = h2_object_frame_with(shot.frame.background, shot.built.options, &H2FrameFeatures { gel_lights: Vec::new(), ..features });
                    failures.extend(gate_feature(gpu, &format!("{model} gel lights"), &shot, Off::Desc(Box::new(off))));
                }
                eprintln!("NOTE gel lights: {gated} of {} objects gated", GEL_OBJECTS.len());
                if gated == 0 {
                    failures.push("no candidate object has a gel light on: the gate saw nothing".to_owned());
                }
                assert!(failures.is_empty(), "{}", failures.join("\n"));
            }

            /// One RGBA8 target of the CPU reference of the game's bloom
            /// chain (SF-H2CE), its texels in [0, 1].
            struct BloomPlane {
                size: [usize; 2],
                texels: Vec<[f32; 4]>,
                /// The bilinear weights in 1/256 steps (SW-H2CE): D3D's
                /// least sub-texel precision, which GPUs' filters keep;
                /// else exact.
                stepped: bool,
            }

            /// How the reference stores a value into an RGBA8 step: to the
            /// nearest (the chain itself), or always down or always up
            /// (F3-H2CE: every pass of the chain is non-decreasing in what
            /// it reads, so the chain stored down everywhere and up
            /// everywhere bounds the chain under any rounding of its
            /// stores).
            #[derive(Debug, Clone, Copy, PartialEq, Eq)]
            enum Store {
                Nearest,
                Down,
                Up,
            }

            impl Store {
                /// `value` clamped and stored to a step (a value already on
                /// a step stays there under all three).
                fn apply(self, value: f32) -> f32 {
                    let scaled = value.clamp(0.0, 1.0) * 255.0;
                    let step = match self {
                        Self::Nearest => scaled.round(),
                        Self::Down => (scaled + 1e-3).floor(),
                        Self::Up => (scaled - 1e-3).ceil(),
                    };
                    step / 255.0
                }
            }

            impl BloomPlane {
                fn from_rgba8(bytes: &[u8], size: [u32; 2], stepped: bool) -> Self {
                    let texels = bytes.as_chunks::<4>().0.iter().map(|pixel| pixel.map(|channel| f32::from(channel) / 255.0)).collect();
                    Self { size: [size[0] as usize, size[1] as usize], texels, stepped }
                }

                /// Bilinear and clamped to the edge (the chain's
                /// `LINEAR_CLAMP`) at `(u, v)`, texel centres at
                /// `(i + ½) / size`.
                fn sample(&self, u: f32, v: f32) -> [f32; 4] {
                    let [width, height] = self.size;
                    let (x, y) = (u * width as f32 - 0.5, v * height as f32 - 0.5);
                    let (x0, y0) = (x.floor(), y.floor());
                    let step = |fraction: f32| if self.stepped { (fraction * 256.0).round() / 256.0 } else { fraction };
                    let (fx, fy) = (step(x - x0), step(y - y0));
                    let at = |column: f32, row: f32| {
                        let column = (column as i64).clamp(0, width as i64 - 1) as usize;
                        let row = (row as i64).clamp(0, height as i64 - 1) as usize;
                        self.texels[row * width + column]
                    };
                    let (a, b, c, d) = (at(x0, y0), at(x0 + 1.0, y0), at(x0, y0 + 1.0), at(x0 + 1.0, y0 + 1.0));
                    std::array::from_fn(|k| (a[k] * (1.0 - fx) + b[k] * fx) * (1.0 - fy) + (c[k] * (1.0 - fx) + d[k] * fx) * fy)
                }

                /// A full-screen pass into an RGBA8 target of `size`:
                /// `pixel` at each texel's screen UV (the corner itself,
                /// `ScreenCoord::screen`), stored.
                fn pass(size: [u32; 2], stepped: bool, store: Store, pixel: impl Fn(f32, f32) -> [f32; 4]) -> Self {
                    let [width, height] = [size[0] as usize, size[1] as usize];
                    let mut texels = Vec::with_capacity(width * height);
                    for row in 0..height {
                        for column in 0..width {
                            texels.push(pixel((column as f32 + 0.5) / width as f32, (row as f32 + 0.5) / height as f32).map(|value| store.apply(value)));
                        }
                    }
                    Self { size: [width, height], texels, stepped }
                }
            }

            /// The game's half-texel UV offset of the threshold and the
            /// composite (S4-H2, `level_frame::bloom_vertex`): half a scene
            /// pixel in u, and half a scene row toward the picture's bottom,
            /// −v in these rows.
            fn half_texel(scene: [u32; 2]) -> [f32; 2] {
                [0.5 / scene[0].max(1) as f32, -0.5 / scene[1].max(1) as f32]
            }

            /// The chain's step 1 (`bloom_vertex`'s threshold): the
            /// resolved scene's four diagonal taps about the scene's
            /// half-texel UV into `bloom_downsampled` (480 lines).
            fn threshold_pass(resolved: &BloomPlane, scene: [u32; 2], selfibloomination: bool, store: Store) -> BloomPlane {
                let bloom = H2Bloom { selfibloomination, ..H2Bloom::default() };
                let (c0, offset) = bloom.threshold_constants(scene);
                let half = half_texel(scene);
                BloomPlane::pass(bloom_size(scene, 480), resolved.stepped, store, |u, v| {
                    let (u, v) = (u + half[0], v + half[1]);
                    let mut mean = [0.0f32; 4];
                    for (dx, dy) in [(1.0, 1.0), (-1.0, 1.0), (1.0, -1.0), (-1.0, -1.0)] {
                        let tap = resolved.sample(u + dx * offset[0], v + dy * offset[1]);
                        for (sum, value) in mean.iter_mut().zip(tap) {
                            *sum += value / 4.0;
                        }
                    }
                    let rgb = |k: usize| ((mean[k] - c0[3]) * 4.0).clamp(0.0, 1.0) + mean[k] * mean[3] * c0[0] * c0[1];
                    [rgb(0), rgb(1), rgb(2), 2.0 * mean[3] * c0[2] * c0[0]]
                })
            }

            /// A plain copy (steps 2 and 3) of `source` into a `size`d
            /// target at the corner's UV.
            fn copy_pass(source: &BloomPlane, size: [u32; 2], store: Store) -> BloomPlane {
                BloomPlane::pass(size, source.stepped, store, |u, v| source.sample(u, v))
            }

            /// One four-tap blur (step 4) of `source` with `kernel`: colour
            /// the weighted taps, alpha `0.5 × w` a tap.
            fn blur_pass(source: &BloomPlane, kernel: &[[f32; 4]; 4], store: Store) -> BloomPlane {
                let size = [source.size[0] as u32, source.size[1] as u32];
                BloomPlane::pass(size, source.stepped, store, |u, v| {
                    let mut out = [0.0f32; 4];
                    for row in kernel {
                        let tap = source.sample(u + row[0], v + row[1]);
                        for (channel, value) in out.iter_mut().zip(tap).take(3) {
                            *channel += value * row[2];
                        }
                        out[3] += tap[3] * row[3] * 0.5;
                    }
                    out
                })
            }

            /// The composite (step 5) of `primary` over `input` (the
            /// picture, `scene` pixels) at the scene's half-texel UV:
            /// `2·(blur.rgb·b + blur.a·F)` blended `dst + src·(1 − dst)`,
            /// colour only, stored as `store` says.
            fn composite_pass(input: &[u8], scene: [u32; 2], primary: &BloomPlane, selfibloomination: bool, store: Store) -> Vec<u8> {
                let bloom = H2Bloom { selfibloomination, ..H2Bloom::default() };
                let (brightness, flag) = bloom.composite_constants();
                let half = half_texel(scene);
                let [width, height] = [scene[0] as usize, scene[1] as usize];
                let mut out = input.to_vec();
                for row in 0..height {
                    for column in 0..width {
                        let blurred = primary.sample((column as f32 + 0.5) / width as f32 + half[0], (row as f32 + 0.5) / height as f32 + half[1]);
                        let at = (row * width + column) * 4;
                        for (k, byte) in out[at..at + 3].iter_mut().enumerate() {
                            let source = (2.0 * (blurred[k] * brightness[k] + blurred[3] * brightness[3] * flag)).clamp(0.0, 1.0);
                            let destination = f32::from(input[at + k]) / 255.0;
                            *byte = (store.apply(destination + source * (1.0 - destination)) * 255.0).round() as u8;
                        }
                    }
                }
                out
            }

            /// The game's bloom chain on the CPU (SF-H2CE), over `input` (the
            /// picture as the resolve copies it, `scene` pixels, RGBA8),
            /// from 3-h2-carryover §3.2 and `core::dxbc::formulas` (each
            /// pass's formula checked there against the kit's DXBC), with
            /// the object frame's values (`H2Bloom`'s defaults, `F` =
            /// `selfibloomination`): [`threshold_pass`] into
            /// `bloom_downsampled` (480 lines), two [`copy_pass`]es down to
            /// `bloom_primary` (240, 120 lines), `blurs` [`blur_pass`]es
            /// (`blur_kernels`), every target RGBA8 bilinear and clamped;
            /// then [`composite_pass`]. The threshold and the composite read
            /// at the scene's half-texel UV (S4-H2, `halo2_tag_test`'s
            /// `sub_9457A0`). The game runs four blurs; fewer is the gate's
            /// wrong chain.
            fn bloom_reference(input: &[u8], scene: [u32; 2], selfibloomination: bool, blurs: usize, stepped: bool) -> Vec<u8> {
                bloom_reference_stored(input, scene, selfibloomination, blurs, stepped, Store::Nearest)
            }

            /// [`bloom_reference`] with every pass's values, and the
            /// composite's, stored as `store` says.
            fn bloom_reference_stored(input: &[u8], scene: [u32; 2], selfibloomination: bool, blurs: usize, stepped: bool, store: Store) -> Vec<u8> {
                let resolved = BloomPlane::from_rgba8(input, scene, stepped);
                let downsampled = threshold_pass(&resolved, scene, selfibloomination, store);
                let downsampled2 = copy_pass(&downsampled, bloom_size(scene, 240), store);
                let primary_size = bloom_size(scene, 120);
                let mut primary = copy_pass(&downsampled2, primary_size, store);
                for kernel in blur_kernels(primary_size).iter().take(blurs) {
                    primary = blur_pass(&primary, kernel, store);
                }
                composite_pass(input, scene, &primary, selfibloomination, store)
            }

            /// Whether `a` and `b` agree in colour at pixel `at`, within the
            /// tolerance (the bloom writes no alpha).
            fn rgb_within(a: &[u8], b: &[u8], at: usize) -> bool {
                a[at * 4..at * 4 + 3].iter().zip(&b[at * 4..at * 4 + 3]).all(|(x, y)| f32::from(x.abs_diff(*y)) / 255.0 <= TOLERANCE)
            }

            /// The share of `pixels` where `a` and `b` agree in colour.
            fn rgb_match_over(a: &[u8], b: &[u8], pixels: &[usize]) -> f64 {
                pixels.iter().filter(|&&at| rgb_within(a, b, at)).count() as f64 / pixels.len().max(1) as f64
            }

            /// `desc` up to the bloom chain's resolve: the picture the chain
            /// reads (the bloom layers' alpha written).
            fn before_the_chain(desc: &FrameDesc) -> FrameDesc {
                let mut cut = desc.clone();
                let at = cut.stages.iter().position(|stage| stage.name == "resolve").unwrap_or(cut.stages.len());
                cut.stages.truncate(at);
                cut
            }

            /// What [`bloom_misses`] reads: ours, the input it bloomed, the
            /// pixels the bloom changes, and the chain's model.
            struct BloomMisses<'a> {
                gpu: &'a Gpu,
                caches: &'a mut ResourceCaches,
                desc: &'a FrameDesc,
                built: &'a H2ObjectScene,
                view: &'a View,
                input: &'a [u8],
                ours: &'a [u8],
                changed: &'a [usize],
                selfibloomination: bool,
                stepped: bool,
            }

            /// Where a bloom under the bar misses (F3-H2CE; diagnostics only,
            /// the gate unchanged):
            /// - the misses' mean ours − chain per channel (a bias, or noise);
            /// - the rounding band: the chain stored down everywhere and up
            ///   everywhere (every pass non-decreasing in what it reads, so
            ///   the two bound the chain under any rounding of its eight
            ///   stores); how many misses lie inside it (within the
            ///   tolerance), and over how many changed pixels the band is
            ///   wider than 3 steps (the chain's own conditioning there);
            /// - the blur ladder: ours with its last blurs left out (0 and 2
            ///   of 4: the composite then reads `bloom primary` after the
            ///   copies, or after two blurs) against the chain with as many,
            ///   so the pass where the agreement falls is named.
            fn bloom_misses(model: &str, at: BloomMisses<'_>) {
                let BloomMisses { gpu, caches, desc, built, view, input, ours, changed, selfibloomination, stepped } = at;
                let reference = bloom_reference(input, SHOT_SIZE, selfibloomination, 4, stepped);
                let misses: Vec<usize> = changed.iter().copied().filter(|&at| !rgb_within(&reference, ours, at)).collect();
                let mut sum = [0i64; 3];
                for &at in &misses {
                    for (k, total) in sum.iter_mut().enumerate() {
                        *total += i64::from(ours[at * 4 + k]) - i64::from(reference[at * 4 + k]);
                    }
                }
                let mean = sum.map(|total| total as f64 / misses.len().max(1) as f64);
                let low = bloom_reference_stored(input, SHOT_SIZE, selfibloomination, 4, stepped, Store::Down);
                let high = bloom_reference_stored(input, SHOT_SIZE, selfibloomination, 4, stepped, Store::Up);
                let tolerance = (TOLERANCE * 255.0).floor() as u8;
                let inside = |at: usize| (0..3).all(|k| ours[at * 4 + k].saturating_add(tolerance) >= low[at * 4 + k] && ours[at * 4 + k] <= high[at * 4 + k].saturating_add(tolerance));
                let in_band = misses.iter().filter(|&&at| inside(at)).count();
                let wide = changed.iter().filter(|&&at| (0..3).any(|k| high[at * 4 + k].saturating_sub(low[at * 4 + k]) > 3)).count();
                let band_hits = changed.iter().filter(|&&at| inside(at)).count();
                eprintln!(
                    "NOTE {model}: chain misses: {} (mean ours−chain {mean:.2?} steps); {in_band} of them inside the rounding band; ours inside the band over {band_hits} of {} changed pixels; the band is wider than 3 steps over {wide}",
                    misses.len(),
                    changed.len()
                );
                for blurs in [0, 2] {
                    let mut fewer = desc.clone();
                    fewer.stages.retain(|stage| !entries::BLOOM_BLUR[blurs..].contains(&stage.entry));
                    let (drawn, _) = draw_scene(gpu, caches, &fewer, built, view);
                    let chain = bloom_reference(input, SHOT_SIZE, selfibloomination, blurs, stepped);
                    let pixels = drawn.len() / 4;
                    let moved: Vec<usize> = (0..pixels).filter(|&at| !rgb_within(&drawn, input, at) || !rgb_within(&chain, input, at)).collect();
                    eprintln!("NOTE {model}: with {blurs} of 4 blurs, ours and the chain alike: {:.2}% of {} changed pixels", 100.0 * rgb_match_over(&chain, &drawn, &moved), moved.len());
                }
            }

            /// Frame target `target` of `desc` as the last draw left it, RGBA8,
            /// and its size (the executor's frame buffers keep each target by
            /// format, size and ordinal: `FrameDesc::target_ordinals`).
            fn read_frame_target(gpu: &Gpu, caches: &ResourceCaches, desc: &FrameDesc, target: TargetRef) -> Option<(Vec<u8>, [u32; 2])> {
                let TargetRef::Frame(index) = target else {
                    return None;
                };
                let size = desc.target_size(index, SHOT_SIZE)?;
                let format = desc.targets.get(index as usize)?.format;
                let nth = *desc.target_ordinals(SHOT_SIZE).get(index as usize)?;
                let (_, _, _, texture) = caches.meshes.frame.targets.iter().find(|(f, s, n, _)| *f == format && *s == size && *n == nth)?;
                Some((read_back_rgba8(gpu, texture), size))
            }

            /// A reference plane's texels as RGBA8 bytes (already on steps).
            fn plane_bytes(plane: &BloomPlane) -> Vec<u8> {
                plane.texels.iter().flat_map(|texel| texel.map(|value| (value * 255.0).round() as u8)).collect()
            }

            /// Over the texels either of `a` and `b` lights (a channel above
            /// the tolerance), how many there are and the share agreeing in
            /// all four channels (alpha carries the bloom's grey term).
            fn lit_match(a: &[u8], b: &[u8]) -> (usize, f64) {
                let tolerance = (TOLERANCE * 255.0).floor() as u8;
                let lit: Vec<usize> = (0..a.len() / 4).filter(|&at| a[at * 4..at * 4 + 4].iter().chain(&b[at * 4..at * 4 + 4]).any(|&value| value > tolerance)).collect();
                let within = lit.iter().filter(|&&at| a[at * 4..at * 4 + 4].iter().zip(&b[at * 4..at * 4 + 4]).all(|(x, y)| x.abs_diff(*y) <= tolerance)).count();
                (lit.len(), within as f64 / lit.len().max(1) as f64)
            }

            /// Each pass of our chain against the game's formula worked on
            /// the CPU over OUR OWN input to that pass (S4-H2): the
            /// threshold over the picture the resolve copied (`input`), each
            /// later pass over the target our previous pass wrote (read back
            /// from the frame cut after it), the composite over our final
            /// `bloom primary` and `input`, compared with `ours`. One pass
            /// is one formula and one RGBA8 store, so the tolerance holds
            /// there without the chain's gain (alpha × 0.25, × 1.4 four
            /// times, × 2 in the composite: a step stored differently
            /// anywhere upstream lands as up to 8 steps): at least
            /// [`DRAWN_MATCH`] of the texels either side lights (fewer than
            /// [`MIN_FEATURE_PIXELS`]: said, not judged), against the better
            /// of exact and 1/256-step bilinear weights. A wrong formula,
            /// sampler, target size, kernel, texture coordinate or wiring
            /// (a pass reading another target) fails its pass. Returns the
            /// failures.
            fn bloom_pass_gate(model: &str, gpu: &Gpu, caches: &mut ResourceCaches, at: (&FrameDesc, &H2ObjectScene, &View), input: &[u8], ours: &[u8], selfibloomination: bool) -> Vec<String> {
                let (desc, built, view) = at;
                let mut failures = Vec::new();
                let mut written: Vec<(TargetRef, Vec<u8>, [u32; 2])> = Vec::new();
                let kernels = blur_kernels(bloom_size(SHOT_SIZE, 120));
                let mut blur = 0;
                for (entry, role, color, source) in BLOOM_PASSES {
                    let (source_bytes, source_size): (&[u8], [u32; 2]) = if source == RESOLVED_TARGET {
                        (input, SHOT_SIZE)
                    } else if let Some((_, bytes, size)) = written.iter().rev().find(|(target, _, _)| *target == source) {
                        (bytes.as_slice(), *size)
                    } else {
                        failures.push(format!("{model}: {}: nothing wrote its source {source:?} before it", entry.0));
                        break;
                    };
                    if role == Role::BloomComposite {
                        let mut best = (0, 0.0, false);
                        for stepped in [false, true] {
                            let primary = BloomPlane::from_rgba8(source_bytes, source_size, stepped);
                            let reference = composite_pass(input, SHOT_SIZE, &primary, selfibloomination, Store::Nearest);
                            let changed: Vec<usize> = (0..ours.len() / 4).filter(|&at| !rgb_within(ours, input, at) || !rgb_within(&reference, input, at)).collect();
                            let share = rgb_match_over(&reference, ours, &changed);
                            if share >= best.1 {
                                best = (changed.len(), share, stepped);
                            }
                        }
                        let (count, share, stepped) = best;
                        eprintln!("NOTE {model}: pass {}: {:.2}% of {count} changed pixels ({} weights)", entry.0, 100.0 * share, if stepped { "1/256-step" } else { "exact" });
                        if count >= MIN_FEATURE_PIXELS && share < DRAWN_MATCH {
                            failures.push(format!("{model}: pass {}: {:.2}% of {count} changed pixels match the game's formula over our own input, under {:.0}%", entry.0, 100.0 * share, 100.0 * DRAWN_MATCH));
                        }
                        continue;
                    }
                    let Some(at) = desc.stages.iter().position(|stage| stage.entry == entry) else {
                        failures.push(format!("{model}: no stage draws {}", entry.0));
                        break;
                    };
                    let mut cut = desc.clone();
                    cut.stages.truncate(at + 1);
                    draw_scene(gpu, caches, &cut, built, view);
                    let Some((bytes, size)) = read_frame_target(gpu, caches, &cut, color) else {
                        failures.push(format!("{model}: {}: its target {color:?} could not be read", entry.0));
                        break;
                    };
                    // The game's target sizes: the threshold's 480 lines,
                    // a blur its source's, a copy whatever it is drawn into.
                    let expected = match role {
                        Role::BloomThreshold => bloom_size(SHOT_SIZE, 480),
                        Role::BloomBlur4 => source_size,
                        _ => size,
                    };
                    if expected != size {
                        failures.push(format!("{model}: pass {}: our target is {size:?}, the game's {expected:?}", entry.0));
                    }
                    let kernel = kernels[blur.min(kernels.len() - 1)];
                    if role == Role::BloomBlur4 {
                        blur += 1;
                    }
                    let mut best = (0, 0.0, false);
                    for stepped in [false, true] {
                        let plane = BloomPlane::from_rgba8(source_bytes, source_size, stepped);
                        let reference = match role {
                            Role::BloomThreshold => threshold_pass(&plane, SHOT_SIZE, selfibloomination, Store::Nearest),
                            Role::BloomBlur4 => blur_pass(&plane, &kernel, Store::Nearest),
                            _ => copy_pass(&plane, size, Store::Nearest),
                        };
                        if reference.texels.len() * 4 != bytes.len() {
                            continue;
                        }
                        let (count, share) = lit_match(&bytes, &plane_bytes(&reference));
                        if share >= best.1 {
                            best = (count, share, stepped);
                        }
                    }
                    let (count, share, stepped) = best;
                    eprintln!("NOTE {model}: pass {}: {:.2}% of {count} lit texels ({} weights)", entry.0, 100.0 * share, if stepped { "1/256-step" } else { "exact" });
                    if count >= MIN_FEATURE_PIXELS && share < DRAWN_MATCH {
                        failures.push(format!("{model}: pass {}: {:.2}% of {count} lit texels match the game's formula over our own input, under {:.0}%", entry.0, 100.0 * share, 100.0 * DRAWN_MATCH));
                    }
                    written.push((color, bytes, size));
                }
                failures
            }

            /// One object's bloom gate (SF-H2CE; the lead's decision: the GL
            /// preview's Halo 2 bloom is its own GLSL, known not to be the
            /// game's, research 3-h2-carryover §3.2, so the object bloom is
            /// not gated against it). Ours with the bloom against the game's
            /// chain (S4-H2): [`bloom_pass_gate`], every pass against the
            /// game's formula over our own input to it; over the pixels the
            /// bloom changes (at least [`MIN_FEATURE_PIXELS`]), ours inside
            /// [`bloom_reference`]'s rounding band (stored down and up
            /// everywhere) at [`DRAWN_MATCH`], and against the chain itself
            /// at [`DRAWN_MATCH`] where that band is within the tolerance
            /// (the end-to-end share over every changed pixel is said: the
            /// chain's gain carries any rounding of its stores past the
            /// tolerance, and the game defines no one rounding). The
            /// reference with one blur in place of four (a wrong chain) must
            /// not match; for the hologram, the reference without the
            /// hologram bloom layer must not either. The frame with the bloom OFF is
            /// still gated against the GL preview's shot with Bloom off (at
            /// least [`DRAWN_MATCH`] of the drawn pixels; the camera turned
            /// 0.3 rad must fail). `Ok(false)` when the bloom changes too few
            /// pixels to judge (said; the GL comparison still gated).
            fn bloom_gate(source: &TagSource, gpu: &Gpu, model: &str, kind: &str, hologram: bool) -> Result<bool, Vec<String>> {
                let (look, mut options) = shot(model, kind);
                if hologram {
                    let probe = shot_frame(source, &look, &options).frame;
                    let Some(control) = probe.preview.h2.hologram_control.clone() else {
                        return Err(vec![format!("{model}: no hologram control: the hologram bloom cannot be gated")]);
                    };
                    eprintln!("NOTE {model}: hologram control {control}, forced to 1");
                    options.forced = vec![(control, 1.0)];
                }
                let mut off_options = options.clone();
                off_options.bloom = false;
                options.bloom = true;
                let frame = shot_frame(source, &look, &options).frame;
                let built = h2_object_scene_with(&frame, Some(source)).map_err(|why| vec![format!("{model}: the scene did not build: {why}")])?;
                for note in &built.notes {
                    eprintln!("NOTE {model}: {note}");
                }
                let features = built.features_sized(&frame, SHOT_SIZE);
                let selfibloomination = built.bloom_parts.0 || (built.bloom_parts.1 && H2ObjectScene::hologram_on(&frame));
                eprintln!("NOTE {model}: bloom {:?}, bloom layer parts {:?}, F {selfibloomination}", features.bloom, built.bloom_parts);
                let Some(bloom) = features.bloom else {
                    return Err(vec![format!("{model}: the scene has no bloom chain: {:?}", built.notes)]);
                };
                let mut failures = Vec::new();
                if hologram && !(bloom.hologram && built.bloom_parts.1) {
                    failures.push(format!("{model}: the hologram bloom does not draw (control up, parts {:?})", built.bloom_parts));
                }
                let view = View::of_orbit(&frame.camera, SHOT_SIZE);
                let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
                built.bake(&frame, SHOT_SIZE);
                if let Some(why) = built.bloom_error() {
                    failures.push(format!("{model}: the bloom's values: {why}"));
                }
                let desc = built.frame_desc_sized(&frame, SHOT_SIZE);
                let input_desc = before_the_chain(&desc);
                let (ours, stats) = draw_scene(gpu, &mut caches, &desc, &built, &view);
                let (input, _) = draw_scene(gpu, &mut caches, &input_desc, &built, &view);
                if stats.pipelines_failed > 0 || !stats.errors.is_empty() {
                    failures.push(format!("{model}: {} pipelines failed: {:?}", stats.pipelines_failed, stats.errors));
                }
                // The chain worked with exact bilinear weights and with
                // weights in 1/256 steps (SW-H2CE: the last run's Tartarus,
                // a hologram blooming over most of the body, matched 87.25%
                // exact while the flak cannon matched 100%: a wide, strong
                // bloom carries the filter's rounding through four blurs and
                // a doubled composite). Ours is judged against the model it
                // matches better, said; the one-blur control is worked in
                // that same model.
                let pixels = ours.len() / 4;
                let everywhere: Vec<usize> = (0..pixels).collect();
                let mut models = Vec::new();
                for stepped in [false, true] {
                    let reference = bloom_reference(&input, SHOT_SIZE, selfibloomination, 4, stepped);
                    let changed: Vec<usize> = (0..pixels).filter(|&at| !rgb_within(&ours, &input, at) || !rgb_within(&reference, &input, at)).collect();
                    let on = rgb_match_over(&reference, &ours, &changed);
                    let misses: Vec<u8> = changed
                        .iter()
                        .filter(|&&at| !rgb_within(&reference, &ours, at))
                        .map(|&at| (0..3).map(|k| reference[at * 4 + k].abs_diff(ours[at * 4 + k])).max().unwrap_or(0))
                        .collect();
                    let worst = misses.iter().copied().max().unwrap_or(0);
                    let within_three = misses.iter().filter(|&&steps| steps <= 3).count();
                    eprintln!(
                        "NOTE {model}: chain with {} weights: {:.2}% of {} changed pixels; {} misses, {within_three} of them within 3 steps, worst {worst}; whole picture {:.2}%",
                        if stepped { "1/256-step" } else { "exact" },
                        100.0 * on,
                        changed.len(),
                        misses.len(),
                        100.0 * rgb_match_over(&reference, &ours, &everywhere)
                    );
                    models.push((on, stepped, changed));
                }
                let (on, stepped, changed) = models.into_iter().max_by(|a, b| a.0.total_cmp(&b.0)).expect("two models");
                let wrong = bloom_reference(&input, SHOT_SIZE, selfibloomination, 1, stepped);
                let control = rgb_match_over(&wrong, &ours, &changed);
                eprintln!(
                    "NOTE {model}: {} stages, {} draws; the bloom changes {} pixels: ours against the game's chain {:.2}% ({} weights), against one blur {:.2}%",
                    desc.stages.len(),
                    stats.draws,
                    changed.len(),
                    100.0 * on,
                    if stepped { "1/256-step" } else { "exact" },
                    100.0 * control
                );
                if on < DRAWN_MATCH && changed.len() >= MIN_FEATURE_PIXELS {
                    bloom_misses(model, BloomMisses { gpu, caches: &mut caches, desc: &desc, built: &built, view: &view, input: &input, ours: &ours, changed: &changed, selfibloomination, stepped });
                }
                // The frame with the bloom off against the GL preview's.
                let off_desc = h2_object_frame_with(frame.background, built.options, &H2FrameFeatures { bloom: None, ..features });
                let (ours_off, _) = draw_scene(gpu, &mut caches, &off_desc, &built, &view);
                let gl_off = golden_pixels("halo2_bloom_off", &look, &off_options, &ours_off);
                let background = frame.background.map(|channel| (channel * 255.0).round() as u8);
                let (union, matched) = drawn_match(&gl_off, &ours_off, background);
                let off_drawn = matched as f64 / union.max(1) as f64;
                let mut turned = frame.clone();
                turned.camera.yaw += 0.3;
                built.bake(&turned, SHOT_SIZE);
                let turned_desc = h2_object_frame_with(turned.background, built.options, &H2FrameFeatures { bloom: None, ..built.features_sized(&turned, SHOT_SIZE) });
                let (turned_off, _) = draw_scene(gpu, &mut caches, &turned_desc, &built, &View::of_orbit(&turned.camera, SHOT_SIZE));
                built.bake(&frame, SHOT_SIZE);
                let (turned_union, turned_matched) = drawn_match(&gl_off, &turned_off, background);
                let turned_drawn = turned_matched as f64 / turned_union.max(1) as f64;
                eprintln!("NOTE {model}: bloom off against the GL preview's: drawn {matched} of {union} ({:.2}%); turned control {:.2}%", 100.0 * off_drawn, 100.0 * turned_drawn);
                if union < 1000 {
                    failures.push(format!("{model}: bloom off, only {union} pixels drawn"));
                }
                if off_drawn < DRAWN_MATCH {
                    failures.push(format!("{model}: bloom off, {:.2}% of drawn pixels match the GL preview's, under {:.0}%", 100.0 * off_drawn, 100.0 * DRAWN_MATCH));
                }
                if turned_drawn >= DRAWN_MATCH {
                    failures.push(format!("{model}: bloom off, the turned control matched {:.2}%: the gate cannot tell a wrong picture", 100.0 * turned_drawn));
                }
                if changed.len() < MIN_FEATURE_PIXELS {
                    eprintln!("NOTE {model}: the bloom changes only {} pixels, under {MIN_FEATURE_PIXELS}: not gated against the chain", changed.len());
                    return if failures.is_empty() { Ok(false) } else { Err(failures) };
                }
                // S4-H2: the end-to-end share (`on`) is said, not gated. The
                // game defines each pass (one formula, one RGBA8 store, read
                // in `halo2_tag_test`), not the eight stores' rounding: with
                // the alpha path's gain a step stored either way upstream
                // moves the picture by up to 8 steps, and D3D11 leaves each
                // store and each filter's weights that much room. So: every
                // pass against the game's formula over our own input; ours
                // inside the chain's rounding band (the chain stored down
                // and up everywhere); and, where that band is no wider than
                // the tolerance (the game's picture defined to it), ours
                // against the chain itself. Controls: the one-blur chain and
                // the chain without the hologram layer must disagree (the
                // one-blur chain's band is said, a wide band's measure).
                failures.extend(bloom_pass_gate(model, gpu, &mut caches, (&desc, &built, &view), &input, &ours, selfibloomination));
                let tolerance = (TOLERANCE * 255.0).floor() as u8;
                let band_of = |blurs: usize| {
                    (
                        bloom_reference_stored(&input, SHOT_SIZE, selfibloomination, blurs, stepped, Store::Down),
                        bloom_reference_stored(&input, SHOT_SIZE, selfibloomination, blurs, stepped, Store::Up),
                    )
                };
                let inside = |(low, high): &(Vec<u8>, Vec<u8>), at: usize| (0..3).all(|k| ours[at * 4 + k].saturating_add(tolerance) >= low[at * 4 + k] && ours[at * 4 + k] <= high[at * 4 + k].saturating_add(tolerance));
                let band = band_of(4);
                let band_share = changed.iter().filter(|&&at| inside(&band, at)).count() as f64 / changed.len().max(1) as f64;
                let wrong_band = band_of(1);
                let wrong_band_share = changed.iter().filter(|&&at| inside(&wrong_band, at)).count() as f64 / changed.len().max(1) as f64;
                let defined: Vec<usize> = changed.iter().copied().filter(|&at| (0..3).all(|k| band.1[at * 4 + k].saturating_sub(band.0[at * 4 + k]) <= tolerance)).collect();
                let chain = bloom_reference(&input, SHOT_SIZE, selfibloomination, 4, stepped);
                let defined_share = rgb_match_over(&chain, &ours, &defined);
                eprintln!(
                    "NOTE {model}: ours inside the chain's rounding band over {:.2}% of {} changed pixels (one blur's band {:.2}%); where the band is within the tolerance ({} pixels) ours matches the chain {:.2}%",
                    100.0 * band_share,
                    changed.len(),
                    100.0 * wrong_band_share,
                    defined.len(),
                    100.0 * defined_share
                );
                if band_share < DRAWN_MATCH {
                    failures.push(format!("{model}: ours inside the chain's rounding band over {:.2}% of the pixels the bloom changes, under {:.0}%", 100.0 * band_share, 100.0 * DRAWN_MATCH));
                }
                if defined.len() >= MIN_FEATURE_PIXELS && defined_share < DRAWN_MATCH {
                    failures.push(format!("{model}: where the chain's band is within the tolerance, {:.2}% of {} pixels match the game's chain, under {:.0}%", 100.0 * defined_share, defined.len(), 100.0 * DRAWN_MATCH));
                }
                if control >= DRAWN_MATCH {
                    failures.push(format!("{model}: the chain with one blur matches {:.2}%: the gate cannot tell a wrong chain", 100.0 * control));
                }
                if hologram {
                    // The hologram bloom layer's alpha must matter: the
                    // chain over the input drawn without it must not match.
                    let mut held = input_desc.clone();
                    held.stages.retain(|stage| stage.entry != HOLOGRAM_BLOOM);
                    let (without, _) = draw_scene(gpu, &mut caches, &held, &built, &view);
                    let held_reference = bloom_reference(&without, SHOT_SIZE, built.bloom_parts.0, 4, stepped);
                    let held_match = rgb_match_over(&held_reference, &ours, &changed);
                    eprintln!("NOTE {model}: without the hologram bloom layer the chain matches {:.2}%", 100.0 * held_match);
                    if held_match >= DRAWN_MATCH {
                        failures.push(format!("{model}: without the hologram bloom layer the chain matches {:.2}%: the gate cannot tell the layer", 100.0 * held_match));
                    }
                }
                if failures.is_empty() { Ok(true) } else { Err(failures) }
            }

            /// The bloom gate's objects: the masterchief (no bloom layer:
            /// only the threshold of its highlights, `F` 0), objects whose
            /// shaders have a `bloom` layer (`illum_bloom` and
            /// `tex_bump_illum_bloom` templates: the monitor, the flak
            /// cannon, the news drone; `F` 1), and Tartarus, whose model's
            /// hologram shader (`tartarus_overshield`, a `bloom` layer)
            /// draws while its `hologram control function` is up (the last
            /// round's cortana has none in the kit). Each with whether its
            /// hologram is gated.
            const BLOOM_OBJECTS: [(&str, &str, bool); 5] = [
                ("objects\\characters\\masterchief\\masterchief", "biped", false),
                ("objects\\characters\\monitor\\monitor", "biped", false),
                ("objects\\weapons\\support_high\\flak_cannon\\flak_cannon", "weapon", false),
                ("objects\\cinematics\\news_drone\\news_drone", "scenery", false),
                ("objects\\characters\\brute\\tartarus\\brute_tartarus", "biped", true),
            ];

            /// The object bloom (SW-H2b's port of the game's DXBC chain)
            /// against the game's chain worked on the CPU, on every
            /// [`BLOOM_OBJECTS`] object ([`bloom_gate`]); at least one must
            /// be gated, and the hologram's must be. Skipped, and said,
            /// without the kit's `halo2_tag_test.exe`.
            #[test]
            fn halo2_bloom_matches_the_games_chain() {
                let Some(source) = kit_source(GameId::Halo2) else {
                    eprintln!("halo2_bloom_matches_the_games_chain: kit skipped (no Halo 2 kit)");
                    return;
                };
                if kit_library(&source).is_none() {
                    eprintln!("halo2_bloom_matches_the_games_chain: skipped (no halo2_tag_test.exe beside the kit's tags: no bloom chain)");
                    return;
                }
                let Some(gpu) = device::gpu_for("halo2_bloom_matches_the_games_chain") else {
                    return;
                };
                let (mut failures, mut gated) = (Vec::new(), 0);
                for (model, kind, hologram) in BLOOM_OBJECTS {
                    match bloom_gate(&source, gpu, model, kind, hologram) {
                        Ok(true) => gated += 1,
                        Ok(false) if hologram => failures.push(format!("{model}: the hologram bloom changes too few pixels: the gate would see nothing")),
                        Ok(false) => {}
                        Err(why) => {
                            gated += 1;
                            failures.extend(why);
                        }
                    }
                }
                eprintln!("NOTE bloom: {gated} of {} objects gated", BLOOM_OBJECTS.len());
                if gated == 0 {
                    failures.push("no candidate object's bloom changes enough pixels: the gate saw nothing".to_owned());
                }
                assert!(failures.is_empty(), "{}", failures.join("\n"));
            }

            /// One sprite kind's gate over `candidates` (SW-SP): each shot
            /// with `kind` (an `h2.*` feature path) kept and every other
            /// sprite kind dropped, gated by [`gate_feature`] against the
            /// same scene without the sprite stage, where its quads draw.
            /// Returns the failures and how many objects were gated; an
            /// object whose sprites draw nothing, or change fewer pixels
            /// than the gate can judge (off at rest, hidden), is said and
            /// not gated.
            fn gate_sprites(source: &crate::core::source::TagSource, gpu: &Gpu, kind: &str, candidates: &[(&str, &str, f32)]) -> (Vec<String>, usize) {
                let (mut failures, mut gated) = (Vec::new(), 0);
                for &(model, group, time) in candidates {
                    let set = |options: &mut ShotOptions| {
                        options.dropped.retain(|path| path != kind);
                        options.time = time;
                    };
                    // SW-H2CE: a candidate the preview cannot load (the last
                    // run's welder: "This object references no model") is
                    // said and skipped before the GL shot, whose load panics.
                    let (look, mut looking) = shot(model, group);
                    set(&mut looking);
                    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| drop(shot_frame(source, &look, &looking)))).is_err() {
                        eprintln!("NOTE {model}: the preview cannot load it: not gated");
                        continue;
                    }
                    let shot = match feature_shot(source, model, group, &set) {
                        Ok(shot) => shot,
                        Err(why) => {
                            failures.push(why);
                            continue;
                        }
                    };
                    let Some(sprites) = &shot.built.sprites else {
                        eprintln!("NOTE {model}: no sprites of any kind: not gated");
                        continue;
                    };
                    shot.built.bake(&shot.frame, SHOT_SIZE);
                    let (runs, quads, left_out) = sprites.feed.counts();
                    eprintln!("NOTE {model} {kind}: {runs} runs, {quads} quads, {left_out} runs past the slots at t={time}");
                    if quads == 0 {
                        eprintln!("NOTE {model} {kind}: nothing drawn: not gated");
                        continue;
                    }
                    let features = shot.built.features_sized(&shot.frame, SHOT_SIZE);
                    let off = h2_object_frame_with(shot.frame.background, shot.built.options, &H2FrameFeatures { sprites: false, ..features });
                    let found = gate_feature(gpu, &format!("{model} {kind}"), &shot, Off::Desc(Box::new(off)));
                    if found.iter().any(|why| why.contains("the gate cannot see it")) {
                        eprintln!("NOTE {model} {kind}: too few pixels to judge (hidden or faint): not gated");
                        continue;
                    }
                    gated += 1;
                    failures.extend(found);
                }
                (failures, gated)
            }

            /// Kit objects with a light volume: the underwater caustic
            /// light's, the manacles' emitter and restrictor, the armed flak
            /// bolt's effect, the masterchief's flashlight.
            const LIGHT_VOLUME_OBJECTS: [(&str, &str, f32); 4] = [
                ("objects\\cinematics\\nature\\underwater_caustic_light\\underwater_caustic_light", "scenery", 0.0),
                ("objects\\cinematics\\covenant\\manacles\\manacles", "scenery", 0.0),
                ("objects\\weapons\\support_high\\flak_cannon\\projectiles\\flak_bolt\\flak_bolt", "projectile", 0.5),
                ("objects\\characters\\masterchief\\masterchief", "biped", 0.0),
            ];

            /// The light volumes (SW-SP, `draw_before_antennas`) against the
            /// GL preview on every [`LIGHT_VOLUME_OBJECTS`] object that
            /// draws one (none is a failure: the gate would see nothing).
            #[test]
            fn halo2_light_volumes_match_the_gl_preview() {
                let Some(source) = kit_source(GameId::Halo2) else {
                    eprintln!("halo2_light_volumes_match_the_gl_preview: kit skipped (no Halo 2 kit)");
                    return;
                };
                let Some(gpu) = device::gpu_for("halo2_light_volumes_match_the_gl_preview") else {
                    return;
                };
                let (mut failures, gated) = gate_sprites(&source, gpu, "h2.light_volumes", &LIGHT_VOLUME_OBJECTS);
                eprintln!("NOTE light volumes: {gated} of {} objects gated", LIGHT_VOLUME_OBJECTS.len());
                if gated == 0 {
                    failures.push("no candidate object draws a light volume: the gate saw nothing".to_owned());
                }
                assert!(failures.is_empty(), "{}", failures.join("\n"));
            }

            /// Kit objects with a lens flare: the caustic light's, cortana's,
            /// the warthog's head and tail lights, the pelican's jets, the
            /// assault bomb's, the energy blade's effects'.
            const FLARE_OBJECTS: [(&str, &str, f32); 6] = [
                ("objects\\cinematics\\nature\\underwater_caustic_light\\underwater_caustic_light", "scenery", 0.0),
                ("objects\\characters\\cortana\\cortana", "biped", 0.0),
                ("objects\\vehicles\\warthog\\warthog", "vehicle", 0.0),
                ("objects\\vehicles\\pelican\\pelican", "vehicle", 0.0),
                ("objects\\weapons\\multiplayer\\assault_bomb\\assault_bomb", "weapon", 0.0),
                ("objects\\weapons\\melee\\energy_blade\\energy_blade", "weapon", 0.5),
            ];

            /// The lens flares (SW-SP, `draw_flares`: the sprites, their
            /// highlight, their two occlusion shares counted against the
            /// frame's depth) against the GL preview on every
            /// [`FLARE_OBJECTS`] object that draws one (none is a failure).
            #[test]
            fn halo2_object_flares_match_the_gl_preview() {
                let Some(source) = kit_source(GameId::Halo2) else {
                    eprintln!("halo2_object_flares_match_the_gl_preview: kit skipped (no Halo 2 kit)");
                    return;
                };
                let Some(gpu) = device::gpu_for("halo2_object_flares_match_the_gl_preview") else {
                    return;
                };
                let (mut failures, gated) = gate_sprites(&source, gpu, "h2.flares", &FLARE_OBJECTS);
                eprintln!("NOTE flares: {gated} of {} objects gated", FLARE_OBJECTS.len());
                if gated == 0 {
                    failures.push("no candidate object draws a lens flare: the gate saw nothing".to_owned());
                }
                assert!(failures.is_empty(), "{}", failures.join("\n"));
            }

            /// Kit objects with an antenna (SW-H2CE: the kit's three
            /// `.antenna` tags, `warthog_antenna`, `scorpion_short_antenna`
            /// and `scorpion_medium_antenna`, named by these object tags,
            /// a byte search of the kit's `objects\` tags).
            const ANTENNA_OBJECTS: [(&str, &str, f32); 3] = [
                ("objects\\vehicles\\warthog\\warthog", "vehicle", 0.0),
                ("objects\\vehicles\\mongoose\\mongoose", "vehicle", 0.0),
                ("objects\\vehicles\\scorpion\\turrets\\cannon\\cannon", "vehicle", 0.0),
            ];

            /// The antennas (SW-H2CE, `draw_antennas` in the dx9 sprite
            /// pass) against the GL preview on every [`ANTENNA_OBJECTS`]
            /// object that draws one (none is a failure). The feature's
            /// control: the same scene without the sprite stage.
            #[test]
            fn halo2_antennas_match_the_gl_preview() {
                let Some(source) = kit_source(GameId::Halo2) else {
                    eprintln!("halo2_antennas_match_the_gl_preview: kit skipped (no Halo 2 kit)");
                    return;
                };
                let Some(gpu) = device::gpu_for("halo2_antennas_match_the_gl_preview") else {
                    return;
                };
                let (mut failures, gated) = gate_sprites(&source, gpu, "antennas", &ANTENNA_OBJECTS);
                eprintln!("NOTE antennas: {gated} of {} objects gated", ANTENNA_OBJECTS.len());
                if gated == 0 {
                    failures.push("no candidate object draws an antenna: the gate saw nothing".to_owned());
                }
                assert!(failures.is_empty(), "{}", failures.join("\n"));
            }

            /// Kit objects with particle systems, each shot at a time and,
            /// where its systems' LOD needs it, from an eye that far (world
            /// units) off a point beside it ([`particle_framing`]).
            ///
            /// S4-H2, the last run's cause: no candidate drew anything, in
            /// the GL preview either (ours without the feature matched GL
            /// 100%). The cigar's `constant_smoke` system is "independent of
            /// camera mode", so its LOD gets the near pair (`h2_baked_lod`:
            /// near 0, feather in 1 at its rate), and both its emission rate
            /// and its alpha are multiplied by `system lod` (the emitter's
            /// output modifier input 7, tag read): `calc_lod_amount` (tag_test
            /// `sub_5D7990`) is `distance / 1` under a world unit, and the
            /// default framing of a 0.015-unit cigar puts the eye about 0.03
            /// units off (`eye = 1.1·r / tan 30° / scale`), so lod ≈ 0.03 and
            /// nothing shows, as in the game. Its particles are also tiny
            /// (0.01–0.075 units) and few (rate ≤ 0.5). So the cigar is shot
            /// from 1.2 units, and two effect sceneries whose systems are
            /// bigger are added from 3 units, inside their LOD (feather in 1,
            /// out at 10 − 2.5 and 15 − 5): `fire_basic_large` (fire, 0.5
            /// units, and fiery smoke) and `smoke_thin_medium` (0.2–0.8
            /// units). The masterchief's, Tartarus', the flak cannon's and
            /// the scarab rear gun's systems are their events' (none at
            /// rest): kept, said when they show nothing.
            const PARTICLE_OBJECTS: [(&str, &str, f32, Option<f32>); 7] = [
                ("objects\\characters\\masterchief\\masterchief", "biped", 2.0, None),
                ("objects\\characters\\brute\\tartarus\\brute_tartarus", "biped", 2.0, None),
                ("objects\\weapons\\support_high\\flak_cannon\\flak_cannon", "weapon", 2.0, None),
                ("scenarios\\objects\\covenant\\military\\scarab\\scarab_rear_gun\\scarab_rear_gun", "vehicle", 2.0, None),
                ("objects\\cinematics\\cigar\\cigar", "scenery", 2.0, Some(1.2)),
                ("effects\\scenery\\fires\\fire_basic_large", "scenery", 2.0, Some(3.0)),
                ("effects\\scenery\\smoke\\smoke_thin_medium", "scenery", 3.0, Some(3.0)),
            ];

            /// The scale and focus that put the eye `eye` world units from
            /// the orbit point, and that point a quarter of `eye` beside the
            /// object's centre along model x (S4-H2): the eye's world
            /// distance goes as `1 / scale` (`eye_position`), so a probe at
            /// the default scale gives it; the point is off the centre so the
            /// gate's control, the camera turned 0.3 rad about it, moves a
            /// plume rising through the centre (about the centre it would
            /// stay on the turn's axis).
            fn particle_framing(source: &TagSource, look: &Shot, options: &ShotOptions, eye: f32) -> (f32, [f32; 3]) {
                let probe = shot_frame(source, look, options).frame;
                let center = probe.camera.center;
                let at = eye_position(&probe.camera);
                let fit = (0..3).map(|k| (at[k] - center[k]).powi(2)).sum::<f32>().sqrt();
                eprintln!("NOTE {}: the default framing's eye is {fit} units off; shot from {eye}", look.model);
                (fit / eye.max(1e-3), [center[0] + 0.25 * eye, center[1], center[2]])
            }

            /// The object's particle systems (SW-H2CE, `draw_dx9_particles`)
            /// against the GL preview on every [`PARTICLE_OBJECTS`] object
            /// whose systems show (none is a failure); one whose systems
            /// draw nothing or too little to judge is said and not gated.
            /// The feature's control: the same scene without the particle
            /// stage (and the gate's camera turned 0.3 rad).
            #[test]
            fn halo2_particle_systems_match_the_gl_preview() {
                let Some(source) = kit_source(GameId::Halo2) else {
                    eprintln!("halo2_particle_systems_match_the_gl_preview: kit skipped (no Halo 2 kit)");
                    return;
                };
                let Some(gpu) = device::gpu_for("halo2_particle_systems_match_the_gl_preview") else {
                    return;
                };
                let (mut failures, mut gated) = (Vec::new(), 0);
                for (model, kind, time, eye) in PARTICLE_OBJECTS {
                    let base = |options: &mut ShotOptions| {
                        options.dropped.retain(|path| path != "particles");
                        options.time = time;
                    };
                    let framing = eye.map(|eye| {
                        let (look, mut options) = shot(model, kind);
                        base(&mut options);
                        particle_framing(&source, &look, &options, eye)
                    });
                    let set = |options: &mut ShotOptions| {
                        base(options);
                        if let Some((scale, focus)) = framing {
                            options.scale = Some(scale);
                            options.focus = Some(focus);
                        }
                    };
                    let shot = match feature_shot(&source, model, kind, &set) {
                        Ok(shot) => shot,
                        Err(why) => {
                            failures.push(why);
                            continue;
                        }
                    };
                    let Some(layer) = &shot.built.particles else {
                        eprintln!("NOTE {model}: {} particle systems, none drawn here: not gated", shot.frame.preview.particles.len());
                        continue;
                    };
                    let eye_at = eye_position(&shot.frame.camera);
                    eprintln!("NOTE {model}: {} particle parts, {} systems of {}, eye at {eye_at:?}; {:?}", layer.instances().len(), layer.counts.drawn, layer.counts.systems, layer.notes);
                    let features = shot.built.features_sized(&shot.frame, SHOT_SIZE);
                    let off = h2_object_frame_with(shot.frame.background, shot.built.options, &H2FrameFeatures { particles: false, ..features });
                    let found = gate_feature(gpu, &format!("{model} particles"), &shot, Off::Desc(Box::new(off)));
                    if found.iter().any(|why| why.contains(CANNOT_SEE)) {
                        eprintln!("NOTE {model}: its particles change too few pixels to judge at t={time}: not gated");
                        failures.extend(found.into_iter().filter(|why| !why.contains(CANNOT_SEE)));
                        continue;
                    }
                    gated += 1;
                    failures.extend(found);
                }
                eprintln!("NOTE particle systems: {gated} of {} objects gated", PARTICLE_OBJECTS.len());
                if gated == 0 {
                    failures.push("no candidate object's particle systems show: the gate saw nothing".to_owned());
                }
                assert!(failures.is_empty(), "{}", failures.join("\n"));
            }

            /// Liquids and contrails (SW-SP): no kit object found to show
            /// either at rest (the kit's liquids are fired beams; a contrail
            /// trails motion, and a still shot has none). Each candidate
            /// that does draw one is gated; none drawing is said, not failed
            /// (the gate cannot judge what the kit does not show).
            #[test]
            fn halo2_liquids_and_contrails_match_the_gl_preview_where_shown() {
                let Some(source) = kit_source(GameId::Halo2) else {
                    eprintln!("halo2_liquids_and_contrails_match_the_gl_preview_where_shown: kit skipped (no Halo 2 kit)");
                    return;
                };
                let Some(gpu) = device::gpu_for("halo2_liquids_and_contrails_match_the_gl_preview_where_shown") else {
                    return;
                };
                let liquids = [("objects\\characters\\sentinel_aggressor\\weapons\\beam\\sentinel_aggressor_beam", "weapon", 1.0)];
                // The welder has no model (the last run's panic); the probe
                // in `gate_sprites` would skip it, said.
                let contrails = [("objects\\vehicles\\banshee\\banshee", "vehicle", 2.0)];
                let (mut failures, liquid_gated) = gate_sprites(&source, gpu, "h2.liquids", &liquids);
                let (contrail_failures, contrail_gated) = gate_sprites(&source, gpu, "h2.contrails", &contrails);
                failures.extend(contrail_failures);
                eprintln!("NOTE liquids: {liquid_gated} of {} gated; contrails: {contrail_gated} of {} gated (none shown is not a failure here)", liquids.len(), contrails.len());
                assert!(failures.is_empty(), "{}", failures.join("\n"));
            }
        }
    }
}
