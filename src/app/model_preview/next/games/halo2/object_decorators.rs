//! A Halo 2 `.decorator_set` opened on its own, on the wgpu object view:
//! the GL preview's decorator-set preview drawn as a level draws a set's
//! placements (`decorators::set_preview_drawables`, the per-set build the
//! level's octree walk runs).
//!
//! - **Placements**: the preview's records of the shown types, coloured
//!   and lit as the GL preview's bake colours and lights them (a placement's
//!   own tint white, its lightmap colour mid-grey at the Lighting card's
//!   level; a model's `c203` straight down), each model one draw with its
//!   own rows, the quads and decals one mesh.
//! - **Materials**: each permutation's shader through its class's
//!   classification of the kit's `decorator` vertex shader, translated
//!   (`H2TranslatedMaterial`), answering the object frame's layer entries.
//! - **The frame**: the object frame's (`h2_object_frame_with`) with the
//!   structure's lightmap layer (`h2 lightmap`, which the decorator passes
//!   answer, as a level draws them in the structure's layers), no PRT, no
//!   self shadow; the decorators are tagged as the object.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use super::decorators::{DecoratorDrawables, H2DecoratorRows, set_preview_drawables};
use super::object_frame::{H2FrameFeatures, H2FrameOptions, h2_object_frame_with};
use crate::app::model_preview::decorators::DecoratorSet;
use blam_render::render::render::ModelGpuFrame;
use crate::app::model_preview::load::TagReader;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderCache;
use crate::app::model_preview::next::games::halo3::object_decorators::{draw_from_direct_view, shown_types};
use crate::app::model_preview::next::host::object_view::ObjectDraw;
use blam_sim::math::bounds::Aabb;
use blam_render::render::render_instance::DrawableTags;
use blam_sim::visibility::visibility_collection::FadeRange;
use blam_render::render::render_instance::Instance;
use blam_render::render::render_instance::InstanceLighting;
use blam_render::render::render_mesh::MeshEntry;
use blam_render::render::render_mesh::MeshId;
use blam_render::render::render_instance::PickId;
use blam_render::render::render_scene::Scene;
use blam_render::render::render_visibility::VisibleSet;
use blam_render::render::FrameDesc;
use crate::core::source::TagSource;

/// The frame's options: the structure's lightmap layer, no PRT, no shadow.
pub const DECORATOR_SET_OPTIONS: H2FrameOptions = H2FrameOptions { default_lights: true, prt: false, self_shadow: false };

/// `frame`'s decorator set when it is Halo 2's.
pub(in crate::app::model_preview) fn halo2_set(frame: &ModelGpuFrame) -> Option<&Arc<DecoratorSet>> {
    frame.preview.decorators.as_ref().filter(|set| set.halo2.is_some())
}

/// What the per-set build made, as a scene: each mesh once, each instance
/// tagged as the object, the models' rows by scene instance.
pub(in crate::app::model_preview) fn drawables_scene(built: DecoratorDrawables, materials: Vec<blam_render::render_methods::render_method_submit::MaterialEntry>, rows: &H2DecoratorRows) -> Scene {
    let mut scene = Scene { materials, ..Scene::default() };
    let mut bounds: Option<Aabb> = None;
    for desc in built.meshes {
        bounds = Some(match bounds {
            Some(known) => Aabb { min: std::array::from_fn(|k| known.min[k].min(desc.bounds.min[k])), max: std::array::from_fn(|k| known.max[k].max(desc.bounds.max[k])) },
            None => desc.bounds,
        });
        scene.meshes.push(MeshEntry { desc });
    }
    let mut own = HashMap::new();
    for placed in built.instances {
        let at = scene.instances.len() as u32;
        scene.instances.push(Instance {
            mesh: MeshId(placed.mesh as u32),
            transform: placed.transform,
            lighting: InstanceLighting::None,
            cubemap: None,
            fade: FadeRange::default(),
            cluster: None,
            tags: DrawableTags::OBJECT,
            pick: PickId::object(0),
        });
        if let Some(placement_rows) = placed.rows {
            own.insert(at, placement_rows);
        }
    }
    let _ = rows.set(own);
    if let Some(bounds) = bounds {
        scene.bounds = bounds;
    }
    scene
}

/// A Halo 2 decorator set's object draw (module doc).
pub(in crate::app::model_preview) struct H2DecoratorSetDraw {
    pub scene: Scene,
    pub notes: Vec<String>,
    /// Placements read, drawn.
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    pub counts: (usize, usize),
}

/// `frame`'s set drawn as a level draws a set's placements, or why not;
/// `None` where `frame` is no Halo 2 decorator set.
pub(in crate::app::model_preview) fn h2_decorator_set_draw(source: Option<&TagSource>, frame: &ModelGpuFrame) -> Option<Result<H2DecoratorSetDraw, String>> {
    let set = halo2_set(frame)?;
    let Some(source) = source else { return Some(Err("no editing kit to read the decorator shaders from".to_owned())) };
    let halo2 = set.halo2.as_ref()?;
    let reader = TagReader::new(source);
    let rows: H2DecoratorRows = Arc::new(OnceLock::new());
    let mut materials = Vec::new();
    let mut notes = Vec::new();
    let built = set_preview_drawables(halo2, set.layout.light, set.layout.fade, &shown_types(set, frame), &reader, &mut materials, &rows, &mut notes);
    let counts = (built.placements, built.drawn);
    let scene = drawables_scene(built, materials, &rows);
    Some(Ok(H2DecoratorSetDraw { scene, notes, counts }))
}

impl ObjectDraw for H2DecoratorSetDraw {
    fn name(&self) -> &'static str {
        "Halo 2 decorators"
    }
    fn scene(&self) -> &Scene {
        &self.scene
    }
    /// Every placement, drawn whole (the GL preview holds the fade at 1).
    fn visible(&self) -> VisibleSet {
        VisibleSet { instances: (0..self.scene.instances.len() as u32).map(|i| (i, 1.0)).collect(), objects: Vec::new() }
    }
    fn register(&self, _cache: &mut ShaderCache) {}
    fn bake(&self, _frame: &ModelGpuFrame, _size: [u32; 2]) {}
    /// The decorators' stages drawn from the level's depth form of the
    /// frame's camera (`direct_view`: their bank takes the view's matrix as
    /// the level's).
    fn frame_desc(&self, frame: &ModelGpuFrame, size: [u32; 2]) -> FrameDesc {
        let mut desc = h2_object_frame_with(frame.background, DECORATOR_SET_OPTIONS, &H2FrameFeatures::default());
        for stage in desc.stages.iter_mut().filter(|stage| stage.select.tags == DrawableTags::OBJECT) {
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
    use crate::app::model_preview::next::games::halo2::decorators::DecoratorInstanceDesc;
    use blam_render::render::render_mesh::MeshDesc;

    /// The per-set build's meshes and instances become the scene: instances
    /// tagged as the object (the object frame's layer stages select
    /// `OBJECT`), the models' rows keyed by their scene instance. The
    /// control: a quad's instance has no rows.
    #[test]
    fn the_build_becomes_an_object_scene() {
        let mesh = MeshDesc { layout: super::super::decorators::decorator_layout(), vertices: Arc::from(Vec::new()), indices: Arc::from(Vec::new()), parts: Vec::new(), streams: Vec::new(), bounds: Aabb { min: [0.0; 3], max: [1.0; 3] } };
        let built = DecoratorDrawables {
            meshes: vec![mesh.clone(), mesh],
            instances: vec![
                DecoratorInstanceDesc { mesh: 1, transform: [0.0; 12], cluster: 0, cell: 0, rows: None },
                DecoratorInstanceDesc { mesh: 0, transform: [0.0; 12], cluster: 0, cell: 0, rows: Some([[1.0; 4], [2.0; 4]]) },
            ],
            ..DecoratorDrawables::default()
        };
        let rows: H2DecoratorRows = Arc::new(OnceLock::new());
        let scene = drawables_scene(built, Vec::new(), &rows);
        assert_eq!(scene.meshes.len(), 2);
        assert!(scene.instances.iter().all(|i| i.tags == DrawableTags::OBJECT));
        assert_eq!(scene.instances[1].mesh, MeshId(0));
        let rows = rows.get().expect("the rows are set");
        assert_eq!(rows.get(&1), Some(&[[1.0; 4], [2.0; 4]]));
        assert!(!rows.contains_key(&0), "the control: a quad has no rows");
    }

    /// The Distance card's fade off holds every permutation unfaded (`c53`
    /// at 1); the control, the fade on, keeps the permutation's rate.
    #[test]
    fn fade_off_holds_the_permutations_unfaded() {
        use crate::app::model_preview::next::games::halo2::decorators::{fade_row, faded};
        let mut set = crate::app::model_preview::decorators::Halo2Set::default();
        let mut class = crate::app::model_preview::decorators::Halo2Class::default();
        class.permutations.push(crate::app::model_preview::decorators::Halo2Permutation { fade: Some(0.375), ..Default::default() });
        set.classes.push(class);
        let off = faded(&set, false);
        assert_eq!(fade_row(off.classes[0].permutations[0].fade), [0.0, 1.0, 1.0, 1.0]);
        let on = faded(&set, true);
        assert_eq!(on.classes[0].permutations[0].fade, Some(0.375), "the control");
    }

    /// The frame draws the structure's lightmap layer, which the decorator
    /// passes answer (`H2LevelUse::Structure`); the control: the object's
    /// own frame without default lights draws the object lightmap instead.
    #[test]
    fn the_frame_draws_the_structures_lightmap_layer() {
        let entries = |options| -> Vec<&'static str> { h2_object_frame_with([0.0; 3], options, &H2FrameFeatures::default()).stages.iter().map(|s| s.entry.0).collect() };
        let ours = entries(DECORATOR_SET_OPTIONS);
        assert!(ours.contains(&"h2 lightmap"), "{ours:?}");
        let object = entries(H2FrameOptions { default_lights: false, ..DECORATOR_SET_OPTIONS });
        assert!(!object.contains(&"h2 lightmap") && object.contains(&"h2 object lightmap"), "the control: {object:?}");
    }

    /// With `BLAM_TEST_H2EK`: a kit decorator set, loaded as the panel loads
    /// it, builds parts and placements and routes to this draw with Game
    /// Shaders on. The control: Game Shaders off draws plainly.
    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn a_kit_halo2_set_builds_its_object_draw() {
        use crate::app::model_preview::frame::build_frame;
        use crate::app::model_preview::harness::kit::{kit_preview, kit_root, kit_source};
        use crate::app::model_preview::next::host::object_draws::build_object_draws;
        use crate::app::model_preview::state::ModelPreviewState;
        use crate::core::game::GameId;
        let (Some(root), Some(source)) = (kit_root(GameId::Halo2), kit_source(GameId::Halo2)) else { return };
        let Some(found) = walkdir::WalkDir::new(&root).into_iter().filter_map(Result::ok).find(|e| e.path().extension().is_some_and(|x| x == "decorator_set")) else {
            eprintln!("no Halo 2 decorator set in the kit");
            return;
        };
        let relative = found.path().strip_prefix(&root).unwrap().with_extension("").to_string_lossy().replace('/', "\\");
        let mut data = kit_preview(&root, GameId::Halo2, &relative, "decorator_set", *b"DECR");
        data.set_textures(Vec::new(), true);
        let mut state = ModelPreviewState { game_shaders: true, ..ModelPreviewState::default() };
        // The panel picks each region's permutation on load; without it no batch shows.
        crate::app::model_preview::selection::reset_model_preview_selection(&mut state, &data, crate::app::model_preview::selection::default_variant_index(&data));
        let rect = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, eframe::egui::vec2(400.0, 300.0));
        let frame = build_frame(&data, &state, rect, 1.0, [0.1, 0.2, 0.3], &[]);
        let built = h2_decorator_set_draw(Some(&source), &frame).expect("a decorator set").expect("it builds");
        eprintln!("{relative}: {:?} placements read and drawn, {} instances, notes {:?}", built.counts, built.scene.instances.len(), built.notes);
        assert!(built.counts.1 > 0 && !built.scene.instances.is_empty(), "{:?}", built.notes);
        assert!(built.scene.meshes.iter().any(|m| !m.desc.parts.is_empty()), "some pass translated: {:?}", built.notes);
        let (draws, notes) = build_object_draws(Some(&source), &frame, &[]).expect("the draws build");
        assert_eq!(draws[0].name(), "Halo 2 decorators", "{notes:?}");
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
