//! The viewport with its stats footer.

use blam_sim::models::models::LoadedRenderModel;
use crate::app::ui_kit::button_icons::{ButtonIcon, icon_button};
use crate::app::ui_kit::style::{
    foundation_input_edge, foundation_section_bar, subtle_dark, text_dark,
};
use blam_render::render_methods::render_method_submit::ResolvedMaterial;
use crate::app::model_preview::data::ModelPreviewData;
use crate::app::model_preview::state::ModelPreviewState;
use crate::app::model_preview::viewport::draw_model_viewport;
use blam_sim::models::models::{RenderModelLayer, RenderModelBatch, RenderModelMaterial};
use super::section::MODEL_PREVIEW_STATS_FOOTER_HEIGHT;
use eframe::egui;
use eframe::egui::{RichText, Sense, Stroke, Ui, Vec2};

pub(in crate::app::model_preview) fn draw_model_viewport_with_stats(
    ui: &mut Ui,
    data: &ModelPreviewData,
    state: &mut ModelPreviewState,
    desired_size: Vec2,
    reloading: bool,
) {
    // Hold the viewport until the textures land, rather than drawing the model
    // untextured and re-shading it a second later — a model that changes
    // appearance under the cursor reads as a glitch, not as progress. Game
    // Shaders turned on waits the same way for the textures it resolves.
    let waiting_for_textures = state.render_mode.uses_textures()
        && !data.model.materials.is_empty()
        && data.textures_for(state.game_shaders).is_none();
    // A reload (Game Shaders, a weapon) waits the same way, the page around
    // it drawn from the model as it was.
    if reloading || waiting_for_textures {
        let (rect, _) = ui.allocate_exact_size(desired_size, Sense::hover());
        ui.painter().rect_stroke(
            rect,
            0.0,
            Stroke::new(1.0_f32, foundation_input_edge()),
            egui::StrokeKind::Middle,
        );
        crate::app::shell::loading::paint_loading_rings(ui, rect);
    } else {
        let origin = ui.cursor().min;
        draw_model_viewport(ui, data, state, desired_size);
        if state.pose.on && !data.model.nodes.is_empty() {
            draw_pose_strip(ui, data, state, egui::Rect::from_min_size(origin, desired_size));
        }
    }
    let footer_width = ui.available_width().max(desired_size.x);
    let (footer_rect, _) = ui.allocate_exact_size(
        Vec2::new(footer_width, MODEL_PREVIEW_STATS_FOOTER_HEIGHT),
        Sense::hover(),
    );
    ui.painter()
        .rect_filled(footer_rect, eframe::egui::CornerRadius { sw: 5, se: 5, ..Default::default() }, foundation_section_bar());
    ui.painter().hline(
        footer_rect.x_range(),
        footer_rect.top(),
        Stroke::new(1.0_f32, crate::app::ui_kit::style::foundation_group_edge()),
    );
    // About, the stats, then what the load left out and why materials drew
    // untextured, all in the footer's one row so the card keeps its height.
    // Laid out as the Strings Editor's and the folder browser's footers are.
    let mut footer = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(footer_rect.shrink(6.0))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    footer.spacing_mut().item_spacing.x = 8.0;
    if icon_button(
        &mut footer,
        ButtonIcon::About,
        "About the Model Preview",
        true,
        text_dark(),
    )
    .clicked()
    {
        state.help_requested = true;
    }
    // While the LOD model stands in for the render model, its counts show.
    let swapped = data
        .model
        .lod_model
        .as_ref()
        .filter(|lod| lod.missing.is_none() && state.show_lod_model && state.show_render);
    let (vertices, triangles) = match swapped {
        Some(lod) => (lod.vertices, lod.triangles),
        None => {
            let id = egui::Id::unique(("model_render_counts", data.mesh_id));
            footer.ctx().data_mut(|memory| {
                *memory.get_temp_mut_or_insert_with(id, || render_counts(&data.model))
            })
        }
    };
    footer.label(model_counts(&footer, vertices, triangles));
    footer.spacing_mut().item_spacing.x = 12.0;
    // What the load left out, which would otherwise just be missing.
    if !data.notes.is_empty() {
        let summary = match data.notes.len() {
            1 => "1 part of this preview left out".to_owned(),
            count => format!("{count} parts of this preview left out"),
        };
        footer
            .label(RichText::new(summary).small().color(subtle_dark()))
            .on_hover_text(data.notes.join("\n"));
    }
    // Why a material drew untextured, which the resolve records and nothing
    // showed: the model just looked flat.
    if state.render_mode.uses_textures()
        && let Some(textures) = data.textures.as_deref()
        && let Some((summary, detail)) =
            texture_resolve_note(textures, &data.model.materials, &data.model.batches, state.game_shaders)
    {
        footer
            .label(RichText::new(summary).small().color(subtle_dark()))
            .on_hover_text(detail);
    }
    // What Game Shaders left out, which otherwise only reaches a console a
    // Windows release build does not have: the model just drew as with them
    // off.
    if state.game_shaders
        && let Some((summary, detail)) = game_shaders_note(
            renderer_notes(footer.ctx(), data.geometry_id),
            data.textures.as_deref().map_or(&[], Vec::as_slice),
            &data.model.materials,
        )
    {
        footer
            .label(
                RichText::new(summary)
                    .small()
                    .color(footer.visuals().warn_fg_color),
            )
            .on_hover_text(detail);
    }
}

/// What the renderer drawing the model of load `geometry_id` left out, and
/// its context: the object view's notes (`next::host::object_view`, "drawn
/// plainly" among them); `None` with no renderer installed.
fn renderer_notes(ctx: &egui::Context, geometry_id: u64) -> Option<(Vec<String>, String)> {
    if let Some(host) = crate::app::model_preview::next::host::state::host(ctx) {
        let view = crate::app::model_preview::next::host::object_view::model_view_notes(ctx, geometry_id);
        return wgpu_notes(view, host.failure.as_deref(), host.context());
    }
    None
}

/// What the footer says: why the renderer could not start, then what the
/// object view left out,
/// with the adapter as the context; `None` when there is neither.
fn wgpu_notes(view: Option<Vec<String>>, failure: Option<&str>, context: String) -> Option<(Vec<String>, String)> {
    let mut notes: Vec<String> = failure.map(|failure| format!("the renderer could not start: {failure}")).into_iter().collect();
    notes.extend(view.unwrap_or_default());
    (!notes.is_empty()).then_some((notes, context))
}

/// "N vertices · N triangles", the dot muted as the other footers' are.
/// The model's own vertices and triangles: its render geometry, without the
/// collision, physics or stand-in geometry drawn with it. The footer counts
/// once per load of the mesh (`mesh_id`), not every frame.
fn render_counts(preview: &LoadedRenderModel) -> (usize, usize) {
    let mut used = vec![false; preview.vertices.len()];
    let mut triangles = 0;
    for batch in preview.batches.iter().filter(|batch| batch.layer == RenderModelLayer::Render) {
        let start = (batch.index_start as usize).min(preview.indices.len());
        let end = start.saturating_add(batch.index_count as usize).min(preview.indices.len());
        triangles += (end - start) / 3;
        for &index in &preview.indices[start..end] {
            if let Some(slot) = used.get_mut(index as usize) {
                *slot = true;
            }
        }
    }
    (used.into_iter().filter(|used| *used).count(), triangles)
}

fn model_counts(ui: &Ui, vertices: usize, triangles: usize) -> egui::text::LayoutJob {
    let count = |count: usize, one: &str, many: &str| {
        format!("{count} {}", if count == 1 { one } else { many })
    };
    let mut counts = egui::text::LayoutJob::default();
    for (text, color) in [
        (count(vertices, "vertex", "vertices"), text_dark()),
        (" · ".to_owned(), subtle_dark()),
        (count(triangles, "triangle", "triangles"), text_dark()),
    ] {
        RichText::new(text).color(color).append_to(
            &mut counts,
            ui.style(),
            egui::FontSelection::Default,
            egui::Align::Center,
        );
    }
    counts
}

/// A line saying Game Shaders left something out, and why, for hover: what
/// the renderer noted while drawing (`renderer`, with the context it drew
/// in) and the materials whose own shader was not translated. `None` when
/// nothing was left out.
pub(in crate::app::model_preview) fn game_shaders_note(
    renderer: Option<(Vec<String>, String)>,
    textures: &[ResolvedMaterial],
    materials: &[RenderModelMaterial],
) -> Option<(String, String)> {
    let untranslated: Vec<String> = textures
        .iter()
        .enumerate()
        .filter_map(|(index, texture)| {
            let error = texture
                .game_shaders_error
                .as_ref()
                .or(texture.passes_dropped.as_ref())?;
            let name = materials
                .get(index)
                .map(|material| material.shader_path.as_str())
                .filter(|path| !path.is_empty())
                .unwrap_or("(no shader)");
            Some(format!("{name}: {error}"))
        })
        .collect();
    let (notes, context) = renderer.unwrap_or_default();
    if notes.is_empty() && untranslated.is_empty() {
        return None;
    }
    let mut detail = notes;
    if !untranslated.is_empty() {
        detail.push(format!(
            "{} of {} materials not translated, drawn as with Game Shaders off:",
            untranslated.len(),
            textures.len()
        ));
        detail.extend(untranslated);
    }
    if !context.is_empty() {
        detail.push(format!("Context: {context}"));
    }
    // A game frame not drawn at all (the object view's "drawn plainly") is
    // said as such: the model looks just as with Game Shaders off.
    let summary = if detail.iter().any(|note| note.contains("drawn plainly")) {
        "Game Shaders not drawn — hover for why"
    } else {
        "Game Shaders incomplete — hover for why"
    };
    Some((summary.to_owned(), detail.join("\n")))
}

/// A line saying which materials resolved badly, and the reasons, for hover.
/// `None` when every material resolved from its definition.
pub(in crate::app::model_preview) fn texture_resolve_note(
    textures: &[ResolvedMaterial],
    materials: &[RenderModelMaterial],
    batches: &[RenderModelBatch],
    game_shaders: bool,
) -> Option<(String, String)> {
    // A material only flat-coloured batches draw (a collision face set, a
    // portal) is never textured, so it is no material's failure.
    let drawn_flat = |index: usize| {
        let mut drawing = batches.iter().filter(|batch| usize::from(batch.material_index) == index);
        drawing.clone().next().is_some() && drawing.all(|batch| batch.flat_color.is_some())
    };
    let counted = textures.len() - (0..textures.len()).filter(|&index| drawn_flat(index)).count();
    let name = |index: usize| {
        materials
            .get(index)
            .map(|material| material.shader_path.as_str())
            .filter(|path| !path.is_empty())
            .unwrap_or("(no shader)")
            .to_owned()
    };
    let failed: Vec<String> = textures
        .iter()
        .enumerate()
        .filter(|(index, _)| !drawn_flat(*index))
        .filter_map(|(index, texture)| {
            let bare = texture
                .bare_without_passes
                .as_ref()
                .filter(|_| !game_shaders);
            let error = texture.error.as_ref().or(bare);
            error.map(|error| format!("{}: {error}", name(index)))
        })
        .collect();
    let partial: Vec<String> = textures
        .iter()
        .enumerate()
        .filter(|(_, texture)| texture.error.is_none() && texture.used_shader_parameters_only)
        .map(|(index, _)| name(index))
        .collect();
    if failed.is_empty() && partial.is_empty() {
        return None;
    }
    let mut summary = Vec::new();
    let mut detail = Vec::new();
    if !failed.is_empty() {
        summary.push(format!(
            "{} of {} materials untextured",
            failed.len(),
            counted
        ));
        detail.extend(failed);
    }
    if !partial.is_empty() {
        summary.push(format!(
            "{} read without their definition or template defaults",
            partial.len()
        ));
        detail.push(format!(
            "Read from the shader's own parameters, without the defaults its render \
             method definition or shader template supplies, such as detail-map \
             tiling:\n{}",
            partial.join("\n")
        ));
    }
    Some((
        format!("{} — hover for why", summary.join("; ")),
        detail.join("\n"),
    ))
}

/// Pose mode's tools, in a strip in the viewport's top-left corner while
/// posing, by the model they act on rather than in the crowded header.
/// Drawn after the viewport, so a click on a tool is the tool's, not the
/// viewport's; cut off at the viewport's edge in a very narrow card.
fn draw_pose_strip(ui: &mut Ui, data: &ModelPreviewData, state: &mut ModelPreviewState, viewport: egui::Rect) {
    let mut strip = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("pose_strip")
            .max_rect(viewport.shrink(8.0))
            .layout(egui::Layout::left_to_right(egui::Align::Min)),
    );
    strip.set_clip_rect(viewport.intersect(ui.clip_rect()));
    egui::Frame::NONE
        .fill(crate::app::ui_kit::style::foundation_group_bg())
        .stroke(Stroke::new(1.0_f32, crate::app::ui_kit::style::foundation_group_edge()))
        .corner_radius(5)
        .inner_margin(4)
        .show(&mut strip, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let most_chain = crate::app::model_preview::viewport::deepest_chain(&data.model.nodes);
                super::view_menu::draw_pose_tools(ui, state, !data.model.joint_limits.is_empty(), most_chain);
            });
        });
}

#[cfg(test)]
mod tests {
    use blam_sim::models::models::LoadedRenderModel;
    use blam_sim::models::models::{RenderModelLayer, RenderModelBatch, RenderModelVertex};

    /// The footer's notes carry the adapter as their context, and a
    /// renderer that could not start says so first; a clean view and a
    /// started renderer say
    /// nothing (the control), whatever the adapter.
    #[test]
    fn the_wgpu_footer_notes_carry_the_adapter() {
        use super::{game_shaders_note, wgpu_notes};
        let adapter = || "Apple M5 (Metal, IntegratedGpu)".to_owned();
        assert_eq!(wgpu_notes(None, None, adapter()), None, "nothing to say: the control");
        let left_out = wgpu_notes(Some(vec!["drawn plainly".to_owned()]), None, adapter());
        assert_eq!(left_out, Some((vec!["drawn plainly".to_owned()], adapter())));
        let (summary, detail) = game_shaders_note(left_out, &[], &[]).expect("a note");
        assert_eq!(summary, "Game Shaders not drawn — hover for why");
        assert!(detail.ends_with("Context: Apple M5 (Metal, IntegratedGpu)"), "{detail}");
        let failed = wgpu_notes(Some(vec!["a".to_owned()]), Some("no pipelines"), adapter()).expect("notes");
        assert_eq!(failed.0, ["the renderer could not start: no pipelines", "a"]);
    }

    /// The footer counts the render model alone: collision drawn with it
    /// adds nothing.
    #[test]
    fn the_footer_counts_the_render_geometry_alone() {
        let batch = |index_start, layer| RenderModelBatch {
            index_start,
            index_count: 3,
            layer,
            ..Default::default()
        };
        let preview = LoadedRenderModel {
            vertices: vec![RenderModelVertex::default(); 7],
            // A render triangle on 0-2, a collision one on 3-5, vertex 6 unused.
            indices: vec![0, 1, 2, 3, 4, 5],
            batches: vec![batch(0, RenderModelLayer::Render), batch(3, RenderModelLayer::Collision)],
            ..Default::default()
        };
        assert_eq!(super::render_counts(&preview), (3, 1));
    }
}
