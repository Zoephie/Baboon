//! Tests of `crate::app::model_preview::ce::flags` that read through the preview (its kits and reader).

// The imports the module these tests were written in had.
#[allow(unused_imports)]
use blam_sim::math::real_math::cross;
#[allow(unused_imports)]
use blam_sim::math::real_math::length;
#[allow(unused_imports)]
use blam_sim::render::render_view::posed_on;
#[allow(unused_imports)]
use blam_sim::game::game_clock::SimClock;
#[allow(unused_imports)]
use blam_sim::game::game_clock::frame_steps;
#[allow(unused_imports)]
use blam_sim::objects::object_markers_halo1::CeObjectMarkers;
#[allow(unused_imports)]
use blam_sim::physics::point_physics::PointPhysics;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_options_halo1::CeOption;
#[allow(unused_imports)]
use blam_sim::tag_files::tag_options_halo1::ce_options;
#[allow(unused_imports)]
use blam_sim::math::random_math_halo1::CeRandom;

#[allow(unused_imports)]
use blam_sim::objects::flags_halo1::*;
#[allow(unused_imports)]
use crate::app::model_preview::ce::flag_geometry::*;

/// Each trailing edge shape cuts a 3 by 3 flag's four cells (column by
/// column) as `flag_set_trailing_shape` does: whole, empty, or the
/// triangle each region keeps.
#[test]
fn each_trailing_edge_shape_cuts_its_cells() {
    use CellShape::{Empty as E, NoBottomRight as BR, NoTopRight as TR, Whole as W};
    for (trailing, want) in [
        (TrailingEdge::Flat, [W, W, W, W]),
        (TrailingEdge::ConcaveTriangular, [W, W, BR, TR]),
        (TrailingEdge::ConvexTriangular, [W, W, TR, BR]),
        (TrailingEdge::TrapezoidShortTop, [TR, W, E, TR]),
        (TrailingEdge::TrapezoidShortBottom, [W, BR, BR, E]),
    ] {
        let mut cells = vec![W; 4];
        cut_trailing_edge(&mut cells, 3, 3, trailing, 0);
        assert_eq!(cells, want, "trailing edge shape {trailing:?}");
    }
}

/// The game's numbers for the cell shapes, which the test above was
/// first written in: 0 whole, 1 empty, 2 to 5 one triangle.
#[test]
fn cell_shapes_keep_the_games_order() {
    let order = [
        CellShape::Whole,
        CellShape::Empty,
        CellShape::NoBottomRight,
        CellShape::NoTopRight,
        CellShape::NoBottomLeft,
        CellShape::NoTopLeft,
    ];
    for (number, shape) in order.into_iter().enumerate() {
        assert_eq!(shape as usize, number);
    }
    assert_eq!(TrailingEdge::TrapezoidShortBottom.number(), 4);
}
