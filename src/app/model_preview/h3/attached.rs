//! What hangs on a Halo 3 or ODST object attached to another, or on the one
//! opened (`name` none; `h3::object` adds what is only its own).

use blam_sim::objects::cloth::ClothGame;
use crate::app::model_preview::gen3::attached::{
    cloth_alone, read_gen3_light_volumes, read_gen3_particles_and_strips, read_gen3_screen_effects,
};
use crate::app::model_preview::load::LoadCx;
use crate::app::model_preview::data::RenderModelPreview;
use blam_sim::models::render_model_markers::RenderModelPreviewMarker;
use blam_sim::objects::object_markers::MarkerFrame;
use std::sync::Arc;

/// What hangs on a Halo 3 or ODST object brought into the preview: its
/// lights, flares, light volumes, particle systems and the strips they carry,
/// strips, cloth, antennas and screen effects, at `markers` as `frame`
/// places them.
pub(in crate::app::model_preview) fn read_h3_attached_features<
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
    if cloth_alone(cx, preview, ClothGame::Halo3, [0.0; 3]) {
        return;
    }

    // Its own shield impact, by its own type and model (WP16-a-S3-03).
    let model = crate::app::editor::object_reference(object, "model")
        .and_then(|path| reader.load(&path, "model", *b"hlmt").ok());
    let settings = model
        .as_ref()
        .and_then(|model| model.root().read_tag_ref_path("shield impact parameter override"))
        .filter(|path| !path.is_empty())
        .and_then(|path| crate::app::model_preview::gen3::materials::read_shield_settings(reader, &path));
    preview
        .h3
        .object_shields
        .push(blam_sim::render_methods::render_method_types::Gen3ObjectShield::read(
            owner,
            object.header.group_tag.to_be_bytes(),
            model.as_ref().map(|model| model.root()),
            settings,
            blam_sim::render_methods::render_method_types::Gen3BoundSphere::read(object, frame),
        ));

    let lights = blam_sim::objects::object_lights_halo3::read_h3_lights(reader, object, owner, markers, frame);
    let flares =
        blam_sim::effects::lens_flares_gen3::read_h3_flares(reader, object, owner, markers, frame);
    read_gen3_light_volumes(cx, preview);
    preview.gen3.ripples.extend(blam_sim::effects::ripples::read_h3_ripples(reader, object, markers, frame));
    read_gen3_particles_and_strips(cx, preview);
    crate::app::model_preview::cloth::read_cloth(cx, preview, ClothGame::Halo3, [0.0; 3]);
    // `object_create_attachments` makes every object but a projectile its
    // own widgets (`widgets_new`, Ares `widgets.cpp` 280), and
    // `submit_object_attachments` draws them for every visible object, so an
    // attached object's antennas hang on it.
    if object.header.group_tag.to_be_bytes() != *b"proj" {
        preview.antennas.extend(blam_sim::objects::antennas::read_antennas(
            reader, object, markers, frame, name,
        ));
    }
    read_gen3_screen_effects(cx, preview);
    // The suck draws from every live screen effect's sum, an attachment's
    // too, with the globals' settings alone (`screen_effect_sample`, ODST
    // tag_test 0x14059A6D0).
    if preview.h3.motion_blur.is_none()
        && preview.gen3.screen_effects.iter().any(|effect| effect.sucks())
    {
        preview.h3.motion_blur = blam_sim::render::render_hud_camera_view_odst::read_h3_motion_blur(reader);
    }
    // VISR too, with the main object's class, which its load kept: the
    // settings belong to the object being looked through.
    if preview.h3.vision.is_none()
        && let Some(class) = preview.h3.vision_class
        && preview.gen3.screen_effects.iter().any(|effect| effect.turns_on_vision())
    {
        preview.h3.vision =
            blam_sim::render::render_hud_camera_view_odst::read_h3_vision_for_class(reader, class).map(Arc::new);
    }
    let lights: Vec<_> = cx.named(lights).collect();
    preview.gen3.flares.extend(cx.named(flares));
    preview
        .gen3
        .flares
        .extend(blam_sim::objects::object_lights_halo3::light_flares(&lights));
    preview.h3.lights.extend(lights);
}
