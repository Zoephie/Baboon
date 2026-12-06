//! Three-component vector arithmetic.
//!
//! The ways to make a vector unit length are kept apart, each under a name
//! that says what it does with a short vector: the games disagree there, in
//! the comparison, the threshold, whether they divide or multiply by the
//! reciprocal, and what comes back. The tests pin each one's bits.

use blam_tags::math::Matrix4;

pub(in crate::app::model_preview) fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub(in crate::app::model_preview) fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

pub(in crate::app::model_preview) fn plus(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|axis| a[axis] + b[axis])
}

pub(in crate::app::model_preview) fn minus(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|axis| a[axis] - b[axis])
}

pub(in crate::app::model_preview) fn scaled(a: [f32; 3], by: f32) -> [f32; 3] {
    a.map(|axis| axis * by)
}

pub(in crate::app::model_preview) fn length(a: [f32; 3]) -> f32 {
    dot(a, a).sqrt()
}

pub(in crate::app::model_preview) fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Divided by its length, or as it is when it has none.
pub(in crate::app::model_preview) fn unit_or_unchanged(a: [f32; 3]) -> [f32; 3] {
    let length = length(a);
    if length > 0.0 {
        a.map(|axis| axis / length)
    } else {
        a
    }
}

/// As it is under a length of 1e-6, else divided by its length. Unlike
/// [`unit_or_unchanged`], a NaN length divides.
pub(in crate::app::model_preview) fn unit_unless_under_micro(a: [f32; 3]) -> [f32; 3] {
    let length = length(a);
    if length < 1e-6 {
        a
    } else {
        a.map(|axis| axis / length)
    }
}

/// Times the reciprocal of its length from 1e-4 on, or as it is below.
pub(in crate::app::model_preview) fn unit_by_reciprocal(a: [f32; 3]) -> [f32; 3] {
    let length = length(a);
    if length >= 0.0001 {
        scaled(a, 1.0 / length)
    } else {
        a
    }
}

/// Times the reciprocal of its length, or as it is when it has none: what
/// [`unit_or_unchanged`] does, with the game's multiply in place of its
/// divide, which can round differently.
pub(in crate::app::model_preview) fn unit_by_reciprocal_or_unchanged(a: [f32; 3]) -> [f32; 3] {
    let length = length(a);
    if length > 0.0 {
        scaled(a, 1.0 / length)
    } else {
        a
    }
}

/// Divided by its length from 1e-4 on, or none below.
pub(in crate::app::model_preview) fn checked_unit(a: [f32; 3]) -> Option<[f32; 3]> {
    let length = length(a);
    (length >= 0.0001).then(|| a.map(|axis| axis / length))
}

/// Divided by its length, or none when it has none.
pub(in crate::app::model_preview) fn nonzero_unit(a: [f32; 3]) -> Option<[f32; 3]> {
    let length = length(a);
    (length > 0.0).then(|| a.map(|axis| axis / length))
}

/// Divided by its length, or by 1e-6 when that is shorter.
pub(in crate::app::model_preview) fn clamped_unit(a: [f32; 3]) -> [f32; 3] {
    let length = length(a).max(1e-6);
    a.map(|axis| axis / length)
}

/// Divided by its length above 1e-4, or straight up below.
pub(in crate::app::model_preview) fn unit_or_up(a: [f32; 3]) -> [f32; 3] {
    let length = length(a);
    if length > 0.0001 {
        a.map(|axis| axis / length)
    } else {
        [0.0, 0.0, 1.0]
    }
}

pub(in crate::app::model_preview) const IDENTITY: Matrix4 = Matrix4 {
    m: [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ],
};

/// `perpendicular3d`: a vector square to `a`, from its two largest parts.
/// Halo 2's, ties included (halo2_tag_test `sub_41E220`, which its decal
/// and decorator model builders call), and Halo 3's up to how it breaks ties
/// (Ares `real_math.cpp` 318).
pub(in crate::app::model_preview) fn perpendicular(a: [f32; 3]) -> [f32; 3] {
    let [x, y, z] = a.map(f32::abs);
    if x > y || x > z {
        if y > z {
            [a[1], -a[0], 0.0]
        } else {
            [-a[2], 0.0, a[0]]
        }
    } else {
        [0.0, a[2], -a[1]]
    }
}

pub(in crate::app::model_preview) fn axis_of(matrix: &Matrix4, axis: usize) -> [f32; 3] {
    std::array::from_fn(|row| matrix.m[row][axis])
}

pub(in crate::app::model_preview) fn place_of(matrix: &Matrix4) -> [f32; 3] {
    axis_of(matrix, 3)
}

pub(in crate::app::model_preview) fn matrix_of(axes: [[f32; 3]; 3], position: [f32; 3]) -> Matrix4 {
    let mut matrix = IDENTITY;
    for row in 0..3 {
        for axis in 0..3 {
            matrix.m[row][axis] = axes[axis][row];
        }
        matrix.m[row][3] = position[row];
    }
    matrix
}

pub(in crate::app::model_preview) fn rigid_inverse(matrix: &Matrix4) -> Matrix4 {
    let axes = [axis_of(matrix, 0), axis_of(matrix, 1), axis_of(matrix, 2)];
    let place = place_of(matrix);
    let mut inverse = IDENTITY;
    for row in 0..3 {
        inverse.m[row][0] = axes[row][0];
        inverse.m[row][1] = axes[row][1];
        inverse.m[row][2] = axes[row][2];
        inverse.m[row][3] = -dot(axes[row], place);
    }
    inverse
}

/// The least a length, cone or power is taken to be (`_real_epsilon`).
pub(in crate::app::model_preview) const SMALLEST: f32 = 1e-6;

/// A row-major `N`×`N` matrix of plain rows, as the screen effects and
/// lights build them (the [`Matrix4`] type is the model's own).
pub(in crate::app::model_preview) type Rows<const N: usize> = [[f32; N]; N];

/// `a` times `b`, row by column.
pub(in crate::app::model_preview) fn rows_product<const N: usize>(a: Rows<N>, b: Rows<N>) -> Rows<N> {
    std::array::from_fn(|row| {
        std::array::from_fn(|column| (0..N).map(|at| a[row][at] * b[at][column]).sum())
    })
}

/// A scale along each of x, y and z.
pub(in crate::app::model_preview) fn rows4_scaling([x, y, z]: [f32; 3]) -> Rows<4> {
    [
        [x, 0.0, 0.0, 0.0],
        [0.0, y, 0.0, 0.0],
        [0.0, 0.0, z, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

/// The inverse by Gauss-Jordan with partial pivoting; none for a singular
/// matrix (a pivot under 1e-12).
pub(in crate::app::model_preview) fn rows4_inverse(matrix: &Rows<4>) -> Option<Rows<4>> {
    let mut left = *matrix;
    let mut right: Rows<4> =
        std::array::from_fn(|row| std::array::from_fn(|column| f32::from(u8::from(row == column))));
    for column in 0..4 {
        let pivot =
            (column..4).max_by(|a, b| left[*a][column].abs().total_cmp(&left[*b][column].abs()))?;
        if left[pivot][column].abs() < 1e-12 {
            return None;
        }
        left.swap(column, pivot);
        right.swap(column, pivot);
        let scale = 1.0 / left[column][column];
        for at in 0..4 {
            left[column][at] *= scale;
            right[column][at] *= scale;
        }
        for row in (0..4).filter(|row| *row != column) {
            let factor = left[row][column];
            for at in 0..4 {
                left[row][at] -= factor * left[column][at];
                right[row][at] -= factor * right[column][at];
            }
        }
    }
    Some(right)
}

/// Tool's postprocess takes bounds all under this as unset.
pub(in crate::app::model_preview) const UNSET: f32 = 0.0001;

/// `rotate_vector_about_axis`: `vector` turned about the unit `axis` by the
/// angle whose sine and cosine are given (Rodrigues), summed as
/// `v·cos + (axis × v)·sin + axis·(axis·v)(1 − cos)`. Halo 2 and Halo 3's
/// cloth, winds and leaves.
pub(in crate::app::model_preview) fn rotate_about(
    vector: [f32; 3],
    axis: [f32; 3],
    sine: f32,
    cosine: f32,
) -> [f32; 3] {
    let along = dot(axis, vector) * (1.0 - cosine);
    let across = cross(axis, vector);
    std::array::from_fn(|at| vector[at] * cosine + across[at] * sine + axis[at] * along)
}

/// [`rotate_about`] with the terms summed axis first, as Reach's antennas
/// have it (`sub_421A90`): `axis·(axis·v)(1 − cos) + v·cos + (axis × v)·sin`.
pub(in crate::app::model_preview) fn rotate_about_axis_first(
    vector: [f32; 3],
    axis: [f32; 3],
    sine: f32,
    cosine: f32,
) -> [f32; 3] {
    let along = dot(vector, axis) * (1.0 - cosine);
    let across = cross(axis, vector);
    std::array::from_fn(|i| axis[i] * along + vector[i] * cosine + across[i] * sine)
}

/// [`rotate_about`] with `1 − cos` applied last, after `axis·(axis·v)`, as
/// Halo CE's effects have it.
pub(in crate::app::model_preview) fn rotate_about_scaled_last(
    vector: [f32; 3],
    axis: [f32; 3],
    sine: f32,
    cosine: f32,
) -> [f32; 3] {
    let along = dot(axis, vector);
    let across = cross(axis, vector);
    std::array::from_fn(|at| {
        vector[at] * cosine + across[at] * sine + axis[at] * along * (1.0 - cosine)
    })
}

/// `point` through the first three of `rows`, a node's skinning rows (each
/// row an axis's x, y and z, then its offset), summed left to right.
///
/// # Panics
///
/// When `rows` holds fewer than three.
pub(in crate::app::model_preview) fn transform_point(rows: &[[f32; 4]], point: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|axis| {
        let row = rows[axis];
        row[0] * point[0] + row[1] * point[1] + row[2] * point[2] + row[3]
    })
}

/// `vector` turned by the first three columns of `rows`, without their
/// translation: [`transform_point`] for a direction.
pub(in crate::app::model_preview) fn rotate_by_rows(rows: &[[f32; 4]], vector: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|axis| {
        let row = rows[axis];
        row[0] * vector[0] + row[1] * vector[1] + row[2] * vector[2]
    })
}

/// The axes of no turn, as rows.
pub(in crate::app::model_preview) const IDENTITY3: [[f32; 3]; 3] =
    [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

/// `vector` in the basis `axes`: `axes[0]·x + axes[1]·y + axes[2]·z`, summed
/// left to right.
pub(in crate::app::model_preview) fn basis_apply(axes: &[[f32; 3]; 3], [x, y, z]: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|axis| axes[0][axis] * x + axes[1][axis] * y + axes[2][axis] * z)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::common::marker::MarkerFrame;

    #[test]
    fn the_inverse_of_a_rigid_transform_undoes_it() {
        let matrix = matrix_of(MarkerFrame::TURNED_FOR_TEST.axes, [1.0, 2.0, 3.0]);
        let round = matrix * rigid_inverse(&matrix);
        let gap = minus(place_of(&round), place_of(&IDENTITY));
        assert!(dot(gap, gap).sqrt() < 1e-6);
        assert!((axis_of(&round, 0)[0] - 1.0).abs() < 1e-6);
    }


    fn bits(a: [f32; 3]) -> [u32; 3] {
        a.map(f32::to_bits)
    }

    fn bits_of(a: Option<[f32; 3]>) -> Option<[u32; 3]> {
        a.map(bits)
    }

    const ZERO: [f32; 3] = [0.0; 3];
    const TINY: [f32; 3] = [1e-7, 0.0, 0.0];
    const NAN: [f32; 3] = [f32::NAN, 0.0, 0.0];
    /// Between 1e-6 and 1e-4: some rules divide it, some leave it.
    const SHORT: [f32; 3] = [1e-5, 0.0, 0.0];
    const LONG: [f32; 3] = [3.0, 4.0, 12.0];

    /// Halo 2's `perpendicular3d` (`sub_41E220`): up gives +y, which the
    /// decorators' decal and aligned-model frames start from.
    #[test]
    fn rotations_that_look_alike_disagree() {
        // A quarter turn about a unit axis lands square to it either way.
        let axis = [0.0, 0.0, 1.0];
        for rotate in [rotate_about, rotate_about_axis_first, rotate_about_scaled_last] {
            let turned = rotate([1.0, 0.0, 0.0], axis, 1.0, 0.0);
            assert!((turned[1] - 1.0).abs() < 1e-6 && turned[0].abs() < 1e-6);
        }
        // The three orders round differently somewhere, which is why they are kept.
        let mut seed = 1u32;
        let mut draw = || {
            seed = crate::app::model_preview::common::random::lcg_step(seed);
            (seed >> 8) as f32 / 16_777_216.0 * 2.0 - 1.0
        };
        let (mut first, mut last) = (false, false);
        for _ in 0..4096 {
            let vector = [draw(), draw(), draw()];
            let axis = unit_or_unchanged([draw(), draw(), draw()]);
            let (sine, cosine) = (draw() * 3.0).sin_cos();
            let plain = bits(rotate_about(vector, axis, sine, cosine));
            first |= plain != bits(rotate_about_axis_first(vector, axis, sine, cosine));
            last |= plain != bits(rotate_about_scaled_last(vector, axis, sine, cosine));
        }
        assert!(first && last, "axis first {first}, scaled last {last}");
    }

    #[test]
    fn perpendicular_follows_halo_2s_branches() {
        assert_eq!(perpendicular([0.0, 0.0, 1.0]), [0.0, 1.0, -0.0]);
        assert_eq!(perpendicular([1.0, 0.0, 0.0]), [-0.0, 0.0, 1.0]);
        assert_eq!(perpendicular([2.0, 3.0, 1.0]), [3.0, -2.0, 0.0]);
    }

    #[test]
    fn each_unit_rule_keeps_its_bits_at_the_edges() {
        let divided = LONG.map(|axis| axis / 13.0);
        assert_eq!(bits(unit_or_unchanged(ZERO)), bits(ZERO));
        assert_eq!(bits(unit_or_unchanged(TINY)), bits([1.0, 0.0, 0.0]));
        assert_eq!(
            bits(unit_or_unchanged(NAN)),
            bits(NAN),
            "a NaN length leaves it as it is"
        );
        assert_eq!(bits(unit_or_unchanged(LONG)), bits(divided));

        assert_eq!(bits(unit_unless_under_micro(TINY)), bits(TINY));
        assert!(
            unit_unless_under_micro(NAN)[1].is_nan(),
            "a NaN length divides, NaN everywhere"
        );
        assert_eq!(bits(unit_unless_under_micro(SHORT)), bits([1.0, 0.0, 0.0]));

        assert_eq!(bits(unit_by_reciprocal(SHORT)), bits(SHORT));
        assert_eq!(
            bits(unit_by_reciprocal(LONG)),
            bits(scaled(LONG, 1.0 / 13.0))
        );

        assert_eq!(checked_unit(SHORT), None);
        assert_eq!(bits_of(checked_unit(LONG)), Some(bits(divided)));
        assert_eq!(checked_unit(NAN), None);

        assert_eq!(nonzero_unit(ZERO), None);
        assert_eq!(bits_of(nonzero_unit(TINY)), Some(bits([1.0, 0.0, 0.0])));

        assert_eq!(bits(clamped_unit(ZERO)), bits(ZERO));
        assert_eq!(bits(clamped_unit(TINY)), bits([1e-7 / 1e-6, 0.0, 0.0]));
        // NaN max 1e-6 is 1e-6: the NaN axis stays NaN and the rest divide.
        let clamped = clamped_unit(NAN);
        assert!(clamped[0].is_nan());
        assert_eq!([clamped[1].to_bits(), clamped[2].to_bits()], [0, 0]);

        assert_eq!(bits(unit_or_up(SHORT)), bits([0.0, 0.0, 1.0]));
        assert_eq!(bits(unit_or_up(LONG)), bits(divided));
    }

    /// Rules that look alike give different bits, which is why they are kept.
    #[test]
    fn rules_that_look_alike_disagree() {
        assert_ne!(
            bits(unit_or_unchanged(SHORT)),
            bits(unit_by_reciprocal(SHORT))
        );
        assert_ne!(
            bits(unit_or_unchanged(TINY)),
            bits(unit_unless_under_micro(TINY))
        );
        assert_ne!(bits(clamped_unit(TINY)), bits(unit_or_unchanged(TINY)));
        assert_ne!(bits(unit_or_up(SHORT)), bits(unit_or_unchanged(SHORT)));
        // Dividing and multiplying by the reciprocal part in the last bit.
        let skew = [0.1, 0.7, 0.3];
        assert_ne!(
            bits(unit_or_unchanged(skew)),
            bits(unit_by_reciprocal(skew))
        );
    }

    #[test]
    fn a_square_vector_comes_from_the_two_largest_parts() {
        assert_eq!(perpendicular([0.0, 0.0, -1.0]), [0.0, -1.0, -0.0]);
        assert_eq!(perpendicular([1.0, 0.0, 0.0]), [-0.0, 0.0, 1.0]);
        assert_eq!(perpendicular([0.6, 0.8, 0.0]), [0.8, -0.6, 0.0]);
        for a in [[0.3, -0.5, 0.8], [-0.9, 0.1, 0.2], [0.0, 1.0, 0.0]] {
            let b = perpendicular(a);
            assert!(dot(a, b).abs() < 1e-6);
            assert!(dot(b, b) > 0.0);
        }
    }
}
