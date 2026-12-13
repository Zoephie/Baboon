//! A Reach `.decorator_set` opened on its own, on the wgpu object view: the
//! GL preview's decorator-set preview drawn through the level's decorator
//! layer (`decorators::reach_decorators_layer`).
//!
//! - **Placements**: the preview's patch, gridded into cull blocks of the
//!   set's `cull block size` (`decorators::blocks`, the GL preview's), each
//!   block packed as the GL preview packs Reach's 16-byte instance
//!   (UHenD3N position, aux bytes, signed quaternion, RGBE light from the
//!   preview's probe) and handed to the level layer as one cluster's
//!   blocks of one set. The mesh byte is the type's `mesh` (its render
//!   model instance placement, whose subpart the level layer draws), as the
//!   level's build writes it (`decorator_bake_reach`, byte 7).
//! - **The set**: read from its tag as the level's build reads it (models,
//!   texture, flags, shader, LODs, translucency, waves, contrast).
//! - **LOD**: the game's per view, as in a level: each block's levels and
//!   their stipple cross-fade against the pattern the frame lays first
//!   (`stipple::pattern_stages`), from the frame's view
//!   (`ReachDecoratorsBuilt::set_view`). [differs from GL: the GL preview's
//!   Distance card chose a level and the fade; the level's rule is the
//!   game's.]
//! - **The frame**: clear, the stipple pattern, the decorators onto the
//!   accumulation (stage 4's `decorator_stage`), Reach's composite.
//! - **Wind**: the globals' default by Reach's rule, on the frame's clock
//!   (`halo3::object_decorators::ClockedDecorator`); held with Sway off.

use std::sync::{Arc, Mutex, PoisonError};

use blam_sim::decorators::decorator_bake_reach::{DecoratorLod, ReachBspDecorators, ReachDecoratorBlock, ReachDecoratorSetDefinition, ReachDecorators};
use blam_sim::tag_files::TagRef;

use super::decorators::{ReachDecoratorsBuilt, decorator_stage, reach_decorators_layer};
use super::object_frame::{ReachCompositeSettings, reach_composite_stage};
use super::shaders::ReachShaders;
use super::stipple::{pattern_shaders, pattern_stages};
use crate::app::model_preview::common::fields::elements;
use crate::app::model_preview::decorators::{DecoratorSet, INSTANCE_BYTES, InstanceLayout, Placement, baked_light, blocks, pack, placement_light};
use crate::app::model_preview::frame::ModelGpuFrame;
use crate::app::model_preview::gen3::effects::screen::Gen3ScreenSettings;
use crate::app::model_preview::load::TagReader;
use crate::app::model_preview::next::cache::shaders::{ShaderCache, ShaderStage};
use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::games::halo3::level_frame::BitmapSource;
use crate::app::model_preview::next::games::halo3::object_decorators::{ClockedDecorator, DecoratorClock, SUN, draw_from_direct_view, gen3_set, shown_types};
use crate::app::model_preview::next::games::halo3::object_frame::composite_state;
use crate::app::model_preview::next::games::halo4::decorators::{H4DecoratorWind, WindRule};
use crate::app::model_preview::next::gpu::{DEPTH_CLEAR, Filter, SamplerState, ShaderId};
use crate::app::model_preview::next::host::object_view::ObjectDraw;
use crate::app::model_preview::next::scene::{DrawableTags, EntryName, Scene, VisibleSet, cull};
use crate::app::model_preview::next::stages::desc::TargetRef;
use crate::app::model_preview::next::stages::{ClearValues, FrameDesc, PassFilter, Select, StageDesc, StageKind, TargetSet};
use crate::core::game::GameId;
use crate::core::shader_interface::TextureKind as InterfaceTextureKind;
use crate::core::source::TagSource;

/// A set's definition as the level's build reads it
/// (`decorator_bake_reach::read_set_definition`), from its tag.
pub(in crate::app::model_preview) fn read_definition(tag: &blam_tags::TagFile) -> ReachDecoratorSetDefinition {
    let root = tag.root();
    let real = |name: &str| root.read_real(name).unwrap_or(0.0);
    let reference = |name: &str, group: &str| root.read_tag_ref_path(name).map(|path| path.trim().to_owned()).filter(|path| !path.is_empty()).map(|path| TagRef { group: group.to_owned(), path });
    ReachDecoratorSetDefinition {
        render_model: reference("Base", "render_model"),
        lod_models: [reference("Lod2", "render_model"), reference("Lod3", "render_model"), reference("Lod4", "render_model")],
        texture: reference("texture", "bitmap"),
        render_flags: root.field("render flags").and_then(|f| f.flag_bits()).unwrap_or(0) as u8,
        render_shader: root.field("render shader").and_then(|f| f.enum_index()).unwrap_or(0) as u8,
        hanging: root.field("light sampling pattern").and_then(|f| f.enum_index()) == Some(1),
        cull_block_size: real("cull block size"),
        max_valid_lod: root.read_int_any("max valid lod").unwrap_or(-1) as i32,
        lods: std::array::from_fn(|k| DecoratorLod {
            start: real(&format!("start point{k}")),
            end: real(&format!("end point{k}")),
            scale: real(&format!("scale{k}")),
            offset: real(&format!("offset{k}")),
        }),
        type_meshes: elements(root, "decorator types").iter().map(|t| t.read_int_any("mesh").unwrap_or(-1) as i32).collect(),
        translucency: real("translucency"),
        wave_flow: [real("wavelength X"), real("wavelength Y"), real("wave speed"), real("wave frequency")],
        contrast: [real("shaded dark"), real("shaded bright"), real("unused1")],
        ..ReachDecoratorSetDefinition::default()
    }
}

/// The end that [`preview_definition`] gives Reach's one level: far past
/// any view, so the level draws whole (its fade above 1 to three quarters
/// of it).
pub const REACH_WHOLE_END: f32 = 1.0e9;

/// Halo 4's: an end of 0 is "LOD 0 whole" (`decorator_lod`) and, on the
/// last level, never culled (`block_culled`).
pub const HALO4_WHOLE_END: f32 = 0.0;

/// `definition` as the GL preview draws it: with the Distance card's fade
/// on, the game's levels as the tag has them; off, the card's level alone
/// (`DecoratorSet::shown_level`, its model from the set's levels), drawn
/// whole at every distance through one level ending at `whole_end`
/// ([`REACH_WHOLE_END`], [`HALO4_WHOLE_END`]). The GL preview's fade off
/// held each block's chosen level whole too (`DecoratorBuffers::draw`).
pub(in crate::app::model_preview) fn preview_definition(mut definition: ReachDecoratorSetDefinition, set: &DecoratorSet, whole_end: f32) -> ReachDecoratorSetDefinition {
    if set.layout.fade {
        return definition;
    }
    let level = set.shown_level();
    let model = set
        .detail
        .as_ref()
        .and_then(|detail| detail.models.get(level))
        .filter(|path| !path.is_empty())
        .map(|path| TagRef { group: "render_model".to_owned(), path: path.clone() });
    if level > 0 && model.is_some() {
        definition.render_model = model;
    }
    definition.lod_models = [None, None, None];
    // Starting at three quarters of the end, the postprocess's `x·scale +
    // offset` is 4 at the eye and above 1 to the start: a fade byte of 255.
    definition.lods = [DecoratorLod { start: whole_end * 0.75, end: whole_end, scale: 0.0, offset: 0.0 }, DecoratorLod::default(), DecoratorLod::default(), DecoratorLod::default()];
    definition.max_valid_lod = 0;
    definition
}

/// One cull block of a set's packed placements: its instances, from byte
/// `byte_offset` of the buffer, and its bounds and sphere.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::app::model_preview) struct PackedBlock {
    pub count: u16,
    pub byte_offset: u32,
    pub bounds_min: [f32; 3],
    pub bounds_size: [f32; 3],
    pub center: [f32; 3],
    pub radius: f32,
}

/// `set`'s placements of the `shown` types gridded into cull blocks of
/// `block_size` (the GL preview's `decorators::blocks`) and packed for
/// `layout` (Reach's or Halo 4's 16-byte instance), the mesh byte each
/// type's `type_meshes` entry, as the level's build writes it.
pub(in crate::app::model_preview) fn pack_blocks(set: &DecoratorSet, shown: &[bool], type_meshes: &[i32], block_size: f32, layout: InstanceLayout) -> (Vec<u8>, Vec<PackedBlock>) {
    let placements: Vec<Placement> = set.placements.iter().filter(|p| shown.get(p.type_index).copied().unwrap_or(false)).copied().collect();
    let (block_of, cells) = blocks(&placements, block_size);
    let light = baked_light().map(|channel| channel * set.layout.light);
    let packed = pack(layout, &placements, |placement| placement_light(placement, light), set.types.len(), &block_of, cells.len());
    let mut buffer = packed.bytes.clone();
    for instance in buffer.as_chunks_mut::<INSTANCE_BYTES>().0 {
        let mesh = type_meshes.get(usize::from(instance[7])).copied().unwrap_or(0);
        instance[7] = u8::try_from(mesh).unwrap_or(0);
    }
    // The farthest vertex at the largest scale a quaternion carries.
    let reach = set.meshes.iter().flat_map(|mesh| mesh.positions.iter()).map(|p| (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt()).fold(0.0f32, f32::max) * layout.vertex_scale();
    let mut out = Vec::new();
    for (index, cell) in cells.iter().enumerate() {
        let (Some((first, _)), Some((last, count))) = (packed.range(index, 0), packed.range(index, set.types.len().saturating_sub(1))) else { continue };
        let total = last + count - first;
        if total == 0 {
            continue;
        }
        let (bounds_min, size) = packed.bound(index);
        for start in (0..total).step_by(u16::MAX as usize) {
            out.push(PackedBlock {
                count: (total - start).min(u16::MAX as usize) as u16,
                byte_offset: ((first + start) * INSTANCE_BYTES) as u32,
                bounds_min,
                bounds_size: size.map(|axis| axis.max(1e-4)),
                center: cell.center,
                radius: cell.radius + reach,
            });
        }
    }
    (buffer, out)
}

/// `set`'s placements of the `shown` types as one cluster's cull blocks of
/// one set (module doc), the mesh byte each type's `type_meshes` entry.
pub(in crate::app::model_preview) fn set_blocks(set: &DecoratorSet, shown: &[bool], definition: ReachDecoratorSetDefinition) -> ReachDecorators {
    let size = set.detail.as_ref().map_or(definition.cull_block_size, |detail| detail.block_size);
    let (buffer, packed) = pack_blocks(set, shown, &definition.type_meshes, size, InstanceLayout::Reach);
    let cluster = packed
        .into_iter()
        .map(|b| ReachDecoratorBlock { count: b.count, set: 0, buffer: 0, byte_offset: b.byte_offset, bounds_min: b.bounds_min, bounds_size: b.bounds_size, center: b.center, radius: b.radius })
        .collect();
    ReachDecorators {
        bsps: vec![ReachBspDecorators { bsp: 0, sets: vec![0], buffers: vec![buffer], clusters: vec![cluster], ..ReachBspDecorators::default() }],
        definitions: vec![Some(definition)],
    }
}

/// A Reach decorator set's object draw (module doc).
pub(in crate::app::model_preview) struct ReachDecoratorSetDraw {
    pub scene: Scene,
    pub built: ReachDecoratorsBuilt,
    pub clock: Arc<DecoratorClock>,
    visible: Mutex<VisibleSet>,
    composite: ShaderStage,
}

/// `frame`'s set drawn as a level draws a set's blocks, or why not; `None`
/// where `frame` is no Reach decorator set.
pub(in crate::app::model_preview) fn reach_decorator_set_draw(source: &TagSource, frame: &ModelGpuFrame) -> Option<Result<ReachDecoratorSetDraw, String>> {
    let set = gen3_set(frame)?;
    Some(build(source, frame, set))
}

fn build(source: &TagSource, frame: &ModelGpuFrame, set: &DecoratorSet) -> Result<ReachDecoratorSetDraw, String> {
    let path = frame.preview.materials.first().map(|material| material.shader_path.clone()).unwrap_or_default();
    let reader = TagReader::new(source);
    let tag = reader.load(&path, "decorator_set", *b"dctr").map_err(|error| format!("{path}: {error}"))?;
    let definition = preview_definition(read_definition(&tag), set, REACH_WHOLE_END);
    let decorators = set_blocks(set, &shown_types(set, frame), definition);
    let game = frame.preview.game.unwrap_or(GameId::HaloReach);
    let definitions = match source {
        TagSource::LooseFolder { definitions_root, .. } => definitions_root.clone(),
        _ => crate::core::bundled::locate_definitions_root(),
    };
    let mut provider = crate::app::model_preview::next::level::provider::SourceProvider::new(source.clone(), game, &definitions);
    let sampler = SamplerState { filter: Filter::Bilinear, ..SamplerState::wrap() };
    let mut texture = |path: &str| Some(BitmapSource { source: source.clone(), path: path.to_owned(), image: 0, kind: InterfaceTextureKind::D2 }.texture(sampler));
    // Each level's distance measured through the preview's lens, as the GL
    // preview's decorators measured it (`H4DecoratorWind::lens`).
    let lens = (crate::app::model_preview::common::camera::PERSPECTIVE_FOV_Y * 0.5).tan();
    let wind = Arc::new(H4DecoratorWind::read_gen3(&mut provider, "", WindRule::Reach, &mut texture).with_lens(lens));
    let clock = Arc::new(DecoratorClock::new(Some(Arc::clone(&wind)), set.layout.sway));
    let mut shaders = ReachShaders::new(source);
    let mut scene = Scene::default();
    let built = reach_decorators_layer(&mut scene, &decorators, &mut provider, source, &mut shaders, SUN, Gen3ScreenSettings::default().stops(), &wind, super::decorators::DECORATOR_THROTTLE);
    for entry in &mut scene.materials {
        let inner = Arc::clone(&entry.passes);
        entry.passes = Arc::new(ClockedDecorator { inner, clock: Arc::clone(&clock) });
    }
    Ok(ReachDecoratorSetDraw { scene, built, clock, visible: Mutex::new(VisibleSet::default()), composite: reach_composite_stage(&ReachCompositeSettings::default()) })
}

/// The decorator set's frame: clear, the stipple pattern, the decorators
/// onto the accumulation, Reach's composite over `background`.
pub fn reach_decorator_set_frame(composite: ShaderId, background: [f32; 3]) -> FrameDesc {
    let [r, g, b] = background.map(f64::from);
    let mut stages = vec![StageDesc {
        name: "reach decorator set clear",
        kind: StageKind::Clear,
        targets: TargetSet { color: vec![TargetRef::Hdr], depth: Some(TargetRef::Depth), inputs: Vec::new() },
        clear: Some(ClearValues { color: Some([0.0; 4]), depth: Some(DEPTH_CLEAR), stencil: Some(0) }),
        select: Select { tags: DrawableTags(0), pass: PassFilter::All },
        ..StageDesc::default()
    }];
    stages.extend(pattern_stages("reach decorator stipple"));
    stages.push(decorator_stage());
    stages.push(StageDesc {
        name: "composite",
        kind: StageKind::FullScreen(composite),
        targets: TargetSet { color: vec![TargetRef::Ldr], depth: None, inputs: vec![TargetRef::Hdr, TargetRef::Depth] },
        clear: Some(ClearValues { color: Some([r, g, b, 1.0]), depth: None, stencil: None }),
        select: Select { tags: DrawableTags::ALL, pass: PassFilter::All },
        entry: EntryName(""),
        state_override: Some(composite_state()),
        ..StageDesc::default()
    });
    FrameDesc { targets: Vec::new(), stages, shaders: pattern_shaders() }
}

impl ObjectDraw for ReachDecoratorSetDraw {
    fn name(&self) -> &'static str {
        "Reach decorators"
    }
    fn scene(&self) -> &Scene {
        &self.scene
    }
    fn visible(&self) -> VisibleSet {
        self.visible.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
    fn register(&self, cache: &mut ShaderCache) {
        for stage in &self.built.stages {
            cache.register(stage.clone());
        }
    }
    /// The frame's time for the wind, its view for each block's LOD and
    /// stipple, and the blocks in view.
    fn bake(&self, frame: &ModelGpuFrame, size: [u32; 2]) {
        self.clock.set_time(frame.time);
        let view = View::from_model_camera(&frame.camera, size);
        self.built.set_view(&view);
        *self.visible.lock().unwrap_or_else(PoisonError::into_inner) = cull(&self.scene, &view, None);
    }
    /// The decorators drawn from the level's depth form of the frame's
    /// camera (`direct_view`: their pass is patched for it).
    fn frame_desc(&self, frame: &ModelGpuFrame, size: [u32; 2]) -> FrameDesc {
        let mut desc = reach_decorator_set_frame(self.composite.id(), frame.background);
        for stage in desc.stages.iter_mut().filter(|stage| stage.name == "decorators") {
            draw_from_direct_view(stage, frame, size);
        }
        desc.shaders.push(self.composite.clone());
        desc
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn notes(&self) -> &[String] {
        &self.built.notes
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::decorators::{DecoratorMesh, DecoratorType, Layout};
    use blam_sim::decorators::decorator_bake_reach::unpack_uhend3n;

    fn two_types() -> DecoratorSet {
        let quad = DecoratorMesh {
            positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 1.0]],
            normals: vec![[0.0, -1.0, 0.0]; 4],
            texcoords: vec![[0.0, 0.0]; 4],
            strip: vec![0, 1, 2, 3],
            indices: vec![0, 1, 2, 2, 1, 3],
        };
        let placement = |type_index: usize, x: f32| Placement {
            type_index,
            position: [x, 2.0, 0.5],
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: 1.0,
            motion: 0.5,
            tint: [1.0; 3],
            ground_tint: 0.0,
        };
        DecoratorSet {
            types: vec![DecoratorType::default(), DecoratorType::default()],
            meshes: vec![quad.clone(), quad].into(),
            placements: vec![placement(0, 1.0), placement(1, 3.0), placement(1, 30.0)],
            layout: Layout { light: 1.0, ..Default::default() },
            ..Default::default()
        }
    }

    /// The patch's placements become the level layer's blocks: gridded by
    /// the cull block size (two cells here), each instance's UHenD3N
    /// position decoding back to its placement within its block's bounds
    /// and its mesh byte the type's `mesh`. The control: a hidden type is
    /// not packed, and the mesh byte without the remap would be the type.
    #[test]
    fn a_sets_placements_become_reachs_blocks() {
        let set = two_types();
        let definition = ReachDecoratorSetDefinition { type_meshes: vec![5, 7], cull_block_size: 10.0, ..ReachDecoratorSetDefinition::default() };
        let decorators = set_blocks(&set, &[true, true], definition.clone());
        let bsp = &decorators.bsps[0];
        let blocks = &bsp.clusters[0];
        assert_eq!(blocks.len(), 2, "{blocks:?}");
        assert_eq!(blocks.iter().map(|b| b.count).sum::<u16>(), 3);
        let buffer = &bsp.buffers[0];
        let mut found = Vec::new();
        for block in blocks {
            for k in 0..usize::from(block.count) {
                let at = block.byte_offset as usize + 16 * k;
                let unit = unpack_uhend3n(u32::from_le_bytes(buffer[at..at + 4].try_into().unwrap()));
                let x = block.bounds_min[0] + unit[0] * block.bounds_size[0];
                found.push((x, buffer[at + 7]));
            }
        }
        found.sort_by(|a, b| a.0.total_cmp(&b.0));
        let xs: Vec<f32> = found.iter().map(|f| f.0).collect();
        assert!(xs.iter().zip([1.0, 3.0, 30.0]).all(|(x, want)| (x - want).abs() < 0.05), "{xs:?}");
        assert_eq!(found.iter().map(|f| f.1).collect::<Vec<_>>(), [5, 7, 7], "the type's mesh, not the type (0, 1, 1)");
        let only = set_blocks(&set, &[true, false], definition);
        assert_eq!(only.bsps[0].clusters[0].iter().map(|b| b.count).sum::<u16>(), 1, "the control: type 1 hidden");
    }

    /// With the Distance card's fade off the set's one level draws whole far
    /// from the camera (the level's rule chooses it, fade 1); the control,
    /// the fade on with the tag's levels, culls it there.
    #[test]
    fn fade_off_draws_the_shown_level_whole() {
        use super::super::decorators::{reach_lod_choice, reach_lod_distance};
        let mut set = two_types();
        let tag_levels = ReachDecoratorSetDefinition {
            render_model: Some(TagRef { group: "render_model".into(), path: "base".into() }),
            lod_models: [Some(TagRef { group: "render_model".into(), path: "far".into() }), None, None],
            lods: [DecoratorLod { start: 4.0, end: 10.0, ..DecoratorLod::default() }, DecoratorLod { start: 10.0, end: 20.0, ..DecoratorLod::default() }, DecoratorLod::default(), DecoratorLod::default()],
            ..ReachDecoratorSetDefinition::default()
        };
        let x = reach_lod_distance(500.0, 1.0, 1.0, 3.0);
        let whole = preview_definition(tag_levels.clone(), &set, REACH_WHOLE_END);
        let levels: Vec<DecoratorLod> = whole.postprocessed_levels([true, false, false, false]).iter().map(|level| level.lod).collect();
        assert_eq!(levels.len(), 1);
        assert_eq!(reach_lod_choice(&levels, x), Some((0, 1.0, false)), "drawn whole far off");
        assert_eq!(super::super::stipple::fade_byte(1.0), 255, "a whole level's byte");
        assert_eq!(whole.lod_models, [None, None, None]);
        set.layout.fade = true;
        let game = preview_definition(tag_levels, &set, REACH_WHOLE_END);
        let levels: Vec<DecoratorLod> = game.postprocessed_levels([true, true, false, false]).iter().map(|level| level.lod).collect();
        assert_eq!(reach_lod_choice(&levels, x), None, "the control: the game's levels cull it");
    }

    /// The frame lays the stipple pattern before the decorators (whose
    /// cross-fade tests it) and composites the accumulation; the control:
    /// the decorators' stage tests a stencil only the pattern stages write.
    #[test]
    fn the_frame_lays_the_pattern_before_the_decorators() {
        let frame = reach_decorator_set_frame(ShaderId(9), [0.0; 3]);
        let names: Vec<&str> = frame.stages.iter().map(|stage| stage.name).collect();
        let pattern = names.iter().position(|n| *n == "reach decorator stipple").expect("the pattern");
        let decorators = names.iter().position(|n| *n == "decorators").expect("the decorators");
        assert!(pattern < decorators && decorators < names.len() - 1, "{names:?}");
        assert_eq!(*names.last().unwrap(), "composite");
        assert_eq!(frame.shaders.len(), 3, "the pattern's three shaders");
        let writes_stencil: Vec<&str> = frame.stages.iter().filter(|s| s.state_override.as_ref().is_some_and(|state| state.stencil.state().write_mask != 0)).map(|s| s.name).collect();
        assert!(writes_stencil.iter().all(|n| *n == "reach decorator stipple") && !writes_stencil.is_empty(), "{writes_stencil:?}");
    }

    /// The kit's arid grass (`BLAM_TEST_HREK`), loaded as the panel loads
    /// it, builds as its object draw: blocks placed, a material and mesh per
    /// block and level, its shader's stages; the object view routes it with
    /// Game Shaders on. The control: Game Shaders off draws plainly.
    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn a_kit_reach_set_builds_its_object_draw() {
        use crate::app::model_preview::frame::build_frame;
        use crate::app::model_preview::harness::kit::{kit_preview, kit_root, kit_source};
        use crate::app::model_preview::next::host::object_draws::build_object_draws;
        use crate::app::model_preview::state::ModelPreviewState;
        let (Some(root), Some(source)) = (kit_root(GameId::HaloReach), kit_source(GameId::HaloReach)) else { return };
        let mut data = kit_preview(&root, GameId::HaloReach, "levels\\shared\\decorators\\grass_arid\\grass_arid", "decorator_set", *b"dctr");
        data.set_textures(Vec::new(), true);
        let mut state = ModelPreviewState { game_shaders: true, ..ModelPreviewState::default() };
        // The panel picks each region's permutation on load; without it no batch shows.
        crate::app::model_preview::selection::reset_model_preview_selection(&mut state, &data, crate::app::model_preview::selection::default_variant_index(&data));
        let rect = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, eframe::egui::vec2(400.0, 300.0));
        let frame = build_frame(&data, &state, rect, 1.0, [0.1, 0.2, 0.3], &[]);
        let built = reach_decorator_set_draw(&source, &frame).expect("a decorator set").expect("it builds");
        eprintln!("{} blocks, {} instances, notes {:?}", built.built.blocks, built.built.instances, built.built.notes);
        assert!(built.built.blocks > 0 && !built.scene.instances.is_empty(), "{:?}", built.built.notes);
        assert_eq!(built.scene.materials.len(), built.scene.instances.len(), "a material per block and level");
        assert!(!built.built.stages.is_empty());
        let (draws, notes) = build_object_draws(Some(&source), &frame, &[]).expect("the draws build");
        assert_eq!(draws[0].name(), "Reach decorators", "{notes:?}");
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
