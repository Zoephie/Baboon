//! The attached-feature reads Halo 4 makes with Reach (cheap emitters,
//! antennas). What Halo 3, ODST and Reach share is the engine's
//! (`blam_sim::objects::object_attachments`).

use crate::app::model_preview::load::LoadCx;
use blam_sim::models::models::LoadedRenderModel;
use blam_sim::models::render_model_markers::RenderModelPreviewMarker;
use blam_sim::objects::object_markers::MarkerFrame;

/// An object's cheap particle emitters, by Reach's definitions, which
/// Halo 4 shares.
pub(in crate::app::model_preview) fn read_reach_cheap_emitters<
    F: Fn(&RenderModelPreviewMarker) -> (MarkerFrame, usize),
>(
    cx: &LoadCx<'_, F>,
    preview: &mut LoadedRenderModel,
) {
    let LoadCx { reader, object, owner, markers, frame, .. } = *cx;
    let cheap = crate::app::model_preview::particles::cheap::read_reach_cheap_emitters(
        reader, object, owner, markers, frame,
    );
    preview.gen3.cheap_emitters.extend(cx.named(cheap));
}

/// An object's antennas, by Reach's definitions, which Halo 4 shares
/// (`docs/h4-preview-research/objects.md` §3.10).
pub(in crate::app::model_preview) fn read_reach_antennas<
    F: Fn(&RenderModelPreviewMarker) -> (MarkerFrame, usize),
>(
    cx: &LoadCx<'_, F>,
    preview: &mut LoadedRenderModel,
) {
    let LoadCx { reader, object, markers, frame, name, .. } = *cx;
    preview
        .antennas
        .extend(crate::app::model_preview::reach::antennas::read_reach_antennas(
            reader, object, markers, frame, name,
        ));
}

