//! Halo 4's tracers: the engine's (`blam_sim::effects::tracers_halo4`), read
//! here through Baboon's `TagReader` with the renderer's resolve of each
//! tracer's material (`blam_render::gpu_particle::tracer_gpu_halo4`, which
//! also draws them).

use blam_sim::effects::tracers_halo4::H4TracerAt;
use blam_sim::models::render_model_markers::RenderModelPreviewMarker;
use blam_sim::objects::object_markers::MarkerFrame;

use crate::app::model_preview::load::TagReader;

#[cfg(test)]
mod tests;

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
    let resolve = blam_render::gpu_particle::tracer_gpu_halo4::h4_tracer_material(reader);
    blam_sim::effects::tracers_halo4::read_h4_tracers(reader, object, owner, markers, frame, &resolve)
}
