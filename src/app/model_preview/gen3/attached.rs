//! What the gen3 games' attached-feature readers share: the skeleton every
//! one opens with, the effect reads Halo 3, ODST and Reach make alike, and
//! the ones Halo 4 makes with them (light volumes) or with Reach (cheap
//! emitters, antennas). What only one game reads, and the order each reads
//! in, stays in that game's own `attached` reader.

use blam_sim::objects::cloth::ClothGame;
use crate::app::model_preview::load::LoadCx;
use crate::app::model_preview::data::RenderModelPreview;
use blam_sim::models::render_model_markers::RenderModelPreviewMarker;
use blam_sim::objects::object_attachments::named;
use blam_sim::objects::object_markers::MarkerFrame;
use std::sync::Arc;

/// Without Game Shaders an object brings its cloth alone
/// (`TagReader::game_shaders`): reads it, as `game` hangs it about `center`,
/// and says so, for the reader to stop there.
pub(in crate::app::model_preview) fn cloth_alone<
    F: Fn(&RenderModelPreviewMarker) -> (MarkerFrame, usize),
>(
    cx: &LoadCx<'_, F>,
    preview: &mut RenderModelPreview,
    game: ClothGame,
    center: [f32; 3],
) -> bool {
    if cx.reader.game_shaders() {
        return false;
    }
    crate::app::model_preview::cloth::read_cloth(cx, preview, game, center);
    true
}

/// An object's particle systems, renamed after it when it is attached, then
/// its own strips, then the strips its particles carry, as Halo 3, ODST and
/// Reach add them. The game keeps no list order between the two kinds -- the
/// transparency renderer sorts contrails by layer and depth (Ares
/// `render_transparents.cpp` 582-680), and `gen3::sprites` sorts them by
/// layered distance, stably -- so the order here only settles exact ties, and
/// it is creation order: an object's own contrails are made with its
/// attachments, a carried one only once a particle has spawned (WP16b-06).
pub(in crate::app::model_preview) fn read_gen3_particles_and_strips<
    F: Fn(&RenderModelPreviewMarker) -> (MarkerFrame, usize),
>(
    cx: &LoadCx<'_, F>,
    preview: &mut RenderModelPreview,
) {
    let LoadCx {
        reader,
        object,
        owner,
        markers,
        frame,
        name,
    } = *cx;
    let particles = blam_sim::effects::particles::read_particles(reader, object, owner, markers, frame);
    let particles: Vec<_> = named(particles, name).map(Arc::new).collect();
    let carried = blam_sim::effects::particles::carried_strips(&particles);
    preview.particles.extend(particles);
    let strips = blam_sim::effects::strips::read_h3_strips(reader, object, owner, markers, frame);
    preview
        .gen3
        .strips
        .extend(named(strips, name).map(Arc::new));
    preview.gen3.strips.extend(carried);
}

/// An object's light volumes, read alike by Halo 3, ODST, Reach and Halo 4.
pub(in crate::app::model_preview) fn read_gen3_light_volumes<
    F: Fn(&RenderModelPreviewMarker) -> (MarkerFrame, usize),
>(
    cx: &LoadCx<'_, F>,
    preview: &mut RenderModelPreview,
) {
    let LoadCx { reader, object, owner, markers, frame, .. } = *cx;
    let volumes =
        super::effects::light_volumes::read_h3_light_volumes(reader, object, owner, markers, frame);
    preview.gen3.light_volumes.extend(cx.named(volumes));
}

/// An object's cheap particle emitters, by Reach's definitions, which
/// Halo 4 shares.
pub(in crate::app::model_preview) fn read_reach_cheap_emitters<
    F: Fn(&RenderModelPreviewMarker) -> (MarkerFrame, usize),
>(
    cx: &LoadCx<'_, F>,
    preview: &mut RenderModelPreview,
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
    preview: &mut RenderModelPreview,
) {
    let LoadCx { reader, object, markers, frame, name, .. } = *cx;
    preview
        .antennas
        .extend(crate::app::model_preview::reach::antennas::read_reach_antennas(
            reader, object, markers, frame, name,
        ));
}

/// An attached object's screen effects, and the materials their shaders
/// draw with.
pub(in crate::app::model_preview) fn read_gen3_screen_effects<
    F: Fn(&RenderModelPreviewMarker) -> (MarkerFrame, usize),
>(
    cx: &LoadCx<'_, F>,
    preview: &mut RenderModelPreview,
) {
    let LoadCx {
        reader,
        object,
        owner,
        markers,
        frame,
        ..
    } = *cx;
    let screens =
        blam_sim::effects::screen_effect::read_h3_screen_effects(reader, object, owner, markers, frame);
    preview.gen3.screen_effects.extend(screens);
    super::effects::screen_materials::add_screen_shader_materials(preview);
}
