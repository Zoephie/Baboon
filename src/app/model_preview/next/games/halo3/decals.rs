//! Halo 3's scenario decals: E-G's meshes (walked over collision surfaces,
//! `structure_runtime_decals.rs`), drawn in their two passes. Package B-8.
//! Sources: 1-h3 E.1, 2-h3 §6.
//!
//! - **Pass.** `_pass_post_albedo` (the decal's `runtime pass` 0) draws into
//!   the albedo target after object, structure and sky albedo;
//!   `_pass_post_static_lighting` (1, option `render_pass` = `post_lighting`)
//!   into the accumulation after static lighting (E.1.5; T `0x140A87A20`
//!   derives the field, 2-h3 §6.2). Post-lighting decals carry
//!   [`DECAL_LIT`], the rest [`DrawableTags::DECAL`].
//! - **Vertex.** `rasterizer_vertex_world` (E.1.4), drawn on vertex type
//!   `world` when the decal bump-modulates, else `flat_world` (Ares
//!   `decals.cpp:3264`; MCC `4 * ((flags & 2) == 0)`). On PC both read
//!   `s_world_vertex`'s float position, texcoord, normal, tangent and
//!   binormal: [`decal_layout`].
//! - **Strip.** E-G's mesh is the game's strip with degenerate joins; it is
//!   drawn here as the triangle list the strip makes (odd triangles turned
//!   back), the same triangles, since decals draw with no culling.
//! - **State** (2-h3 §6.3, E.1.5): depth tested, not written; the `decals`
//!   z-mode's slope bias −0.5, sign turned for the reversed float depth
//!   (+0.5); no culling; blend from the render method's `blend_mode`; the
//!   albedo pass writes RGB of the albedo target (RGBA when it
//!   specular-modulates) and nothing of the normal target; the lit pass
//!   writes RGB. Stencil mode `decals` rejects a pixel where a decorator set
//!   bit 32: tested here as "bit 32 clear" (`Equal` against the reference 0
//!   with read mask 32, the same predicate as the engine's `NotEqual` 32).
//! - **Fade.** `get_distance_fade` (MCC `0x1801C1B54`): `clamp((end − d) /
//!   (end − start))` over the system's `distance fade range` (0/0 → 10/15,
//!   `end ≥ start + 0.0001` at cache build) is [`DistanceFade::LinearFrom`],
//!   `d` measured from the system's collision point ([`decal_fade`]). A
//!   decal faded to 0 is not drawn.
//! - **Clusters.** A system is drawn when any of the clusters its
//!   collision point's sphere reaches is visible ([`decal_system_clusters`],
//!   [`place_decal_clusters`]).
//!
//! - **Bump** (`c_decal::render`, Ares `decals.cpp:3244-3343`): a
//!   bump-modulating post-albedo decal draws twice: first with the normal
//!   target's writes off, then with the albedo target's off, the normal
//!   target's all, blended `alpha_blend`. The second draws are a stage of
//!   their own after the first ([`DECAL_BUMP`]), so where two bump decals
//!   overlap the engine's per-decal interleave is not kept.
//! - **Specular**: a specular-modulating albedo draw writes the albedo
//!   target's alpha too, with the separate alpha blend `to_constant`
//!   (`rasterizer_states.cpp:609`: `BLEND_FACTOR`, `INV_SRC_ALPHA`, add) and
//!   the blend factor `real_alpha_to_pixel32(specular multiplier)`
//!   ([`LayerMaterial::blend_constant`]; the executor sets no blend constant
//!   yet, so wgpu's 0 is used until it does).
//!
//! Not drawn as the engine does: the
//! constant depth bias (−0.000005 of the D3D9 range: no float-depth
//! equivalent), the per-decal `fade` constant (the material's, 1) and a
//! sprite chosen per decal (the material's is the definition's).

use std::collections::HashMap;
use std::sync::Arc;

use blam_sim::geometry::geometry_sampling::quaternion_basis;
use blam_sim::physics::collision_bsp::CollisionTestFlags;
use blam_sim::physics::collisions::LeafLocator;
use blam_sim::scenario::scenario_zone_state::Level;
use blam_sim::structures::cluster_partitions::structure_clusters_in_sphere;
use blam_sim::structures::structure_bsp_constants::ClusterReference;
use blam_sim::structures::structure_runtime_decals::{
    DecalMesh, DecalPass, DecalSystemDefinition, RuntimeDecalInputs, runtime_decal_test_point,
};
use blam_tags::math::{RealPoint3d, RealVector3d};

use blam_sim::render::render_blend::Gen3Blend;
use blam_render::rasterizer::rasterizer_states::BlendKey;
use blam_render::rasterizer::rasterizer_states::CullKey;
use blam_render::rasterizer::rasterizer_states::DepthBiasKey;
use blam_render::rasterizer::rasterizer_states::StencilKey;
use blam_render::rasterizer::PassState;
use blam_sim::math::bounds::Aabb;
use blam_sim::math::bounds::IDENTITY_TRANSFORM;
use blam_sim::visibility::visibility_collection::DistanceFade;
use blam_render::render::render_picking::Picked;
use blam_render::render::render_mesh::VertexFormat;
use blam_render::render::render_instance::DrawableTags;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_sim::visibility::visibility_collection::FadeRange;
use blam_render::render::render_instance::Instance;
use blam_render::render::render_instance::InstanceLighting;
use blam_render::render_methods::render_method_submit::MaterialEntry;
use blam_render::render_methods::render_method_submit::MaterialId;
use blam_render::render::render_mesh::MeshDesc;
use blam_render::render::render_mesh::MeshEntry;
use blam_render::render::render_mesh::MeshId;
use blam_render::render::render_mesh::MeshPart;
use blam_render::render::render_mesh::PartKind;
use blam_render::render::render_instance::PickId;
use blam_render::render::render_scene::Scene;
use blam_render::render::render_mesh::VertexLayout;
use blam_render::render::render_stages::DrawOrder;
use blam_render::render::render_stages::PassFilter;
use blam_render::render::render_stages::Select;
use blam_render::render::render_stages::StageDesc;
use blam_render::render::render_stages::StageKind;
use blam_render::render::render_stages::TargetRef;

use super::materials::{LIT, pass_state};
use super::shaders::Halo3Vertex;
use super::transparents::{
    DECAL_BUMP, DECAL_LIT, FrameSlot, Layer, LayerMaterial, LayerMaterials, LayerOutput, LayerStage, LayerTargets, MethodRef, attribute, pick_kind,
    push_f32s,
};

/// The stage entries of the two passes, and of the bump decals' second draw.
pub const DECAL_ALBEDO_ENTRY: EntryName = EntryName("halo3_decal_post_albedo");
pub const DECAL_BUMP_ENTRY: EntryName = EntryName("halo3_decal_bump");
pub const DECAL_LIT_ENTRY: EntryName = EntryName("halo3_decal_post_lighting");

/// The render-method entry a decal draws (`decal_fx` `default_vs/ps`).
pub const DECAL_METHOD_ENTRY: &str = "default";

/// Bytes per decal vertex.
pub const DECAL_VERTEX_BYTES: u32 = 56;

/// `s_world_vertex` on PC (`hlsl_vertex_types_fx:39`), floats, at the
/// semantics' fixed locations.
pub fn decal_layout() -> VertexLayout {
    use VertexFormat::{Float32x2, Float32x3};
    VertexLayout {
        stride: DECAL_VERTEX_BYTES,
        attributes: vec![
            attribute("POSITION0", Float32x3, 0),
            attribute("TEXCOORD0", Float32x2, 12),
            attribute("NORMAL0", Float32x3, 20),
            attribute("TANGENT0", Float32x3, 32),
            attribute("BINORMAL0", Float32x3, 44),
        ],
    }
}

/// The triangles of a strip with degenerate joins: triangle `i` is
/// `(s[i], s[i+1], s[i+2])`, odd ones turned back so every triangle keeps
/// the strip's winding; a triangle naming one vertex twice is a join.
pub fn strip_triangles(strip: &[u16]) -> Vec<u32> {
    let mut out = Vec::with_capacity(strip.len().saturating_sub(2) * 3);
    for (i, w) in strip.windows(3).enumerate() {
        let (a, b, c) = (u32::from(w[0]), u32::from(w[1]), u32::from(w[2]));
        if a == b || b == c || a == c {
            continue;
        }
        if i % 2 == 0 {
            out.extend_from_slice(&[a, b, c]);
        } else {
            out.extend_from_slice(&[b, a, c]);
        }
    }
    out
}

/// `blend_mode_from_string`'s modes (`e_render_method_blend_mode` order,
/// blam_tags `BLEND_MODES`).
const HALO3_BLENDS: [Gen3Blend; 14] = [
    Gen3Blend::Opaque,
    Gen3Blend::Additive,
    Gen3Blend::Multiply,
    Gen3Blend::AlphaBlend,
    Gen3Blend::DoubleMultiply,
    Gen3Blend::PreMultiplied,
    Gen3Blend::Maximum,
    Gen3Blend::MultiplyAdd,
    Gen3Blend::AddSrcTimesDstAlpha,
    Gen3Blend::AddSrcTimesSrcAlpha,
    Gen3Blend::InvAlphaBlend,
    Gen3Blend::MotionBlurStatic,
    Gen3Blend::MotionBlurInhibit,
    Gen3Blend::AddSrcTimesSrcAlphaAccumAlpha,
];

/// A decal's blend mode by its `blend_mode` option name, as the bake reads
/// it (a prefix match in the table's order, `opaque` when none).
pub fn decal_blend(options: &[(String, String)]) -> Gen3Blend {
    let name = options.iter().find(|(category, _)| category == "blend_mode").map_or("opaque", |(_, option)| option.as_str());
    HALO3_BLENDS[blam_tags::render_method::BlendDialect::Halo3.mode_index(name)]
}

/// The decals' constant bias on the reversed float depth: one wgpu step is
/// `2^(e − 23)` of the fragment's depth, so 8192 steps pull a decal about
/// 0.1% of its distance toward the camera (1 cm at 10 wu). The game's
/// −0.000005 of a fixed 24-bit range has no float equivalent, and the
/// engine-clipped decal triangles are not bit-coplanar with the structure's
/// decompressed positions: without it 45 of 48 guardian cameras saw no
/// decal pixel (measured: 0 → 8192 steps turns them on; 100 does not).
pub const DECAL_FLOAT_BIAS: i32 = 8192;

fn decal_stencil() -> StencilKey {
    let face = wgpu::StencilFaceState {
        compare: wgpu::CompareFunction::Equal,
        fail_op: wgpu::StencilOperation::Keep,
        depth_fail_op: wgpu::StencilOperation::Keep,
        pass_op: wgpu::StencilOperation::Keep,
    };
    StencilKey::new(&wgpu::StencilState { front: face, back: face, read_mask: 32, write_mask: 0 })
}

/// The `decals` z-mode, stencil mode and cull, with `blend` and `write_mask`.
fn decal_base(blend: [BlendKey; 4], write_mask: [u8; 4]) -> PassState {
    // H3-FERNS diagnostic (tests only): `BABOON_DECAL_BIAS=<constant>,<slope>`
    // replaces the decals' depth bias; `BABOON_DECAL_DEPTH=always` turns
    // their depth test off.
    #[cfg(test)]
    let (bias, depth_compare) = {
        let bias = std::env::var("BABOON_DECAL_BIAS").ok().map_or(DepthBiasKey::new(DECAL_FLOAT_BIAS, 0.5), |v| {
            let (c, s) = v.split_once(',').expect("BABOON_DECAL_BIAS: constant,slope");
            DepthBiasKey::new(c.trim().parse().expect("a constant"), s.trim().parse().expect("a slope"))
        });
        let always = std::env::var("BABOON_DECAL_DEPTH").is_ok_and(|v| v == "always");
        (bias, if always { Some(wgpu::CompareFunction::Always) } else { None })
    };
    #[cfg(not(test))]
    let (bias, depth_compare): (DepthBiasKey, Option<wgpu::CompareFunction>) = (DepthBiasKey::new(DECAL_FLOAT_BIAS, 0.5), None);
    let state = PassState {
        blend,
        depth_write: false,
        stencil: decal_stencil(),
        cull: CullKey::NONE,
        bias,
        write_mask,
        ..PassState::default()
    };
    match depth_compare {
        Some(compare) => PassState { depth_compare: blam_render::rasterizer::rasterizer_states::CompareKey::new(compare), ..state },
        None => state,
    }
}

/// `_separate_alpha_blend_to_constant`: alpha `src·K + dst·(1 − src.a)`.
const TO_CONSTANT: wgpu::BlendComponent = wgpu::BlendComponent {
    src_factor: wgpu::BlendFactor::Constant,
    dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
    operation: wgpu::BlendOperation::Add,
};

/// The state a decal's (first) draw is in (module doc).
pub fn decal_state(blend: Gen3Blend, pass: DecalPass, specular_modulate: bool) -> PassState {
    // The method's blend as an object's blended pass takes it.
    let blended = pass_state(LIT, if blend == Gen3Blend::Opaque { Gen3Blend::AlphaBlend } else { blend }, true);
    let mut blend_keys = if blend == Gen3Blend::Opaque { PassState::default().blend } else { blended.blend };
    let rgb = wgpu::ColorWrites::COLOR.bits() as u8;
    let all = wgpu::ColorWrites::ALL.bits() as u8;
    let specular = specular_modulate && pass == DecalPass::PostAlbedo;
    if specular {
        let color = blend_keys[0].state().map_or(wgpu::BlendComponent::REPLACE, |state| state.color);
        blend_keys[0] = BlendKey::new(Some(wgpu::BlendState { color, alpha: TO_CONSTANT }));
    }
    let write_mask = match pass {
        DecalPass::PostAlbedo => [if specular { all } else { rgb }, 0, 0, 0],
        DecalPass::PostStaticLighting => [rgb; 4],
    };
    decal_base(blend_keys, write_mask)
}

/// A bump-modulating decal's second draw: the normal target only, every
/// channel, `alpha_blend`.
pub fn decal_bump_state() -> PassState {
    // `_alpha_blend_alpha_blend`, as an object's blended pass takes it.
    let alpha = pass_state(LIT, Gen3Blend::AlphaBlend, true).blend[0];
    // H3-FERNS diagnostic (tests only): `BABOON_DECAL_BUMP_BLEND=none`
    // writes the bump pass's normal unblended.
    #[cfg(test)]
    let alpha = if std::env::var("BABOON_DECAL_BUMP_BLEND").is_ok_and(|v| v == "none") { BlendKey::NONE } else { alpha };
    decal_base([BlendKey::NONE, alpha, BlendKey::NONE, BlendKey::NONE], [0, wgpu::ColorWrites::ALL.bits() as u8, 0, 0])
}

/// `real_alpha_to_pixel32(multiplier)` as the blend constant: the
/// multiplier through a byte.
pub fn specular_blend_constant(multiplier: f32) -> [f64; 4] {
    let k = f64::from((multiplier.clamp(0.0, 1.0) * 255.0).round()) / 255.0;
    [k; 4]
}

/// A system's distance fade as a scene fade, measured from `center`, the
/// system's primary collision point (E-G's `hit_point`): `(0, 0)` is
/// already E-G's `(10, 15)`; the end is kept past the start. MCC scales the
/// distance by `1 / decal fade distance scale` (throttle +0x1C, MCC
/// `0x1801C0E19`), which `performance_throttles_apply_video_settings_mcc`
/// (`0x1800D862C`) leaves at the tags' 1, so no scale is taken.
pub fn decal_fade(system: &DecalSystemDefinition, center: [f32; 3]) -> FadeRange {
    let (start, end) = system.distance_fade_range;
    let end = end.max(start + 0.0001);
    FadeRange { distance: Some(DistanceFade::LinearFrom { center, begin: start, disappear: end }), ..FadeRange::default() }
}

/// The most clusters a decal system is listed in: MCC halo3.dll's
/// `c_decal_system::collide` asks `structure_clusters_in_sphere` for 6
/// (`0x1801C13DC`); the 360's (Ares `decals.h:56` `k_max_cluster_count`) 4.
pub const DECAL_SYSTEM_MAX_CLUSTERS: usize = 6;

/// The cluster of a decal system's primary collision, as
/// `collision_test_vector` locates it: a structure hit at the last leaf the
/// ray was in (Ares `collisions.cpp:930`), an instance hit at its point
/// (`scenario_location_from_point`, `collisions.cpp:1136`). The ray is
/// E-G's (`origin − 0.01·forward`, one unit along `forward = −M.up`).
fn decal_hit_location(level: &Level, decal: &DecalMesh) -> Option<ClusterReference> {
    if decal.instance.is_some() {
        return level.collision.cluster_at(level.active, decal.hit_point);
    }
    let placed = level.scenario.decals.get(decal.scenario_decal as usize)?;
    let rotation = placed.rotation?;
    let origin = runtime_decal_test_point(placed.position, rotation);
    let up = quaternion_basis(rotation)[2];
    let length = (up[0] * up[0] + up[1] * up[1] + up[2] * up[2]).sqrt();
    let forward = if length > 0.0 { up.map(|v| -v / length) } else { [1.0, 0.0, 0.0] };
    let start = RealPoint3d { x: origin.x - 0.01 * forward[0], y: origin.y - 0.01 * forward[1], z: origin.z - 0.01 * forward[2] };
    let v = RealVector3d { i: forward[0], j: forward[1], k: forward[2] };
    let flags = CollisionTestFlags::new(CollisionTestFlags::FRONT_FACING | CollisionTestFlags::IGNORE_INVISIBLE);
    let (bsp, hit) = level
        .collision
        .bsps
        .iter()
        .filter(|b| level.active.contains(b.index))
        .filter_map(|b| b.structure.test_vector(start, v, 1.0, flags).map(|hit| (b, hit)))
        .min_by(|a, b| a.1.t.total_cmp(&b.1.t))?;
    let cluster = bsp.cluster_of_leaf(hit.leaf)?;
    Some(ClusterReference { bsp: bsp.index, cluster })
}

/// The clusters `decal`'s system is listed in (`c_decal_system::collide`,
/// MCC `0x1801C13C6`–`0x1801C1442`): the primary collision's cluster, then
/// every cluster the sphere at the collision point of radius
/// `max(r, r/2)` reaches through the portals, `r` the system's `runtime max
/// radius`, at most [`DECAL_SYSTEM_MAX_CLUSTERS`]. `c_decal_system::submit`
/// (MCC `0x1801C0DEC`, Ares `decals.cpp:2701`) draws the system's decals
/// when any of them is visible, with no frustum test.
pub fn decal_system_clusters(level: &Level, decal: &DecalMesh, radius: f32) -> Vec<(u8, u16)> {
    let fallback = ClusterReference { bsp: decal.bsp, cluster: decal.hit_cluster.unwrap_or(decal.cluster) };
    let start = decal_hit_location(level, decal).unwrap_or(fallback);
    let reached = structure_clusters_in_sphere(&level.portals, start, decal.hit_point, radius.max(0.5 * radius), DECAL_SYSTEM_MAX_CLUSTERS);
    let clusters: Vec<(u8, u16)> = reached.into_iter().map(|c| (c.bsp, c.cluster)).collect();
    if clusters.is_empty() { vec![(start.bsp, start.cluster)] } else { clusters }
}

/// Put the decal instances of `scene` in `span` (the decal layer's, as
/// added) in their systems' clusters ([`decal_system_clusters`]): each
/// instance's own cluster becomes the first, and every cluster is returned
/// as a `(cluster, instance)` listing for the walk's `RegionCluster::whole`,
/// so a decal is drawn when any of its clusters is visible, with no volume
/// test, as `c_decal_system::submit` draws it.
pub fn place_decal_clusters(
    level: &Level,
    decals: &[DecalMesh],
    systems: &RuntimeDecalInputs,
    scene: &mut Scene,
    span: std::ops::Range<u32>,
) -> Vec<((u8, u16), u32)> {
    let mut by_decal: HashMap<u32, Vec<(u8, u16)>> = HashMap::new();
    for decal in decals {
        if by_decal.contains_key(&decal.scenario_decal) {
            continue;
        }
        let Some(system) = systems.system(&decal.definition) else { continue };
        by_decal.insert(decal.scenario_decal, decal_system_clusters(level, decal, system.runtime_max_radius));
    }
    let mut listings = Vec::new();
    for index in span {
        let Some(instance) = scene.instances.get_mut(index as usize) else { continue };
        let Picked::Other(pick_kind::DECAL, scenario_decal) = instance.pick.decode() else { continue };
        let Some(clusters) = by_decal.get(&scenario_decal).filter(|c| !c.is_empty()) else { continue };
        instance.cluster = Some(clusters[0]);
        listings.extend(clusters.iter().map(|&cluster| (cluster, index)));
    }
    listings
}

/// The decal stages: post-albedo decals into the albedo targets, the bump
/// decals' second draw into them, and post-lighting decals into the lit
/// targets.
pub fn decal_stages(targets: &LayerTargets) -> Vec<LayerStage> {
    let stage = |name: &'static str, tags: DrawableTags, entry: EntryName, color: &[TargetRef]| StageDesc {
        name,
        kind: StageKind::Draw,
        targets: targets.set(color),
        clear: None,
        select: Select { tags, pass: PassFilter::All },
        entry,
        // Preplaced decals draw in submit order (E.1.5): the scene order.
        order: DrawOrder::StateSorted,
        state_override: None,
        stencil_reference: 0,
        depth_read_only: false,
        view: None,
        blend_constant: None,
        scissor: None,
    };
    vec![
        LayerStage { slot: FrameSlot::AlbedoDecals, stage: stage("halo3 decals post albedo", DrawableTags::DECAL, DECAL_ALBEDO_ENTRY, targets.albedo.as_slice()) },
        LayerStage { slot: FrameSlot::AlbedoDecals, stage: stage("halo3 decals bump", DECAL_BUMP, DECAL_BUMP_ENTRY, targets.albedo.as_slice()) },
        LayerStage { slot: FrameSlot::StaticLightingDecals, stage: stage("halo3 decals post lighting", DECAL_LIT, DECAL_LIT_ENTRY, targets.lit.as_slice()) },
    ]
}

/// One decal's vertex bytes.
pub fn decal_vertices(mesh: &DecalMesh) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(mesh.vertices.len() * DECAL_VERTEX_BYTES as usize);
    for v in &mesh.vertices {
        push_f32s(&mut bytes, &[v.position.x, v.position.y, v.position.z, v.texcoord[0], v.texcoord[1]]);
        push_f32s(&mut bytes, &v.normal);
        push_f32s(&mut bytes, &v.tangent);
        push_f32s(&mut bytes, &v.binormal);
    }
    bytes
}

/// [`halo3_decals`] as a layer for the level frame (`decals`: E-H's
/// `Halo3LevelAssembly::decals`; `systems`: the decal systems they name).
pub fn halo3_decals_layer(decals: &[DecalMesh], systems: &RuntimeDecalInputs, materials: &mut dyn LayerMaterials, targets: &LayerTargets) -> Layer {
    let mut scene = Scene::default();
    let output = halo3_decals(&mut scene, decals, systems, materials, targets);
    Layer::from_output("halo3 decals", scene, output, Vec::new())
}

/// Add `decals` (E-H's runtime decal meshes) to `scene`, each its own mesh
/// placed in the cluster it hit, and return the stages that draw them.
pub fn halo3_decals(
    scene: &mut Scene,
    decals: &[DecalMesh],
    systems: &RuntimeDecalInputs,
    materials: &mut dyn LayerMaterials,
    targets: &LayerTargets,
) -> LayerOutput {
    let mut out = LayerOutput::default();
    let layout = decal_layout();
    let layout_id = layout.id();
    let mut made: HashMap<(String, u16), Option<MaterialId>> = HashMap::new();
    let (mut no_system, mut no_material, mut vision_only, mut empty) = (0usize, 0usize, 0usize, 0usize);
    for decal in decals {
        let Some(system) = systems.system(&decal.definition) else {
            no_system += 1;
            continue;
        };
        if system.flags.draws_only_in_vision_mode {
            vision_only += 1;
            continue;
        }
        let Some(definition) = system.decals.get(usize::from(decal.decal_index)) else {
            no_system += 1;
            continue;
        };
        let indices = strip_triangles(&decal.indices);
        if indices.is_empty() {
            empty += 1;
            continue;
        }
        let key = (decal.definition.path.to_ascii_lowercase(), decal.decal_index);
        let material = *made.entry(key).or_insert_with(|| {
            let vertex = if definition.bump_modulate { Halo3Vertex::World } else { Halo3Vertex::FlatWorld };
            let method = MethodRef::Decal { system: &decal.definition.path, decal: decal.decal_index };
            let (inner, inner_entry) = materials.method(&method, vertex, DECAL_METHOD_ENTRY)?;
            let entry = match definition.pass {
                DecalPass::PostAlbedo => DECAL_ALBEDO_ENTRY,
                DecalPass::PostStaticLighting => DECAL_LIT_ENTRY,
            };
            let state = decal_state(decal_blend(&definition.options), definition.pass, definition.specular_modulate);
            let mut passes = LayerMaterial::new(inner, layout_id, entry, state, inner_entry);
            if definition.pass == DecalPass::PostAlbedo {
                if definition.bump_modulate {
                    passes.entries.push((DECAL_BUMP_ENTRY, decal_bump_state()));
                }
                if definition.specular_modulate {
                    passes.blend_constant = Some(specular_blend_constant(definition.specular_multiplier));
                }
            }
            let id = MaterialId(scene.materials.len() as u32);
            scene.materials.push(MaterialEntry { passes: Arc::new(passes) });
            Some(id)
        });
        let Some(material) = material else {
            no_material += 1;
            continue;
        };
        let vertices = decal_vertices(decal);
        let bounds = Aabb::from_points(decal.vertices.iter().map(|v| [v.position.x, v.position.y, v.position.z]));
        out.bytes += (vertices.len() + indices.len() * 4) as u64;
        let count = indices.len() as u32;
        let mesh = MeshId(scene.meshes.len() as u32);
        scene.meshes.push(MeshEntry {
            desc: MeshDesc {
                layout: layout.clone(),
                vertices: Arc::from(vertices),
                indices: Arc::from(indices),
                parts: vec![MeshPart { index_start: 0, index_count: count, material, kind: PartKind::Opaque, sort: None }],
                streams: Vec::new(),
                bounds,
            },
        });
        let tags = match definition.pass {
            DecalPass::PostAlbedo if definition.bump_modulate => DrawableTags::DECAL.union(DECAL_BUMP),
            DecalPass::PostAlbedo => DrawableTags::DECAL,
            DecalPass::PostStaticLighting => DECAL_LIT,
        };
        scene.instances.push(Instance {
            mesh,
            transform: IDENTITY_TRANSFORM,
            lighting: InstanceLighting::None,
            cubemap: None,
            fade: decal_fade(system, [decal.hit_point.x, decal.hit_point.y, decal.hit_point.z]),
            cluster: Some((decal.bsp, decal.hit_cluster.unwrap_or(decal.cluster))),
            tags,
            pick: PickId::new(pick_kind::DECAL, decal.scenario_decal),
        });
        out.meshes += 1;
        out.instances += 1;
    }
    for (count, why) in [
        (no_system, "had no decal system or decal definition"),
        (no_material, "had no material"),
        (vision_only, "draw only in vision mode"),
        (empty, "had no triangles"),
    ] {
        if count > 0 {
            out.notes.push(format!("decals: {count} {why}"));
        }
    }
    if out.instances > 0 {
        out.stages = decal_stages(targets);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::camera::flying_camera::FlyingCamera;
    use blam_sim::math::bounds::BoundingSphere;
    use blam_render::render_methods::render_method_submit::MaterialTexture;
    use blam_render::render_methods::render_method_submit::MaterialPasses;
    use blam_render::render_methods::render_method_submit::PassRef;
    use blam_render::render_methods::render_method_submit::VertexKind;
    use blam_sim::structures::structure_runtime_decals::{DecalDefinition, DecalSystemFlags, DecalVertex};
    use blam_sim::tag_files::TagRef;
    use blam_tags::math::RealPoint3d;

    #[test]
    fn a_strip_with_joins_becomes_its_triangles() {
        // Two quads joined by degenerates: 0 1 2 3, 3 4 (join), 4 5 6 7.
        let strip = [0u16, 1, 2, 3, 3, 4, 4, 5, 6, 7];
        let list = strip_triangles(&strip);
        assert_eq!(list, vec![0, 1, 2, 2, 1, 3, 4, 5, 6, 6, 5, 7]);
        // Every triangle keeps one winding: with the points on a plane, all
        // signed areas agree.
        let p = |i: u32| [(i / 2) as f32, (i % 2) as f32];
        let area = |t: &[u32]| {
            let (a, b, c) = (p(t[0]), p(t[1]), p(t[2]));
            (b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1])
        };
        let signs: Vec<bool> = list.chunks(3).map(|t| area(t) > 0.0).collect();
        assert!(signs.iter().all(|&s| s == signs[0]), "{signs:?}");
        // Without turning odd triangles back the windings would alternate.
        let naive: Vec<bool> = strip.windows(3).filter(|w| w[0] != w[1] && w[1] != w[2] && w[0] != w[2]).map(|w| area(&[u32::from(w[0]), u32::from(w[1]), u32::from(w[2])]) > 0.0).collect();
        assert!(naive.iter().any(|&s| s != naive[0]));
    }

    #[test]
    fn decal_blend_and_state_follow_the_options() {
        let options = |mode: &str| vec![("albedo".to_owned(), "diffuse_only".to_owned()), ("blend_mode".to_owned(), mode.to_owned())];
        assert_eq!(decal_blend(&options("alpha_blend")), Gen3Blend::AlphaBlend);
        assert_eq!(decal_blend(&options("pre_multiplied_alpha")), Gen3Blend::PreMultiplied);
        assert_eq!(decal_blend(&options("add_src_times_srcalpha")), Gen3Blend::AddSrcTimesSrcAlpha);
        assert_eq!(decal_blend(&[]), Gen3Blend::Opaque);
        let albedo = decal_state(Gen3Blend::Multiply, DecalPass::PostAlbedo, false);
        assert!(!albedo.depth_write && albedo.cull == CullKey::NONE);
        assert_eq!(albedo.write_mask[1], 0, "the normal target is not written");
        assert_eq!(albedo.write_mask[0], wgpu::ColorWrites::COLOR.bits() as u8);
        assert_eq!(decal_state(Gen3Blend::Multiply, DecalPass::PostAlbedo, true).write_mask[0], wgpu::ColorWrites::ALL.bits() as u8);
        assert_ne!(albedo.blend[0], decal_state(Gen3Blend::Additive, DecalPass::PostAlbedo, false).blend[0]);
        let stencil = albedo.stencil.state();
        assert_eq!((stencil.read_mask, stencil.write_mask, stencil.front.compare), (32, 0, wgpu::CompareFunction::Equal));
        assert!(albedo.bias.state().slope_scale > 0.0, "toward the camera under reversed depth");
        // Specular: the alpha goes to the blend factor, the colour keeps the
        // method's blend (replace for opaque); a lit decal has no such draw.
        let specular = decal_state(Gen3Blend::Multiply, DecalPass::PostAlbedo, true).blend[0].state().expect("blended");
        assert_eq!(specular.alpha, TO_CONSTANT);
        assert_eq!(Some(specular.color), albedo.blend[0].state().map(|b| b.color));
        let opaque = decal_state(Gen3Blend::Opaque, DecalPass::PostAlbedo, true).blend[0].state().expect("blended");
        assert_eq!((opaque.color, opaque.alpha), (wgpu::BlendComponent::REPLACE, TO_CONSTANT));
        assert_eq!(decal_state(Gen3Blend::Opaque, DecalPass::PostAlbedo, false).blend[0], BlendKey::NONE);
        assert_eq!(decal_state(Gen3Blend::Opaque, DecalPass::PostStaticLighting, true).blend[0], BlendKey::NONE);
        assert_eq!(specular_blend_constant(0.5), [128.0 / 255.0; 4]);
        // Bump: the normal target only, alpha blended.
        let bump = decal_bump_state();
        assert_eq!(bump.write_mask, [0, wgpu::ColorWrites::ALL.bits() as u8, 0, 0]);
        assert_eq!(bump.blend[1].state().map(|b| b.color.src_factor), Some(wgpu::BlendFactor::SrcAlpha));
        assert_eq!(bump.stencil, albedo.stencil);
    }

    #[test]
    fn the_distance_fade_is_the_engines() {
        let system = DecalSystemDefinition { distance_fade_range: (10.0, 15.0), ..Default::default() };
        let view = FlyingCamera { fov_y: 1.2, speed: 1.0, ..FlyingCamera::default() }.view([100, 100]);
        // Measured from the system's collision point, wherever the drawn
        // mesh's sphere is (`c_decal_system::get_distance_fade`): the old
        // rule took the sphere's centre, 1 here, and drew every case whole.
        let sphere = BoundingSphere { center: [1.0, 0.0, 0.0], radius: 0.1 };
        let at = |d: f32| decal_fade(&system, [d, 0.0, 0.0]).alpha(&view, &sphere);
        assert_eq!(at(5.0), 1.0);
        assert!((at(12.5) - 0.5).abs() < 1e-5);
        assert_eq!(at(15.0), 0.0);
        // A degenerate range still fades, over 0.0001.
        let step = |d: f32| decal_fade(&DecalSystemDefinition { distance_fade_range: (20.0, 20.0), ..Default::default() }, [d, 0.0, 0.0]);
        assert_eq!(step(19.0).alpha(&view, &sphere), 1.0);
        assert_eq!(step(20.001).alpha(&view, &sphere), 0.0);
    }

    /// A material that answers one entry, for the layer's tests.
    struct Inner;
    impl MaterialPasses for Inner {
        fn pass(&self, entry: EntryName, _vertex: VertexKind) -> Option<PassRef> {
            (entry == EntryName("inner")).then(|| PassRef {
                vertex: blam_render::rasterizer::ShaderId(1),
                fragment: None,
                layout: blam_render::rasterizer::VertexLayoutId(0),
                interface: None,
                state: PassState::opaque(),
            })
        }
        fn textures(&self, _entry: EntryName) -> Vec<MaterialTexture> {
            Vec::new()
        }
    }

    struct Materials {
        asked: Vec<(String, Halo3Vertex)>,
    }
    impl LayerMaterials for Materials {
        fn method(&mut self, method: &MethodRef<'_>, vertex: Halo3Vertex, entry: &str) -> Option<(Arc<dyn MaterialPasses>, EntryName)> {
            assert_eq!(entry, DECAL_METHOD_ENTRY);
            let MethodRef::Decal { system, decal } = method else { return None };
            self.asked.push((format!("{system}#{decal}"), vertex));
            (*system != "missing").then(|| (Arc::new(Inner) as Arc<dyn MaterialPasses>, EntryName("inner")))
        }
        fn bitmap(&mut self, _path: &str, _sampler: blam_render::rasterizer::SamplerState) -> Option<MaterialTexture> {
            None
        }
        fn frame_texture(&mut self, _name: &str) -> Option<MaterialTexture> {
            None
        }
    }

    fn decal(path: &str, index: u16, cluster: u16, hit: Option<u16>) -> DecalMesh {
        let v = |x: f32, y: f32| DecalVertex { position: RealPoint3d { x, y, z: 0.0 }, texcoord: [x, y], normal: [0.0, 0.0, 1.0], ..Default::default() };
        DecalMesh {
            scenario_decal: u32::from(index) * 10,
            definition: TagRef { group: "decal_system".into(), path: path.into() },
            decal_index: index,
            bsp: 1,
            cluster,
            hit_cluster: hit,
            vertices: vec![v(0.0, 0.0), v(0.0, 1.0), v(1.0, 0.0), v(1.0, 1.0)],
            indices: vec![0, 1, 2, 3],
            ..Default::default()
        }
    }

    /// Decals become one mesh and instance each, in the stage of their pass,
    /// on `flat world` unless they bump-modulate, in the cluster they hit;
    /// one material per (system, decal); a decal whose material cannot be
    /// made, or whose system is missing, is counted and left out.
    #[test]
    fn decals_land_in_their_pass_and_cluster() {
        let definition = |pass, bump| DecalDefinition { pass, bump_modulate: bump, options: vec![("blend_mode".into(), "multiply".into())], ..Default::default() };
        let system = DecalSystemDefinition {
            flags: DecalSystemFlags::default(),
            distance_fade_range: (10.0, 15.0),
            decals: vec![definition(DecalPass::PostAlbedo, false), definition(DecalPass::PostStaticLighting, true)],
            ..Default::default()
        };
        let mut systems = RuntimeDecalInputs::default();
        systems.systems.insert("fx\\decals\\a".into(), system.clone());
        systems.systems.insert("missing".into(), system);
        let decals = [decal("fx\\decals\\A", 0, 3, Some(4)), decal("fx\\decals\\a", 1, 5, None), decal("fx\\decals\\a", 0, 6, None), decal("missing", 0, 1, None), decal("none", 0, 1, None)];
        let mut scene = Scene::default();
        let mut materials = Materials { asked: Vec::new() };
        let targets = LayerTargets { albedo: vec![TargetRef::Frame(0), TargetRef::Frame(1)], lit: vec![TargetRef::Hdr], depth: TargetRef::Depth, scene_copy: TargetRef::Frame(2) };
        let out = halo3_decals(&mut scene, &decals, &systems, &mut materials, &targets);
        assert_eq!((out.meshes, out.instances), (3, 3));
        assert_eq!(scene.materials.len(), 2, "one material per (system, decal)");
        assert_eq!(materials.asked, vec![("fx\\decals\\A#0".to_owned(), Halo3Vertex::FlatWorld), ("fx\\decals\\a#1".to_owned(), Halo3Vertex::World), ("missing#0".to_owned(), Halo3Vertex::FlatWorld)]);
        assert_eq!(scene.instances[0].cluster, Some((1, 4)), "the hit's cluster");
        assert_eq!(scene.instances[1].cluster, Some((1, 5)));
        assert_eq!(scene.instances[0].tags, DrawableTags::DECAL);
        assert_eq!(scene.instances[1].tags, DECAL_LIT);
        assert_eq!(scene.meshes[0].desc.indices.len(), 6, "the quad strip's two triangles");
        assert_eq!(out.notes.len(), 2, "{:?}", out.notes);
        // The layer's material answers its stage's entry only, with the
        // decal layout and the decal state.
        let passes = &scene.materials[0].passes;
        let pass = passes.pass(DECAL_ALBEDO_ENTRY, VertexKind::World).expect("its entry");
        assert_eq!(pass.layout, decal_layout().id());
        assert!(!pass.state.depth_write);
        assert!(passes.pass(DECAL_LIT_ENTRY, VertexKind::World).is_none());
        let stages = decal_stages(&targets);
        assert_eq!(stages[0].stage.targets.color, targets.albedo);
        assert_eq!(stages[1].stage.select.tags, DECAL_BUMP);
        assert_eq!(stages[2].stage.select.tags, DECAL_LIT);
        // The bump decal (index 1 of the system, post lighting here) is not
        // a post-albedo bump: no second draw.
        assert!(scene.materials[1].passes.pass(DECAL_BUMP_ENTRY, VertexKind::World).is_none());
    }

    // ------------------------------------------------------------ GPU gates

    /// Decal materials over B-8's two-target plain material (`gpu_test`).
    struct GateMaterials {
        color: [f32; 4],
    }

    impl LayerMaterials for GateMaterials {
        fn method(&mut self, _method: &MethodRef<'_>, _vertex: Halo3Vertex, _entry: &str) -> Option<(Arc<dyn MaterialPasses>, EntryName)> {
            let inner = super::super::transparents::gpu_test::TwoTargets { color: self.color, answers: EntryName("inner") };
            Some((Arc::new(inner) as Arc<dyn MaterialPasses>, EntryName("inner")))
        }
        fn bitmap(&mut self, _path: &str, _sampler: blam_render::rasterizer::SamplerState) -> Option<MaterialTexture> {
            None
        }
        fn frame_texture(&mut self, _name: &str) -> Option<MaterialTexture> {
            None
        }
    }

    /// A decal quad facing the camera (which looks down +x) at `x`, half
    /// side `h`, as E-G's strip.
    fn facing(x: f32, h: f32, bump: bool) -> (DecalMesh, RuntimeDecalInputs) {
        let v = |y: f32, z: f32| DecalVertex { position: RealPoint3d { x, y, z }, texcoord: [0.5, 0.5], normal: [-1.0, 0.0, 0.0], ..Default::default() };
        let mesh = DecalMesh {
            definition: TagRef { group: "decal_system".into(), path: "gate".into() },
            vertices: vec![v(-h, -h), v(-h, h), v(h, -h), v(h, h)],
            indices: vec![0, 1, 2, 3],
            ..Default::default()
        };
        let definition = DecalDefinition { pass: DecalPass::PostAlbedo, bump_modulate: bump, options: vec![("blend_mode".into(), "opaque".into())], ..Default::default() };
        let mut systems = RuntimeDecalInputs::default();
        systems.systems.insert("gate".into(), DecalSystemDefinition { distance_fade_range: (10.0, 15.0), decals: vec![definition], ..Default::default() });
        (mesh, systems)
    }

    fn gate_frame(stages: Vec<StageDesc>) -> blam_render::render::render_stages::FrameDesc {
        use blam_render::render::render_stages::FrameDesc;
        use blam_render::render::render_stages::TargetDesc;
        let target = |name| TargetDesc { name, format: wgpu::TextureFormat::Rgba16Float, size: None };
        FrameDesc { targets: vec![target("b8 gate 0"), target("b8 gate 1")], stages, ..FrameDesc::default() }
    }

    /// A decorator (B-8's decorator state and stage, reference 32) and a
    /// larger decal in front of it (B-8's decal state and stage): the decal
    /// covers everything but the decorator, whose stencil bit 32 rejects it,
    /// so the decorator's blue survives inside the decal's red. The control,
    /// the decorator stage at reference 0 (the executor before B-9), writes
    /// 0 and the decal covers the decorator: no blue.
    #[test]
    fn decorators_mask_decals_through_the_stage_stencil_reference() {
        use super::super::decorators::{DECORATOR_ENTRY, decorator_stage, decorator_state};
        use super::super::transparents::gpu_test::{boxed, clear_stage, dominant, draw, encode_stage, gpu, placed, setup};
        use blam_render::render::render_plain as plain;
        use blam_render::render::render_plain::PlainMaterial;
        let Some(gpu) = gpu() else { return };
        let (out, mut caches) = setup(&gpu);
        if !out.depth.format.has_stencil_aspect() {
            println!("SKIPPED: the depth target has no stencil ({:?})", out.depth.format);
            return;
        }
        let targets = LayerTargets { albedo: vec![TargetRef::Hdr, TargetRef::Frame(0)], lit: vec![TargetRef::Hdr], depth: TargetRef::Depth, scene_copy: TargetRef::Frame(1) };
        let all = wgpu::ColorWrites::ALL.bits() as u8;
        // The plain material writes one target: the decorator keeps to it.
        let decorator = LayerMaterial::new(
            Arc::new(PlainMaterial::new([0.0, 0.0, 1.0, 1.0])),
            VertexLayout::plain().id(),
            DECORATOR_ENTRY,
            PassState { write_mask: [all, 0, 0, 0], ..decorator_state(true) },
            plain::MATERIAL,
        );
        let mut scene = Scene { materials: vec![MaterialEntry { passes: Arc::new(decorator) }], meshes: vec![boxed(MaterialId(0), 1.0)], ..Scene::default() };
        scene.instances.push(placed(0, [6.0, 0.0, 0.0], DrawableTags::DECORATOR));
        let (mesh, systems) = facing(4.0, 3.0, false);
        let added = halo3_decals(&mut scene, &[mesh], &systems, &mut GateMaterials { color: [1.0, 0.0, 0.0, 1.0] }, &targets);
        assert_eq!(added.instances, 1);
        let albedo_decals = added.stages.iter().find(|s| s.slot == FrameSlot::AlbedoDecals).expect("the albedo decals").stage.clone();
        let run = |caches: &mut blam_render::cache::ResourceCaches, reference: u32| {
            let mut decorators = decorator_stage(&targets).stage;
            assert_eq!(decorators.stencil_reference, 32, "the layer's stage");
            decorators.stencil_reference = reference;
            let frame = gate_frame(vec![clear_stage(vec![TargetRef::Hdr, TargetRef::Frame(0)]), decorators, albedo_decals.clone(), encode_stage()]);
            let (picture, stats) = draw(&gpu, caches, &scene, &frame, &out);
            (dominant(&picture, 2), dominant(&picture, 0), stats)
        };
        let (blue, red, stats) = run(&mut caches, 32);
        let (blue_control, red_control, _) = run(&mut caches, 0);
        println!("reference 32: blue {blue}, red {red}; reference 0: blue {blue_control}, red {red_control}; draws {}", stats.draws);
        assert!(blue > 200, "the decorator shows through the decal ({blue})");
        assert!(red > blue, "the decal covers the rest ({red})");
        assert_eq!(blue_control, 0, "without the reference the decal covers the decorator");
        assert!(red_control > red, "and so more red ({red_control} <= {red})");
    }

    /// Guardian's ferns under the walkway: a decorator (blue) hidden behind
    /// a floor (green), with a decal (red) in front of the floor. The
    /// floor draws in the structure's albedo state, whose stencil clears
    /// the decorator's bit 32 where the floor covers it
    /// (`structure_albedo_state`, MCC mode 16 with the value `0x1F`). So the
    /// decal covers the floor whole: no green. The control is the floor
    /// in the state from before the fix (opaque, no stencil). It keeps
    /// bit 32, and the decal leaves a green hole in the decorator's shape.
    #[test]
    fn a_floor_over_a_hidden_decorator_keeps_the_decal_whole() {
        use super::super::decorators::{DECORATOR_ENTRY, decorator_stage, decorator_state};
        use super::super::level_frame::structure_albedo_state;
        use super::super::transparents::gpu_test::{boxed, clear_stage, dominant, draw, encode_stage, gpu, placed, setup};
        use blam_render::render::render_plain as plain;
        use blam_render::render::render_plain::PlainMaterial;
        let Some(gpu) = gpu() else { return };
        let (out, mut caches) = setup(&gpu);
        if !out.depth.format.has_stencil_aspect() {
            println!("SKIPPED: the depth target has no stencil ({:?})", out.depth.format);
            return;
        }
        let targets = LayerTargets { albedo: vec![TargetRef::Hdr, TargetRef::Frame(0)], lit: vec![TargetRef::Hdr], depth: TargetRef::Depth, scene_copy: TargetRef::Frame(1) };
        let all = wgpu::ColorWrites::ALL.bits() as u8;
        let decorator_stage = decorator_stage(&targets).stage;
        // The floor's stage: the albedo stage's reference (0) and the
        // structure's tag, after the decorators as in `render_albedo`.
        let floor_stage = StageDesc {
            name: "floor",
            select: blam_render::render::Select { tags: DrawableTags::INSTANCE, pass: blam_render::render::PassFilter::All },
            stencil_reference: 0,
            ..decorator_stage.clone()
        };
        let (mesh, systems) = facing(2.9, 3.0, false);
        let run = |caches: &mut blam_render::cache::ResourceCaches, floor_state: PassState| {
            let decorator = LayerMaterial::new(
                Arc::new(PlainMaterial::new([0.0, 0.0, 1.0, 1.0])),
                VertexLayout::plain().id(),
                DECORATOR_ENTRY,
                PassState { write_mask: [all, 0, 0, 0], ..decorator_state(true) },
                plain::MATERIAL,
            );
            let floor = LayerMaterial::new(
                Arc::new(PlainMaterial::new([0.0, 1.0, 0.0, 1.0])),
                VertexLayout::plain().id(),
                DECORATOR_ENTRY,
                PassState { write_mask: [all, 0, 0, 0], ..floor_state },
                plain::MATERIAL,
            );
            let mut scene = Scene {
                materials: vec![MaterialEntry { passes: Arc::new(decorator) }, MaterialEntry { passes: Arc::new(floor) }],
                meshes: vec![boxed(MaterialId(0), 1.0), boxed(MaterialId(1), 2.0)],
                ..Scene::default()
            };
            // The decorator spans x 7..9, wholly behind the floor's front
            // face at x 3 (half side 2).
            scene.instances.push(placed(0, [8.0, 0.0, 0.0], DrawableTags::DECORATOR));
            scene.instances.push(placed(1, [5.0, 0.0, 0.0], DrawableTags::INSTANCE));
            let added = halo3_decals(&mut scene, std::slice::from_ref(&mesh), &systems, &mut GateMaterials { color: [1.0, 0.0, 0.0, 1.0] }, &targets);
            assert_eq!(added.instances, 1);
            let albedo_decals = added.stages.iter().find(|s| s.slot == FrameSlot::AlbedoDecals).expect("the albedo decals").stage.clone();
            let frame = gate_frame(vec![clear_stage(vec![TargetRef::Hdr, TargetRef::Frame(0)]), decorator_stage.clone(), floor_stage.clone(), albedo_decals, encode_stage()]);
            let (picture, _) = draw(&gpu, caches, &scene, &frame, &out);
            (dominant(&picture, 1), dominant(&picture, 2), dominant(&picture, 0))
        };
        let (green, blue, red) = run(&mut caches, structure_albedo_state());
        let (green_control, blue_control, red_control) = run(&mut caches, PassState { cull: blam_render::rasterizer::rasterizer_states::CullKey::BACK, ..PassState::opaque() });
        println!("structure state: green {green}, blue {blue}, red {red}; control: green {green_control}, blue {blue_control}, red {red_control}");
        assert_eq!(blue + blue_control, 0, "the floor hides the decorator");
        assert!(green_control > 200, "the control leaves the decorator's hole in the decal ({green_control})");
        assert_eq!(green, 0, "the structure's stencil clears bit 32: the decal covers the floor whole");
        assert!(red > red_control, "and so more red ({red} <= {red_control})");
    }

    /// A material answering `reference` as its stencil reference, as
    /// `Halo3Material` answers its albedo's; every other answer `inner`'s.
    struct WithReference {
        inner: LayerMaterial,
        reference: u32,
    }

    impl MaterialPasses for WithReference {
        fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<blam_render::render_methods::render_method_submit::PassRef> {
            self.inner.pass(entry, vertex)
        }
        fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
            self.inner.textures(entry)
        }
        fn uniforms(&self, entry: EntryName) -> Vec<u8> {
            self.inner.uniforms(entry)
        }
        fn merges_instances(&self, entry: EntryName) -> bool {
            self.inner.merges_instances(entry)
        }
        fn draw_block(&self, entry: EntryName, draw: &blam_render::render_methods::render_method_submit::DrawContext<'_>) -> Option<Vec<u8>> {
            self.inner.draw_block(entry, draw)
        }
        fn stage(&self, id: blam_render::rasterizer::ShaderId) -> Option<blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage> {
            self.inner.stage(id)
        }
        fn draw_textures(&self, entry: EntryName, draw: &blam_render::render_methods::render_method_submit::DrawContext<'_>) -> Vec<MaterialTexture> {
            self.inner.draw_textures(entry, draw)
        }
        fn draw_uniforms(&self, entry: EntryName, draw: &blam_render::render_methods::render_method_submit::DrawContext<'_>) -> Vec<u8> {
            self.inner.draw_uniforms(entry, draw)
        }
        fn stencil_reference(&self, _entry: EntryName) -> Option<u32> {
            Some(self.reference)
        }
    }

    /// An object (green) behind a decal (red) that covers it. The object
    /// draws in the objects' albedo stencil with their value
    /// (`materials::object_albedo_stencil`, `OBJECT_ALBEDO_STENCIL_VALUE`:
    /// MCC mode 16 with `0x20 + 31`), answered through the level's
    /// `ObjectEntries`. It sets bit 32, so the decal's `NOT_EQUAL 32` leaves
    /// the object green, as the game keeps decals off objects. The control
    /// is the same object answering the structure's value 0x1F: bit 32 is
    /// clear, and the decal covers it.
    #[test]
    fn decals_skip_objects() {
        use super::super::decorators::{DECORATOR_ENTRY, decorator_stage};
        use super::super::materials::{OBJECT_ALBEDO_STENCIL_VALUE, object_albedo_stencil};
        use super::super::transparents::gpu_test::{boxed, clear_stage, dominant, draw, encode_stage, gpu, placed, setup};
        use crate::app::model_preview::next::level::halo3_compose::ObjectEntries;
        use blam_render::render::render_plain as plain;
        use blam_render::render::render_plain::PlainMaterial;
        let Some(gpu) = gpu() else { return };
        let (out, mut caches) = setup(&gpu);
        if !out.depth.format.has_stencil_aspect() {
            println!("SKIPPED: the depth target has no stencil ({:?})", out.depth.format);
            return;
        }
        let targets = LayerTargets { albedo: vec![TargetRef::Hdr, TargetRef::Frame(0)], lit: vec![TargetRef::Hdr], depth: TargetRef::Depth, scene_copy: TargetRef::Frame(1) };
        let all = wgpu::ColorWrites::ALL.bits() as u8;
        // The objects' stage: the albedo stage's reference (0), so only the
        // material's own reference sets the bit.
        let object_stage = StageDesc {
            name: "objects",
            select: blam_render::render::Select { tags: DrawableTags::OBJECT, pass: blam_render::render::PassFilter::All },
            stencil_reference: 0,
            ..decorator_stage(&targets).stage
        };
        let (mesh, systems) = facing(2.9, 3.0, false);
        let run = |caches: &mut blam_render::cache::ResourceCaches, reference: u32| {
            let object = LayerMaterial::new(
                Arc::new(PlainMaterial::new([0.0, 1.0, 0.0, 1.0])),
                VertexLayout::plain().id(),
                DECORATOR_ENTRY,
                PassState { write_mask: [all, 0, 0, 0], stencil: object_albedo_stencil(), ..PassState::opaque() },
                plain::MATERIAL,
            );
            let object = ObjectEntries { inner: Arc::new(WithReference { inner: object, reference }), sort_bias: 0.0, sky: false };
            let mut scene = Scene { materials: vec![MaterialEntry { passes: Arc::new(object) }], meshes: vec![boxed(MaterialId(0), 1.0)], ..Scene::default() };
            // Its front face at x 4, behind the decal at 2.9.
            scene.instances.push(placed(0, [5.0, 0.0, 0.0], DrawableTags::OBJECT));
            let added = halo3_decals(&mut scene, std::slice::from_ref(&mesh), &systems, &mut GateMaterials { color: [1.0, 0.0, 0.0, 1.0] }, &targets);
            assert_eq!(added.instances, 1);
            let albedo_decals = added.stages.iter().find(|s| s.slot == FrameSlot::AlbedoDecals).expect("the albedo decals").stage.clone();
            let frame = gate_frame(vec![clear_stage(vec![TargetRef::Hdr, TargetRef::Frame(0)]), object_stage.clone(), albedo_decals, encode_stage()]);
            let (picture, _) = draw(&gpu, caches, &scene, &frame, &out);
            (dominant(&picture, 1), dominant(&picture, 0))
        };
        assert_eq!(OBJECT_ALBEDO_STENCIL_VALUE, 0x3F);
        let (green, red) = run(&mut caches, OBJECT_ALBEDO_STENCIL_VALUE);
        let (green_control, red_control) = run(&mut caches, 0x1F);
        println!("object value: green {green}, red {red}; structure value: green {green_control}, red {red_control}");
        assert!(green > 200, "the decal skips the object ({green})");
        assert!(red > 200, "and covers the rest ({red})");
        assert_eq!(green_control, 0, "with bit 32 clear the decal covers the object");
        assert!(red_control > red, "and so more red ({red_control} <= {red})");
    }

    /// A bump-modulating decal draws its second pass into the normal target
    /// (here the HDR target, which the frame reads back): red there. The
    /// same decal without bump modulation leaves the normal target black:
    /// its one draw writes the albedo target only. Dropping the bump stage
    /// loses the red too.
    #[test]
    fn a_bump_decal_draws_its_normal_pass_second() {
        use super::super::transparents::gpu_test::{clear_stage, dominant, draw, encode_stage, gpu, setup};
        let Some(gpu) = gpu() else { return };
        let (out, mut caches) = setup(&gpu);
        let targets = LayerTargets { albedo: vec![TargetRef::Frame(0), TargetRef::Hdr], lit: vec![TargetRef::Hdr], depth: TargetRef::Depth, scene_copy: TargetRef::Frame(1) };
        let mut run = |bump: bool, keep_bump_stage: bool| {
            let mut scene = Scene::default();
            let (mesh, systems) = facing(4.0, 1.0, bump);
            let added = halo3_decals(&mut scene, &[mesh], &systems, &mut GateMaterials { color: [1.0, 0.0, 0.0, 1.0] }, &targets);
            let mut stages = vec![clear_stage(vec![TargetRef::Frame(0), TargetRef::Hdr])];
            stages.extend(added.stages.iter().filter(|s| s.slot == FrameSlot::AlbedoDecals && (keep_bump_stage || s.stage.entry != DECAL_BUMP_ENTRY)).map(|s| s.stage.clone()));
            stages.push(encode_stage());
            let (picture, _) = draw(&gpu, &mut caches, &scene, &gate_frame(stages), &out);
            dominant(&picture, 0)
        };
        let (bump, flat, no_stage) = (run(true, true), run(false, true), run(true, false));
        println!("normal target red: bump {bump}, not bump {flat}, bump without its stage {no_stage}");
        assert!(bump > 200, "the second draw writes the normal target ({bump})");
        assert_eq!(flat, 0, "a decal that does not bump-modulate leaves it");
        assert_eq!(no_stage, 0, "the bump stage is what draws it");
    }

    /// F16 issue 2, the user's s3d_avalanche view (camera 43.19, 28.06, 2.59
    /// in cluster 6, turned to yaw −0.16): scenario decal 251
    /// (`avalanche_granite_large_decal`) lies over cluster 6's rock, but the
    /// point of its hit is in cluster 9, which the walk does not reach from
    /// here. Listed in cluster 9 alone (the old rule, the control) it was
    /// culled and the stained rock under it showed; the game draws a system
    /// when any cluster its collision sphere reaches is visible.
    #[test]
    fn a_decal_draws_through_any_cluster_its_system_reaches() {
        use crate::app::model_preview::next::level::debug_frame::{engine_point, visible_level};
        use crate::app::model_preview::next::level::load::{LevelRequest, load_level};
        use crate::core::game::GameId;
        use blam_sim::visibility::visibility_collection::CameraClusterState;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("levels/multi/s3d_avalanche/s3d_avalanche.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let request = LevelRequest {
            tags_root: tags,
            kit_root: None,
            game: GameId::Halo3,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: r"levels\multi\s3d_avalanche\s3d_avalanche".to_owned(),
            document: None,
            selection: None,
        };
        let loaded = load_level(request).expect("s3d_avalanche loads");
        let scene = &loaded.scene.scene;
        let pick = PickId::new(pick_kind::DECAL, 251);
        let decal = scene.instances.iter().position(|i| i.pick == pick).expect("decal 251 is drawn") as u32;
        let whole = &loaded.scene.halo3.as_ref().expect("a Halo 3 level").whole_instances;
        let clusters: Vec<(u8, u16)> = whole.iter().filter(|(_, list)| list.contains(&decal)).map(|(&key, _)| key).collect();
        println!("decal 251 in clusters {clusters:?}");
        assert!(clusters.contains(&(0, 6)) && clusters.contains(&(0, 9)), "its sphere reaches clusters 6 and 9: {clusters:?}");
        let size = [1230, 784];
        let fov_y = crate::app::model_preview::next::host::input::level_fov_y(Some(GameId::Halo3), None, size);
        let camera = FlyingCamera { position: engine_point([43.19, 28.06, 2.59]), yaw: -0.16, pitch: 0.05, fov_y, speed: 1.0 };
        let visible = visible_level(&loaded.level, &loaded.scene, &camera, size, false, &mut CameraClusterState::default());
        let reached = |c: u16| visible.clusters.iter().any(|r| r.bsp == 0 && r.cluster == c);
        assert!(reached(6) && !reached(9), "the control: the walk reaches cluster 6, not 9");
        assert!(visible.visible.instances.iter().any(|&(i, _)| i == decal), "decal 251 is drawn through cluster 6");
    }
}
