//! An object's water ripple parts: the `render_water_ripple` (`rwrd`) parts
//! of its attached effects, at their markers.
//!
//! Halo 3's `event_generate_part` (halo3.dll 0x180154288, case `rwrd`; Ares
//! `effects.cpp:6428-6447`) makes nothing to draw: it tests a 0.01 sphere
//! 0.025 below the part's origin against the water volumes
//! (`water_physics_test_sphere`), takes the point straight up by the found
//! surface distance, and when a player's camera is within 40 units of it
//! (`active_user_close_to_point_not_deterministic`) adds an interaction
//! event with the part's ripple (`game_interation_event_add`). The parts are
//! made as any part is: once as their event enters its duration, and every
//! tick of it under `make every tick` (`event_generate_parts`). The level
//! view turns them into ripples (`next::games::halo3::ripples`).

use crate::app::model_preview::common::marker::MarkerFrame;
use crate::app::model_preview::common::view::PartFollow;
use crate::app::model_preview::data::RenderModelPreviewMarker;
use crate::app::model_preview::effects::{EffectTimes, for_each_attached_part, part_frame, read_part_placement};
use crate::app::model_preview::common::fields::has_flag;
use crate::app::model_preview::load::TagReader;
use std::sync::Arc;

/// `_effect_part_definition_make_every_tick_bit`, by its option's name.
const EVERY_TICK: &str = "make every tick";

/// One ripple part at one marker of the object its effect is attached to.
#[derive(Debug, Clone)]
pub(crate) struct Gen3RippleAt {
    pub(in crate::app::model_preview) node: usize,
    /// The part's origin in the object's space at rest.
    pub(in crate::app::model_preview) position: [f32; 3],
    pub(in crate::app::model_preview) follow: PartFollow,
    /// The attachment's `primary scale`, which decides whether it starts.
    pub(in crate::app::model_preview) scale_by: String,
    /// The `render_water_ripple` tag.
    pub(in crate::app::model_preview) path: String,
    /// `make every tick`: made each tick of its event's duration, not only
    /// as it enters it.
    pub(in crate::app::model_preview) every_tick: bool,
    pub(in crate::app::model_preview) times: Arc<EffectTimes>,
    pub(in crate::app::model_preview) event: usize,
}

impl Gen3RippleAt {
    /// Its origin in the object's space, at rest.
    pub(in crate::app::model_preview) fn origin(&self) -> [f32; 3] {
        self.follow.place(self.node, self.position, None)
    }

    pub(in crate::app::model_preview) fn scale_name(&self) -> &str {
        &self.scale_by
    }

    /// Whether the event makes it in the step `(from, to]` of the effect's
    /// clock: its event begins in it, or under `make every tick` the event
    /// is in its duration at `to`.
    pub(in crate::app::model_preview) fn made_within(&self, from: f32, to: f32) -> bool {
        if self.every_tick {
            return self.times.age(self.event, to).is_some();
        }
        self.times.begins_within(self.event, from, to).is_some()
    }
}

/// The ripple parts an object's attached effects run, one at each marker of
/// a location.
pub(in crate::app::model_preview) fn read_h3_ripples(
    reader: &TagReader,
    object: &blam_tags::TagFile,
    markers: &[RenderModelPreviewMarker],
    frame: impl Fn(&RenderModelPreviewMarker) -> (MarkerFrame, usize),
) -> Vec<Gen3RippleAt> {
    let mut ripples = Vec::new();
    let ripple_group = u32::from_be_bytes(*b"rwrd");
    for_each_attached_part(reader, object, |part| {
        if part.group != ripple_group {
            return;
        }
        let (offset, yaw, pitch) = read_part_placement(part.part);
        let every_tick = has_flag(part.part, "flags", EVERY_TICK);
        for marker in &part.effect.locations(markers, &part.marker, &frame) {
            let (place, node) = frame(marker);
            let (place, node, follow) = part.placed(place, node);
            let place = part_frame(&place, offset, yaw, pitch);
            ripples.push(Gen3RippleAt {
                node,
                position: place.position,
                follow,
                scale_by: part.effect.scale_by.clone(),
                path: part.path.clone(),
                every_tick,
                times: Arc::clone(&part.times),
                event: part.event,
            });
        }
    });
    ripples
}
