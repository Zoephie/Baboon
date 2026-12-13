//! Screen-facing quads (antennas, volumes, liquids), their corner colours,
//! and the distance transparents sort by within their sort layer.

pub(in crate::app::model_preview) use blam_tags::render_method::GlobalSortLayer;

/// The mean of a quad's four corner colours: what it draws in where the
/// driver gave no per-corner vertex array.
#[cfg(test)]
pub(in crate::app::model_preview) fn mean_color(colors: &[[f32; 4]; 4]) -> [f32; 4] {
    std::array::from_fn(|channel| colors.iter().map(|color| color[channel]).sum::<f32>() * 0.25)
}

/// One antenna sprite's corners, in strip order, with texture coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct AntennaQuad {
    pub(crate) corners: [[f32; 5]; 4],
    pub(crate) color: [f32; 4],
}

/// A screen-facing quad's two axes, turned by `cos` and `sin` in the view's
/// plane: its side (the view's right at no turn) and its lift (the view's up).
pub(in crate::app::model_preview) fn screen_axes(
    cos: f32,
    sin: f32,
    view: &super::view::ViewFrame,
) -> ([f32; 3], [f32; 3]) {
    let side = std::array::from_fn(|axis| view.right[axis] * cos + view.up[axis] * sin);
    let lift = std::array::from_fn(|axis| view.up[axis] * cos - view.right[axis] * sin);
    (side, lift)
}

/// A quad about `center`, `half[0]` along `side` and `half[1]` along `lift`
/// each way, its map across it from the top left, in `color`.
pub(in crate::app::model_preview) fn facing_quad(
    center: [f32; 3],
    side: [f32; 3],
    lift: [f32; 3],
    half: [f32; 2],
    color: [f32; 4],
) -> AntennaQuad {
    let corner = |x: f32, y: f32, u: f32, v: f32| -> [f32; 5] {
        let [a, b, c] = std::array::from_fn(|axis| {
            center[axis] + side[axis] * x * half[0] + lift[axis] * y * half[1]
        });
        [a, b, c, u, v]
    };
    AntennaQuad {
        corners: [
            corner(-1.0, 1.0, 0.0, 0.0),
            corner(1.0, 1.0, 1.0, 0.0),
            corner(-1.0, -1.0, 0.0, 1.0),
            corner(1.0, -1.0, 1.0, 1.0),
        ],
        color,
    }
}

/// A distance to sort by, far first, that puts `sort layer` before it:
/// each layer past `invalid` (what an opaque material carries) a span
/// nearer, so a later layer draws after however far it lies.
/// In f64: at the layer offsets (≈ 2·10⁶) an f32 step is 0.125, which
/// loses sort-bias gaps of 0.05 and ties keys the engine orders.
pub(in crate::app::model_preview) fn layered_distance(layer: GlobalSortLayer, distance: f32) -> f64 {
    f64::from(distance) - f64::from(layer as i8) * f64::from(SORT_LAYER_SPAN)
}

/// A material's sort layer as Halo 4's tracers and light volumes take it:
/// held within pre-pass to post-pass, so an invalid one is pre-pass.
pub(in crate::app::model_preview) fn held_sort_layer(layer: GlobalSortLayer) -> GlobalSortLayer {
    layer.clamp(GlobalSortLayer::PrePass, GlobalSortLayer::PostPass)
}

/// More than any preview is deep.
const SORT_LAYER_SPAN: f32 = 1e6;

#[cfg(test)]
mod layer_tests {
    use super::{GlobalSortLayer, held_sort_layer, layered_distance};

    #[test]
    fn a_later_layer_draws_after_however_far_it_lies() {
        let far_post = layered_distance(GlobalSortLayer::PostPass, 500.0);
        let near_normal = layered_distance(GlobalSortLayer::Normal, 1.0);
        assert!(far_post < near_normal);
        assert!(
            layered_distance(GlobalSortLayer::Normal, 5.0) > layered_distance(GlobalSortLayer::Normal, 1.0)
        );
        assert_eq!(layered_distance(GlobalSortLayer::Invalid, 5.0), 5.0, "an opaque material sits at its distance");
    }

    /// Halo 4's tracers and volumes hold a material's layer within pre-pass
    /// to post-pass (WP19b-18: the engine's typed layer, not a number).
    #[test]
    fn tracers_and_volumes_hold_the_layer_within_the_passes() {
        assert_eq!(held_sort_layer(GlobalSortLayer::Invalid), GlobalSortLayer::PrePass);
        assert_eq!(held_sort_layer(GlobalSortLayer::Normal), GlobalSortLayer::Normal);
        assert_eq!(held_sort_layer(GlobalSortLayer::PostPass), GlobalSortLayer::PostPass);
    }
}
