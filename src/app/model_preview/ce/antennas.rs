//! Halo CE's antennas: what `antenna_new` makes of a `widget`, and the
//! sprites `antenna_render_proper` draws along it.

use std::sync::Arc;

use blam_tags::TagFile;

use crate::app::model_preview::load::TagReader;
use crate::app::model_preview::antennas::{ANTENNA_TRIM, AntennaSprite, aimed, antenna_sprite, vertex_rest_offset};
use crate::app::model_preview::common::fields::{elements, object_block};
use crate::app::model_preview::common::image::Image;
use crate::app::model_preview::common::math::{cross, dot, nonzero_unit};
use crate::app::model_preview::common::sprites::AntennaQuad;
use crate::app::model_preview::common::view::{ViewFrame, posed_on};
use crate::app::model_preview::materials::decode_image;
use super::markers::CeObjectMarkers;
use crate::app::model_preview::common::fields::argb;
use crate::core::shader_translate::SamplerKind;

/// One segment of an antenna: a bitmap sprite stretched along it.
#[derive(Debug, Clone)]
pub(crate) struct CeAntennaSegment {
    /// The vertex's rest offset from its `angles` and `length`, in its
    /// link's frame: what tool's postprocess fills the vertex's runtime
    /// offset (+116) with, and `antenna_new`/`antenna_update` chain.
    offset: [f32; 3],
    color: [f32; 4],
    /// Left, right, top and bottom of the sprite, across the bitmap.
    rect: [f32; 4],
    /// The sprite's registration point.
    registration: [f32; 2],
    /// World units per width of the bitmap: what `antenna_new` works out so
    /// the sprite runs the length of the segment.
    scale: f32,
    /// Which of the antenna's `images` its sprite is cut from.
    image: usize,
}

/// A `widget` that hangs a line of sprites from a marker.
#[derive(Debug, Clone)]
pub(crate) struct CeAntenna {
    node: usize,
    position: [f32; 3],
    forward: [f32; 3],
    segments: Vec<CeAntennaSegment>,
    /// `antenna_render_proper`'s alpha for every sprite; see
    /// [`ANTENNA_FADE_PIXELS`].
    fade: f32,
    /// Each distinct image the vertices' sprites are cut from: HCEX's
    /// `antenna_render_proper` (0x8380D778) builds each vertex's sprite from
    /// its own sequence's first sprite's bitmap, grouped by bitmap.
    pub(crate) images: Vec<Arc<Image>>,
}

/// What `antenna_render_proper` measures an antenna's `falloff pixels` and
/// `cutoff pixels` against: a constant (`flt_A2AFDC` in MCC tag_test), not
/// the antenna's size on screen, so its fade,
/// `(100 - cutoff) / (falloff - cutoff)`, is the same at any distance.
const ANTENNA_FADE_PIXELS: f32 = 100.0;

impl CeAntenna {
    /// `antenna_render_proper`, for an antenna at rest: each vertex where
    /// `antenna_update`'s spring pulls it, without the point physics that
    /// sway it. HCEX `antenna_update` (0x8380D8F8) aims each vertex's rest
    /// offset off the link before it (the marker's forward for the first),
    /// swinging the offset's +Z onto that link, and `antenna_new`
    /// (0x8380D340) adds the offsets up; a vertex pitched 0 runs straight on.
    /// Each segment's quad with the index of the image it draws from.
    pub(crate) fn quads(
        &self,
        bones: Option<&[[f32; 4]]>,
        view: &ViewFrame,
    ) -> Vec<(usize, AntennaQuad)> {
        let (mut origin, forward) = posed_on(self.node, self.position, self.forward, bones);
        let length = dot(forward, forward).sqrt().max(0.0001);
        let mut forward = forward.map(|axis| axis / length);
        if self.fade <= 0.0 {
            return Vec::new();
        }
        let mut quads = Vec::with_capacity(self.segments.len());
        for segment in &self.segments {
            let link = aimed(segment.offset, forward);
            // The sprite runs along its link; a link of no length keeps the
            // way the last one went (its sprite has no length either).
            if let Some(along) = nonzero_unit(link) {
                forward = along;
            }
            let to_eye: [f32; 3] = std::array::from_fn(|axis| view.eye[axis] - origin[axis]);
            let across = cross(forward, to_eye);
            let width = dot(across, across).sqrt().max(0.0001);
            let across = across.map(|axis| axis / width);
            let [left, right, top, bottom] = segment.rect;
            let [x, y] = segment.registration;
            let corner = |u: f32, v: f32| {
                let along = (u - (x + left)) * segment.scale;
                let side = (y + top - v) * segment.scale;
                let place: [f32; 3] = std::array::from_fn(|axis| {
                    origin[axis] + forward[axis] * along + across[axis] * side
                });
                [place[0], place[1], place[2], u, v]
            };
            let [red, green, blue, alpha] = segment.color;
            quads.push((
                segment.image,
                AntennaQuad {
                    corners: [
                        corner(left, bottom),
                        corner(right, bottom),
                        corner(left, top),
                        corner(right, top),
                    ],
                    color: [red, green, blue, alpha * self.fade],
                },
            ));
            origin = std::array::from_fn(|axis| origin[axis] + link[axis]);
        }
        quads
    }
}

fn read_antenna(reader: &TagReader, path: &str, markers: &CeObjectMarkers) -> Option<CeAntenna> {
    let tag = reader.load(path, "antenna", *b"ant!").ok()?;
    let root = tag.root();
    let name = root
        .read_string("attachment marker name")
        .unwrap_or_default();
    // `antenna_update_attachment` reads the first slot, the origin when the
    // marker is not found.
    let at = markers.get(&name, 1).first();
    let (node, position, forward) = (at.node, at.position, at.forward());
    let bitmap_path = root
        .read_tag_ref_path("bitmaps")
        .filter(|path| !path.is_empty())?;
    let bitmap = reader.load(&bitmap_path, "bitmap", *b"bitm").ok()?;
    let mut indices: Vec<usize> = Vec::new();
    let mut images: Vec<Arc<Image>> = Vec::new();
    let mut segments = Vec::new();
    for vertex in elements(root, "vertices") {
        let sequence = vertex.read_int_any("sequence index").unwrap_or(0).max(0) as usize;
        // A vertex whose sprite won't read is left out, as Reach's path
        // does, rather than the whole antenna with it.
        let Some(AntennaSprite {
            rect,
            registration,
            index,
            covered,
            ..
        }) = antenna_sprite(&bitmap, sequence, ANTENNA_TRIM)
        else {
            continue;
        };
        // Each image decoded once; a vertex whose image won't decode is
        // left out with it.
        let image = match indices.iter().position(|known| *known == index) {
            Some(image) => image,
            None => {
                let Some(decoded) = decode_image(reader, &bitmap_path, SamplerKind::Texture2D, index)
                else {
                    continue;
                };
                indices.push(index);
                images.push(Arc::new(decoded));
                images.len() - 1
            }
        };
        let length = vertex.read_real("length").unwrap_or(0.0);
        segments.push(CeAntennaSegment {
            offset: vertex_rest_offset(vertex.read_euler2d("angles"), length),
            color: argb(vertex, "color"),
            rect,
            registration,
            scale: length / covered,
            image,
        });
    }
    if images.is_empty() {
        return None;
    }
    let real = |name: &str| root.read_real(name).unwrap_or(0.0);
    let (falloff, cutoff) = (real("falloff pixels"), real("cutoff pixels"));
    let fade = (ANTENNA_FADE_PIXELS - cutoff) / (falloff - cutoff);
    Some(CeAntenna {
        node,
        position,
        forward,
        segments,
        // The game's clamp, `>= 0 ? min(1) : 0`, which sends NaN to 0.
        fade: if fade >= 0.0 { fade.min(1.0) } else { 0.0 },
        images,
    })
}

/// The antennas among `object`'s widgets.
pub(in crate::app::model_preview) fn read_ce_antennas(
    reader: &TagReader,
    object: &TagFile,
    markers: &CeObjectMarkers,
) -> Vec<CeAntenna> {
    let Some(block) = object_block(object, "widgets") else {
        return Vec::new();
    };
    let antenna_group = u32::from_be_bytes(*b"ant!");
    elements(block, "widgets")
        .iter()
        .filter_map(|widget| widget.read_tag_ref_with_group("reference"))
        .filter(|(group, _)| *group == antenna_group)
        .filter_map(|(_, path)| read_antenna(reader, &path, markers))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::app::model_preview::ce::lights::tests::VIEW;

    #[test]
    fn an_antenna_runs_straight_out_of_its_marker_facing_the_viewer() {
        let segment = CeAntennaSegment {
            offset: [0.0, 0.0, 0.05],
            color: [1.0; 4],
            rect: [0.0, 1.0, 0.25, 0.75],
            registration: [0.0, 0.25],
            scale: 0.05,
            image: 0,
        };
        let antenna = CeAntenna {
            node: 0,
            position: [0.0, 0.0, 1.0],
            forward: [0.0, 0.0, 2.0],
            segments: vec![
                segment.clone(),
                CeAntennaSegment {
                    image: 1,
                    ..segment
                },
            ],
            fade: 1.0,
            images: vec![Arc::new(Image::Flat(
                crate::app::model_preview::materials::TextureImage {
                    rgba: std::sync::Arc::new(Vec::new().into()),
                    width: 0,
                    height: 0,
                    repeat_x: true,
                    repeat_y: true,
                    scale: [1.0; 2],
                },
            ))],
        };
        let drawn = antenna.quads(None, &VIEW);
        // Each segment draws from its own sprite's image.
        assert_eq!(drawn.iter().map(|(image, _)| *image).collect::<Vec<_>>(), [0, 1]);
        let quads: Vec<AntennaQuad> = drawn.into_iter().map(|(_, quad)| quad).collect();
        assert_eq!(quads.len(), 2);
        let [first, _, _, last] = quads[0].corners;
        assert!((first[2] - 1.0).abs() < 1e-6);
        assert!((last[2] - 1.05).abs() < 1e-6);
        // The second starts where the first ends.
        assert!((quads[1].corners[0][2] - 1.05).abs() < 1e-6);
        // Facing the viewer down y, its width lies along x.
        assert!(first[1].abs() < 1e-6);
        assert!((first[0] - last[0]).abs() > 0.02);
    }

    /// A pitched vertex bends the antenna: its rest offset, from `angles`
    /// and `length` as tool's postprocess fills it, swings off the link
    /// before it. Pitched a quarter turn at yaw 0 off a marker facing up,
    /// the first link runs along +x; the second, pitched 0, runs straight
    /// on from it, along +x too, not back up the marker.
    #[test]
    fn a_pitched_antenna_vertex_bends_its_link_off_the_last() {
        let quarter = blam_tags::math::RealEulerAngles2d {
            yaw: 0.0,
            pitch: std::f32::consts::FRAC_PI_2,
        };
        let straight = blam_tags::math::RealEulerAngles2d { yaw: 0.0, pitch: 0.0 };
        let segment = |angles| CeAntennaSegment {
            offset: vertex_rest_offset(angles, 0.05),
            color: [1.0; 4],
            rect: [0.0, 1.0, 0.25, 0.75],
            registration: [0.0, 0.25],
            scale: 0.05,
            image: 0,
        };
        let antenna = CeAntenna {
            node: 0,
            position: [0.0, 0.0, 1.0],
            forward: [0.0, 0.0, 1.0],
            segments: vec![segment(quarter), segment(straight)],
            fade: 1.0,
            images: Vec::new(),
        };
        let quads: Vec<AntennaQuad> = antenna
            .quads(None, &VIEW)
            .into_iter()
            .map(|(_, quad)| quad)
            .collect();
        assert_eq!(quads.len(), 2);
        let start = |quad: &AntennaQuad| quad.corners[0];
        let end = |quad: &AntennaQuad| quad.corners[3];
        // The first runs from the marker out along +x, about its height.
        assert!((start(&quads[0])[0]).abs() < 1e-6);
        assert!((end(&quads[0])[0] - 0.05).abs() < 1e-5, "{:?}", end(&quads[0]));
        // Square to the eye's ray, the sprite's width tilts it a little in z,
        // but nowhere near the 0.05 a link up the marker would climb.
        assert!((end(&quads[0])[2] - 1.0).abs() < 0.02);
        // The second starts where the first's link ends and keeps on along +x.
        assert!((start(&quads[1])[0] - 0.05).abs() < 1e-5, "{:?}", start(&quads[1]));
        assert!((end(&quads[1])[0] - 0.1).abs() < 1e-5, "{:?}", end(&quads[1]));
        assert!((end(&quads[1])[2] - 1.0).abs() < 0.02);
    }
}
