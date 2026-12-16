//! Halo 4's tracers: the engine's (`blam_sim::effects::tracers_halo4`), read
//! here with the preview's resolve of each tracer's material, and drawn from
//! each profile's packed state (`draw`).

pub(in crate::app::model_preview) use blam_sim::effects::tracers_halo4::*;
use blam_sim::models::render_model_markers::RenderModelPreviewMarker;
use blam_sim::objects::object_markers::MarkerFrame;
use blam_sim::tag_files::extension::Extension;

use crate::app::model_preview::load::TagReader;

mod draw;
pub(in crate::app::model_preview) use draw::*;
#[cfg(test)]
mod tests;

/// The preview's resolve of a tracer's `actual material`, through the load's
/// effect material caches: what the engine's tracer reads
/// ([`blam_sim::objects::object_attachments_halo4::read_h4_attached_features`])
/// take as their host hook.
pub(in crate::app::model_preview) fn h4_tracer_material(
    reader: &blam_sim::tag_files::tag_loader::TagLoader,
) -> impl Fn(&blam_tags::material::Material) -> Result<Box<dyn Extension>, String> + '_ {
    move |material| {
        crate::app::model_preview::h4::materials::resolve_h4_effect_material(reader, material, "tracer")
            .map(|resolved| Box::new(resolved) as Box<dyn Extension>)
    }
}

/// The tracers of an object's attached effects
/// ([`blam_sim::effects::tracers_halo4::read_h4_tracers`]), each tracer's
/// material resolved through the load's effect material caches.
pub(in crate::app::model_preview) fn read_h4_tracers(
    reader: &TagReader,
    object: &blam_tags::TagFile,
    owner: u8,
    markers: &[RenderModelPreviewMarker],
    frame: impl Fn(&RenderModelPreviewMarker) -> (MarkerFrame, usize),
) -> Vec<H4TracerAt> {
    let resolve = h4_tracer_material(reader);
    blam_sim::effects::tracers_halo4::read_h4_tracers(reader, object, owner, markers, frame, &resolve)
}
