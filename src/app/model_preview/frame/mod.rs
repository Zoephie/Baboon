//! What one paint of a preview draws: the frame snapshot the panel builds
//! from its state, the visibility it derives and the function values.

use blam_sim::models::models::LoadedRenderModel;
use blam_sim::render::render_layers_dx9::Dx9Layer;
use blam_sim::objects::object_functions::change_colors_for;
use crate::app::model_preview::{
    materials::ResolvedMaterial, common::camera::ModelGpuCamera, viewport::camera::PreviewCamera,
    data::{ModelPreviewData},
    state::{ModelPreviewState, ModelRenderMode}, animation::animation_skinning_rows, ce};
use blam_sim::models::models::RenderModelLayer;
use eframe::egui;
use eframe::egui::Ui;
use std::sync::Arc;

mod visibility;
pub(in crate::app::model_preview) use visibility::*;
#[allow(unused_imports)]
use blam_sim::models::render_model_markers::marker_active;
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
        render_mode: state.render_mode,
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
        h2: Default::default(),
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
    super::h2::frame::prepare(frame);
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

#[derive(Clone)]
pub(in crate::app::model_preview) struct ModelGpuFrame {
    pub(in crate::app::model_preview) preview: Arc<LoadedRenderModel>,
    /// See `ModelPreviewData::passes`.
    pub(in crate::app::model_preview) passes: Arc<super::passes::ObjectPasses>,
    pub(in crate::app::model_preview) geometry_id: u64,
    /// See `ModelPreviewData::mesh_id`.
    pub(in crate::app::model_preview) mesh_id: u64,
    /// What `textures` belongs to; see `ModelPreviewData::textures_id`.
    pub(in crate::app::model_preview) textures_id: u64,
    pub(in crate::app::model_preview) visible_batches: Vec<usize>,
    /// The visible collision and physics batches, left out of
    /// `visible_batches`: they draw see-through with solid edges, over the
    /// model, whatever the render mode.
    pub(in crate::app::model_preview) overlay_batches: Vec<usize>,
    /// `visible_batches` with the parts only a shield draws.
    pub(in crate::app::model_preview) shield_batches: Vec<usize>,
    /// The parts the Material Editor's hovered material covers, which draw
    /// lit over the finished picture.
    pub(in crate::app::model_preview) highlight: Vec<usize>,
    pub(in crate::app::model_preview) camera: ModelGpuCamera,
    pub(in crate::app::model_preview) render_mode: ModelRenderMode,
    pub(in crate::app::model_preview) show_backfaces: bool,
    /// What the frame clears to.
    pub(in crate::app::model_preview) background: [f32; 3],
    /// Draw the world-unit ground grid on the z = 0 plane.
    pub(in crate::app::model_preview) show_grid: bool,
    /// `None` until the worker has resolved them, or when shading is off.
    pub(in crate::app::model_preview) textures: Option<Arc<Vec<ResolvedMaterial>>>,
    /// Skinning matrices for this frame — three vec4 rows per bone, in
    /// `LoadedRenderModel::nodes` order. `None` draws the bind pose.
    pub(in crate::app::model_preview) bones: Option<Arc<Vec<[f32; 4]>>>,
    /// The selected variant's change colors, for the game's passes.
    pub(in crate::app::model_preview) change_colors: [[f32; 3]; 4],
    /// Halo CE's: each object's state, point lights and the panel's plays.
    pub(in crate::app::model_preview) ce: blam_sim::objects::objects_halo1::CeFrame,
    /// Whether those change by themselves.
    pub(in crate::app::model_preview) object_moves: bool,
    /// What the game's shaders can read of the object's functions.
    pub(in crate::app::model_preview) function_values: Option<blam_sim::objects::object_functions::FunctionValues>,
    /// What a held weapon's own functions read, by owner.
    pub(in crate::app::model_preview) attached_values: Vec<(u8, blam_sim::objects::object_functions::FunctionValues)>,
    /// Each attached Halo 2 or Halo 3 object's own change colors, by owner.
    pub(in crate::app::model_preview) attached_colors: Vec<(u8, [[f32; 3]; 4])>,
    /// Which of each feature show under the chosen regions.
    pub(in crate::app::model_preview) shown: blam_sim::models::model_features::FeatureShown,
    /// Draw materials through the game's own passes.
    pub(in crate::app::model_preview) game_shaders: bool,
    pub(in crate::app::model_preview) default_lights: bool,
    pub(in crate::app::model_preview) active_camo: bool,
    pub(in crate::app::model_preview) bloom: bool,
    pub(in crate::app::model_preview) self_shadow: bool,
    pub(in crate::app::model_preview) prt: bool,
    /// ODST's VISR toggle (`ModelPreviewState::visr`).
    pub(in crate::app::model_preview) visr: bool,
    pub(in crate::app::model_preview) light_follows_camera: bool,
    /// Seconds, for what the game's shaders animate.
    pub(in crate::app::model_preview) time: f32,
    /// Halo 2's: a PRT model's constants.
    pub(in crate::app::model_preview) h2: super::h2::frame::H2Frame,
}

/// Wrapped to keep a frame time precise in the `f32` the shaders take.
const TIME_WRAP: f64 = 3600.0;

/// The time the preview's simulations and functions run by.
pub(in crate::app::model_preview) fn preview_clock(ui: &Ui) -> f32 {
    ui.input(|input| input.time % TIME_WRAP) as f32
}

impl ModelGpuFrame {
    /// Whether the picture culls the back faces of batch `batch`: not with
    /// Render Backfaces on, not for collision and physics (drawn both sides
    /// over the model), and not where the material's own passes draw both
    /// sides ([`ResolvedMaterial::draws_both_sides`]). Inspect picks by this,
    /// so the back of a two-sided face names that face.
    pub(in crate::app::model_preview) fn batch_culls_back(&self, batch: usize) -> bool {
        if self.show_backfaces {
            return false;
        }
        let Some(batch) = self.preview.batches.get(batch) else {
            return true;
        };
        if matches!(batch.layer, RenderModelLayer::Collision | RenderModelLayer::Physics) {
            return false;
        }
        let material = usize::from(batch.material_index);
        let group = self.preview.materials.get(material).map(|known| known.shader_group);
        let decorators_two_sided = self.preview.decorators.as_ref().is_some_and(|set| set.two_sided);
        !self
            .textures
            .as_ref()
            .and_then(|textures| textures.get(material))
            .is_some_and(|textures| textures.draws_both_sides(self.game_shaders, group, decorators_two_sided))
    }

    /// The outputs of the object that owns `material`.
    pub(in crate::app::model_preview) fn outputs_of(&self, material: usize) -> [f32; 4] {
        let object = self
            .preview
            .materials
            .get(material)
            .map_or(0, |material| material.object);
        self.ce.outputs_of(object).unwrap_or([0.0; 4])
    }

    /// The function values of the object that owns `material`.
    pub(in crate::app::model_preview) fn function_values_of(
        &self,
        material: usize,
    ) -> Option<&blam_sim::objects::object_functions::FunctionValues> {
        let object = self
            .preview
            .materials
            .get(material)
            .map_or(0, |material| material.object);
        self.function_values_of_object(object)
    }

    pub(in crate::app::model_preview) fn function_values_of_object(
        &self,
        object: u8,
    ) -> Option<&blam_sim::objects::object_functions::FunctionValues> {
        if object == 0 {
            return self.function_values.as_ref();
        }
        self.attached_values
            .iter()
            .find(|(owner, _)| *owner == object)
            .map(|(_, values)| values)
    }

    /// The change colors of the object that owns `material`.
    pub(in crate::app::model_preview) fn change_colors_of(&self, material: usize) -> [[f32; 3]; 4] {
        let object = self
            .preview
            .materials
            .get(material)
            .map_or(0, |material| material.object);
        self.change_colors_of_object(object)
    }

    /// The opened object's change colors by the selected variant; each
    /// attached object has its own, as `object_set_initial_change_colors`
    /// gives every object.
    pub(in crate::app::model_preview) fn change_colors_of_object(
        &self,
        object: u8,
    ) -> [[f32; 3]; 4] {
        if object == 0 {
            return self.change_colors;
        }
        if let Some((_, colors)) = self
            .attached_colors
            .iter()
            .find(|(owner, _)| *owner == object)
        {
            return *colors;
        }
        self.ce.change_colors_of(object).unwrap_or([[1.0; 3]; 4])
    }

    /// Whether anything in the frame changes over time, so the view keeps
    /// redrawing: an effect or simulation that runs, or a pass that animates.
    pub(in crate::app::model_preview) fn moves(&self) -> bool {
        // VISR's ping sweeps out while it is on.
        if self.visr && self.preview.h3.vision.is_some() {
            return true;
        }
        // What draws, lights or simulates outside the passes runs whatever
        // the passes do.
        if self.object_moves && has_effects(&self.preview) {
            return true;
        }
        let Some(textures) = self.textures.as_ref() else {
            return false;
        };
        // Halo 3 has no layers to ask: what moves it is all in `object_moves`.
        if self.object_moves && textures.iter().any(|texture| texture.gen3.is_some()) {
            return true;
        }
        self.visible_batches.iter().any(|&index| {
            let Some(batch) = self.preview.batches.get(index) else {
                return false;
            };
            textures
                .get(batch.material_index as usize)
                .is_some_and(|material| {
                    Dx9Layer::ALL
                        .iter()
                        .filter(|layer| self.dx9_draws(**layer))
                        .flat_map(|layer| &material.dx9_layers[*layer as usize])
                        .any(|pass| {
                            // The kept answer first; the outputs only when it is no.
                            pass.moves()
                                || pass.moves_with(&self.outputs_of(batch.material_index as usize))
                                || (self.object_moves && pass.reads_outputs())
                        })
                })
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::app::model_preview::material_editor::MaterialKey;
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
        let overshield = crate::app::model_preview::gen3::shield_quantities::OVERSHIELD.to_owned();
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
        use crate::app::model_preview::dx9::passes::{Dx9Compare, Dx9Cull, Dx9Depth, Dx9DrawPass};
        use crate::app::model_preview::dx9::stage::Dx9VertexStage;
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
}
