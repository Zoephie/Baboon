//! What a flare hands the sprite pass: where it tests its
//! occlusion from, and the quad it draws; and the gen3 games' corona turn.

use super::image::Image;
use super::math::{cross, dot};
use super::view::ViewFrame;
use super::fields::elements;
use super::named_function::tag_function_at;
use blam_tags::{TagFunction, TagStruct};
use std::sync::Arc;

/// The `function` of the first element of a flare's curve block `block`
/// (`time brightness`, `age rotation` …), none where the block is empty.
pub(in crate::app::model_preview) fn block_function(
    root: TagStruct<'_>,
    block: &str,
) -> Option<Arc<TagFunction>> {
    let first = elements(root, block).into_iter().next()?;
    tag_function_at(&first, "function").map(Arc::new)
}

/// A flare's `occlusion offset direction`: where it tests from, beside its
/// marker (gen3's `lens_flare_render_internal` moves its occlusion quad
/// `occlusion offset distance` that way).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::app::model_preview) enum OcclusionOffset {
    /// Along the flare-to-eye line.
    TowardViewer,
    MarkerForward,
    None,
}

/// Halo 2 and Halo 3's `occlusion inner radius scale`, an enum (`none`,
/// `1/2` … `1/64`), by option name: the share of the flare's radius its
/// occlusion patch covers, none for `none`, an unnamed value or no field.
pub(in crate::app::model_preview) fn occlusion_inner_scale(root: TagStruct<'_>) -> Option<f32> {
    let scale = match root.read_enum_option("occlusion inner radius scale")?.as_str() {
        "1/2" => 0.5,
        "1/4" => 0.25,
        "1/8" => 0.125,
        "1/16" => 0.0625,
        "1/32" => 0.031_25,
        "1/64" => 0.015_625,
        _ => return None,
    };
    Some(scale)
}

impl OcclusionOffset {
    /// The option by name; one with no name, or none, is `unnamed`: Halo CE
    /// and Halo 2 test from the marker ([`Self::None`]), the gen3 games
    /// toward the viewer.
    pub(in crate::app::model_preview) fn read(root: TagStruct<'_>, unnamed: Self) -> Self {
        match root
            .read_enum_option("occlusion offset direction")
            .as_deref()
        {
            Some("toward viewer") => Self::TowardViewer,
            Some("marker forward") => Self::MarkerForward,
            Some("none") => Self::None,
            _ => unnamed,
        }
    }
}

/// One quad, ready to place.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct FlareSprite {
    pub(crate) center: [f32; 3],
    /// Half its width and height, in world units.
    pub(crate) extent: [f32; 2],
    /// Radians, about the view axis.
    pub(crate) rotation: f32,
    pub(crate) color: [f32; 3],
    pub(crate) alpha: f32,
    pub(crate) image: usize,
    /// Halo 2: how strongly the map's brightest parts run to white.
    pub(crate) highlight: Option<f32>,
    /// Halo 3: how the map's own color adds, and the power that takes it to.
    pub(crate) tint: Option<[f32; 2]>,
    /// Halo 2: whether the world's depth hides it.
    pub(crate) depth_tested: bool,
}

/// A gen3 flare's `rotation function`: how its corona turns against the view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::app::model_preview) enum CoronaRotation {
    None,
    RotationA,
    RotationB,
    RotationTranslation,
    Translation,
}

impl CoronaRotation {
    /// `root`'s `rotation function`, by option name; [`Self::None`] for
    /// `none`, an unnamed value or no field.
    pub(in crate::app::model_preview) fn read(root: TagStruct<'_>) -> Self {
        match root.read_enum_option("rotation function").as_deref() {
            Some("rotation A") => Self::RotationA,
            Some("rotation B") => Self::RotationB,
            Some("rotation-translation") => Self::RotationTranslation,
            Some("translation") => Self::Translation,
            _ => Self::None,
        }
    }
}

/// `lens_flares_evaluate_corona_rotation_function` (Halo 3's, and Halo 4's
/// X360 0x83AEA388, which agree): a corona's turn for how the flare at
/// `position`, facing `forward`, sits against the view, in units of
/// `atan2 * scale / pi`; none for `none`. Halo 2's and Halo CE's are their own.
pub(in crate::app::model_preview) fn corona_rotation(
    function: CoronaRotation,
    scale: f32,
    position: [f32; 3],
    forward: [f32; 3],
    view: &ViewFrame,
) -> f32 {
    let across = cross(cross(forward, view.forward), forward);
    let to_flare: [f32; 3] = std::array::from_fn(|axis| position[axis] - view.eye[axis]);
    let back = forward.map(|axis| -axis);
    let (x, y) = match function {
        CoronaRotation::RotationA => (dot(view.forward, across), -dot(view.forward, forward)),
        CoronaRotation::RotationB => (dot(back, view.forward), -dot(back, view.up)),
        CoronaRotation::RotationTranslation => (dot(to_flare, across), -dot(to_flare, forward)),
        CoronaRotation::Translation => (dot(to_flare, view.forward), -dot(to_flare, view.up)),
        CoronaRotation::None => return 0.0,
    };
    if x == 0.0 {
        0.0
    } else {
        x.atan2(y) * scale / std::f32::consts::PI
    }
}

/// `lens_flare_get_bitmap_aspect_ratio`: a gen3 flare's quad stretched along
/// its bitmap's longer side by the whole times it outruns the shorter; square
/// for anything but a flat image.
pub(in crate::app::model_preview) fn bitmap_aspect(image: &Image) -> [f32; 2] {
    let (width, height) = match image {
        Image::Flat(image) => (image.width as f32, image.height as f32),
        _ => (1.0, 1.0),
    };
    if width > height {
        [1.0, (width / height).floor()]
    } else if height > width {
        [(height / width).floor(), 1.0]
    } else {
        [1.0, 1.0]
    }
}


/// A lens flare's images, each distinct `bitmap index` of its reflections
/// decoded once.
#[derive(Default)]
pub(in crate::app::model_preview) struct FlareImages {
    pub(in crate::app::model_preview) images: Vec<std::sync::Arc<Image>>,
    /// The bitmap index each of `images` was decoded from.
    indices: Vec<usize>,
}

impl FlareImages {
    /// The slot in `images` of `bitmap`'s image `index`, decoded on first
    /// asking; none when it won't decode (asked again next time).
    pub(in crate::app::model_preview) fn slot(
        &mut self,
        reader: &crate::app::model_preview::TagReader,
        bitmap: &str,
        index: usize,
    ) -> Option<usize> {
        self.indices.iter().position(|known| *known == index).or_else(|| {
            let image = crate::app::model_preview::materials::decode_image(
                reader,
                bitmap,
                crate::core::shader_translate::SamplerKind::Texture2D,
                index,
            )?;
            self.images.push(std::sync::Arc::new(image));
            self.indices.push(index);
            Some(self.images.len() - 1)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_coronas_rotation_follows_the_eye_only_when_it_has_a_function() {
        let view = ViewFrame {
            eye: [0.0; 3],
            forward: [1.0, 0.0, 0.0],
            right: [0.0, -1.0, 0.0],
            up: [0.0, 0.0, 1.0],
        };
        assert_eq!(
            corona_rotation(CoronaRotation::None, 1.0, [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], &view),
            0.0
        );
        let turned = corona_rotation(
            CoronaRotation::Translation,
            std::f32::consts::PI,
            [1.0, 0.0, 1.0],
            [0.0, 1.0, 0.0],
            &view,
        );
        assert!((turned - (1.0f32).atan2(-1.0)).abs() < 1e-5, "{turned}");
    }
}
