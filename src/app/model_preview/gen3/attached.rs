//! What the gen3 games' attached-feature readers share: the skeleton every
//! one opens with, and the effect reads Halo 3, ODST and Reach make alike.

use crate::app::model_preview::cloth::ClothGame;
use crate::app::model_preview::load::LoadCx;
use crate::app::model_preview::data::{RenderModelPreview, RenderModelPreviewMarker};
use crate::app::model_preview::common::attached::named;
use crate::app::model_preview::common::marker::MarkerFrame;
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
    let particles = crate::app::model_preview::particles::read_particles(reader, object, owner, markers, frame);
    let particles: Vec<_> = named(particles, name).map(Arc::new).collect();
    let carried = crate::app::model_preview::particles::carried_strips(&particles);
    preview.particles.extend(particles);
    let strips = super::effects::strips::read_h3_strips(reader, object, owner, markers, frame);
    preview
        .gen3
        .strips
        .extend(named(strips, name).map(Arc::new));
    preview.gen3.strips.extend(carried);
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
        super::effects::screen::read_h3_screen_effects(reader, object, owner, markers, frame);
    preview.gen3.screen_effects.extend(screens);
    super::effects::screen::add_screen_shader_materials(preview);
}
