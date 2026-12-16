//! A Halo 4 `.decorator_set` opened on its own, on the wgpu object view:
//! the GL preview's decorator-set preview drawn as a level draws its
//! decorators (`decorators::h4_decorators_layer`), in a small frame of the
//! level frame's stages for them (`halo4_compose` step 5).
//!
//! - **Placements**: the preview's patch gridded into the set's cull blocks
//!   and packed as the GL preview packs Halo 4's instance (Reach's, the
//!   rotation over √5, RGBk light), the mesh byte the type's `mesh`
//!   (`reach::object_decorators::pack_blocks`), handed to the level layer
//!   as one cluster's blocks of one set.
//! - **The set**: read from its tag as the level's load reads it
//!   (`blam_sim::decorators::decorator_bake_reach::set_definition_from_tag`; Halo 4's reader is the
//!   same), its own constants from the tag by the layer.
//! - **Sun**: the one the GL preview sets, straight up and white (a baked
//!   sun of `(0, 0, −1)` and π, which `decorator_sun` turns into that).
//!   Throttle 1 (the built-in). Exposure the object preview's
//!   (`H4Exposure::preview`).
//! - **The frame**: clear (the shadow mask white: nothing in shadow);
//!   stage 5's stipple pattern (explicit 45) then the decorators into the
//!   albedo, at each LOD's stipple reference from the frame's view (the
//!   wind carries the view, `H4DecoratorWind::view`); stage 12's
//!   single-pass composite (explicit 144) moving what they stamped into the
//!   light; the object frame's composite (`H4Composite`) onto the picture.
//! - **Wind**: the globals' default by Reach's rule (Halo 4's update is
//!   Reach's), on the frame's clock (`ClockedDecorator`); held with Sway
//!   off.

use std::sync::{Arc, Mutex, PoisonError};

use blam_sim::decorators::decorator_bake_halo4::{Halo4BspDecorators, Halo4DecoratorBlock};
use blam_sim::tag_files::TagRef;

use super::decorators::{H4DecoratorWind, H4DecoratorsBuilt, H4SinglePassComposite, H4StipplePass, WindRule, composite_quad, composite_stage, decorator_stage, h4_decorators_layer, stipple_stage};
use super::fog::fog_quad;
use super::level_frame::{H4Exposure, frame_targets};
use super::object_frame::{COMPOSITE, H4Composite, H4CompositeSettings};
use super::shaders::H4Shaders;
use crate::app::model_preview::decorators::{DecoratorSet, InstanceLayout};
use blam_sim::bitmaps::bitmap_images::Image;
use blam_render::render::render::ModelGpuFrame;
use blam_sim::effects::screen_effect::Gen3ScreenSettings;
use crate::app::model_preview::load::TagReader;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderCache;
use blam_sim::render::render_view::View;
use crate::app::model_preview::next::games::halo2::screen::{screen_instance, screen_quad};
use crate::app::model_preview::next::games::halo3::level_frame::BitmapSource;
use crate::app::model_preview::next::games::halo3::object_decorators::{ClockedDecorator, DecoratorClock, draw_from_direct_view, gen3_set, shown_types};
use crate::app::model_preview::next::games::reach::object_decorators::{HALO4_WHOLE_END, pack_blocks, preview_definition};
use blam_render::rasterizer::DEPTH_CLEAR;
use blam_render::rasterizer::Filter;
use blam_render::rasterizer::SamplerState;
use crate::app::model_preview::next::host::object_view::ObjectDraw;
use blam_render::render::render_instance::DrawableTags;
use blam_render::render_methods::render_method_submit::MaterialEntry;
use blam_render::render_methods::render_method_submit::MaterialId;
use blam_render::render::render_mesh::MeshEntry;
use blam_render::render::render_mesh::MeshId;
use blam_render::render::render_scene::Scene;
use blam_render::render::render_visibility::VisibleSet;
use blam_render::render::render_visibility::cull;
use blam_render::render::render_stages::DrawOrder;
use blam_render::render::render_stages::PassFilter;
use blam_render::render::render_stages::Select;
use blam_render::render::render_stages::StageKind;
use blam_render::render::render_stages::StageView;
use blam_render::render::render_stages::TargetRef;
use blam_render::render::render_stages::TargetSet;
use blam_render::render::ClearValues;
use blam_render::render::FrameDesc;
use blam_render::render::StageDesc;
use crate::core::game::GameId;
use blam_shade::interface::TextureKind as InterfaceTextureKind;
use crate::core::source::TagSource;

/// The sun the GL preview sets, as a level's baked sun: `decorator_sun`
/// turns `(0, 0, −1)` and π into straight up at intensity 1.
pub const PREVIEW_BAKED_SUN: ([f32; 3], [f32; 3]) = ([0.0, 0.0, -1.0], [std::f32::consts::PI; 3]);

/// The built-in `decorator fade dist scale` (no throttle tag).
pub const PREVIEW_THROTTLE: f32 = 1.0;

/// The level frame's targets the decorators use: albedo, normal, shadow mask.
const FRAME_TARGETS: usize = 3;

/// The screen quads' scene instances: the stipple, the single-pass
/// composite and the composite.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DecoratorQuads {
    pub stipple: Option<u32>,
    pub single_pass: Option<u32>,
    pub composite: u32,
}

/// A Halo 4 decorator set's object draw (module doc).
pub(in crate::app::model_preview) struct H4DecoratorSetDraw {
    pub scene: Scene,
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    pub built: H4DecoratorsBuilt,
    pub quads: DecoratorQuads,
    pub clock: Arc<DecoratorClock>,
    wind: Arc<H4DecoratorWind>,
    composite: Arc<H4Composite>,
    visible: Mutex<VisibleSet>,
    notes: Vec<String>,
}

/// `frame`'s set drawn as a level draws its decorators, or why not; `None`
/// where `frame` is no Halo 4 decorator set.
pub(in crate::app::model_preview) fn h4_decorator_set_draw(source: &TagSource, frame: &ModelGpuFrame) -> Option<Result<H4DecoratorSetDraw, String>> {
    let set = gen3_set(frame)?;
    Some(build(source, frame, set))
}

/// `material` on its own screen quad in `scene`; the quad's instance.
fn add_quad(scene: &mut Scene, mesh: blam_render::render::render_mesh::MeshDesc) -> u32 {
    let id = MeshId(scene.meshes.len() as u32);
    scene.meshes.push(MeshEntry { desc: mesh });
    scene.instances.push(screen_instance(id));
    scene.instances.len() as u32 - 1
}

fn build(source: &TagSource, frame: &ModelGpuFrame, set: &DecoratorSet) -> Result<H4DecoratorSetDraw, String> {
    let path = frame.preview.materials.first().map(|material| material.shader_path.clone()).unwrap_or_default();
    let reader = TagReader::new(source);
    let tag = reader.load(&path, "decorator_set", *b"dctr").map_err(|error| format!("{path}: {error}"))?;
    let definition = preview_definition(blam_sim::decorators::decorator_bake_reach::set_definition_from_tag(&tag), set, HALO4_WHOLE_END);
    let size = set.detail.as_ref().map_or(definition.cull_block_size, |detail| detail.block_size);
    let (buffer, packed) = pack_blocks(set, &shown_types(set, frame), &definition.type_meshes, size, InstanceLayout::Halo4);
    let blocks = packed
        .into_iter()
        .map(|b| Halo4DecoratorBlock { count: b.count, set: 0, byte_offset: b.byte_offset, bounds_min: b.bounds_min, bounds_size: b.bounds_size, center: b.center, radius: b.radius })
        .collect();
    let bsps = vec![Halo4BspDecorators { bsp: 0, sets: vec![0], buffers: vec![buffer], clusters: vec![blocks], ..Halo4BspDecorators::default() }];
    let definitions = vec![(Some(TagRef { group: "decorator_set".to_owned(), path }), Some(definition))];
    let game = frame.preview.game.unwrap_or(GameId::Halo4);
    let definitions_root = match source {
        TagSource::LooseFolder { definitions_root, .. } => definitions_root.clone(),
        _ => crate::core::bundled::locate_definitions_root(),
    };
    let provider = crate::core::source::store::source_tags(source.clone(), game, &definitions_root);
    let sampler = SamplerState { filter: Filter::Bilinear, ..SamplerState::wrap() };
    let mut texture = |path: &str| Some(BitmapSource { source: source.clone(), path: path.to_owned(), image: 0, kind: InterfaceTextureKind::D2 }.texture(sampler));
    // Each level's distance measured through the preview's lens, as the GL
    // preview's decorators measured it (`H4DecoratorWind::lens`).
    let lens = (crate::app::model_preview::common::camera::PERSPECTIVE_FOV_Y * 0.5).tan();
    let wind = Arc::new(H4DecoratorWind::read_gen3(&provider, "", WindRule::Reach, &mut texture).with_lens(lens));
    let clock = Arc::new(DecoratorClock::new(Some(Arc::clone(&wind)), set.layout.sway));
    let exposure = Arc::new(H4Exposure::preview());
    let mut shaders = H4Shaders::new(source);
    let mut scene = Scene::default();
    let built = h4_decorators_layer(&mut scene, &bsps, &definitions, &provider, source, &mut shaders, &|_| Some(PREVIEW_BAKED_SUN), PREVIEW_THROTTLE, &wind, &exposure);
    for entry in &mut scene.materials {
        let inner = Arc::clone(&entry.passes);
        entry.passes = Arc::new(ClockedDecorator { inner, clock: Arc::clone(&clock) });
    }
    let mut notes = built.notes.clone();
    // Stage 5's stipple pattern and stage 12's composite, each on a quad.
    let stipple = match H4StipplePass::all(&mut shaders, source) {
        Ok(passes) => {
            let first = scene.materials.len() as u32;
            let ids: Vec<MaterialId> = (0..passes.len() as u32).map(|k| MaterialId(first + k)).collect();
            scene.materials.extend(passes.into_iter().map(|pass| MaterialEntry { passes: Arc::new(pass) }));
            Some(add_quad(&mut scene, fog_quad(&ids)))
        }
        Err(why) => {
            notes.push(format!("stencil stipple (explicit 45): {why}"));
            None
        }
    };
    let single_pass = match H4SinglePassComposite::new(&mut shaders, source) {
        Ok(made) => {
            let id = MaterialId(scene.materials.len() as u32);
            scene.materials.push(MaterialEntry { passes: Arc::new(made) });
            Some(add_quad(&mut scene, composite_quad(id)))
        }
        Err(why) => {
            notes.push(format!("single-pass composite (explicit 144): {why}"));
            None
        }
    };
    // The preview's colour grading lookup (the default camera fx's, read
    // with the set), as the object frame's composite takes it: with none
    // the composite reads a white lookup, and the whole picture is white.
    let grading = frame.preview.h4.color_grading.as_ref().map(|(image, ..)| Arc::clone(image));
    let grading_size = grading.as_deref().and_then(|image| match image {
        Image::Volume { width, height, depth, .. } => Some([*width, *height, *depth]),
        _ => None,
    });
    let composite = Arc::new(H4Composite::new(&H4CompositeSettings::new(&Gen3ScreenSettings::default(), grading_size), grading));
    let id = MaterialId(scene.materials.len() as u32);
    scene.materials.push(MaterialEntry { passes: composite.clone() });
    let composite_quad_at = add_quad(&mut scene, screen_quad(&[id]));
    let quads = DecoratorQuads { stipple, single_pass, composite: composite_quad_at };
    Ok(H4DecoratorSetDraw { scene, built, quads, clock, wind, composite, visible: Mutex::new(VisibleSet::default()), notes })
}

/// The set's frame over `background` (module doc), its quads `quads`.
pub fn h4_decorator_set_frame(quads: DecoratorQuads, background: [f32; 3]) -> FrameDesc {
    let [r, g, b] = background.map(f64::from);
    let mut stages = vec![StageDesc {
        name: "halo4 decorator set clear",
        kind: StageKind::Clear,
        targets: TargetSet { color: vec![TargetRef::Hdr, TargetRef::Frame(0), TargetRef::Frame(1)], depth: Some(TargetRef::Depth), inputs: Vec::new() },
        clear: Some(ClearValues { color: Some([0.0; 4]), depth: Some(DEPTH_CLEAR), stencil: Some(0) }),
        select: Select { tags: DrawableTags(0), pass: PassFilter::All },
        ..StageDesc::default()
    }];
    // Nothing in shadow: the mask cleared white.
    stages.push(StageDesc {
        name: "halo4 decorator set shadow mask",
        kind: StageKind::Clear,
        targets: TargetSet { color: vec![TargetRef::Frame(2)], depth: None, inputs: Vec::new() },
        clear: Some(ClearValues { color: Some([1.0; 4]), depth: None, stencil: None }),
        select: Select { tags: DrawableTags(0), pass: PassFilter::All },
        ..StageDesc::default()
    });
    if let Some(quad) = quads.stipple {
        stages.push(stipple_stage(quad));
    }
    stages.push(decorator_stage());
    if let Some(quad) = quads.single_pass {
        stages.push(composite_stage(quad));
    }
    let visible = VisibleSet { instances: vec![(quads.composite, 1.0)], objects: Vec::new() };
    stages.push(StageDesc {
        name: "composite",
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![TargetRef::Ldr], depth: None, inputs: Vec::new() },
        clear: Some(ClearValues { color: Some([r, g, b, 1.0]), depth: None, stencil: None }),
        select: Select { tags: DrawableTags::SCREEN, pass: PassFilter::All },
        entry: COMPOSITE,
        order: DrawOrder::StateSorted,
        view: Some(Arc::new(StageView { view: View::default(), visible: Some(visible), viewport: None })),
        ..StageDesc::default()
    });
    FrameDesc { targets: frame_targets().into_iter().take(FRAME_TARGETS).collect(), stages, shaders: Vec::new() }
}

impl ObjectDraw for H4DecoratorSetDraw {
    fn name(&self) -> &'static str {
        "Halo 4 decorators"
    }
    fn scene(&self) -> &Scene {
        &self.scene
    }
    fn visible(&self) -> VisibleSet {
        self.visible.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
    fn register(&self, cache: &mut ShaderCache) {
        self.composite.register(cache);
    }
    /// The frame's time for the wind, its view for each block's LOD and
    /// stipple reference, and the blocks in view.
    fn bake(&self, frame: &ModelGpuFrame, size: [u32; 2]) {
        self.clock.set_time(frame.time);
        let view = View::of_orbit(&frame.camera, size);
        *self.wind.view.lock().unwrap_or_else(PoisonError::into_inner) = Some(view);
        *self.visible.lock().unwrap_or_else(PoisonError::into_inner) = cull(&self.scene, &view, None);
    }
    /// The decorators drawn from the level's depth form of the frame's
    /// camera (`direct_view`: their block reads the view's matrix as is).
    fn frame_desc(&self, frame: &ModelGpuFrame, size: [u32; 2]) -> FrameDesc {
        let mut desc = h4_decorator_set_frame(self.quads, frame.background);
        for stage in desc.stages.iter_mut().filter(|stage| stage.name == "decorators") {
            draw_from_direct_view(stage, frame, size);
        }
        desc
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn notes(&self) -> &[String] {
        &self.notes
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::decorators::decorator_sun;

    /// The baked sun stands for the GL preview's: straight up, intensity 1;
    /// the control, no baked sun, draws with intensity 0.
    #[test]
    fn the_preview_sun_is_straight_up_and_white() {
        let (direction, intensity) = decorator_sun(Some(PREVIEW_BAKED_SUN));
        assert_eq!(&direction[..3], &[0.0, 0.0, 1.0]);
        assert!(intensity[..3].iter().all(|i| (i - 1.0).abs() < 1e-6), "{intensity:?}");
        assert_eq!(decorator_sun(None).1, [0.0; 4], "the control: no sun");
    }

    /// With the fade off the shown level draws whole at any distance (end 0:
    /// `decorator_lod` draws LOD 0 whole and `block_culled` never culls);
    /// the control, a level ending at 10, culls a block 500 off.
    #[test]
    fn fade_off_draws_the_shown_level_whole() {
        use super::super::decorators::{DecoratorLods, block_culled, decorator_lod};
        use crate::app::model_preview::decorators::DecoratorSet;
        use blam_sim::decorators::decorator_bake_reach::{DecoratorLod, ReachDecoratorSetDefinition};
        let tag = ReachDecoratorSetDefinition { lods: [DecoratorLod { start: 4.0, end: 10.0, ..DecoratorLod::default() }, DecoratorLod::default(), DecoratorLod::default(), DecoratorLod { start: 15.0, end: 20.0, ..DecoratorLod::default() }], ..ReachDecoratorSetDefinition::default() };
        let whole = preview_definition(tag.clone(), &DecoratorSet::default(), HALO4_WHOLE_END);
        let lods = DecoratorLods::of(&whole, 0.0);
        assert!(!block_culled(&lods, 1.0, 500.0, 1.0));
        assert_eq!(decorator_lod(&lods, 500.0, 1.0), Some((0, 1.0, false)));
        let game = DecoratorLods::of(&tag, 0.0);
        assert!(block_culled(&game, 1.0, 500.0, 1.0), "the control: the tag's levels cull it");
    }

    /// The frame clears the mask white, lays the stipple before the
    /// decorators, composites stage 12 into the accumulation and then the
    /// picture; the control: without the explicit shaders' quads their
    /// stages are left out and the decorators still draw.
    #[test]
    fn the_frame_follows_the_levels_decorator_stages() {
        let frame = h4_decorator_set_frame(DecoratorQuads { stipple: Some(1), single_pass: Some(2), composite: 3 }, [0.0; 3]);
        let names: Vec<&str> = frame.stages.iter().map(|stage| stage.name).collect();
        assert_eq!(names, ["halo4 decorator set clear", "halo4 decorator set shadow mask", "stipple", "decorators", "single-pass composite", "composite"]);
        assert_eq!(frame.stages[1].clear.as_ref().and_then(|clear| clear.color), Some([1.0; 4]), "nothing in shadow");
        assert_eq!(frame.targets.len(), FRAME_TARGETS);
        let bare = h4_decorator_set_frame(DecoratorQuads { stipple: None, single_pass: None, composite: 3 }, [0.0; 3]);
        let names: Vec<&str> = bare.stages.iter().map(|stage| stage.name).collect();
        assert!(!names.contains(&"stipple") && !names.contains(&"single-pass composite") && names.contains(&"decorators"), "the control: {names:?}");
    }

    /// With `BLAM_TEST_H4EK`: the kit's juniper, loaded as the panel loads
    /// it, builds blocks with their shader, the stipple and both composites,
    /// and routes to this draw with Game Shaders on. The control: Game
    /// Shaders off draws plainly.
    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn a_kit_halo4_set_builds_its_object_draw() {
        use crate::app::model_preview::frame::build_frame;
        use crate::app::model_preview::harness::kit::{kit_preview, kit_root, kit_source};
        use crate::app::model_preview::next::host::object_draws::build_object_draws;
        use crate::app::model_preview::state::ModelPreviewState;
        let (Some(root), Some(source)) = (kit_root(GameId::Halo4), kit_source(GameId::Halo4)) else { return };
        let mut data = kit_preview(&root, GameId::Halo4, "levels\\multi\\ca_gore_valley\\decorators\\ca_longbow_juniper_bush\\ca_longbow_juniper_bush", "decorator_set", *b"dctr");
        data.set_textures(Vec::new(), true);
        let mut state = ModelPreviewState { game_shaders: true, ..ModelPreviewState::default() };
        // The panel picks each region's permutation on load; without it no batch shows.
        crate::app::model_preview::selection::reset_model_preview_selection(&mut state, &data, crate::app::model_preview::selection::default_variant_index(&data));
        let rect = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, eframe::egui::vec2(400.0, 300.0));
        let frame = build_frame(&data, &state, rect, 1.0, [0.1, 0.2, 0.3], &[]);
        let built = h4_decorator_set_draw(&source, &frame).expect("a decorator set").expect("it builds");
        eprintln!("{} blocks, {} instances, quads {:?}, notes {:?}", built.built.blocks, built.built.instances, built.quads, built.notes);
        assert!(built.built.blocks > 0, "{:?}", built.notes);
        assert!(built.quads.stipple.is_some() && built.quads.single_pass.is_some(), "{:?}", built.notes);
        let (draws, notes) = build_object_draws(Some(&source), &frame, &[]).expect("the draws build");
        assert_eq!(draws[0].name(), "Halo 4 decorators", "{notes:?}");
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
