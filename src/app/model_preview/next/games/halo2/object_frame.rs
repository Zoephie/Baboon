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
//!    object path's `ObjectLightmap`), PRT when on, environment,
//!    self-illumination, overlay; with the default lights each light's
//!    diffuse and specular; then the hologram layer.
//! 5. **transparent**: far to near by the GL preview's sort points
//!    (`draw_order`).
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
//! Not ported (each noted where it applies): active camouflage, the self
//! shadow, Halo 2's own sphere and gel lights, the shield layers (they draw
//! only above zero shield damage or overshield), PRT, decorators, the
//! bloom, the sprites (flares, light volumes, contrails, liquids), and the
//! slots' own drawing of a material whose passes do not replace them.

use std::collections::HashMap;
use std::sync::Arc;

use super::materials::{FRAME_COPY_TARGET, H2_TARGET_FORMAT, H2PassMaterial, TEXACCUM_TARGET, h2_skinned_layout, h2_vertices};
use crate::app::model_preview::common::streams::VertexStreamKind;
use crate::app::model_preview::dx9::draw::{posed_sort_point, sort_points};
use crate::app::model_preview::dx9::passes::{DEFAULT_LIGHTS, Dx9Layer, Dx9Light};
use crate::app::model_preview::frame::ModelGpuFrame;
use crate::app::model_preview::load::has_vertex_stream;
use crate::app::model_preview::materials::TextureSlot;
use crate::app::model_preview::next::gpu::DEPTH_CLEAR;
use crate::app::model_preview::next::scene::bounds::Aabb;
use crate::app::model_preview::next::scene::{
    DrawableTags, EntryName, FadeRange, Instance, InstanceLighting, MaterialEntry, MaterialId, MeshDesc, MeshEntry, MeshId, MeshPart, PartKind, PickId, Scene,
    SortPoint, VisibleSet,
};
use crate::app::model_preview::next::stages::desc::TargetRef;
use crate::app::model_preview::next::stages::{ClearValues, DrawOrder, FrameDesc, PassFilter, Select, StageDesc, StageKind, TargetDesc, TargetSet};

/// The gate's objects: what the GL preview's Halo 2 snapshot shoots, and the
/// warthog.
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

/// What the frame draws beyond its fixed layers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct H2FrameOptions {
    /// The preview's Default Lights: the fallback lightmap layer and the two
    /// default lights' passes.
    pub default_lights: bool,
    /// PRT on, and the model has its stream.
    pub prt: bool,
}

impl H2FrameOptions {
    pub(in crate::app::model_preview) fn of(frame: &ModelGpuFrame) -> Self {
        Self { default_lights: frame.default_lights, prt: frame.prt && has_vertex_stream(&frame.preview, VertexStreamKind::Dx9Prt) }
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

/// Halo 2's object frame (see the module doc) over `background`.
pub fn h2_object_frame(background: [f32; 3], options: H2FrameOptions) -> FrameDesc {
    let depth = Some(TargetRef::Depth);
    let [r, g, b] = background.map(f64::from);
    let mut stages = vec![
        StageDesc {
            name: "clear",
            kind: StageKind::Clear,
            targets: TargetSet { color: vec![TargetRef::Ldr], depth, inputs: Vec::new() },
            clear: Some(ClearValues { color: Some([r, g, b, 1.0]), depth: Some(DEPTH_CLEAR), stencil: Some(0) }),
            ..StageDesc::default()
        },
        StageDesc { name: "frame copy", kind: StageKind::Copy { from: TargetRef::Ldr.index(), to: FRAME_COPY_TARGET.index() }, ..StageDesc::default() },
    ];
    for (layer, light) in h2_object_layers(options) {
        let Some(entry) = layer_entry(layer, light) else { continue };
        let texaccum = matches!(layer, Dx9Layer::Texaccum | Dx9Layer::LightAlbedo);
        stages.push(StageDesc {
            name: entry.0,
            kind: StageKind::Draw,
            targets: TargetSet { color: vec![if texaccum { TEXACCUM_TARGET } else { TargetRef::Ldr }], depth, inputs: Vec::new() },
            clear: (layer == Dx9Layer::Texaccum).then_some(ClearValues { color: Some([0.0, 0.0, 0.0, 1.0]), depth: None, stencil: None }),
            select: Select {
                tags: DrawableTags::OBJECT,
                pass: if layer == Dx9Layer::Transparent { PassFilter::Transparent } else { PassFilter::Opaque },
            },
            entry,
            order: DrawOrder::BackToFront,
            ..StageDesc::default()
        });
    }
    FrameDesc { targets: h2_object_targets(), stages, shaders: Vec::new() }
}

/// An object preview's model as a scene of Halo 2 pass materials.
pub struct H2ObjectScene {
    pub scene: Scene,
    /// Each scene material, with the preview material it draws a pass of.
    pub materials: Vec<(usize, Arc<H2PassMaterial>)>,
    pub options: H2FrameOptions,
    pub notes: Vec<String>,
}

/// One layer's materials for one preview material: one per pass, `None`
/// where a pass did not build (the layer then draws nothing, as
/// `dx9_material_ready`).
type LayerMaterials = Option<Vec<MaterialId>>;

/// The model `frame` shows as one skinned mesh placed once, tagged `OBJECT`
/// (see the module doc).
pub(in crate::app::model_preview) fn h2_object_scene(frame: &ModelGpuFrame) -> Result<H2ObjectScene, String> {
    if !frame.game_shaders {
        return Err("Game Shaders are off: the GL preview draws the slots".to_owned());
    }
    let textures = frame.textures.as_ref().ok_or("the preview's materials are not resolved")?;
    let options = H2FrameOptions::of(frame);
    let layers = h2_object_layers(options);
    let mut notes = Vec::new();
    if frame.active_camo {
        notes.push("active camo: not ported; the lit layers draw".to_owned());
    }
    if frame.self_shadow {
        notes.push("self shadow: not ported".to_owned());
    }
    let mut materials: Vec<(usize, Arc<H2PassMaterial>)> = Vec::new();
    let mut failures: HashMap<String, usize> = HashMap::new();
    // By preview material, then by place in `layers`.
    let mut ready: Vec<Vec<LayerMaterials>> = Vec::with_capacity(textures.len());
    for (index, material) in textures.iter().enumerate() {
        let mut per_layer = Vec::with_capacity(layers.len());
        for &(layer, light) in &layers {
            let passes = &material.dx9_layers[layer as usize];
            let entry = layer_entry(layer, light).expect("every drawn layer has an entry");
            let light: Option<Dx9Light> = light.and_then(|at| DEFAULT_LIGHTS.get(at).copied());
            if passes.is_empty() {
                per_layer.push(None);
                continue;
            }
            let mut ids = Vec::with_capacity(passes.len());
            for pass in passes {
                match H2PassMaterial::new(pass, index, entry, light, frame.show_backfaces) {
                    Ok(built) => {
                        ids.push(MaterialId(materials.len() as u32));
                        materials.push((index, Arc::new(built)));
                    }
                    Err(why) => *failures.entry(format!("{layer:?}: {why}")).or_default() += 1,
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
    let place = |layer: Dx9Layer| layers.iter().position(|(known, light)| *known == layer && light.is_none());
    let is_ready = |material: usize, layer: Dx9Layer| place(layer).is_some_and(|at| ready[material][at].is_some());
    // `dx9_replaces_slots_when`, camo off.
    let replaces = |material: usize| {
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
    let mut by_slots = 0;
    for &batch_index in &frame.visible_batches {
        let Some(batch) = frame.preview.batches.get(batch_index) else { continue };
        let material = usize::from(batch.material_index);
        if material >= textures.len() {
            continue;
        }
        let end = u64::from(batch.index_start) + u64::from(batch.index_count);
        if batch.index_count == 0 || end > frame.preview.indices.len() as u64 {
            continue;
        }
        let replaced = replaces(material);
        if !replaced {
            by_slots += 1;
        }
        let point = points.get(batch_index).map_or([0.0; 3], |&point| posed_sort_point(point, bones));
        for (at, &(layer, _)) in layers.iter().enumerate() {
            let transparent = layer == Dx9Layer::Transparent;
            if !transparent && !replaced {
                continue;
            }
            let Some(ids) = &ready[material][at] else { continue };
            let passes = &textures[material].dx9_layers[layer as usize];
            for (pass, id) in passes.iter().zip(ids) {
                if pass.numeric.as_ref().is_some_and(|numeric| !numeric.shows(&frame.outputs_of(material))) {
                    continue;
                }
                parts.push(MeshPart {
                    index_start: batch.index_start,
                    index_count: batch.index_count,
                    material: *id,
                    kind: if transparent { PartKind::Transparent } else { PartKind::Opaque },
                    sort: Some(SortPoint { position: if transparent { point } else { [0.0; 3] } }),
                });
            }
        }
    }
    if by_slots > 0 {
        notes.push(format!("{by_slots} visible batches draw through the GL preview's slots (their passes do not replace them): left out"));
    }
    let bounds = Aabb { min: frame.preview.bounds_min, max: frame.preview.bounds_max };
    let mesh = MeshDesc {
        layout: h2_skinned_layout(),
        vertices: Arc::from(h2_vertices(&frame.preview.vertices)),
        indices: Arc::from(frame.preview.indices.as_slice()),
        parts,
        streams: Vec::new(),
        bounds,
    };
    let scene = Scene {
        meshes: vec![MeshEntry { desc: mesh }],
        instances: vec![Instance {
            mesh: MeshId(0),
            transform: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0],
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
    Ok(H2ObjectScene { scene, materials, options, notes })
}

impl H2ObjectScene {
    pub fn visible(&self) -> VisibleSet {
        VisibleSet { instances: vec![(0, 1.0)], objects: Vec::new() }
    }

    /// Every pass's block for `frame` drawn at `size`.
    pub(in crate::app::model_preview) fn bake(&self, frame: &ModelGpuFrame, size: [u32; 2]) {
        for (_, material) in &self.materials {
            material.bake(frame, size);
        }
    }

    /// The frame this scene draws in.
    pub(in crate::app::model_preview) fn frame_desc(&self, frame: &ModelGpuFrame) -> FrameDesc {
        h2_object_frame(frame.background, self.options)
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
        let plain = h2_object_layers(H2FrameOptions { default_lights: false, prt: false });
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
        let lit = h2_object_layers(H2FrameOptions { default_lights: true, prt: true });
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
        let frame = h2_object_frame([0.1, 0.2, 0.3], H2FrameOptions { default_lights: false, prt: false });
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
        use crate::app::model_preview::next::scene::VertexKind;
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
            let desc = built.frame_desc(&frame);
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
        use super::*;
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
            use crate::app::model_preview::harness::shot::{shoot, shot_frame};
            use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
            use crate::app::model_preview::next::camera::View;
            use crate::app::model_preview::next::gpu::{Gpu, SceneTargets};
            use crate::app::model_preview::next::harness::device;
            use crate::app::model_preview::next::harness::gates::compare;
            use crate::app::model_preview::next::harness::shot::shoot_into;
            use crate::app::model_preview::next::stages::{FrameStats, run_frame};

            const DRAWN_MATCH: f64 = 0.98;
            const TOLERANCE: f32 = 1.5 / 255.0;

            fn draw_scene(gpu: &Gpu, caches: &mut ResourceCaches, desc: &FrameDesc, built: &H2ObjectScene, view: &View) -> (Vec<u8>, FrameStats) {
                draw_in(gpu, caches, desc, &built.scene, view)
            }

            fn draw_in(gpu: &Gpu, caches: &mut ResourceCaches, desc: &FrameDesc, scene: &Scene, view: &View) -> (Vec<u8>, FrameStats) {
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
                        materials: built.materials.iter().map(|(_, material)| MaterialEntry { passes: Arc::new(material.retied(rule)) }).collect(),
                        constants: Default::default(),
                        bounds: built.scene.bounds,
                    };
                    let (retied, _) = draw_in(gpu, caches, desc, &scene, view);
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
                        meshes: vec![MeshEntry { desc: MeshDesc { parts, ..desc_mesh.clone() } }],
                        instances: built.scene.instances.clone(),
                        objects: Vec::new(),
                        materials: built.materials.iter().map(|(_, material)| MaterialEntry { passes: material.clone() }).collect(),
                        constants: Default::default(),
                        bounds: built.scene.bounds,
                    };
                    let (missing, _) = draw_in(gpu, caches, desc, &scene, view);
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
                        meshes: vec![MeshEntry { desc: MeshDesc { parts, ..desc_mesh.clone() } }],
                        instances: built.scene.instances.clone(),
                        objects: Vec::new(),
                        materials: built.materials.iter().map(|(_, material)| MaterialEntry { passes: material.clone() }).collect(),
                        constants: Default::default(),
                        bounds: built.scene.bounds,
                    };
                    let (missing, _) = draw_in(gpu, caches, desc, &scene, view);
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
                    let gl = shoot(&source, &[(shot.clone(), options.clone())]).remove(0).pixels;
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
                    let view = View::from_model_camera(&frame.camera, SHOT_SIZE);
                    let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
                    let desc = built.frame_desc(frame);
                    let (ours, stats) = draw_scene(gpu, &mut caches, &desc, &built, &view);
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
                    let (control, _) = draw_scene(gpu, &mut caches, &desc, &built, &View::from_model_camera(&turned.camera, SHOT_SIZE));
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
        }
    }
}
