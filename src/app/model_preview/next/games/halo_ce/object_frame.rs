//! Halo CE's object frame on the wgpu renderer: the GL preview's dx9
//! drawing of a CE model (`dx9/render.rs` `Dx9Pipeline::shade`,
//! `draw_dx9_passes` with `ce/render.rs`'s hooks) as a [`FrameDesc`], and
//! the object preview's model built into a [`Scene`] of
//! [`CePassMaterial`]s, so the GL preview is its pixel oracle (as B-5's
//! Halo 3 and R-B's Reach object frames).
//!
//! The GL frame for a CE model with Game Shaders and the default lights:
//! the scene target cleared to the background (RGBA8, alpha 1); the frame
//! copied (`copy_dx9_frame`); the shaders' opaque layer
//! (`Dx9Layer::Lightmap`, every pass of each visible batch in batch
//! order), or with Active Camo on and a material whose camo passes build
//! (`dx9_camo_on`), the camo layer (`Dx9Layer::ActiveCamo`) in its place;
//! then the transparents sorted far to near from each part's centroid on
//! its node, with the object's sprite groups sorted in among them
//! (`draw_ce_transparents`; [`super::object_sprites`]), or drawn after
//! them in their own order when the batches carry no sort point
//! (`draw_own_sprites`). Halo CE has no bloom, no tone map and no
//! composite: the passes draw the picture itself, so the stages here draw
//! straight into the LDR target.
//!
//! [`ce_object_scene_with_features`] adds what moves (SW-CE): the flags'
//! cloth stepped to the frame (`move_ce_flags`, into the mesh's vertices,
//! so a scene with flags is built again each frame), and the sprite slots
//! [`CeObjectScene::bake_at`] deals each frame's effects, particle systems,
//! glows, contrails, lightning, antennas and light volumes to; the lights
//! the effects make light the passes that frame (`ce_point_lights_with`);
//! then, last (SW-SP), the lens flares of the object's lights and of the
//! lights its effects made (`draw_flares`, [`super::object_flares`]) in
//! their own stage, the depth read for their occlusion.
//! [`ce_object_scene`] is the model alone.
//!
//! Not ported here (the gates drop each from both pictures or do not turn
//! it on): the slots' own draw of a material with no linked passes (left
//! out and noted; with camo on, a material without camo passes too). The
//! self shadow changes nothing of a CE model in the
//! GL preview: `draw_dx9_shadow` draws the `ShadowCaster` and `ShadowMask`
//! layers and redraws `ObjectLightmap`, `LightDiffuse` and `LightSpecular`
//! under its stencil, and CE's shaders fill none of them (only
//! `Lightmap`, `ActiveCamo` and `Transparent`). The object path without
//! the default lights (`Dx9Layer::ObjectLightmap`, empty for CE: its
//! materials then draw through the slots) is left out.

use std::collections::HashMap;
use std::sync::Arc;

use super::materials::{CeObjectValues, CePassMaterial, DECAL, FRAME_COPY, OPAQUE, TRANSPARENT};
use super::object_flares::{CE_OBJECT_FLARES, CE_OBJECT_FLARES_STAGE, ce_flare_quads};
use super::object_sprites::{CeSpriteFeed, CeSpriteSlots, SPRITES, add_sprite_slots};
use super::sprite_quads::{QuadSlots, add_quad_slots, quad_stage};
use blam_sim::objects::lights_halo1::CeLight;
use super::stages::OBJECT_BONES;
use blam_sim::models::models::RenderModelVertex;
use blam_sim::render::render_transparents_dx9::sort_points;
use blam_render::render_methods::render_method_submit_dx9::Dx9DrawPass;
use blam_sim::render::render_layers_dx9::Dx9Layer;
use blam_sim::render::render_globals_dx9::CE_POINT_LIGHT_ROWS;
use blam_render::render::render::ModelGpuFrame;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderCache;
use blam_render::render_methods::render_method_submit::skinned_layout;
use blam_render::rasterizer::DEPTH_CLEAR;
use blam_sim::math::bounds::Aabb;
use blam_sim::math::bounds::IDENTITY_TRANSFORM;
use blam_render::render::render_instance::DrawableTags;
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
use blam_render::render::render_mesh::SortPoint;
use blam_render::render::render_visibility::VisibleSet;
use blam_render::render::render_stages::ClearValues;
use blam_render::render::render_stages::DrawOrder;
use blam_render::render::render_stages::PassFilter;
use blam_render::render::render_stages::Select;
use blam_render::render::render_stages::StageKind;
use blam_render::render::render_stages::TargetDesc;
use blam_render::render::render_stages::TargetRef;
use blam_render::render::render_stages::TargetSet;
use blam_render::render::FrameDesc;
use blam_render::render::StageDesc;

/// Halo CE's object frame: cleared to `background`, the frame copied, the
/// opaque passes, the blended passes of the opaque layer, the transparents
/// back to front (the sprite groups sorted in), then the sprite groups that
/// are not sorted in, in their own order, then the lens flares (the depth
/// attached read-only), all into the LDR target.
pub fn ce_object_frame(background: [f32; 3]) -> FrameDesc {
    let [r, g, b] = background.map(f64::from);
    let scene = TargetSet { color: vec![TargetRef::Ldr], depth: Some(TargetRef::Depth), inputs: Vec::new() };
    let objects = |pass| Select { tags: DrawableTags::OBJECT, pass };
    let draw = |name, entry, pass, order| StageDesc {
        name,
        kind: StageKind::Draw,
        targets: scene.clone(),
        select: objects(pass),
        entry,
        order,
        ..StageDesc::default()
    };
    FrameDesc {
        targets: vec![TargetDesc { name: "frame copy", format: wgpu::TextureFormat::Rgba8Unorm, size: None }],
        stages: vec![
            StageDesc {
                name: "clear",
                kind: StageKind::Clear,
                targets: scene.clone(),
                clear: Some(ClearValues { color: Some([r, g, b, 1.0]), depth: Some(DEPTH_CLEAR), stencil: Some(0) }),
                ..StageDesc::default()
            },
            StageDesc { name: "frame copy", kind: StageKind::Copy { from: TargetRef::Ldr.index(), to: FRAME_COPY.index() }, ..StageDesc::default() },
            draw("opaque", OPAQUE, PassFilter::Opaque, DrawOrder::StateSorted),
            draw("decals", DECAL, PassFilter::Opaque, DrawOrder::StateSorted),
            draw("transparents", TRANSPARENT, PassFilter::Transparent, DrawOrder::BackToFront),
            draw("sprites", SPRITES, PassFilter::Transparent, DrawOrder::BackToFront),
            quad_stage(CE_OBJECT_FLARES_STAGE, CE_OBJECT_FLARES),
        ],
        shaders: Vec::new(),
    }
}

/// The preview's vertices as the 88-byte records the object stages read
/// (`skinned_layout`: `RenderModelVertex`'s own fields in order). A
/// vertex weighted to a node past [`OBJECT_BONES`] is refused.
pub(in crate::app::model_preview) fn object_vertices(vertices: &[RenderModelVertex]) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::with_capacity(vertices.len() * 88);
    for vertex in vertices {
        for (index, weight) in vertex.node_indices.iter().zip(vertex.node_weights) {
            if weight > 0.0 && index.max(0.0) as usize >= OBJECT_BONES {
                return Err(format!("a vertex weighted to node {index}, past the {OBJECT_BONES} the stages hold"));
            }
        }
        let fields = vertex
            .position
            .iter()
            .chain(&vertex.normal)
            .chain(&vertex.texcoord)
            .chain(&vertex.tangent)
            .chain(&vertex.binormal)
            .chain(&vertex.node_indices)
            .chain(&vertex.node_weights);
        for value in fields {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    Ok(bytes)
}

/// An object preview's model as a scene of CE pass materials.
pub struct CeObjectScene {
    pub scene: Scene,
    /// Each scene material, with the preview material it draws.
    pub materials: Vec<(usize, Arc<CePassMaterial>)>,
    pub notes: Vec<String>,
    /// The sprite slots, in a scene built with the object's features.
    pub sprites: Option<CeSpriteSlots>,
    /// The lens flares' slots, likewise (SW-SP).
    pub flares: Option<QuadSlots>,
}

/// The model `frame` shows as one mesh placed once, tagged `OBJECT`: each
/// visible batch a part per pass of its material's opaque layer (the camo
/// layer when camouflaged) and of its transparent layer, in pass order. A
/// material whose passes do not all build is left out (the GL preview draws
/// it through its slots then) and noted.
#[cfg(test)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "used only by the macOS-only tests"))]
pub(in crate::app::model_preview) fn ce_object_scene(frame: &ModelGpuFrame) -> Result<CeObjectScene, String> {
    build_object_scene(frame, None)
}

/// [`ce_object_scene`] with what the object brings that moves (module
/// doc): its flags stepped to the frame into the mesh, and the sprite slots
/// (`SPRITES` drawn in their own stage, or `TRANSPARENT` sorted in when the
/// batches carry sort points: `ce_sorts_transparents`). The flags' and the
/// sprites' simulations run on in the slots' feed from frame to frame.
#[cfg(test)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "used only by the macOS-only tests"))]
pub(in crate::app::model_preview) fn ce_object_scene_with_features(frame: &ModelGpuFrame) -> Result<CeObjectScene, String> {
    ce_object_scene_after(frame, None)
}

/// [`ce_object_scene_with_features`] built again over `previous` (a scene
/// with flags is built each frame, their cloth in its mesh): its feed, and
/// so its flags', effects' and widgets' simulations, carry on into the new
/// scene, as the GL preview's slot keeps them, unless the frame's sorting
/// of the groups changed.
pub(in crate::app::model_preview) fn ce_object_scene_after(frame: &ModelGpuFrame, previous: Option<&CeObjectScene>) -> Result<CeObjectScene, String> {
    let sorted_in = crate::app::model_preview::ce::draw::ce_sorts_transparents(frame);
    let feed = previous
        .and_then(|scene| scene.sprites.as_ref())
        .map(|slots| Arc::clone(&slots.feed))
        .filter(|feed| feed.sorted_in() == sorted_in)
        .unwrap_or_else(|| Arc::new(CeSpriteFeed::new(sorted_in)));
    let mut scratch = Scene::default();
    let slots = add_sprite_slots(&mut scratch, if sorted_in { TRANSPARENT } else { SPRITES }, feed);
    let flares = add_quad_slots(&mut scratch, CE_OBJECT_FLARES, "ce object flares");
    let mut built = build_object_scene(frame, Some(&slots))?;
    // The slots after the model: its instance first, as the GL preview's
    // sort takes the parts before the groups.
    let material_base = built.scene.materials.len() as u32;
    let mesh_base = built.scene.meshes.len() as u32;
    let instance_base = built.scene.instances.len() as u32;
    let Scene { meshes, instances, materials, .. } = scratch;
    built.scene.materials.extend(materials);
    for mut mesh in meshes {
        for part in &mut mesh.desc.parts {
            part.material = MaterialId(part.material.0 + material_base);
        }
        built.scene.meshes.push(mesh);
    }
    for mut instance in instances {
        instance.mesh = MeshId(instance.mesh.0 + mesh_base);
        built.scene.instances.push(instance);
    }
    built.sprites = Some(CeSpriteSlots { instance: instance_base + slots.instance, ..slots });
    built.flares = Some(QuadSlots { instance: instance_base + flares.instance, ..flares });
    Ok(built)
}

/// The camo layer's passes of each material whose camo passes all build,
/// `None` for the rest: `dx9_material_ready(.., ActiveCamo)`.
fn camo_passes(frame: &ModelGpuFrame, layout_id: blam_render::rasterizer::VertexLayoutId) -> Vec<Option<Vec<Dx9DrawPass>>> {
    let Some(textures) = frame.textures.as_ref() else { return Vec::new() };
    textures
        .iter()
        .map(|resolved| {
            let passes = &resolved.dx9_layers[Dx9Layer::ActiveCamo as usize];
            let builds = !passes.is_empty() && passes.iter().all(|pass| CePassMaterial::new(pass.clone(), OPAQUE, layout_id, frame.show_backfaces).is_ok());
            builds.then(|| passes.clone())
        })
        .collect()
}

fn build_object_scene(frame: &ModelGpuFrame, features: Option<&CeSpriteSlots>) -> Result<CeObjectScene, String> {
    let textures = frame.textures.as_ref().ok_or("the preview's materials are not resolved")?;
    let layout = skinned_layout();
    let layout_id = layout.id();
    let mut notes = Vec::new();
    let mut materials: Vec<(usize, Arc<CePassMaterial>)> = Vec::new();
    // Per preview material: its opaque passes' scene materials, then its
    // transparent passes'.
    let mut by_preview: HashMap<usize, (Vec<MaterialId>, Vec<MaterialId>)> = HashMap::new();
    // `dx9_camo_on`: camo on, and some material's camo passes build.
    let camo = if frame.active_camo { camo_passes(frame, layout_id) } else { Vec::new() };
    let camouflaged = camo.iter().any(Option::is_some);
    if frame.active_camo && !camouflaged {
        notes.push("active camo is on but no material's camo passes build: the materials draw uncamouflaged".to_owned());
    }
    let opaque_layer = frame.dx9_lightmap_layer();
    for (index, resolved) in textures.iter().enumerate() {
        let outputs = frame.outputs_of(index);
        // `draw_dx9_layer`: a pass the camo hides (`hidden_by_camo`: a
        // transparent without `don't fade active-camouflage`, glass) is
        // left out while camouflaged (SW-H2CE: the cyborg's `light shield`
        // and `light shield generator` chicago shaders have `extra flags`
        // 0, so no `don't fade active-camouflage`: the GL hides them, and
        // the last run's 534 pixels drawn only here, bluer by 22 steps,
        // are where they drew over the camo).
        let shows = |pass: &&Dx9DrawPass| !(camouflaged && pass.hidden_by_camo) && pass.numeric.as_ref().is_none_or(|numeric| numeric.shows(&outputs));
        let mut built = (Vec::new(), Vec::new());
        let mut failed = None;
        let opaque_passes: &[Dx9DrawPass] = if camouflaged {
            // A material with no camo passes draws only its transparents
            // while camouflaged (they replace its slot), or else keeps to
            // the slots (left out here).
            camo.get(index).and_then(Option::as_ref).map_or(&[][..], Vec::as_slice)
        } else {
            resolved.dx9_layers[opaque_layer as usize].as_slice()
        };
        let opaque = opaque_passes.iter().filter(shows).map(|pass| (pass, if pass.blend.is_some() { DECAL } else { OPAQUE }, false));
        let transparent = resolved.dx9_layers[Dx9Layer::Transparent as usize].iter().filter(shows).map(|pass| (pass, TRANSPARENT, true));
        let mut made = Vec::new();
        for (pass, entry, is_transparent) in opaque.chain(transparent) {
            match CePassMaterial::new(pass.clone(), entry, layout_id, frame.show_backfaces) {
                Ok(material) => made.push((Arc::new(material), is_transparent)),
                Err(why) => {
                    failed = Some(why);
                    break;
                }
            }
        }
        if let Some(why) = failed {
            let path = frame.preview.materials.get(index).map_or("?", |m| m.shader_path.as_str());
            notes.push(format!("{path}: {why}"));
            continue;
        }
        for (material, is_transparent) in made {
            let id = MaterialId(materials.len() as u32);
            materials.push((index, material));
            if is_transparent { built.1.push(id) } else { built.0.push(id) }
        }
        if !built.0.is_empty() || !built.1.is_empty() {
            by_preview.insert(index, built);
        }
    }
    let points = sort_points(&frame.preview);
    let bones = frame.bones.as_ref().map(|bones| bones.as_slice());
    let mut parts = Vec::new();
    let mut left_out = 0;
    for &batch_index in &frame.visible_batches {
        let Some(batch) = frame.preview.batches.get(batch_index) else { continue };
        let Some((opaque, transparent)) = by_preview.get(&usize::from(batch.material_index)) else {
            left_out += 1;
            continue;
        };
        let part = |material: MaterialId, kind: PartKind, sort: Option<SortPoint>| MeshPart {
            index_start: batch.index_start,
            index_count: batch.index_count,
            material,
            kind,
            sort,
        };
        parts.extend(opaque.iter().map(|&material| part(material, PartKind::Opaque, None)));
        if !transparent.is_empty() {
            let point = match batch.sort_position {
                Some(sort) => blam_sim::render::render_view::posed_on(sort.node, sort.point, [0.0; 3], bones).0,
                None => points.get(batch_index).map_or(frame.camera.center, |(point, _)| *point),
            };
            let sort = Some(SortPoint { position: point, farther: 0.0, plane: None });
            parts.extend(transparent.iter().map(|&material| part(material, PartKind::Transparent, sort)));
        }
    }
    if parts.is_empty() && left_out > 0 {
        // Nothing of the model would draw: the GL preview draws it all
        // through its slots, which the host's plain object draw stands for.
        return Err(format!("none of the {left_out} visible batches has CE passes"));
    }
    if left_out > 0 {
        notes.push(format!("{left_out} visible batches have no CE passes here and are left out"));
    }
    // `move_ce_flags`: each flag's vertices as its cloth stands now, over
    // the loaded ones (`rewrite_vertices`: a run past the mesh is not
    // written).
    let moved = features.map(|slots| slots.feed.with_simulations(|simulations| simulations.move_flags(frame))).unwrap_or_default();
    let vertices = if moved.is_empty() {
        object_vertices(&frame.preview.vertices)?
    } else {
        let mut vertices = frame.preview.vertices.clone();
        for (first, cloth) in moved {
            if first + cloth.len() > vertices.len() {
                continue;
            }
            for (vertex, (position, normal)) in vertices[first..].iter_mut().zip(cloth) {
                vertex.position = position;
                vertex.normal = normal;
            }
        }
        object_vertices(&vertices)?
    };
    let bounds = Aabb { min: frame.preview.bounds_min, max: frame.preview.bounds_max };
    let mesh = MeshDesc { layout, vertices: Arc::from(vertices), indices: Arc::from(frame.preview.indices.as_slice()), parts, streams: Vec::new(), bounds };
    let scene = Scene {
        meshes: vec![MeshEntry { desc: mesh }],
        instances: vec![Instance {
            mesh: MeshId(0),
            transform: IDENTITY_TRANSFORM,
            lighting: InstanceLighting::None,
            cubemap: None,
            fade: FadeRange::default(),
            cluster: None,
            tags: DrawableTags::OBJECT,
            pick: PickId::object(0),
        }],
        objects: Vec::new(),
        materials: materials.iter().map(|(_, material)| MaterialEntry { passes: material.clone() }).collect(),
        constants: Default::default(),
        bounds,
        moving: Default::default(),
    };
    Ok(CeObjectScene { scene, materials, notes, sprites: None, flares: None })
}

impl CeObjectScene {
    pub fn register(&self, cache: &mut ShaderCache) {
        for (_, material) in &self.materials {
            material.register(cache);
        }
        for material in self.sprites.iter().flat_map(|slots| &slots.materials) {
            material.register(cache);
        }
        if let Some(flares) = &self.flares {
            flares.register(cache);
        }
    }

    /// The model, and the sprite slots when the scene has them (they follow
    /// the effects: no bounds to cull by).
    pub fn visible(&self) -> VisibleSet {
        VisibleSet { instances: (0..self.scene.instances.len() as u32).map(|instance| (instance, 1.0)).collect(), objects: Vec::new() }
    }

    /// [`Self::bake`] for a view `size` pixels across, with the object's
    /// features: the sprite slots' feed stepped to `frame` and dealt its
    /// runs, the passes lit by the lights the effects made this frame, and
    /// the lens flares of the object's lights and of those (`draw_flares`).
    pub(in crate::app::model_preview) fn bake_at(&self, frame: &ModelGpuFrame, size: [u32; 2]) {
        let points = self.sprites.as_ref().and_then(|slots| {
            slots.feed.bake(frame, size[0]);
            slots.feed.points()
        });
        if let Some(flares) = &self.flares {
            let made: Vec<CeLight> = self
                .sprites
                .as_ref()
                .map(|slots| slots.feed.with_simulations(|simulations| simulations.frame_lights.iter().map(|(_, _, light)| light.clone()).collect()))
                .unwrap_or_default();
            flares.feed.set(&ce_flare_quads(frame, &made));
        }
        self.bake_lit(frame, points.as_deref());
    }

    /// Every material's object values for `frame`, as `bind_dx9_uniforms`
    /// and `CePointBinds` take them from the frame for the material's owner:
    /// the pose, outputs, change colours, functions and time, the camera's
    /// light where the light follows the camera, the owner's point lights.
    #[cfg(test)]
    #[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "used only by the macOS-only tests"))]
    pub(in crate::app::model_preview) fn bake(&self, frame: &ModelGpuFrame) {
        self.bake_lit(frame, None);
    }

    /// [`Self::bake`] with `points` in place of the frame's point lights
    /// (`CePointBinds::now`: the effects' lights with the object's).
    fn bake_lit(&self, frame: &ModelGpuFrame, points: Option<&[[[f32; 4]; CE_POINT_LIGHT_ROWS]]>) {
        let points = points.unwrap_or(frame.ce.points.as_slice());
        for (index, material) in &self.materials {
            let object = frame.preview.materials.get(*index).map_or(0, |known| known.object);
            material.set_object(CeObjectValues {
                bones: frame.bones.clone(),
                outputs: frame.outputs_of(*index),
                change_colors: frame.change_colors_of(*index),
                functions: frame.function_values_of(*index).cloned(),
                time: Some(frame.time),
                active_camo: frame.active_camo,
                light_direct: frame.light_follows_camera.then(|| frame.dx9_object_light().map(|value| -value)),
                points: points.get(usize::from(object)).copied().unwrap_or_default(),
                lighting: None,
                sky: false,
                object_functions: None,
                animation: None,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Cleared, copied, opaque, decals, transparents back to front, then the
    /// sprites not sorted in, then the flares reading the depth, all into
    /// the LDR target; the copy goes into the frame's own target.
    #[test]
    fn the_ce_object_frame_draws_into_the_ldr_target() {
        let frame = ce_object_frame([0.1, 0.2, 0.3]);
        let names: Vec<_> = frame.stages.iter().map(|stage| stage.name).collect();
        assert_eq!(names, ["clear", "frame copy", "opaque", "decals", "transparents", "sprites", "flares"]);
        assert!(frame.stages[6].depth_read_only && frame.stages[6].entry == CE_OBJECT_FLARES, "the flares read the depth they are hidden by");
        assert!(!frame.stages[5].depth_read_only);
        assert!(matches!(frame.stages[1].kind, StageKind::Copy { from: 1, to: 3 }));
        assert_eq!(frame.stages[4].order, DrawOrder::BackToFront);
        assert_eq!(frame.stages[5].order, DrawOrder::BackToFront, "ties keep the groups' own order");
        assert_eq!((frame.stages[2].entry, frame.stages[3].entry, frame.stages[4].entry, frame.stages[5].entry), (OPAQUE, DECAL, TRANSPARENT, SPRITES));
        assert!(frame.stages.iter().skip(2).all(|stage| stage.targets.color == [TargetRef::Ldr]));
        assert_eq!(frame.targets[0].format, wgpu::TextureFormat::Rgba8Unorm, "the copy is the LDR target's format");
    }

    fn vertex(index: f32, weight: f32) -> RenderModelVertex {
        RenderModelVertex {
            position: [1.0, 2.0, 3.0],
            normal: [0.0, 0.0, 1.0],
            texcoord: [0.5, 0.25],
            tangent: [1.0, 0.0, 0.0],
            binormal: [0.0, 1.0, 0.0],
            node_indices: [index, 0.0, 0.0, 0.0],
            node_weights: [weight, 0.0, 0.0, 0.0],
        }
    }

    /// 88-byte records in the preview's field order; a weighted node past
    /// the stages' 64 is refused, an unweighted one is not.
    #[test]
    fn object_vertices_keep_the_preview_layout() {
        let bytes = object_vertices(&[vertex(3.0, 1.0)]).unwrap();
        assert_eq!(bytes.len(), 88);
        assert_eq!(skinned_layout().stride, 88);
        let float = |at: usize| f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        assert_eq!((float(24), float(56), float(72)), (0.5, 3.0, 1.0), "texcoord, first index, first weight");
        assert!(object_vertices(&[vertex(64.0, 1.0)]).is_err());
        assert!(object_vertices(&[vertex(64.0, 0.0)]).is_ok());
    }
}

/// The gate: CE objects drawn by the GL preview and by this frame from the
/// same loaded frame and camera, with Game Shaders and the default lights,
/// every CE feature dropped from both (lights, effects, antennas, flags,
/// light volumes, lightning, glows, particle systems, contrails), compared
/// as B-5's and R-B's gates compare: a pixel matches when every channel is
/// within one 8-bit step; over the pixels either picture draws, at least
/// [`DRAWN_MATCH`] must match. The control, which must fail, is the frame
/// from a camera turned 0.3 radians.
#[cfg(all(test, target_os = "macos"))]
mod gate {
    use super::*;
    use crate::app::model_preview::harness::kit::kit_source;
    use crate::app::model_preview::harness::shot::{SHOT_SIZE, Shot, ShotOptions, shot_frame};
    use crate::app::model_preview::next::harness::object_goldens::golden_pixels;
    use blam_render::cache::Budget;
    use blam_render::cache::ResourceCaches;
    use blam_sim::render::render_view::View;
    use blam_render::rasterizer::Gpu;
    use blam_render::rasterizer::SceneTargets;
    use blam_render::harness::device;
    use blam_render::harness::gates::compare;
    use blam_render::harness::shot::shoot_into;
    use crate::app::model_preview::common::camera::{PERSPECTIVE_FOV_Y, preview_center_radius};
    use blam_render::render::FrameStats;
    use blam_render::render::run_frame;
    use crate::core::game::GameId;

    const DRAWN_MATCH: f64 = 0.98;
    const TOLERANCE: f32 = 1.5 / 255.0;

    const OBJECTS: [(&str, &str); 2] = [("characters\\cyborg\\cyborg", "biped"), ("vehicles\\scorpion\\scorpion", "vehicle")];

    const DROPPED: [&str; 9] =
        ["ce.lights", "ce.antennas", "ce.effects", "ce.contrails", "ce.light_volumes", "ce.lightning", "ce.glows", "ce.flags", "ce.particle_systems"];

    fn draw_scene(gpu: &Gpu, caches: &mut ResourceCaches, desc: &FrameDesc, built: &CeObjectScene, view: &View) -> (Vec<u8>, FrameStats) {
        let targets = SceneTargets::new(gpu, SHOT_SIZE);
        let visible = built.visible();
        let scene = &built.scene;
        let mut last = None;
        for _ in 0..8 {
            let shot = shoot_into(gpu, &targets, |encoder| run_frame(gpu, desc, scene, &visible, caches, view, encoder, &targets));
            let settled = shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0;
            last = Some((shot.ldr, shot.stats));
            if settled {
                break;
            }
            caches.pipelines.wait_idle();
        }
        last.expect("at least one round")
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

    #[test]
    fn ce_objects_match_the_gl_preview() {
        let Some(source) = kit_source(GameId::HaloCe) else {
            eprintln!("ce_objects_match_the_gl_preview: kit skipped (no Halo CE kit)");
            return;
        };
        let Some(gpu) = device::gpu_for("ce_objects_match_the_gl_preview") else {
            return;
        };
        let mut failures = Vec::new();
        for (model, kind) in OBJECTS {
            let shot = Shot { model: model.to_owned(), shaders: true, lights: true, yaw: 0.6, pitch: 0.25, kind: Some(kind.to_owned()) };
            let mut options = ShotOptions::new(GameId::HaloCe);
            options.dropped = DROPPED.iter().map(|feature| (*feature).to_owned()).collect();
            let loaded = shot_frame(&source, &shot, &options);
            let frame = &loaded.frame;
            let built = match ce_object_scene(frame) {
                Ok(built) => built,
                Err(why) => {
                    failures.push(format!("{model}: the scene did not build: {why}"));
                    continue;
                }
            };
            for note in &built.notes {
                eprintln!("NOTE {model}: {note}");
            }
            let entries = |entry| built.materials.iter().filter(|(_, material)| material.entry() == entry).count();
            eprintln!(
                "NOTE {model}: {} pass materials ({} opaque, {} decal, {} transparent), {} parts",
                built.materials.len(),
                entries(OPAQUE),
                entries(DECAL),
                entries(TRANSPARENT),
                built.scene.meshes[0].desc.parts.len()
            );
            built.bake(frame);
            let background = frame.background;
            let view = View::of_orbit(&frame.camera, SHOT_SIZE);
            let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
            built.register(&mut caches.shaders);
            let desc = ce_object_frame(background);
            let (ours, stats) = draw_scene(gpu, &mut caches, &desc, &built, &view);
            let gl = golden_pixels("ce_objects", &shot, &options, &ours);
            eprintln!(
                "NOTE {model}: {} draws, {} waiting, {} failed, {} without pass, {} layout mismatches, {} missing textures, errors {:?}",
                stats.draws, stats.draws_waiting, stats.pipelines_failed, stats.parts_without_pass, stats.layout_mismatches, stats.missing_textures, stats.errors
            );
            let background_bytes = background.map(|channel| (channel * 255.0).round() as u8);
            let whole = compare(&gl, &ours, TOLERANCE);
            let (union, matched) = drawn_match(&gl, &ours, background_bytes);
            let drawn = matched as f64 / union.max(1) as f64;
            eprintln!(
                "NOTE {model}: {} of {} pixels within {TOLERANCE}, largest {:.4}; drawn: {matched} of {union} ({:.2}%)",
                whole.pixels - whole.differing,
                whole.pixels,
                whole.max,
                100.0 * drawn
            );
            let mut turned = frame.clone();
            turned.camera.yaw += 0.3;
            built.bake(&turned);
            let (control, _) = draw_scene(gpu, &mut caches, &desc, &built, &View::of_orbit(&turned.camera, SHOT_SIZE));
            built.bake(frame);
            let (control_union, control_matched) = drawn_match(&gl, &control, background_bytes);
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

    /// A pixel's channels all within [`TOLERANCE`].
    fn mismatched(gl: &[u8], wgpu: &[u8]) -> usize {
        gl.as_chunks::<4>().0.iter().zip(wgpu.as_chunks::<4>().0.iter()).filter(|(a, b)| a.iter().zip(*b).any(|(x, y)| f32::from(x.abs_diff(*y)) / 255.0 > TOLERANCE)).count()
    }

    /// One feature gate: `model` shot by the GL preview with `keep` among
    /// [`DROPPED`] kept (and `tweak`'s options), against this frame with
    /// the object's features (`ce_object_scene_with_features`, baked by
    /// `bake_at`) and, the control, `control`'s scene with the feature off.
    /// Passes when at least [`DRAWN_MATCH`] of the drawn pixels match and
    /// the control mismatches at least 50 pixels and twice as many as the
    /// feature picture does. Returns the failures, and whether there was
    /// anything to judge (SF-H2CE): the control or ours at least 50 pixels
    /// off the GL picture; with neither, both pictures show the same
    /// featureless frame.
    fn feature_gate(
        source: &crate::core::source::TagSource,
        gpu: &Gpu,
        (model, kind): (&str, &str),
        keep: &[&str],
        tweak: impl Fn(&mut ShotOptions),
        control: impl Fn(&ModelGpuFrame) -> Result<CeObjectScene, String>,
    ) -> (Vec<String>, bool) {
        let mut failures = Vec::new();
        let shot = Shot { model: model.to_owned(), shaders: true, lights: true, yaw: 0.6, pitch: 0.25, kind: Some(kind.to_owned()) };
        let mut options = ShotOptions::new(GameId::HaloCe);
        options.dropped = DROPPED.iter().filter(|feature| !keep.contains(feature)).map(|feature| (*feature).to_owned()).collect();
        tweak(&mut options);
        let loaded = shot_frame(source, &shot, &options);
        let frame = &loaded.frame;
        let label = format!("{model} {keep:?}");
        let built = match ce_object_scene_with_features(frame) {
            Ok(built) => built,
            Err(why) => return (vec![format!("{label}: the scene did not build: {why}")], true),
        };
        for note in &built.notes {
            eprintln!("NOTE {label}: {note}");
        }
        let background = frame.background;
        let view = View::of_orbit(&frame.camera, SHOT_SIZE);
        let desc = ce_object_frame(background);
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        built.register(&mut caches.shaders);
        built.bake_at(frame, SHOT_SIZE);
        let (runs, sprites, left_out) = built.sprites.as_ref().map_or((0, 0, 0), |slots| slots.feed.counts());
        let (ours, stats) = draw_scene(gpu, &mut caches, &desc, &built, &view);
        let gl = golden_pixels("ce_object_features", &shot, &options, &ours);
        eprintln!(
            "NOTE {label}: {runs} sprite runs ({sprites} sprites, {left_out} past the slots), {} draws, {} failed, errors {:?}",
            stats.draws, stats.pipelines_failed, stats.errors
        );
        let off = match control(frame) {
            Ok(off) => off,
            Err(why) => return (vec![format!("{label}: the control scene did not build: {why}")], true),
        };
        off.register(&mut caches.shaders);
        off.bake(frame);
        let (without, _) = draw_scene(gpu, &mut caches, &desc, &off, &view);
        let background_bytes = background.map(|channel| (channel * 255.0).round() as u8);
        let (union, matched) = drawn_match(&gl, &ours, background_bytes);
        let drawn = matched as f64 / union.max(1) as f64;
        let (ours_off, control_off) = (mismatched(&gl, &ours), mismatched(&gl, &without));
        eprintln!("NOTE {label}: drawn {matched} of {union} ({:.2}%); {ours_off} pixels off; the feature off: {control_off} pixels off", 100.0 * drawn);
        if stats.pipelines_failed > 0 || !stats.errors.is_empty() {
            failures.push(format!("{label}: {} pipelines failed: {:?}", stats.pipelines_failed, stats.errors));
        }
        if drawn < DRAWN_MATCH {
            failures.push(format!("{label}: {:.2}% of drawn pixels match, under {:.0}%", 100.0 * drawn, 100.0 * DRAWN_MATCH));
            misses(&label, &gl, &ours, background_bytes);
        }
        if control_off < 50 || control_off < 2 * ours_off {
            failures.push(format!("{label}: the feature off is {control_off} pixels off against {ours_off}: the gate cannot see the feature"));
        }
        (failures, control_off >= 50 || ours_off >= 50)
    }

    /// Where the misses are, for the next round (SF-H2CE): the pixels only
    /// the GL picture draws, only ours draws, and both draw but differ,
    /// with the mean ours − GL in steps over those last, and how far the
    /// worst is.
    fn misses(label: &str, gl: &[u8], ours: &[u8], background: [u8; 3]) {
        let drawn = |pixel: &[u8; 4]| pixel[..3].iter().zip(background).any(|(channel, clear)| channel.abs_diff(clear) > 1);
        let (mut gl_only, mut ours_only, mut both, mut worst) = (0usize, 0usize, 0usize, 0u8);
        let mut sum = [0i64; 4];
        for (a, b) in gl.as_chunks::<4>().0.iter().zip(ours.as_chunks::<4>().0.iter()) {
            let steps = a.iter().zip(b).map(|(x, y)| x.abs_diff(*y)).max().unwrap_or(0);
            if f32::from(steps) / 255.0 <= TOLERANCE {
                continue;
            }
            worst = worst.max(steps);
            match (drawn(a), drawn(b)) {
                (true, false) => gl_only += 1,
                (false, true) => ours_only += 1,
                _ => {
                    both += 1;
                    for (total, (x, y)) in sum.iter_mut().zip(a.iter().zip(b)) {
                        *total += i64::from(*y) - i64::from(*x);
                    }
                }
            }
        }
        let mean = sum.map(|total| total as f64 / both.max(1) as f64);
        eprintln!("NOTE {label}: misses: {gl_only} only the GL preview draws, {ours_only} only ours, {both} both (mean ours−GL {mean:.2?} steps), worst {worst} steps");
    }

    /// The eye's least distance from the focus for the particle systems'
    /// candidates, in world units (SF-H2CE).
    const PARTICLE_EYE: f32 = 4.0;

    /// Kit objects that attach a particle system (`blam-tag-shell find` of
    /// `attachments[*]/type` naming a `.particle_system` over the kit's
    /// tags), each at the time it is shot: the steam jets (a null model),
    /// the tube wire's constant steam, the plasma flame's and the
    /// non-dynamic burning flame's smoke.
    const PARTICLE_OBJECTS: [((&str, &str), f32); 4] = [
        (("scenery\\emitters\\steam jets\\steam jets", "scenery"), 3.0),
        (("scenery\\tubewire\\tubewire", "scenery"), 3.0),
        (("scenery\\emitters\\plasma_flame\\plasma_flame", "scenery"), 3.0),
        (("scenery\\emitters\\burning_flame_nondynamic\\burning_flame_nondynamic", "scenery"), 3.0),
    ];

    /// Kit objects that each show one feature, against the GL preview: an
    /// antenna (the scorpion's), a glow (the energy sword's), a light volume
    /// (the baton's), lightning and an effect (the monitor's tendril and
    /// glow rings), attached particle systems (every [`PARTICLE_OBJECTS`]
    /// object that shows them); and Active Camo (the cyborg). The control of
    /// each is the same frame with the feature off. The flag's cloth is not
    /// here: still air folds the kit's only flag flat (SF-H2CE; see
    /// [`ce_flag_cloth_steps_into_the_mesh`]).
    #[test]
    fn ce_object_features_match_the_gl_preview() {
        let Some(source) = kit_source(GameId::HaloCe) else {
            eprintln!("ce_object_features_match_the_gl_preview: kit skipped (no Halo CE kit)");
            return;
        };
        let Some(gpu) = device::gpu_for("ce_object_features_match_the_gl_preview") else {
            return;
        };
        let at = |time: f32| move |options: &mut ShotOptions| options.time = time;
        let mut failures = Vec::new();
        let features: [((&str, &str), &str, f32); 5] = [
            (("vehicles\\scorpion\\scorpion", "vehicle"), "ce.antennas", 0.0),
            (("weapons\\energy sword\\energy sword", "weapon"), "ce.glows", 2.0),
            (("scenery\\baton\\baton", "scenery"), "ce.light_volumes", 0.0),
            (("characters\\monitor\\monitor", "biped"), "ce.lightning", 0.5),
            (("characters\\monitor\\monitor", "biped"), "ce.effects", 2.0),
        ];
        for (object, feature, time) in features {
            failures.extend(feature_gate(&source, gpu, object, &[feature], at(time), ce_object_scene).0);
        }
        // Attached particle systems (SF-H2CE): the steam jets' null model
        // (radius 0.014) put the fitted eye 0.03 from its emitter, the jet
        // out of view: 0 of 0 drawn in both pictures. Each candidate is
        // framed from at least `PARTICLE_EYE` (the effects gate's way with
        // a null model), and those whose particles show are gated; none
        // shown is a failure.
        let mut particles_gated = 0;
        for ((model, kind), time) in PARTICLE_OBJECTS {
            let shot = Shot { model: model.to_owned(), shaders: true, lights: true, yaw: 0.6, pitch: 0.25, kind: Some(kind.to_owned()) };
            let probe = shot_frame(&source, &shot, &ShotOptions::new(GameId::HaloCe));
            let (_, radius) = preview_center_radius(&probe.frame.preview);
            let fit = 1.1 * radius / (PERSPECTIVE_FOV_Y * 0.5).tan();
            let scale = fit / fit.max(PARTICLE_EYE);
            let framed = move |options: &mut ShotOptions| {
                options.time = time;
                options.scale = Some(scale);
            };
            let (found, seen) = feature_gate(&source, gpu, (model, kind), &["ce.particle_systems"], framed, ce_object_scene);
            if !seen {
                // Neither ours nor the control is 50 pixels off the GL
                // picture: nothing to judge (a share of a near-empty
                // picture would only judge noise); a failed pipeline still
                // counts.
                eprintln!("NOTE {model}: no particle shows at t={time} from {:.2} wu (fit {fit:.3}): not gated", fit / scale);
                failures.extend(found.into_iter().filter(|why| why.contains("pipelines failed")));
                continue;
            }
            particles_gated += 1;
            failures.extend(found);
        }
        eprintln!("NOTE particle systems: {particles_gated} of {} objects gated", PARTICLE_OBJECTS.len());
        if particles_gated == 0 {
            failures.push("no candidate object shows its particle systems: the gate saw nothing".to_owned());
        }
        // Active Camo: the camo layer in place of the opaque one; the control
        // draws the frame uncamouflaged.
        let camo = |options: &mut ShotOptions| options.camo = true;
        let uncamouflaged = |frame: &ModelGpuFrame| {
            let mut plain = frame.clone();
            plain.active_camo = false;
            ce_object_scene(&plain)
        };
        failures.extend(feature_gate(&source, gpu, ("characters\\cyborg\\cyborg", "biped"), &[], camo, uncamouflaged).0);
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    /// Halo CE's flag cloth (SW-CE's `move_ce_flags` port), checked where
    /// it goes rather than in pixels (SF-H2CE). The kit's only flag
    /// (`weapons\flag\flag`, its one `.flag` tag) hangs in still air folded
    /// flat against its pole: the last round's pixel gate read the GL
    /// picture, ours and the model with the loaded sheet all alike (0 pixels
    /// off each), as `gates/pixels.rs` says of the GL preview ("still air
    /// hangs it out of sight"). So the scene built with the object's
    /// features must hold, at the flag's vertices, the cloth a fresh
    /// `CeFlagField` steps to the frame (the GL preview's own simulation,
    /// with `particle_ground` as its ground); the model alone (the control)
    /// holds the loaded sheet, which must differ. The sheet's area as it
    /// hangs is printed: the method behind "out of sight".
    #[test]
    fn ce_flag_cloth_steps_into_the_mesh() {
        let Some(source) = kit_source(GameId::HaloCe) else {
            eprintln!("ce_flag_cloth_steps_into_the_mesh: kit skipped (no Halo CE kit)");
            return;
        };
        let shot = Shot { model: "weapons\\flag\\flag".to_owned(), shaders: true, lights: true, yaw: 0.6, pitch: 0.25, kind: Some("weapon".to_owned()) };
        let mut options = ShotOptions::new(GameId::HaloCe);
        options.dropped = DROPPED.iter().filter(|feature| **feature != "ce.flags").map(|feature| (*feature).to_owned()).collect();
        options.time = 1.0;
        let frame = shot_frame(&source, &shot, &options).frame;
        let flags = &frame.preview.ce.flags;
        eprintln!("NOTE flag: {} flags", flags.len());
        assert!(!flags.is_empty(), "the flag weapon's flag");
        let bones = frame.bones.as_ref().map(|bones| bones.as_slice());
        let ground = blam_sim::effects::particles::particle_ground(&frame.preview);
        let moved = blam_sim::objects::flags_halo1::CeFlagField::default().advance(flags, bones, ground, frame.time, frame.geometry_id);
        let mut expected = frame.preview.vertices.clone();
        for (first, cloth) in &moved {
            for (vertex, (position, normal)) in expected[*first..].iter_mut().zip(cloth) {
                vertex.position = *position;
                vertex.normal = *normal;
            }
        }
        let built = ce_object_scene_with_features(&frame).unwrap_or_else(|why| panic!("{why}"));
        let plain = ce_object_scene(&frame).unwrap_or_else(|why| panic!("{why}"));
        let expected = object_vertices(&expected).unwrap();
        assert!(*built.scene.meshes[0].desc.vertices == *expected.as_slice(), "the featured scene's mesh holds the stepped cloth");
        assert!(*plain.scene.meshes[0].desc.vertices != *expected.as_slice(), "the control (the model alone) holds the loaded sheet, not the cloth");
        // The sheet's area as it hangs: its batch's triangles over the
        // stepped places.
        let place = |index: u32| expected_place(&moved, &frame.preview.vertices, index as usize);
        let mut area = 0.0f32;
        for batch in frame.preview.batches.iter().filter(|batch| batch.permutation_name == "flag") {
            let indices = &frame.preview.indices[batch.index_start as usize..(batch.index_start + batch.index_count) as usize];
            for triangle in indices.as_chunks::<3>().0 {
                let [a, b, c] = triangle.map(place);
                let (ab, ac): ([f32; 3], [f32; 3]) = (std::array::from_fn(|k| b[k] - a[k]), std::array::from_fn(|k| c[k] - a[k]));
                let cross = [ab[1] * ac[2] - ab[2] * ac[1], ab[2] * ac[0] - ab[0] * ac[2], ab[0] * ac[1] - ab[1] * ac[0]];
                area += 0.5 * cross.iter().map(|k| k * k).sum::<f32>().sqrt();
            }
        }
        eprintln!("NOTE flag: the hanging sheet's area {area:.6} wu² (flat it would be about 0.1)");
    }

    /// Vertex `index`'s place with the stepped cloth over the loaded ones.
    fn expected_place(moved: &[crate::app::model_preview::next::games::halo_ce::object_sprites::MovedFlag], vertices: &[RenderModelVertex], index: usize) -> [f32; 3] {
        for (first, cloth) in moved {
            if (*first..*first + cloth.len()).contains(&index) {
                return cloth[index - first].0;
            }
        }
        vertices.get(index).map_or([0.0; 3], |vertex| vertex.position)
    }

    /// One flare candidate: the object, the time it is shot at, the opened
    /// object's four inputs, and whether it is a null model framed from
    /// [`PARTICLE_EYE`] (as the particle systems' candidates are).
    struct FlareObject {
        object: (&'static str, &'static str),
        time: f32,
        inputs: Option<[f32; 4]>,
        framed: bool,
    }

    /// Kit objects whose `light` attachments name a lens flare (SW-SP),
    /// each shot where its light is lit (SW-H2CE: the last run read every
    /// one dark at t=0, "0 flare runs"; the tags, read with `blam-tag-shell
    /// export`, say why):
    /// - the landing beacons: the light's `primary scale` is `A out`, a
    ///   period-1 cosine (`function` 2) from the lower colour (red, blue) at
    ///   0 to black at 1, and it reads 1 at t=0. At t=0.7 the table's
    ///   cosine (0.7 of a cycle a second, `PERIODIC_RATE`·`PERIODIC_CYCLES`
    ///   / 1024) is near its trough: the light near its lower colour.
    /// - the banshee: its cockpit and wing lights' `A out` is `one` scaled
    ///   by input A (`scale function by` 1): black at rest, their upper
    ///   colour with the inputs at 1.
    /// - `light lens flare green`: no `primary scale` (it reads 1), green
    ///   both bounds, on a single-marker model (framed from afar).
    const FLARE_OBJECTS: [FlareObject; 4] = [
        FlareObject { object: ("scenery\\landing beacon\\landing beacon", "scenery"), time: 0.7, inputs: None, framed: false },
        FlareObject { object: ("scenery\\blue landing beacon\\blue landing beacon", "scenery"), time: 0.7, inputs: None, framed: false },
        FlareObject { object: ("vehicles\\banshee\\banshee", "vehicle"), time: 0.0, inputs: Some([1.0; 4]), framed: false },
        FlareObject { object: ("scenery\\light lens flare\\light lens flare green", "scenery"), time: 0.0, inputs: None, framed: true },
    ];

    /// The fewest pixels the flares must change for their gate to judge
    /// them.
    const MIN_FLARE_PIXELS: usize = 100;

    /// The share of `pixels` where `ours` is within [`TOLERANCE`] of `gl`.
    fn match_over(gl: &[u8], ours: &[u8], pixels: &[usize]) -> f64 {
        let within = |at: usize| gl[at * 4..at * 4 + 4].iter().zip(&ours[at * 4..at * 4 + 4]).all(|(x, y)| f32::from(x.abs_diff(*y)) / 255.0 <= TOLERANCE);
        pixels.iter().filter(|&&at| within(at)).count() as f64 / pixels.len().max(1) as f64
    }

    /// One object's flare gate: the GL preview's picture with its lights
    /// kept (every other CE feature dropped) against this frame with the
    /// flares (`ce_object_scene_with_features`, `bake_at`). Passes when at
    /// least [`DRAWN_MATCH`] of the drawn pixels match, and over the pixels
    /// the flares change (ours against the same frame without the flare
    /// stage, at least [`MIN_FLARE_PIXELS`]) ours match at least as well and
    /// the flare-less control does not, nor the picture from a camera turned
    /// 0.3 radians and moved aside ([`moved_camera`]). `Ok(false)` when the object draws no flare to judge
    /// (none lit, or all hidden), said.
    fn flare_gate(source: &crate::core::source::TagSource, gpu: &Gpu, candidate: &FlareObject) -> Result<bool, Vec<String>> {
        let FlareObject { object: (model, kind), time, inputs, framed } = *candidate;
        let label = format!("{model} flares");
        let shot = Shot { model: model.to_owned(), shaders: true, lights: true, yaw: 0.6, pitch: 0.25, kind: Some(kind.to_owned()) };
        let mut options = ShotOptions::new(GameId::HaloCe);
        options.dropped = DROPPED.iter().filter(|feature| **feature != "ce.lights").map(|feature| (*feature).to_owned()).collect();
        options.time = time;
        options.inputs = inputs;
        if framed {
            let probe = shot_frame(source, &shot, &ShotOptions::new(GameId::HaloCe));
            let (_, radius) = preview_center_radius(&probe.frame.preview);
            let fit = 1.1 * radius / (PERSPECTIVE_FOV_Y * 0.5).tan();
            options.scale = Some(fit / fit.max(PARTICLE_EYE));
        }
        let loaded = shot_frame(source, &shot, &options);
        let frame = &loaded.frame;
        let built = ce_object_scene_with_features(frame).map_err(|why| vec![format!("{label}: the scene did not build: {why}")])?;
        built.bake_at(frame, SHOT_SIZE);
        let (runs, quads, left_out) = built.flares.as_ref().map_or((0, 0, 0), |flares| flares.feed.counts());
        eprintln!("NOTE {label}: {} lights, {runs} flare runs ({quads} sprites, {left_out} past the slots)", frame.preview.ce.lights.len());
        if quads == 0 {
            // Where each light stops (SW-H2CE): no flare, dark or first
            // person (no occlusion patch), or no sprite with alpha.
            let view = blam_sim::render::render_view::camera_view_frame(&frame.camera);
            let bones = frame.bones.as_ref().map(|bones| bones.as_slice());
            for (index, light) in frame.preview.ce.lights.iter().enumerate() {
                let (outputs, colors) = frame.ce.state_of(light.object);
                let patch = light.occlusion_patch(&outputs, &colors, bones, &view).is_some();
                let sprites = light.sprites(&outputs, &colors, bones, &view, frame.time, 1.0).len();
                eprintln!("NOTE {label}: light {index}: flare {}, outputs {outputs:?}, lit (patch) {patch}, {sprites} sprites", light.flare.is_some());
            }
            eprintln!("NOTE {label}: no flare sprite at t={time}: not gated");
            return Ok(false);
        }
        let view = View::of_orbit(&frame.camera, SHOT_SIZE);
        let desc = ce_object_frame(frame.background);
        let mut off = desc.clone();
        off.stages.retain(|stage| stage.name != CE_OBJECT_FLARES_STAGE);
        let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
        built.register(&mut caches.shaders);
        let (ours, stats) = draw_scene(gpu, &mut caches, &desc, &built, &view);
        let gl = golden_pixels("ce_object_flares", &shot, &options, &ours);
        let (without, _) = draw_scene(gpu, &mut caches, &off, &built, &view);
        let background = frame.background.map(|channel| (channel * 255.0).round() as u8);
        let (union, matched) = drawn_match(&gl, &ours, background);
        let drawn = matched as f64 / union.max(1) as f64;
        let tolerance = (TOLERANCE * 255.0).floor() as u8;
        let feature: Vec<usize> =
            (0..ours.len() / 4).filter(|&at| ours[at * 4..at * 4 + 4].iter().zip(&without[at * 4..at * 4 + 4]).any(|(x, y)| x.abs_diff(*y) > tolerance)).collect();
        let (on_match, off_match) = (match_over(&gl, &ours, &feature), match_over(&gl, &without, &feature));
        // The control: the camera turned 0.3 radians and its centre moved
        // 0.15 of the eye's distance along the view's right (F3-H2CE: the
        // last run's `light lens flare green`, a single marker at the orbit's
        // centre, kept its place under the turn alone, a screen-facing
        // sprite on the same pixels: the turned control matched 99.49%).
        let turned = moved_camera(frame);
        built.bake_at(&turned, SHOT_SIZE);
        let (control, _) = draw_scene(gpu, &mut caches, &desc, &built, &View::of_orbit(&turned.camera, SHOT_SIZE));
        built.bake_at(frame, SHOT_SIZE);
        let (control_union, control_matched) = drawn_match(&gl, &control, background);
        let control_drawn = control_matched as f64 / control_union.max(1) as f64;
        eprintln!(
            "NOTE {label}: {} draws, {} failed, errors {:?}; drawn {matched} of {union} ({:.2}%); the flares change {} pixels: ours {:.2}%, without them {:.2}%; turned and moved control {:.2}%",
            stats.draws,
            stats.pipelines_failed,
            stats.errors,
            100.0 * drawn,
            feature.len(),
            100.0 * on_match,
            100.0 * off_match,
            100.0 * control_drawn
        );
        if feature.len() < MIN_FLARE_PIXELS {
            eprintln!("NOTE {label}: the flares change only {} pixels, under {MIN_FLARE_PIXELS} (hidden or faint): not gated", feature.len());
            return Ok(false);
        }
        let mut failures = Vec::new();
        if stats.pipelines_failed > 0 || !stats.errors.is_empty() {
            failures.push(format!("{label}: {} pipelines failed: {:?}", stats.pipelines_failed, stats.errors));
        }
        if drawn < DRAWN_MATCH {
            failures.push(format!("{label}: {:.2}% of drawn pixels match, under {:.0}%", 100.0 * drawn, 100.0 * DRAWN_MATCH));
        }
        if on_match < DRAWN_MATCH {
            failures.push(format!("{label}: {:.2}% of the pixels the flares change match, under {:.0}%", 100.0 * on_match, 100.0 * DRAWN_MATCH));
        }
        if off_match >= DRAWN_MATCH {
            failures.push(format!("{label}: without the flares {:.2}% of their pixels match: the gate cannot tell them", 100.0 * off_match));
        }
        if control_drawn >= DRAWN_MATCH {
            failures.push(format!("{label}: the turned and moved control matched {:.2}%: the gate cannot tell a wrong picture", 100.0 * control_drawn));
        }
        if failures.is_empty() { Ok(true) } else { Err(failures) }
    }

    /// `frame` from the flare gate's control camera: turned 0.3 radians
    /// about its centre, and the centre moved 0.15 of the eye's distance
    /// along the view's right, so even what sits at the orbit's centre (a
    /// screen-facing flare there keeps its pixels under a turn) leaves its
    /// place, by about a sixth of the picture's width.
    fn moved_camera(frame: &ModelGpuFrame) -> ModelGpuFrame {
        use crate::app::model_preview::common::camera::eye_position;
        let mut moved = frame.clone();
        let right = blam_sim::render::render_view::camera_view_frame(&frame.camera).right;
        let eye = eye_position(&frame.camera);
        let distance = eye.iter().zip(&frame.camera.center).map(|(a, b)| (a - b) * (a - b)).sum::<f32>().sqrt();
        moved.camera.yaw += 0.3;
        for (centre, along) in moved.camera.center.iter_mut().zip(right) {
            *centre += along * 0.15 * distance;
        }
        moved
    }

    /// The object lights' lens flares (SW-SP, `draw_flares`) against the GL
    /// preview, on every [`FLARE_OBJECTS`] object that draws one (none is a
    /// failure: the gate would see nothing).
    #[test]
    fn ce_object_flares_match_the_gl_preview() {
        let Some(source) = kit_source(GameId::HaloCe) else {
            eprintln!("ce_object_flares_match_the_gl_preview: kit skipped (no Halo CE kit)");
            return;
        };
        let Some(gpu) = device::gpu_for("ce_object_flares_match_the_gl_preview") else {
            return;
        };
        let (mut failures, mut gated) = (Vec::new(), 0);
        for candidate in &FLARE_OBJECTS {
            match flare_gate(&source, gpu, candidate) {
                Ok(true) => gated += 1,
                Ok(false) => {}
                Err(why) => {
                    gated += 1;
                    failures.extend(why);
                }
            }
        }
        eprintln!("NOTE flares: {gated} of {} objects gated", FLARE_OBJECTS.len());
        if gated == 0 {
            failures.push("no candidate object draws a lens flare: the gate saw nothing".to_owned());
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}
