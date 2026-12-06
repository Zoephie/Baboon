//! What hangs on a Halo 3 or ODST object attached to another, or on the one
//! opened (`name` none; `h3::object` adds what is only its own).

use crate::app::model_preview::cloth::ClothGame;
use crate::app::model_preview::gen3::attached::{
    cloth_alone, read_gen3_particles_and_strips, read_gen3_screen_effects,
};
use crate::app::model_preview::load::LoadCx;
use crate::app::model_preview::data::{RenderModelPreview, RenderModelPreviewMarker};
use crate::app::model_preview::common::attached::named;
use crate::app::model_preview::common::marker::MarkerFrame;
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
        .push(crate::app::model_preview::gen3::shaders::Gen3ObjectShield::read(
            owner,
            object.header.group_tag.to_be_bytes(),
            model.as_ref().map(|model| model.root()),
            settings,
            crate::app::model_preview::gen3::shaders::Gen3BoundSphere::read(object, frame),
        ));

    let lights = crate::app::model_preview::h3::lights::read_h3_lights(reader, object, owner, markers, frame);
    let flares =
        crate::app::model_preview::gen3::effects::flares::read_h3_flares(reader, object, owner, markers, frame);
    let volumes = crate::app::model_preview::gen3::effects::light_volumes::read_h3_light_volumes(
        reader, object, owner, markers, frame,
    );
    preview.gen3.light_volumes.extend(named(volumes, name));
    read_gen3_particles_and_strips(cx, preview);
    crate::app::model_preview::cloth::read_cloth(cx, preview, ClothGame::Halo3, [0.0; 3]);
    // `object_create_attachments` makes every object but a projectile its
    // own widgets (`widgets_new`, Ares `widgets.cpp` 280), and
    // `submit_object_attachments` draws them for every visible object, so an
    // attached object's antennas hang on it.
    if object.header.group_tag.to_be_bytes() != *b"proj" {
        preview.antennas.extend(crate::app::model_preview::antennas::read_antennas(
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
        preview.h3.motion_blur = crate::app::model_preview::h3::vision::read_h3_motion_blur(reader);
    }
    // VISR too, with the main object's class, which its load kept: the
    // settings belong to the object being looked through.
    if preview.h3.vision.is_none()
        && let Some(class) = preview.h3.vision_class
        && preview.gen3.screen_effects.iter().any(|effect| effect.turns_on_vision())
    {
        preview.h3.vision =
            crate::app::model_preview::h3::vision::read_h3_vision_for_class(reader, class).map(Arc::new);
    }
    let lights: Vec<_> = named(lights, name).collect();
    preview.gen3.flares.extend(named(flares, name));
    preview
        .gen3
        .flares
        .extend(super::lights::light_flares(&lights));
    preview.h3.lights.extend(lights);
}
