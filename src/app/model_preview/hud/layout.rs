//! Where each widget of a HUD lands, and whether it shows, for one screen
//! mode and one set of game states.
//!
//! Widgets are placed in the curvature's virtual screen (1280 by 720 for
//! fullscreen wide), which the HUD's shaders then stretch over the safe area
//! of the real screen and bend through the curvature's nine points.

use std::collections::HashSet;

use super::read::{Base, Curvature, HudDefinition, Placement, ScreenMode, StateTree, WidgetKind};

/// The game states that hold, by `chud_state_enum` name.
pub(crate) type GameStates = HashSet<String>;

/// What the preview opens on: a player on foot with a weapon in hand,
/// unzoomed, with the screen to themselves.
pub(crate) fn default_states() -> GameStates {
    ["weapon is right hand", "unzoomed", "campaign solo"]
        .into_iter()
        .map(str::to_owned)
        .collect()
}

/// `states` with the screen mode's own conditions set, as the game sets
/// them from the split screen.
fn with_mode(states: &GameStates, mode: ScreenMode) -> GameStates {
    let mut states = states.clone();
    states.insert(mode.condition().to_owned());
    states
}

/// Whether `tree` holds: every group has a condition that does. An empty
/// tree is `empty`.
fn holds(tree: &StateTree, states: &GameStates, empty: bool) -> bool {
    if tree.iter().all(Vec::is_empty) {
        return empty;
    }
    tree.iter().filter(|group| !group.is_empty()).all(|group| {
        group
            .iter()
            .any(|condition| states.contains(&condition.name) != condition.invert)
    })
}

/// Whether `base` shows in game: active and not hidden.
pub(crate) fn shows(base: &Base, states: &GameStates) -> bool {
    holds(&base.states.active, states, true) && !holds(&base.states.hidden, states, false)
}

/// The conditions `tree` needs and does not have, for saying why a widget
/// is hidden: the first condition of each group that fails.
pub(crate) fn missing(tree: &StateTree, states: &GameStates) -> Vec<String> {
    tree.iter()
        .filter(|group| {
            !group.is_empty()
                && !group
                    .iter()
                    .any(|condition| states.contains(&condition.name) != condition.invert)
        })
        .filter_map(|group| group.first())
        .map(|condition| {
            if condition.invert {
                format!("not {}", condition.name)
            } else {
                condition.name.clone()
            }
        })
        .collect()
}

/// The placement for `mode`: the first that covers it, else the first.
fn placement_for(placements: &[Placement], mode: ScreenMode) -> Option<&Placement> {
    placements
        .iter()
        .find(|placement| placement.modes & mode.bit() != 0)
        .or_else(|| placements.first())
}

/// Where an anchor sits in the virtual screen. Anchors the game moves at
/// run time (the crosshair, the motion sensor, navpoints) sit at the
/// centre, as Foundation shows them.
pub(crate) fn anchor_point(anchor: &str, virtual_size: [f32; 2]) -> [f32; 2] {
    let [width, height] = virtual_size;
    match anchor {
        "parent" | "top left" => [0.0, 0.0],
        "top center" | "top center savedfilm" => [width * 0.5, 0.0],
        "top right" => [width, 0.0],
        "bottom left" => [0.0, height],
        "bottom center" => [width * 0.5, height],
        "bottom right" => [width, height],
        _ => [width * 0.5, height * 0.5],
    }
}

fn scale_of(placement: &Placement) -> [f32; 2] {
    placement.scale.map(|axis| if axis == 0.0 { 1.0 } else { axis })
}

/// A widget's corners in the virtual screen: left, top, right, bottom.
/// Mirrored copies come out with left past right or top past bottom.
pub(crate) fn widget_rect(
    collection: Option<&Placement>,
    widget: Option<&Placement>,
    size: [f32; 2],
    mirror: [bool; 2],
    virtual_size: [f32; 2],
) -> [f32; 4] {
    let mut position = [0.0, 0.0];
    let mut scale = [1.0, 1.0];
    let mut pivot = [size[0] * 0.5, size[1] * 0.5];
    if let Some(collection) = collection {
        let anchor = anchor_point(&collection.anchor, virtual_size);
        position = [anchor[0] + collection.offset[0], anchor[1] + collection.offset[1]];
        scale = scale_of(collection);
    }
    if let Some(widget) = widget {
        if widget.anchor != "parent" {
            position = anchor_point(&widget.anchor, virtual_size);
            scale = [1.0, 1.0];
        }
        for axis in 0..2 {
            position[axis] += widget.offset[axis] * scale[axis];
            pivot[axis] = (widget.origin[axis] * 0.5 + 0.5) * size[axis];
            scale[axis] *= scale_of(widget)[axis];
        }
    }
    for axis in 0..2 {
        if mirror[axis] {
            scale[axis] = -scale[axis];
        }
    }
    let left = position[0] - scale[0] * pivot[0];
    let top = position[1] - scale[1] * pivot[1];
    [left, top, left + scale[0] * size[0], top + scale[1] * size[1]]
}

/// One quad to draw: which widget, its corners in the virtual screen, and
/// its draw order.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LaidOut {
    pub(crate) collection: usize,
    pub(crate) widget: usize,
    pub(crate) rect: [f32; 4],
    pub(crate) sort_layer: i32,
}

/// Every quad the HUD draws in `mode` with `states`, back to front. A
/// widget's size comes from `size_of` (a bitmap's sprite, a text's string),
/// and a mirrored bitmap draws once more for each way it mirrors.
pub(crate) fn lay_out(
    hud: &HudDefinition,
    mode: ScreenMode,
    curvature: &Curvature,
    states: &GameStates,
    size_of: &dyn Fn(usize, usize) -> Option<[f32; 2]>,
) -> Vec<LaidOut> {
    let states = &with_mode(states, mode);
    let mut quads = Vec::new();
    for (collection_index, collection) in hud.collections.iter().enumerate() {
        if !shows(&collection.base, states) {
            continue;
        }
        let collection_placement = placement_for(&collection.base.placements, mode);
        for (widget_index, widget) in collection.widgets.iter().enumerate() {
            if !shows(&widget.base, states) {
                continue;
            }
            let Some(size) = size_of(collection_index, widget_index) else {
                continue;
            };
            let placement = placement_for(&widget.base.placements, mode);
            let sort_layer = if widget.base.inherit_sort_layer {
                collection.base.sort_layer
            } else {
                widget.base.sort_layer
            };
            let mirrors: &[[bool; 2]] = match &widget.kind {
                WidgetKind::Bitmap { mirror_horizontal: true, mirror_vertical: true, .. } => {
                    &[[false, false], [true, false], [false, true], [true, true]]
                }
                WidgetKind::Bitmap { mirror_horizontal: true, .. } => &[[false, false], [true, false]],
                WidgetKind::Bitmap { mirror_vertical: true, .. } => &[[false, false], [false, true]],
                _ => &[[false, false]],
            };
            for mirror in mirrors {
                quads.push(LaidOut {
                    collection: collection_index,
                    widget: widget_index,
                    rect: widget_rect(collection_placement, placement, size, *mirror, curvature.virtual_size),
                    sort_layer,
                });
            }
        }
    }
    // Stable: equal layers keep the tag's order.
    quads.sort_by_key(|quad| quad.sort_layer);
    quads
}

/// Shrinks `rect` (left, top, width, height) by `ding`'s share of it, half
/// from each side.
fn ding(rect: [f32; 4], ding: [f32; 2]) -> [f32; 4] {
    let [x, y, width, height] = rect;
    let (cut_x, cut_y) = (0.5 * ding[0] * width, 0.5 * ding[1] * height);
    [x + cut_x, y + cut_y, width - 2.0 * cut_x, height - 2.0 * cut_y]
}

fn intersect(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    let left = a[0].max(b[0]);
    let top = a[1].max(b[1]);
    let right = (a[0] + a[2]).min(b[0] + b[2]);
    let bottom = (a[1] + a[3]).min(b[1] + b[3]);
    [left, top, (right - left).max(0.0), (bottom - top).max(0.0)]
}

/// The part of a full screen of `screen` pixels the virtual screen is
/// stretched over: left, top, width, height. Title-safe (10%), cut by the
/// curvature's dings, and kept inside its global safe frame.
pub(crate) fn safe_area(screen: [f32; 2], curvature: &Curvature) -> [f32; 4] {
    let whole = [0.0, 0.0, screen[0], screen[1]];
    let mut area = ding(ding(whole, [0.1, 0.1]), curvature.ding);
    let [horizontal, vertical] = curvature.safe_frame;
    if horizontal != 0.0 && vertical != 0.0 {
        area = intersect(area, ding(whole, [1.0 - horizontal, 1.0 - vertical]));
    }
    area
}

/// The shaders' `chud_basis_*`: the coefficients of the quadratic surface
/// through the curvature's nine points, for the monomials x²y², x²y, x²,
/// xy², xy, x, y², y and 1, in that order. A flat curvature gives x and y.
pub(crate) fn curvature_basis(points: &[[f32; 2]; 9]) -> [[f32; 2]; 9] {
    // Each grid coordinate's Lagrange weight as [t², t, 1] coefficients.
    const WEIGHTS: [[f32; 3]; 3] = [[0.5, -0.5, 0.0], [-1.0, 0.0, 1.0], [0.5, 0.5, 0.0]];
    let mut basis = [[0.0; 2]; 9];
    for (index, point) in points.iter().enumerate() {
        let (u, v) = (index / 3, index % 3);
        for x_power in 0..3 {
            for y_power in 0..3 {
                let weight = WEIGHTS[u][x_power] * WEIGHTS[v][y_power];
                let slot = &mut basis[x_power * 3 + y_power];
                slot[0] += weight * point[0];
                slot[1] += weight * point[1];
            }
        }
    }
    basis
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::hud::read::Condition;

    fn condition(name: &str, invert: bool) -> Condition {
        Condition { name: name.to_owned(), invert }
    }

    #[test]
    fn a_tree_needs_every_group_and_any_condition_of_each() {
        let tree = vec![
            vec![condition("zoomed", false), condition("dual wielding", false)],
            vec![condition("campaign solo", true)],
        ];
        let states = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect::<GameStates>();
        assert!(holds(&tree, &states(&["zoomed"]), false));
        assert!(holds(&tree, &states(&["dual wielding"]), false));
        assert!(!holds(&tree, &states(&["zoomed", "campaign solo"]), false));
        assert!(!holds(&tree, &states(&[]), false));
        assert!(holds(&Vec::new(), &states(&[]), true));
        assert_eq!(missing(&tree, &states(&["campaign solo"])), ["zoomed", "not campaign solo"]);
    }

    /// The flat curvature's basis is the identity: x for x and y for y.
    #[test]
    fn a_flat_curvature_bends_nothing() {
        let basis = curvature_basis(&Curvature::flat().points);
        for (slot, value) in basis.iter().enumerate() {
            let expected = match slot {
                5 => [1.0, 0.0],
                7 => [0.0, 1.0],
                _ => [0.0, 0.0],
            };
            assert!((value[0] - expected[0]).abs() < 1e-6 && (value[1] - expected[1]).abs() < 1e-6, "{slot}: {value:?}");
        }
    }

    /// The surface passes through each of the nine points.
    #[test]
    fn the_bend_passes_through_its_points() {
        let mut points = Curvature::flat().points;
        points[1] = [-0.98, 0.0];
        points[3] = [0.0, -0.92];
        let basis = curvature_basis(&points);
        for (index, point) in points.iter().enumerate() {
            let (x, y) = ((index / 3) as f32 - 1.0, (index % 3) as f32 - 1.0);
            let monomials = [x * x * y * y, x * x * y, x * x, x * y * y, x * y, x, y * y, y, 1.0];
            let at = monomials.iter().zip(basis).fold([0.0, 0.0], |sum, (m, b)| [sum[0] + m * b[0], sum[1] + m * b[1]]);
            assert!((at[0] - point[0]).abs() < 1e-5 && (at[1] - point[1]).abs() < 1e-5, "{index}: {at:?} {point:?}");
        }
    }

    /// A widget with its own corner anchor ignores its collection's, and
    /// its origin is its pivot: (1, 1) puts its bottom-right corner on the
    /// anchor, and mirroring swings it to the other side.
    #[test]
    fn a_widget_hangs_from_its_anchor_by_its_origin() {
        let placement = |anchor: &str, origin: [f32; 2], offset: [f32; 2]| Placement {
            modes: 0,
            anchor: anchor.to_owned(),
            origin,
            offset,
            scale: [0.0, 0.0],
        };
        let virtual_size = [1280.0, 720.0];
        let collection = placement("top right", [0.0, 0.0], [12.0, 31.0]);
        let widget = placement("center", [1.0, 1.0], [0.0, 0.0]);
        let rect = widget_rect(Some(&collection), Some(&widget), [20.0, 10.0], [false, false], virtual_size);
        assert_eq!(rect, [620.0, 350.0, 640.0, 360.0]);
        let mirrored = widget_rect(Some(&collection), Some(&widget), [20.0, 10.0], [true, false], virtual_size);
        assert_eq!(mirrored, [660.0, 350.0, 640.0, 360.0]);
        let parented = placement("parent", [-1.0, -1.0], [5.0, 0.0]);
        let rect = widget_rect(Some(&collection), Some(&parented), [20.0, 10.0], [false, false], virtual_size);
        assert_eq!(rect, [1297.0, 31.0, 1317.0, 41.0]);
    }

    /// Fullscreen wide's safe area: 7% in from each side and 6.5% from the
    /// top and bottom, from its 0.86 by 0.87 safe frame.
    #[test]
    fn the_safe_area_keeps_inside_the_safe_frame() {
        let curvature = Curvature {
            safe_frame: [0.86, 0.87],
            ..Curvature::flat()
        };
        let [x, y, width, height] = safe_area([1000.0, 1000.0], &curvature);
        assert!((x - 70.0).abs() < 1e-3 && (y - 65.0).abs() < 1e-3, "{x} {y}");
        assert!((width - 860.0).abs() < 1e-3 && (height - 870.0).abs() < 1e-3, "{width} {height}");
    }
}
