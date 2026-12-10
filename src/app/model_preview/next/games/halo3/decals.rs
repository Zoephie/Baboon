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
//!   `end ≥ start + 0.0001` at cache build) is [`DistanceFade::Linear`],
//!   measured from the decal mesh's centre. A decal faded to 0 is not drawn.
//!
//! Not drawn as the engine does: the bump-modulating second draw into the
//! normal target, the specular multiplier's constant blend factor, the
//! constant depth bias (−0.000005 of the D3D9 range: no float-depth
//! equivalent), the per-decal `fade` constant (the material's, 1) and a
//! sprite chosen per decal (the material's is the definition's).

use std::collections::HashMap;
use std::sync::Arc;

use blam_sim::structures::structure_runtime_decals::{DecalMesh, DecalPass, DecalSystemDefinition, RuntimeDecalInputs};

use crate::app::model_preview::gen3::shaders::Gen3Blend;
use crate::app::model_preview::next::gpu::pipeline::{CullKey, DepthBiasKey, StencilKey};
use crate::app::model_preview::next::gpu::PassState;
use crate::app::model_preview::next::scene::bounds::{Aabb, IDENTITY_TRANSFORM};
use crate::app::model_preview::next::scene::instance::DistanceFade;
use crate::app::model_preview::next::scene::mesh::VertexFormat;
use crate::app::model_preview::next::scene::{
    DrawableTags, EntryName, FadeRange, Instance, InstanceLighting, MaterialEntry, MaterialId, MeshDesc, MeshEntry, MeshId,
    MeshPart, PartKind, PickId, Scene, VertexLayout,
};
use crate::app::model_preview::next::stages::desc::{DrawOrder, PassFilter, Select, StageDesc, StageKind, TargetRef};

use super::materials::{LIT, pass_state};
use super::shaders::Halo3Vertex;
use super::transparents::{
    DECAL_LIT, FrameSlot, Layer, LayerMaterial, LayerMaterials, LayerOutput, LayerStage, LayerTargets, MethodRef, attribute, pick_kind,
    push_f32s,
};

/// The stage entries of the two passes.
pub const DECAL_ALBEDO_ENTRY: EntryName = EntryName("halo3_decal_post_albedo");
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

/// The state a decal draws in (module doc).
pub fn decal_state(blend: Gen3Blend, pass: DecalPass, specular_modulate: bool) -> PassState {
    // The method's blend as an object's blended pass takes it.
    let blended = pass_state(LIT, if blend == Gen3Blend::Opaque { Gen3Blend::AlphaBlend } else { blend }, true);
    let blend_keys = if blend == Gen3Blend::Opaque { PassState::default().blend } else { blended.blend };
    let rgb = wgpu::ColorWrites::COLOR.bits() as u8;
    let all = wgpu::ColorWrites::ALL.bits() as u8;
    let write_mask = match pass {
        DecalPass::PostAlbedo => [if specular_modulate { all } else { rgb }, 0, 0, 0],
        DecalPass::PostStaticLighting => [rgb; 4],
    };
    let face = wgpu::StencilFaceState {
        compare: wgpu::CompareFunction::Equal,
        fail_op: wgpu::StencilOperation::Keep,
        depth_fail_op: wgpu::StencilOperation::Keep,
        pass_op: wgpu::StencilOperation::Keep,
    };
    PassState {
        blend: blend_keys,
        depth_write: false,
        stencil: StencilKey::new(&wgpu::StencilState { front: face, back: face, read_mask: 32, write_mask: 0 }),
        cull: CullKey::NONE,
        bias: DepthBiasKey::new(0, 0.5),
        write_mask,
        ..PassState::default()
    }
}

/// A system's distance fade as a scene fade: `(0, 0)` is already E-G's
/// `(10, 15)`; the end is kept past the start.
pub fn decal_fade(system: &DecalSystemDefinition) -> FadeRange {
    let (start, end) = system.distance_fade_range;
    let end = end.max(start + 0.0001);
    FadeRange { distance: Some(DistanceFade::Linear { begin: start, disappear: end }), ..FadeRange::default() }
}

/// The two decal stages: post-albedo decals into the albedo target, and
/// post-lighting decals into the lit targets.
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
    };
    vec![
        LayerStage { slot: FrameSlot::AlbedoDecals, stage: stage("halo3 decals post albedo", DrawableTags::DECAL, DECAL_ALBEDO_ENTRY, targets.albedo.as_slice()) },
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
            let id = MaterialId(scene.materials.len() as u32);
            scene.materials.push(MaterialEntry { passes: Arc::new(LayerMaterial { inner, layout: layout_id, state, entry, inner_entry }) });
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
            DecalPass::PostAlbedo => DrawableTags::DECAL,
            DecalPass::PostStaticLighting => DECAL_LIT,
        };
        scene.instances.push(Instance {
            mesh,
            transform: IDENTITY_TRANSFORM,
            lighting: InstanceLighting::None,
            cubemap: None,
            fade: decal_fade(system),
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
    use crate::app::model_preview::next::camera::FreeCamera;
    use crate::app::model_preview::next::scene::bounds::BoundingSphere;
    use crate::app::model_preview::next::scene::material::MaterialTexture;
    use crate::app::model_preview::next::scene::{MaterialPasses, PassRef, VertexKind};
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
    }

    #[test]
    fn the_distance_fade_is_the_engines() {
        let system = DecalSystemDefinition { distance_fade_range: (10.0, 15.0), ..Default::default() };
        let fade = decal_fade(&system);
        let view = FreeCamera { fov_y: 1.2, speed: 1.0, ..FreeCamera::default() }.view([100, 100]);
        let at = |d: f32| BoundingSphere { center: [d, 0.0, 0.0], radius: 0.1 };
        assert_eq!(fade.alpha(&view, &at(5.0)), 1.0);
        assert!((fade.alpha(&view, &at(12.5)) - 0.5).abs() < 1e-5);
        assert_eq!(fade.alpha(&view, &at(15.0)), 0.0);
        // A degenerate range still fades, over 0.0001.
        let step = decal_fade(&DecalSystemDefinition { distance_fade_range: (20.0, 20.0), ..Default::default() });
        assert_eq!(step.alpha(&view, &at(19.0)), 1.0);
        assert_eq!(step.alpha(&view, &at(20.001)), 0.0);
    }

    /// A material that answers one entry, for the layer's tests.
    struct Inner;
    impl MaterialPasses for Inner {
        fn pass(&self, entry: EntryName, _vertex: VertexKind) -> Option<PassRef> {
            (entry == EntryName("inner")).then(|| PassRef {
                vertex: crate::app::model_preview::next::gpu::ShaderId(1),
                fragment: None,
                layout: crate::app::model_preview::next::gpu::VertexLayoutId(0),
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
        fn bitmap(&mut self, _path: &str, _sampler: crate::app::model_preview::next::gpu::SamplerState) -> Option<MaterialTexture> {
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
        assert_eq!(stages[1].stage.select.tags, DECAL_LIT);
    }
}
