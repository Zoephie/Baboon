//! Where a hologram lands on the picture: its sphere, the camera it is seen
//! from, and its screen bounds, coverage and bloom scale.

use crate::app::model_preview::frame::ModelGpuFrame;
use super::Gen3Material;

/// `g_hologramBoundsScale` and `g_hologramBoundsExpand`'s defaults.
const BOUNDS_SCALE: f32 = 1.0;

const BOUNDS_EXPAND: f32 = 0.0;

/// `final_combine_hologram`'s tone curve: the hologram camera fx's is not
/// `enabled` (flags 0x11), so it is identity (`SetFilmicToneCurveParameters`,
/// X360 0x83AFD0A0). `hologram_composite` undoes the view's.
pub(in crate::app::model_preview) const IDENTITY_CURVE: [f32; 5] = [0.0, 1.0, 0.0, 0.0, 1.0];

/// Where the holograms land on the picture, in GL's pixels (y up).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::app::model_preview) struct HologramScreen {
    /// `ps_material_generic_parameters[0]`, mirrored (see the module).
    pub(in crate::app::model_preview) coverage: [f32; 4],
    /// The scissor, `[x0, y0, x1, y1]`.
    pub(in crate::app::model_preview) crop: [i32; 4],
    /// `ps_material_generic_parameters[1]`: `(u0, u1, t0, t1)`.
    pub(in crate::app::model_preview) texcoords: [f32; 4],
    /// `GetHologramBloomIntensityScale`.
    pub(in crate::app::model_preview) bloom_scale: f32,
}

/// The camera a hologram's sphere is seen from: its `right` and `up` axes,
/// whether it sits inside the sphere's box, its `vertical_fov` in radians,
/// and the picture's `size`.
#[derive(Clone, Copy)]
pub(in crate::app::model_preview) struct HologramCamera {
    pub(in crate::app::model_preview) right: [f32; 3],
    pub(in crate::app::model_preview) up: [f32; 3],
    pub(in crate::app::model_preview) inside: bool,
    pub(in crate::app::model_preview) vertical_fov: f32,
    pub(in crate::app::model_preview) size: [i32; 2],
}

/// `GetHologramScreenBounds` (X360 0x83B2DE68), `GetHologramScreenCoverage`
/// (0x83B2E210) and `GetHologramBloomIntensityScale` (0x83B2E170) for one
/// sphere, its centre `center` and radius `radius`. `window` maps a world
/// point to GL pixels and its view depth, or none behind the eye; `camera`
/// is the view it is seen from. None when nothing of it is on the picture.
pub(in crate::app::model_preview) fn hologram_screen(
    center: [f32; 3],
    radius: f32,
    window: impl Fn([f32; 3]) -> Option<([f32; 2], f32)>,
    camera: HologramCamera,
) -> Option<HologramScreen> {
    let HologramCamera {
        right,
        up,
        inside: camera_inside,
        vertical_fov,
        size,
    } = camera;
    let [width, height] = size.map(|side| side as f32);
    let along = |axis: [f32; 3], by: f32| std::array::from_fn(|i| center[i] + axis[i] * by);
    // The world box of one sphere encloses both the last frame's sphere and
    // this one, which are the same here.
    let corners = (0..8).map(|corner: usize| {
        std::array::from_fn(|axis| {
            center[axis]
                + if corner >> axis & 1 == 1 {
                    radius
                } else {
                    -radius
                }
        })
    });
    let sphere = [
        along(right, radius),
        along(right, -radius),
        along(up, radius),
        along(up, -radius),
    ];
    // A point behind the eye lands at the origin, as the game's does.
    let project = |point: [f32; 3]| window(point).unwrap_or(([0.0; 2], 0.0));
    let enclose = |points: &mut dyn Iterator<Item = ([f32; 2], f32)>| {
        points.fold(
            [f32::MAX, f32::MIN, f32::MAX, f32::MIN, f32::MAX, f32::MIN],
            |b, ([x, y], z)| {
                [
                    b[0].min(x),
                    b[1].max(x),
                    b[2].min(y),
                    b[3].max(y),
                    b[4].min(z),
                    b[5].max(z),
                ]
            },
        )
    };
    let scale_rect = enclose(&mut sphere.iter().map(|point| project(*point)));
    let screen_rect = enclose(&mut corners.chain(sphere).map(project));
    let [x0, x1, y0, y1, z0, z1] = scale_rect;
    // Window y runs down the picture in the game: its top is GL's highest y.
    let coverage = [x0, y1, x1 - x0, -(y1 - y0)];
    let force_full = camera_inside || BOUNDS_SCALE <= 0.0;
    let (crop, texcoords) = if force_full {
        ([0, 0, size[0], size[1]], [0.0, 1.0, 0.0, 1.0])
    } else {
        let [sx0, sx1, sy0, sy1, ..] = screen_rect;
        let ex = BOUNDS_EXPAND + BOUNDS_SCALE * (sx1 - sx0) - (sx1 - sx0);
        let ey = BOUNDS_EXPAND + BOUNDS_SCALE * (sy1 - sy0) - (sy1 - sy0);
        let crop = [
            ((sx0 - ex).floor() as i32).max(0),
            ((sy0 - ey).floor() as i32).max(0),
            ((sx1 + ex).ceil() as i32).min(size[0]),
            ((sy1 + ey).ceil() as i32).min(size[1]),
        ];
        if crop[2] <= crop[0] || crop[3] <= crop[1] {
            return None;
        }
        let texcoords = [
            crop[0] as f32 / width,
            crop[2] as f32 / width,
            crop[1] as f32 / height,
            crop[3] as f32 / height,
        ];
        (crop, texcoords)
    };
    // `render_camera_build_projection`: `projection+0xC0` is
    // `1 / (vfov / 0.86 · 720 / H)`; the scale averages the near and far
    // depths of the sphere's four points.
    let per_depth = (vertical_fov / 0.86) * (720.0 / height);
    let bloom_scale = ((z0 * per_depth).max(1.0) + (z1 * per_depth).max(1.0)) / 2.0;
    Some(HologramScreen {
        coverage,
        crop,
        texcoords,
        bloom_scale,
    })
}

/// `GenerateHologramBipedBoundsCallback`'s sphere for the opened object:
/// `object_compute_bounding_sphere_recursive` (X360 0x84A489C0) puts its
/// `bounding offset` through node 0's matrix and takes its `bounding radius`
/// (at scale 1), then `GetScaledBounds` scales the radius by node
/// `min(1, count - 1)`'s skinning matrix, which carries an animation's scale.
/// With no bounding sphere read, the preview's bounds stand in.
pub(in crate::app::model_preview) fn hologram_sphere(frame: &ModelGpuFrame) -> ([f32; 3], f32) {
    let preview = &frame.preview;
    let Some((offset, radius)) = preview.h4.bounding_sphere else {
        let (low, high) = (preview.bounds_min, preview.bounds_max);
        let center: [f32; 3] = std::array::from_fn(|axis| (low[axis] + high[axis]) * 0.5);
        return (
            center,
            (0..3)
                .map(|axis| (high[axis] - center[axis]).powi(2))
                .sum::<f32>()
                .sqrt(),
        );
    };
    let bones = frame.bones.as_deref();
    let skinning = |node: usize| -> Option<[[f32; 4]; 3]> {
        bones?.get(node * 3..node * 3 + 3)?.try_into().ok()
    };
    let node_count = preview.nodes.len();
    let root_bind = preview.nodes.first().map(|node| node.inverse_bind);
    scaled_sphere(
        offset,
        radius,
        root_bind,
        skinning(0),
        skinning(1.min(node_count.saturating_sub(1))),
    )
}

/// The sphere from the tag's offset and radius, node 0's inverse bind and
/// skinning rows (none at rest), and the scaled node's skinning rows.
pub(super) fn scaled_sphere(
    offset: [f32; 3],
    radius: f32,
    root_inverse_bind: Option<[[f32; 4]; 3]>,
    root_skinning: Option<[[f32; 4]; 3]>,
    scaled_skinning: Option<[[f32; 4]; 3]>,
) -> ([f32; 3], f32) {
    use blam_sim::math::real_math::IDENTITY;
    use blam_sim::math::real_math::place_of;
    use blam_sim::math::real_math::rigid_inverse;
    use blam_tags::math::Matrix4;
    let rows = |rows: [[f32; 4]; 3]| Matrix4 {
        m: [rows[0], rows[1], rows[2], [0.0, 0.0, 0.0, 1.0]],
    };
    // Node 0's world matrix is its skinning matrix times its bind pose.
    let bind = root_inverse_bind.map_or(IDENTITY, |inverse| rigid_inverse(&rows(inverse)));
    let world = root_skinning.map_or(bind, |skinning| rows(skinning) * bind);
    let point = Matrix4 {
        m: [
            [1.0, 0.0, 0.0, offset[0]],
            [0.0, 1.0, 0.0, offset[1]],
            [0.0, 0.0, 1.0, offset[2]],
            [0.0, 0.0, 0.0, 1.0],
        ],
    };
    let center = place_of(&(world * point));
    // `real_matrix4x3`'s scale: the length of an axis.
    let scale = scaled_skinning.map_or(1.0, |rows| {
        (0..3)
            .map(|row| rows[row][0] * rows[row][0])
            .sum::<f32>()
            .sqrt()
    });
    (center, radius * scale)
}

/// A hologram's material is drawn by `RenderHolograms` when its screen
/// materials were read.
pub(in crate::app::model_preview) fn draws_as_hologram(material: &Gen3Material) -> bool {
    material
        .h4()
        .is_some_and(|submit| submit.is_hologram() && submit.post().is_some())
}
