//! A Halo CE `.detail_object_collection` opened on its own, on the wgpu
//! object view: the GL preview's patch drawn as a level draws its detail
//! objects (`detail_objects::ce_place_detail_instances`: the kit's
//! `detail_object_type0/1.vsh` and `eff_normal_tint_alpha_blend.psh`,
//! translated, blended over the frame).
//!
//! - **The collection**: read from its tag as the level's assembly reads a
//!   palette entry (`detail_collection_read`): its `collection type`, sprite
//!   plate, and each type's sequence, fades, size and its sequence's first
//!   frame and frame count in the plate.
//! - **Instances**: the preview's patch, each as a baked instance of layer
//!   0: `data` the type (high nibble) and frame (low), its colour to bytes,
//!   its cell `floor(position / 8)`.
//! - **What draws**: every instance of the shown types. [differs from the
//!   level: the game draws only the 27 cells about the camera; the GL
//!   preview drew the whole patch, as here.]
//! - **The frame**: clear to the background, then the detail objects'
//!   stage onto it.

use std::sync::Arc;

use blam_sim::scenario::scenario_level_assembly_halo1::{Halo1DetailCollection, Halo1DetailType};
use blam_sim::structures::structure_detail_objects_halo1::DetailObjectInstance;
use blam_sim::tag_files::TagRef;

use super::detail_objects::{CeDetailObjects, DETAIL_OBJECTS, DETAIL_TAG, ce_place_detail_instances};
use super::structure::CeStructureBuilder;
use crate::app::model_preview::decorators::DecoratorSet;
use blam_render::render::render::ModelGpuFrame;
use crate::app::model_preview::load::TagReader;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderCache;
use crate::app::model_preview::next::games::halo3::object_decorators::{draw_from_direct_view, shown_types};
use blam_render::rasterizer::DEPTH_CLEAR;
use crate::app::model_preview::next::host::object_view::ObjectDraw;
use blam_render::render::render_scene::Scene;
use blam_render::render::render_visibility::VisibleSet;
#[cfg(test)]
use blam_render::render::render_instance::DrawableTags;
use blam_render::render::render_stages::DrawOrder;
use blam_render::render::render_stages::PassFilter;
use blam_render::render::render_stages::Select;
use blam_render::render::render_stages::StageKind;
use blam_render::render::render_stages::TargetRef;
use blam_render::render::render_stages::TargetSet;
use blam_render::render::ClearValues;
use blam_render::render::FrameDesc;
use blam_render::render::StageDesc;
use crate::core::source::TagSource;

/// `frame`'s detail object collection, when it is one.
pub(in crate::app::model_preview) fn ce_collection(frame: &ModelGpuFrame) -> Option<&Arc<DecoratorSet>> {
    frame.preview.decorators.as_ref().filter(|set| set.halo_ce.is_some())
}

/// The collection as the level's assembly holds a palette entry, from its
/// tag at `path` and the GL preview's read of it (`plate`'s sequences).
pub(in crate::app::model_preview) fn assembly_collection(tag: &blam_tags::TagFile, path: &str, collection: &crate::app::model_preview::decorators::HaloCeCollection, fade: bool) -> Halo1DetailCollection {
    let root = tag.root();
    let sprite_plate = root.read_tag_ref_path("sprite plate").map(|p| p.trim().to_owned()).filter(|p| !p.is_empty()).map(|path| TagRef { group: "bitmap".to_owned(), path });
    let counts: Vec<usize> = collection.plate.sequences.iter().map(Vec::len).collect();
    let types = collection
        .types
        .iter()
        .map(|kind| Halo1DetailType {
            name: kind.name.clone(),
            sequence_index: i16::try_from(kind.sequence).unwrap_or(0),
            near_fade_distance: fades(kind, fade).0,
            far_fade_distance: fades(kind, fade).1,
            size: kind.size,
            minimum_color: kind.colors[0],
            maximum_color: kind.colors[1],
            first_frame: counts.iter().take(kind.sequence).sum(),
            frame_count: counts.get(kind.sequence).copied().unwrap_or(0),
        })
        .collect();
    let screen_facing = root.read_enum_option("collection type").is_none_or(|name| name.eq_ignore_ascii_case("screen-facing"));
    Halo1DetailCollection { tag: TagRef { group: "detail_object_collection".to_owned(), path: path.to_owned() }, screen_facing, sprite_plate, types }
}

/// A type's near and far fade as the material reads them: the type's own
/// with the Distance card's fade on; off, none (equal distances, which
/// `detail_material` writes as whole: `c19 + type` = (1, 0)), as the GL
/// preview's `type_data` holds it whole.
pub fn fades(kind: &crate::app::model_preview::decorators::HaloCeDetailType, fade: bool) -> (f32, f32) {
    if fade { (kind.near_fade, kind.far_fade) } else { (0.0, 0.0) }
}

/// The preview's instances of the `shown` types as baked instances of
/// layer 0 (module doc).
pub(in crate::app::model_preview) fn baked_instances(collection: &crate::app::model_preview::decorators::HaloCeCollection, shown: &[bool]) -> Vec<DetailObjectInstance> {
    collection
        .instances
        .iter()
        .filter(|instance| shown.get(instance.type_index).copied().unwrap_or(false) && instance.type_index < 16)
        .map(|instance| DetailObjectInstance {
            position: instance.position,
            layer: 0,
            data: ((instance.type_index as u8) << 4) | (instance.frame % 16) as u8,
            color: instance.color.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8),
            cell: instance.position.map(|c| (c / 8.0).floor() as i16),
        })
        .collect()
}

/// A Halo CE detail object collection's object draw (module doc).
pub(in crate::app::model_preview) struct CeDetailSetDraw {
    pub scene: Scene,
    pub placed: CeDetailObjects,
}

/// `frame`'s collection drawn as a level draws its detail objects, or why
/// not; `None` where `frame` is no detail object collection.
pub(in crate::app::model_preview) fn ce_detail_set_draw(source: Option<&TagSource>, frame: &ModelGpuFrame) -> Option<Result<CeDetailSetDraw, String>> {
    let set = ce_collection(frame)?;
    let collection = set.halo_ce.as_ref()?;
    Some(build(source, frame, set, collection))
}

fn build(source: Option<&TagSource>, frame: &ModelGpuFrame, set: &DecoratorSet, collection: &crate::app::model_preview::decorators::HaloCeCollection) -> Result<CeDetailSetDraw, String> {
    let source = source.ok_or("no editing kit to read the detail object shaders from")?;
    let mut builder = CeStructureBuilder::new(source).ok_or("the detail object shaders need a loose kit")?;
    let path = frame.preview.materials.first().map(|material| material.shader_path.clone()).unwrap_or_default();
    let reader = TagReader::new(source);
    let tag = reader.load(&path, "detail_object_collection", *b"dobc").map_err(|error| format!("{path}: {error}"))?;
    let palette = assembly_collection(&tag, &path, collection, set.layout.fade);
    let instances = baked_instances(collection, &shown_types(set, frame));
    let mut scene = Scene::default();
    let collection_of = |layer: u8| (layer == 0).then_some(&palette);
    let placed = ce_place_detail_instances(&mut builder, &collection_of, instances.iter(), &mut scene);
    Ok(CeDetailSetDraw { scene, placed })
}

/// The collection's frame: clear to `background`, then the detail objects
/// blended over it.
pub fn ce_detail_set_frame(background: [f32; 3]) -> FrameDesc {
    let [r, g, b] = background.map(f64::from);
    let scene = TargetSet { color: vec![TargetRef::Ldr], depth: Some(TargetRef::Depth), inputs: Vec::new() };
    FrameDesc {
        targets: Vec::new(),
        stages: vec![
            StageDesc {
                name: "clear",
                kind: StageKind::Clear,
                targets: scene.clone(),
                clear: Some(ClearValues { color: Some([r, g, b, 1.0]), depth: Some(DEPTH_CLEAR), stencil: Some(0) }),
                ..StageDesc::default()
            },
            StageDesc {
                name: "detail objects",
                kind: StageKind::Draw,
                targets: scene,
                select: Select { tags: DETAIL_TAG, pass: PassFilter::All },
                entry: DETAIL_OBJECTS,
                order: DrawOrder::StateSorted,
                ..StageDesc::default()
            },
        ],
        shaders: Vec::new(),
    }
}

impl ObjectDraw for CeDetailSetDraw {
    fn name(&self) -> &'static str {
        "Halo CE detail objects"
    }
    fn scene(&self) -> &Scene {
        &self.scene
    }
    /// Every cell of the patch (module doc).
    fn visible(&self) -> VisibleSet {
        VisibleSet { instances: self.placed.instances.clone().map(|i| (i, 1.0)).collect(), objects: Vec::new() }
    }
    fn register(&self, cache: &mut ShaderCache) {
        for material in &self.placed.materials {
            material.register(cache);
        }
    }
    fn bake(&self, _frame: &ModelGpuFrame, _size: [u32; 2]) {}
    /// The detail objects drawn from the level's depth form of the frame's
    /// camera (`direct_view`: their block takes the view's matrix as is).
    fn frame_desc(&self, frame: &ModelGpuFrame, size: [u32; 2]) -> FrameDesc {
        let mut desc = ce_detail_set_frame(frame.background);
        for stage in desc.stages.iter_mut().filter(|stage| stage.name == "detail objects") {
            draw_from_direct_view(stage, frame, size);
        }
        desc
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn notes(&self) -> &[String] {
        &self.placed.notes
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::decorators::HaloCeCollection;

    fn collection() -> HaloCeCollection {
        let mut collection = HaloCeCollection::default();
        let instance = |type_index: usize, frame: usize, x: f32| {
            crate::app::model_preview::decorators::HaloCeInstance { type_index, frame, position: [x, -3.0, 1.0], color: [1.0, 0.5, 0.0] }
        };
        collection.instances = vec![instance(0, 2, 1.0), instance(1, 17, 12.0)];
        collection
    }

    /// The patch's instances become baked instances of layer 0: the type in
    /// `data`'s high nibble and the frame in its low (as the level's
    /// `type_index` and `frame` read them back), the colour in bytes, the
    /// cell `floor(position / 8)`. The control: a hidden type is left out.
    #[test]
    fn the_patch_becomes_baked_instances() {
        let baked = baked_instances(&collection(), &[true, true]);
        assert_eq!(baked.len(), 2);
        assert_eq!(baked[0].type_index(2), Some(0));
        assert_eq!(baked[0].frame(10, 4), 12, "frame 2 of the type's 4 from its first, 10");
        assert_eq!(baked[1].type_index(2), Some(1));
        assert_eq!(baked[1].frame(0, 32), 1, "frame 17 keeps its low nibble");
        assert_eq!(baked[0].color, [255, 128, 0]);
        assert_eq!(baked[1].cell, [1, -1, 0]);
        assert!(baked.iter().all(|instance| instance.layer == 0));
        let only = baked_instances(&collection(), &[false, true]);
        assert_eq!(only.len(), 1, "the control: type 0 hidden");
    }

    /// The fade off writes no fade (equal distances); the control, the fade
    /// on, keeps the type's.
    #[test]
    fn fade_off_writes_no_fade() {
        let kind = crate::app::model_preview::decorators::HaloCeDetailType { near_fade: 3.0, far_fade: 8.0, ..Default::default() };
        assert_eq!(fades(&kind, false), (0.0, 0.0));
        assert_eq!(fades(&kind, true), (3.0, 8.0), "the control");
    }

    /// The frame draws the detail objects' entry over the clear; the
    /// control: the object frame's stages select no detail objects.
    #[test]
    fn the_frame_draws_the_detail_objects() {
        let frame = ce_detail_set_frame([0.0; 3]);
        assert_eq!(frame.stages.len(), 2);
        assert_eq!(frame.stages[1].entry, DETAIL_OBJECTS);
        assert!(frame.stages[1].select.tags.0 & DETAIL_TAG.0 != 0);
        let object = super::super::object_frame::ce_object_frame([0.0; 3]);
        assert!(object.stages.iter().all(|stage| stage.select.tags.0 & DETAIL_TAG.0 == 0 || stage.select.tags == DrawableTags::ALL), "the control");
    }

    /// With the CE kit: a kit collection, loaded as the panel loads it,
    /// places its patch and routes to this draw with Game Shaders on. The
    /// control: Game Shaders off draws plainly.
    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn a_kit_collection_builds_its_object_draw() {
        use crate::app::model_preview::frame::build_frame;
        use crate::app::model_preview::harness::kit::{kit_preview, kit_root, kit_source};
        use crate::app::model_preview::next::host::object_draws::build_object_draws;
        use crate::app::model_preview::state::ModelPreviewState;
        use crate::core::game::GameId;
        let (Some(root), Some(source)) = (kit_root(GameId::HaloCe), kit_source(GameId::HaloCe)) else { return };
        let Some(found) = walkdir::WalkDir::new(&root).into_iter().filter_map(Result::ok).find(|e| e.path().extension().is_some_and(|x| x == "detail_object_collection")) else {
            eprintln!("no detail object collection in the kit");
            return;
        };
        let relative = found.path().strip_prefix(&root).unwrap().with_extension("").to_string_lossy().replace('/', "\\");
        let mut data = kit_preview(&root, GameId::HaloCe, &relative, "detail_object_collection", *b"dobc");
        data.set_textures(Vec::new(), true);
        let mut state = ModelPreviewState { game_shaders: true, ..ModelPreviewState::default() };
        // The panel picks each region's permutation on load; without it no batch shows.
        crate::app::model_preview::selection::reset_model_preview_selection(&mut state, &data, crate::app::model_preview::selection::default_variant_index(&data));
        let rect = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, eframe::egui::vec2(400.0, 300.0));
        let frame = build_frame(&data, &state, rect, 1.0, [0.1, 0.2, 0.3], &[]);
        let built = ce_detail_set_draw(Some(&source), &frame).expect("a collection").expect("it builds");
        eprintln!("{relative}: {} placed, {} instances, notes {:?}", built.placed.placed, built.scene.instances.len(), built.placed.notes);
        assert!(built.placed.placed > 0 && !built.scene.instances.is_empty(), "{:?}", built.placed.notes);
        let (draws, notes) = build_object_draws(Some(&source), &frame, &[]).expect("the draws build");
        assert_eq!(draws[0].name(), "Halo CE detail objects", "{notes:?}");
        let off_state = {
            let mut off_state = ModelPreviewState { game_shaders: false, ..ModelPreviewState::default() };
            crate::app::model_preview::selection::reset_model_preview_selection(&mut off_state, &data, crate::app::model_preview::selection::default_variant_index(&data));
            off_state
        };
        let off = build_frame(&data, &off_state, rect, 1.0, [0.1, 0.2, 0.3], &[]);
        let (plain, _) = build_object_draws(Some(&source), &off, &[]).expect("the draws build");
        assert_eq!(plain[0].name(), "plain", "the control: Game Shaders off");
    }
}
