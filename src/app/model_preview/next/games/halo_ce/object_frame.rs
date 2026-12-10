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
//! order); then the transparents sorted far to near from each part's
//! centroid on its node (`draw_ce_transparents`). Halo CE has no bloom, no
//! tone map and no composite: the passes draw the picture itself, so the
//! stages here draw straight into the LDR target.
//!
//! Not ported here (the gate drops each from both pictures or does not
//! turn it on): the slots' own draw of a material with no linked passes
//! (left out and noted), active camo (`Dx9Layer::ActiveCamo`), the self
//! shadow, effects, their sprites and lights, flares, antennas, flags,
//! light volumes, lightning, glows, particle systems. The object path
//! without the default lights (`Dx9Layer::ObjectLightmap`, empty for CE:
//! its materials then draw through the slots) is left out the same way.

use std::collections::HashMap;
use std::sync::Arc;

use super::materials::{CeObjectValues, CePassMaterial, DECAL, FRAME_COPY, OPAQUE, TRANSPARENT};
use super::stages::OBJECT_BONES;
use crate::app::model_preview::data::RenderModelPreviewVertex;
use crate::app::model_preview::dx9::draw::sort_points;
use crate::app::model_preview::dx9::passes::Dx9Layer;
use crate::app::model_preview::frame::ModelGpuFrame;
use crate::app::model_preview::next::cache::shaders::ShaderCache;
use crate::app::model_preview::next::games::halo3::materials::skinned_layout;
use crate::app::model_preview::next::gpu::DEPTH_CLEAR;
use crate::app::model_preview::next::scene::bounds::{Aabb, IDENTITY_TRANSFORM};
use crate::app::model_preview::next::scene::{
    DrawableTags, FadeRange, Instance, InstanceLighting, MaterialEntry, MaterialId, MeshDesc, MeshEntry, MeshId, MeshPart, PartKind, PickId, Scene,
    SortPoint, VisibleSet,
};
use crate::app::model_preview::next::stages::desc::{ClearValues, DrawOrder, PassFilter, Select, StageKind, TargetDesc, TargetRef, TargetSet};
use crate::app::model_preview::next::stages::{FrameDesc, StageDesc};

/// Halo CE's object frame: cleared to `background`, the frame copied, the
/// opaque passes, the blended passes of the opaque layer, then the
/// transparents back to front, all into the LDR target.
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
        ],
        shaders: Vec::new(),
    }
}

/// The preview's vertices as the 88-byte records the object stages read
/// (`skinned_layout`: `RenderModelPreviewVertex`'s own fields in order). A
/// vertex weighted to a node past [`OBJECT_BONES`] is refused.
pub(in crate::app::model_preview) fn object_vertices(vertices: &[RenderModelPreviewVertex]) -> Result<Vec<u8>, String> {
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
}

/// The model `frame` shows as one mesh placed once, tagged `OBJECT`: each
/// visible batch a part per pass of its material's opaque layer and of its
/// transparent layer, in pass order. A material whose passes do not all
/// build is left out (the GL preview draws it through its slots then) and
/// noted.
pub(in crate::app::model_preview) fn ce_object_scene(frame: &ModelGpuFrame) -> Result<CeObjectScene, String> {
    let textures = frame.textures.as_ref().ok_or("the preview's materials are not resolved")?;
    let layout = skinned_layout();
    let layout_id = layout.id();
    let mut notes = Vec::new();
    let mut materials: Vec<(usize, Arc<CePassMaterial>)> = Vec::new();
    // Per preview material: its opaque passes' scene materials, then its
    // transparent passes'.
    let mut by_preview: HashMap<usize, (Vec<MaterialId>, Vec<MaterialId>)> = HashMap::new();
    if frame.active_camo {
        notes.push("active camo is not ported: the materials draw uncamouflaged".to_owned());
    }
    let opaque_layer = frame.dx9_lightmap_layer();
    for (index, resolved) in textures.iter().enumerate() {
        let outputs = frame.outputs_of(index);
        let shows = |pass: &&crate::app::model_preview::dx9::passes::Dx9DrawPass| pass.numeric.as_ref().is_none_or(|numeric| numeric.shows(&outputs));
        let mut built = (Vec::new(), Vec::new());
        let mut failed = None;
        let opaque = resolved.dx9_layers[opaque_layer as usize].iter().filter(shows).map(|pass| (pass, if pass.blend.is_some() { DECAL } else { OPAQUE }, false));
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
                Some(sort) => crate::app::model_preview::common::view::posed_on(sort.node, sort.point, [0.0; 3], bones).0,
                None => points.get(batch_index).map_or(frame.camera.center, |(point, _)| *point),
            };
            let sort = Some(SortPoint { position: point });
            parts.extend(transparent.iter().map(|&material| part(material, PartKind::Transparent, sort)));
        }
    }
    if left_out > 0 {
        notes.push(format!("{left_out} visible batches have no CE passes here and are left out"));
    }
    let vertices = object_vertices(&frame.preview.vertices)?;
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
    };
    Ok(CeObjectScene { scene, materials, notes })
}

impl CeObjectScene {
    pub fn register(&self, cache: &mut ShaderCache) {
        for (_, material) in &self.materials {
            material.register(cache);
        }
    }

    pub fn visible(&self) -> VisibleSet {
        VisibleSet { instances: vec![(0, 1.0)], objects: Vec::new() }
    }

    /// Every material's object values for `frame`, as `bind_dx9_uniforms`
    /// and `CePointBinds` take them from the frame for the material's owner:
    /// the pose, outputs, change colours, functions and time, the camera's
    /// light where the light follows the camera, the owner's point lights.
    pub(in crate::app::model_preview) fn bake(&self, frame: &ModelGpuFrame) {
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
                points: frame.ce.points.get(usize::from(object)).copied().unwrap_or_default(),
                lighting: None,
                sky: false,
                object_functions: None,
                sky_animation: None,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Cleared, copied, opaque, decals, then transparents back to front,
    /// all into the LDR target; the copy goes into the frame's own target.
    #[test]
    fn the_ce_object_frame_draws_into_the_ldr_target() {
        let frame = ce_object_frame([0.1, 0.2, 0.3]);
        let names: Vec<_> = frame.stages.iter().map(|stage| stage.name).collect();
        assert_eq!(names, ["clear", "frame copy", "opaque", "decals", "transparents"]);
        assert!(matches!(frame.stages[1].kind, StageKind::Copy { from: 1, to: 3 }));
        assert_eq!(frame.stages[4].order, DrawOrder::BackToFront);
        assert_eq!((frame.stages[2].entry, frame.stages[3].entry, frame.stages[4].entry), (OPAQUE, DECAL, TRANSPARENT));
        assert!(frame.stages.iter().skip(2).all(|stage| stage.targets.color == [TargetRef::Ldr]));
        assert_eq!(frame.targets[0].format, wgpu::TextureFormat::Rgba8Unorm, "the copy is the LDR target's format");
    }

    fn vertex(index: f32, weight: f32) -> RenderModelPreviewVertex {
        RenderModelPreviewVertex {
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
    use crate::app::model_preview::harness::shot::{SHOT_SIZE, Shot, ShotOptions, shoot, shot_frame};
    use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
    use crate::app::model_preview::next::camera::View;
    use crate::app::model_preview::next::gpu::{Gpu, SceneTargets};
    use crate::app::model_preview::next::harness::device;
    use crate::app::model_preview::next::harness::gates::compare;
    use crate::app::model_preview::next::harness::shot::shoot_into;
    use crate::app::model_preview::next::stages::{FrameStats, run_frame};
    use crate::core::game::GameId;

    const DRAWN_MATCH: f64 = 0.98;
    const TOLERANCE: f32 = 1.5 / 255.0;

    const OBJECTS: [(&str, &str); 2] = [("characters\\cyborg\\cyborg", "biped"), ("vehicles\\scorpion\\scorpion", "vehicle")];

    const DROPPED: [&str; 9] =
        ["ce.lights", "ce.antennas", "ce.effects", "ce.contrails", "ce.light_volumes", "ce.lightning", "ce.glows", "ce.flags", "ce.particle_systems"];

    fn draw_scene(gpu: &Gpu, caches: &mut ResourceCaches, desc: &FrameDesc, scene: &Scene, view: &View) -> (Vec<u8>, FrameStats) {
        let targets = SceneTargets::new(gpu, SHOT_SIZE);
        let visible = VisibleSet { instances: vec![(0, 1.0)], objects: Vec::new() };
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
            let gl = shoot(&source, &[(shot.clone(), options.clone())]).remove(0).pixels;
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
            let view = View::from_model_camera(&frame.camera, SHOT_SIZE);
            let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
            built.register(&mut caches.shaders);
            let desc = ce_object_frame(background);
            let (ours, stats) = draw_scene(gpu, &mut caches, &desc, &built.scene, &view);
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
            let (control, _) = draw_scene(gpu, &mut caches, &desc, &built.scene, &View::from_model_camera(&turned.camera, SHOT_SIZE));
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
}
