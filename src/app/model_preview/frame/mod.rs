//! What one paint of a preview draws: the frame snapshot the panel builds
//! from its state, the visibility it derives and the function values.

use blam_sim::models::models::LoadedRenderModel;
use blam_sim::objects::object_functions::change_colors_for;
use crate::app::model_preview::viewport::camera::PreviewCamera;
use crate::app::model_preview::data::ModelPreviewData;
use crate::app::model_preview::state::ModelPreviewState;
use crate::app::model_preview::animation::animation_skinning_rows;
use crate::app::model_preview::ce;
use blam_sim::models::models::RenderModelLayer;
use eframe::egui;
use eframe::egui::Ui;
use std::sync::Arc;

use blam_render::render::render::ModelGpuFrame;
use blam_render::render::render_halo2::H2Frame;

mod visibility;
pub(in crate::app::model_preview) use visibility::*;
mod functions;
pub(in crate::app::model_preview) use functions::*;

/// The frame `state` shows of `data` in `rect` at `time` over `background`,
/// with `forced` exports set over what the functions make. The app and the
/// headless harness both build their frames here.
pub(in crate::app::model_preview) fn build_frame(
    data: &ModelPreviewData,
    state: &ModelPreviewState,
    rect: egui::Rect,
    time: f32,
    background: [f32; 3],
    forced: &[(String, f32)],
) -> ModelGpuFrame {
    let camera = PreviewCamera::new(data, state, rect);
    let preview = Arc::clone(&data.model);
    let mut visible_batches = visible_batch_indices(&preview, state);
    // Collision and physics draw in a pass of their own, over the model.
    let overlay_batches = take_overlay_batches(&mut visible_batches, &preview);
    let shield_batches = visible_batches.clone();
    let highlight = highlighted_material_batches(data, state, &shield_batches);
    without_shield_parts(
        &mut visible_batches,
        &preview,
        data.textures.as_deref().map(Vec::as_slice),
    );
    let skinning_rows = animation_skinning_rows(data, state);
    // A play of the shield's effects runs its shield (`functions::shield`).
    let shielded = shield_inputs(data, state, time);
    let mut function_values = function_values_for(data, shielded.as_ref().unwrap_or(&state.function_inputs), time);
    // Made once and read twice: by the shaders, and for whether anything
    // runs on by itself.
    let attached = attached_values(data, time);
    let functions_move = object_functions_move(data, function_values.as_ref(), &attached);
    // What a function exports, which its inputs cannot reach: a scripted
    // value, say. Only the harness forces any.
    if let Some(values) = function_values.as_mut() {
        for (name, value) in forced {
            values.insert(name.clone(), *value);
        }
    }
    let mut frame = ModelGpuFrame {
        preview,
        passes: Arc::clone(&data.passes),
        geometry_id: data.geometry_id,
        mesh_id: data.mesh_id,
        textures_id: data.textures_id,
        visible_batches,
        overlay_batches,
        shield_batches,
        highlight,
        camera: camera.gpu_uniforms(),
        render_mode: state.render_mode.into(),
        background,
        show_backfaces: state.show_backfaces,
        show_grid: state.show_grid,
        textures: state
            .render_mode
            .uses_textures()
            .then(|| data.textures.clone())
            .flatten(),
        bones: skinning_rows.map(Arc::new),
        game_shaders: state.game_shaders,
        default_lights: state.default_lights,
        active_camo: state.active_camo,
        bloom: state.bloom,
        self_shadow: state.self_shadow,
        prt: state.prt,
        visr: state.visr,
        light_follows_camera: state.light_follows_camera,
        time,
        h2: H2Frame { variant: state.selected_variant, ..Default::default() },
        ce: Default::default(),
        object_moves: object_moves(data, functions_move, function_values.as_ref()),
        function_values,
        attached_values: attached,
        attached_colors: attached_colors(data),
        shown: blam_sim::models::model_features::FeatureShown::of(&data.model, &state.region_selections),
        change_colors: change_colors_for(
            &data.change_colors,
            state
                .selected_variant
                .and_then(|index| data.variants.get(index))
                .map_or("", |variant| variant.name.as_str()),
        ),
    };
    prepare_game_frames(&mut frame, data, state, time);
    frame
}

/// Each game's own part of a frame of `data`, as `state` shows it at
/// `time`, once the rest of the frame is set: Halo CE's object states and
/// event plays, Halo 2's PRT constants, then Halo CE's point lights.
fn prepare_game_frames(
    frame: &mut ModelGpuFrame,
    data: &ModelPreviewData,
    state: &ModelPreviewState,
    time: f32,
) {
    frame.ce = ce::frame::ce_frame_of(data, &state.ce, time);
    blam_render::render::render_halo2::prepare(frame);
    blam_render::render::render_halo1::prepare(frame);
}

/// The parts of `visible` the Material Editor's hovered material covers.
fn highlighted_material_batches(data: &ModelPreviewData, state: &ModelPreviewState, visible: &[usize]) -> Vec<usize> {
    let Some(hovered) = state.material_editor.as_ref().and_then(|editor| editor.hovered.as_ref()) else {
        return Vec::new();
    };
    let materials = super::material_editor::editor_materials_of(data);
    let Some(material) = materials.iter().find(|material| &material.key == hovered) else {
        return Vec::new();
    };
    super::material_editor::highlighted_batches(&data.model, material)
        .into_iter()
        .filter(|batch| visible.contains(batch))
        .collect()
}

/// Moves `visible`'s collision and physics batches out, and returns them.
fn take_overlay_batches(visible: &mut Vec<usize>, preview: &LoadedRenderModel) -> Vec<usize> {
    let is_overlay = |index: &usize| {
        preview.batches.get(*index).is_some_and(|batch| {
            matches!(batch.layer, RenderModelLayer::Collision | RenderModelLayer::Physics)
        })
    };
    let overlays = visible.iter().copied().filter(is_overlay).collect();
    visible.retain(|index| !is_overlay(index));
    overlays
}

/// Wrapped to keep a frame time precise in the `f32` the shaders take.
const TIME_WRAP: f64 = 3600.0;

/// The time the preview's simulations and functions run by.
pub(in crate::app::model_preview) fn preview_clock(ui: &Ui) -> f32 {
    ui.input(|input| input.time % TIME_WRAP) as f32
}

#[cfg(test)]
mod tests {
    use crate::app::model_preview::material_editor::MaterialKey;
    use blam_render::render_methods::render_method_submit::ResolvedMaterial;
    use blam_sim::render::render_layers_dx9::Dx9Layer;
    use super::*;

    fn frame_of(state: &ModelPreviewState) -> ModelGpuFrame {
        let Some(Ok(data)) = state.data.as_ref() else { unreachable!() };
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(64.0, 64.0));
        build_frame(data, state, rect, 0.0, [0.0; 3], &[])
    }

    /// A Halo 2 overshield shader draws only while `object_overshield_amount`
    /// is above 0, so the object offers it as an input, and a slider.
    #[test]
    fn a_halo_2_overshield_material_offers_its_amount() {
        let mut state = ModelPreviewState::loaded_with_shaders_for_test(
            "objects\\elite.render_model",
            &[(b"shad", "shaders\\overshield")],
        );
        let Some(Ok(data)) = state.data.as_mut() else { unreachable!() };
        let overshield = blam_sim::objects::damage_reach::OVERSHIELD.to_owned();
        assert!(!shader_input_names(data, 0).contains(&overshield));
        let mut preview = (*data.model).clone();
        preview.materials[0].h2.shield = Some(Dx9Layer::Overshield);
        data.model = Arc::new(preview);
        assert!(shader_input_names(data, 0).contains(&overshield));
    }

    /// A material whose game passes draw both sides (Halo CE's `two-sided`,
    /// a pass culling nothing) is not back-culled, so Inspect picks its back;
    /// a single-sided one is, and with Game Shaders off every material is.
    #[test]
    fn only_a_two_sided_materials_batches_keep_their_backs() {
        use blam_sim::render_methods::render_state_dx9::Dx9Compare;
        use blam_sim::render_methods::render_state_dx9::Dx9Cull;
        use blam_sim::render_methods::render_state_dx9::Dx9Depth;
        use blam_render::render_methods::render_method_submit_dx9::Dx9DrawPass;
        use blam_render::rasterizer::dx9::compile_vertex_shaders::vertex_stage::Dx9VertexStage;
        let state = ModelPreviewState::loaded_with_shaders_for_test(
            "objects\\leaves.render_model",
            &[(b"soso", "shaders\\leaf"), (b"soso", "shaders\\bark")],
        );
        let mut frame = frame_of(&state);
        let depth = Dx9Depth { compare: Some(Dx9Compare::LessOrEqual), write: true };
        let mut both = Dx9DrawPass::new(Dx9VertexStage::Default, String::new(), depth);
        both.cull = Dx9Cull::None;
        let mut leaf = ResolvedMaterial::default();
        leaf.dx9_layers[0].push(both);
        let mut bark = ResolvedMaterial::default();
        bark.dx9_layers[0].push(Dx9DrawPass::new(Dx9VertexStage::Default, String::new(), depth));
        frame.textures = Some(Arc::new(vec![leaf, bark]));
        frame.show_backfaces = false;
        frame.game_shaders = true;
        let batch_of = |material: u16| {
            frame.preview.batches.iter().position(|batch| batch.material_index == material).expect("a batch per material")
        };
        let (leaf_batch, bark_batch) = (batch_of(0), batch_of(1));
        assert!(!frame.batch_culls_back(leaf_batch), "a two-sided material's back was culled");
        assert!(frame.batch_culls_back(bark_batch), "a single-sided material's back was kept");
        frame.game_shaders = false;
        assert!(frame.batch_culls_back(leaf_batch), "the slots' own draw culls every material");
    }

    /// The names the sliders and shaders read are found once for a preview
    /// and its textures, and found again when either is replaced.
    #[test]
    fn shader_inputs_are_found_once_per_preview_and_textures() {
        let mut state = ModelPreviewState::loaded_with_shaders_for_test(
            "objects\\elite.render_model",
            &[(b"shad", "shaders\\overshield")],
        );
        let Some(Ok(data)) = state.data.as_mut() else { unreachable!() };
        let first = shader_input_names(data, 0);
        assert!(Arc::ptr_eq(&first, &shader_input_names(data, 0)), "found again for the same preview");
        assert!(data.set_textures(vec![ResolvedMaterial::default()], false));
        assert!(!Arc::ptr_eq(&first, &shader_input_names(data, 0)), "kept over new textures");
        let textured = shader_input_names(data, 0);
        data.model = Arc::new((*data.model).clone());
        assert!(!Arc::ptr_eq(&textured, &shader_input_names(data, 0)), "kept over a new preview");
    }

    /// The Material Editor's hovered material lights the parts it draws,
    /// shown ones only; with nothing hovered, nothing is lit.
    #[test]
    fn the_hovered_material_lights_its_shown_parts() {
        let mut state = ModelPreviewState::loaded_with_shaders_for_test(
            "objects\\smoke.render_model",
            &[(b"rmsh", "shaders\\body"), (b"rmsh", "shaders\\visor")],
        );
        state.material_editor = Some(Default::default());
        // As a load picks it.
        state.region_selections.insert(
            "body".to_owned(),
            blam_sim::models::render_model_markers::ModelRegionSelection { enabled: true, permutation: "base".to_owned() },
        );
        assert_eq!(frame_of(&state).visible_batches, [0, 1]);
        assert!(frame_of(&state).highlight.is_empty(), "nothing hovered");

        state.material_editor.as_mut().unwrap().hovered =
            Some(MaterialKey::new(u32::from_be_bytes(*b"rmsh"), "shaders\\visor"));
        assert_eq!(frame_of(&state).highlight, [1]);

        // Its region hidden, it has no part to light.
        state.region_selections.insert(
            "body".to_owned(),
            blam_sim::models::render_model_markers::ModelRegionSelection { enabled: false, permutation: "base".to_owned() },
        );
        assert!(frame_of(&state).highlight.is_empty(), "hidden parts stay dark");
    }

    /// A Halo 2 object's transparent parts sort where its render model puts
    /// them, carried by their nodes as the pose moves, their regions moved by
    /// the shown variant's `sort order`s, in their shader's sort layer. A
    /// change of variant builds the parts again.
    #[test]
    fn a_halo_2_objects_transparents_sort_by_node_and_variant() {
        use blam_render::rasterizer::dx9::compile_vertex_shaders::vertex_stage::Dx9VertexStage;
        use blam_render::render::views::object_view_halo2::h2_object_scene_with;
        use blam_render::render::views::render_object_view_draws::scene_key;
        use blam_render::render_methods::render_method_submit::SortLayer;
        use blam_render::render_methods::render_method_submit_dx9::Dx9DrawPass;
        use blam_sim::models::models::{BatchSortPosition, RenderModelVertex};
        use blam_sim::render_methods::render_state_dx9::Dx9Depth;

        const PIXEL: &str = "#version 330\nin vec4 v_color0;\nin vec4 v_tc0;\nin float v_fog;\nout vec4 out_color;\nuniform vec4 c1;\nuniform sampler2D s0;\nvec4 pixel_main() {\n    return texture(s0, v_tc0.xy) * v_color0 * c1;\n}\nvoid main() { out_color = pixel_main(); }\n";

        let mut state = ModelPreviewState::loaded_with_shaders_for_test(
            "objects\\pane.render_model",
            &[(b"shad", "shaders\\near"), (b"shad", "shaders\\far")],
        );
        state.region_selections.insert(
            "body".to_owned(),
            blam_sim::models::render_model_markers::ModelRegionSelection { enabled: true, permutation: "base".to_owned() },
        );
        state.selected_variant = Some(0);
        let Some(Ok(data)) = state.data.as_mut() else { unreachable!() };
        let mut preview = (*data.model).clone();
        preview.game = Some(blam_tags::game::GameId::Halo2);
        preview.vertices = vec![RenderModelVertex::default(); 3];
        preview.indices = vec![0, 1, 2, 0, 1, 2];
        for (index, batch) in preview.batches.iter_mut().enumerate() {
            batch.index_start = index as u32 * 3;
            batch.index_count = 3;
            batch.sort_position = Some(BatchSortPosition { point: [index as f32, 0.0, 0.0], node: index, farther: 0.0 });
        }
        preview.h2.region_sort_orders = vec![[("body".to_owned(), 0.25)].into()];
        data.model = Arc::new(preview);

        // The second part's node stands `along` x from where it rests.
        let bones = |along: f32| {
            let node = |x: f32| [[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
            Some(Arc::new([node(0.0), node(along)].concat()))
        };
        let mut frame = frame_of(&state);
        assert_eq!(frame.h2.variant, Some(0));
        let mut pane = ResolvedMaterial { h2_sort_layer: Some(1), ..Default::default() };
        pane.dx9_layers[Dx9Layer::Transparent as usize].push(Dx9DrawPass::new(Dx9VertexStage::Default, PIXEL.to_owned(), Dx9Depth::default()));
        frame.textures = Some(Arc::new(vec![pane.clone(), pane]));
        frame.game_shaders = true;
        frame.bones = bones(5.0);

        let built = h2_object_scene_with(&frame, None).unwrap();
        let sorts = |built: &blam_render::render::views::object_view_halo2::H2ObjectScene| -> Vec<([f32; 3], f32)> {
            let parts = built.scene.meshes[0].desc.parts.iter().enumerate();
            parts
                .map(|(part, desc)| {
                    let sort = desc.sort.unwrap();
                    (built.scene.moving[&0].pose_sort_point(part, sort.position, 0.0), sort.farther)
                })
                .collect()
        };
        assert_eq!(sorts(&built), [([0.0; 3], 0.25), ([6.0, 0.0, 0.0], 0.25)]);
        assert_eq!(built.scene.placed(0), Some(built.scene.instances[0].transform), "the object stays put");
        let material = built.scene.meshes[0].desc.parts[0].material.0 as usize;
        assert_eq!(built.scene.materials[material].passes.sort_layer(), SortLayer(1));

        let posed = ModelGpuFrame { bones: bones(2.0), ..frame.clone() };
        built.bake(&posed, [64, 64]);
        assert_eq!(sorts(&built)[1].0, [3.0, 0.0, 0.0], "the next pose, on the same parts");
        assert!(scene_key(&posed, false) == scene_key(&frame, false));

        let mut custom = frame.clone();
        custom.h2.variant = None;
        assert!(scene_key(&custom, false) != scene_key(&frame, false));
        let built = h2_object_scene_with(&custom, None).unwrap();
        assert_eq!(sorts(&built)[1], ([6.0, 0.0, 0.0], 0.0), "control: no variant moves no region");
    }
}
