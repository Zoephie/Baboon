//! A Halo 4 tracer on an object, and reading the tracers an object carries.

#[allow(unused_imports)]
use blam_sim::effects::tracer_properties_halo4::TracerPropertyExt;
use blam_sim::models::render_model_markers::RenderModelPreviewMarker;
use crate::app::model_preview::load::TagReader;
use super::definition::{H4TracerDefinition, TracerLod, TracerPath, read_tracer};
use super::{
    EffectTimes, MarkerFrame, PartFollow, PlacementTurn, elements, for_each_attached_part, has_flag, part_frame,
    read_part_placement,
};
use blam_sim::math::random_math::indexed_seeds;
use std::sync::Arc;

/// A tracer at a marker of the object it is attached to.
#[derive(Debug, Clone)]
pub(crate) struct H4TracerAt {
    pub(crate) object: u8,
    pub(super) start: (usize, [f32; 3]),
    pub(super) path: TracerPath,
    pub(super) only_under: Option<(String, String)>,
    pub(super) scale_by: String,
    pub(super) secondary_by: String,
    /// `real_random_range(0, 1)` twice, the tracer's correlations.
    pub(super) seeds: [f32; 2],
    pub(super) times: Arc<EffectTimes>,
    pub(super) event: usize,
    pub(super) lod: TracerLod,
    pub(crate) definition: Arc<H4TracerDefinition>,
    /// How its location follows its node ([`PartFollow`]): `use parent
    /// position but world orientation` keeps a trailing tracer's forward
    /// still; one at a world vector was laid out on the world's axes.
    pub(super) follow: PartFollow,
}

impl H4TracerAt {
    /// Itself on an object placed with `turn`, if either end kept the
    /// world's axes when its effect was made ([`PartFollow::placed_by`]);
    /// none if both turn with their object.
    pub(crate) fn placed_by(&self, turn: &PlacementTurn) -> Option<Self> {
        let start = self.follow.placed_by(turn);
        let path = match self.path {
            TracerPath::PointToPoint { end: (node, end, follow) } => {
                let end = follow.placed_by(turn).map_or(end, |placed| placed.point(end));
                TracerPath::PointToPoint { end: (node, end, follow) }
            }
            TracerPath::Trailing { forward } => TracerPath::Trailing {
                forward: start.map_or(forward, |placed| placed.direction(forward)),
            },
        };
        if start.is_none() && path == self.path {
            return None;
        }
        let position = start.map_or(self.start.1, |placed| placed.point(self.start.1));
        Some(Self { start: (self.start.0, position), path, ..self.clone() })
    }
}

/// The tracers of an object's attached effects, one for each location (and,
/// point to point, each location pair). A part runs only when the system's
/// `point-to-point` agrees with its having a secondary location
/// (`UpdateLocations` X 0x8296EB50).
pub(in crate::app::model_preview) fn read_h4_tracers(
    reader: &TagReader,
    object: &blam_tags::TagFile,
    owner: u8,
    markers: &[RenderModelPreviewMarker],
    frame: impl Fn(&RenderModelPreviewMarker) -> (MarkerFrame, usize),
) -> Vec<H4TracerAt> {
    let mut tracers = Vec::new();
    let tracer_group = u32::from_be_bytes(*b"trac");
    for_each_attached_part(reader, object, |part| {
        if part.group != tracer_group {
            return;
        }
        let tag = match reader.load(&part.path, "tracer_system", *b"trac") {
            Ok(tag) => tag,
            Err(error) => {
                reader.note(format!("Halo 4 tracer system {} not read: {error}", part.path));
                return;
            }
        };
        let root = tag.root();
        let point_to_point = has_flag(root, "tracer system flags", "point-to-point");
        if point_to_point != part.secondary_marker.is_some() {
            // "… It won't render."
            return;
        }
        let lod = TracerLod::read(root);
        let definitions: Vec<Arc<H4TracerDefinition>> = elements(root, "tracers")
            .into_iter()
            .filter_map(|element| read_tracer(reader, element))
            .map(Arc::new)
            .collect();
        let (offset, yaw, pitch) = read_part_placement(part.part);
        let starts = part.effect.locations(markers, &part.marker, &frame);
        let ends = match &part.secondary_marker {
            Some(secondary) => part
                .effect
                .locations(markers, secondary, &frame)
                .into_iter()
                .map(Some)
                .collect(),
            None => vec![None; starts.len()],
        };
        // A location as `effect_get_part_to_world` (H4 X360 0x82977828)
        // places it: the part's offset and turn on the location, its axes
        // the world's where the part asks, on the location's node.
        let placed = |location: &RenderModelPreviewMarker, name: &str| {
            let (place, node) = frame(location);
            let (place, _, follow) = part.placed_on(place, node, name);
            (part_frame(&place, offset, yaw, pitch), node, follow)
        };
        for (start, end) in starts.iter().zip(ends) {
            let (place, node, follow, path) = match end {
                // `UpdateLocationsPointToPoint` (under 0x8296EB50) gives both
                // ends that same transform every update and reads the part's
                // `never attached to object` for neither, so both follow
                // their nodes.
                Some(end) => {
                    let (place, node, follow) = placed(start, &part.marker);
                    let secondary = part.secondary_marker.as_deref().unwrap_or_default();
                    let (far, far_node, far_follow) = placed(&end, secondary);
                    let path = TracerPath::PointToPoint {
                        end: (far_node, far.position, far_follow),
                    };
                    (place, node, follow, path)
                }
                None => {
                    let (place, node) = frame(start);
                    // Halo 4's markers carry no node bind (`own_marker_frame`),
                    // so a world-oriented tracer's follow is the flag alone.
                    let (place, node, follow) = part.placed(place, node);
                    let place = part_frame(&place, offset, yaw, pitch);
                    let path = TracerPath::Trailing {
                        forward: place.axes[0],
                    };
                    (place, node, follow, path)
                }
            };
            for definition in &definitions {
                tracers.push(H4TracerAt {
                    object: owner,
                    start: (node, place.position),
                    path,
                    only_under: start.only_under.clone(),
                    scale_by: part.effect.scale_by.clone(),
                    secondary_by: part.effect.secondary_by.clone(),
                    seeds: indexed_seeds(tracers.len()),
                    times: Arc::clone(&part.times),
                    event: part.event,
                    lod,
                    definition: Arc::clone(definition),
                    follow,
                });
            }
        }
    });
    tracers
}
