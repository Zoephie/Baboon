//! Halo CE's `seed_random`: one linear congruential seed, and the draws its
//! effects, particle systems, contrails, flags and widgets make from it.
//!
//! Each draw follows the game's `random_math.c`: the real draws take the
//! seed's high 16 bits times the `f32` nearest 1/65535 (`real_seed_random`,
//! HCEX 0x83722F58, constant 0x37800080), the integer range multiplies those
//! 16 bits in integers (`seed_random_range`, HCEX 0x83723008), and a random
//! direction is one entry of a table of geosphere vertices
//! (`seed_random_direction3d`, HCEX 0x83723080, MCC tag_test `sub_7B42A0`).

use crate::app::model_preview::common::random::{high_bits, high16_times_inverse_65535, lcg_step};
use std::sync::LazyLock;

/// `seed_random` and the draws made from it.
#[derive(Debug, Clone, Copy, Default)]
pub(in crate::app::model_preview) struct CeRandom(pub(super) u32);

impl CeRandom {
    pub(super) fn seeded(seed: u32) -> Self {
        Self(seed)
    }

    /// The seed the `at`th of a field's running items starts from: its
    /// flags, contrails and glows each take one.
    pub(super) fn for_slot(at: usize) -> Self {
        Self(at as u32 * 977 + 1)
    }

    /// `real_seed_random`: the next seed's high 16 bits times the `f32`
    /// nearest 1/65535, in [0, 1].
    pub(super) fn next(&mut self) -> f32 {
        self.0 = lcg_step(self.0);
        high16_times_inverse_65535(self.0)
    }

    /// `real_seed_random_range` (HCEX 0x83722F98): `low + r * (high - low)`.
    pub(super) fn range(&mut self, low: f32, high: f32) -> f32 {
        low + self.next() * (high - low)
    }

    /// `seed_random_range(0, high)`: the next seed's high 16 bits times
    /// `high`, then shifted down 16, all in integers, so in [0, high).
    pub(super) fn index(&mut self, high: usize) -> usize {
        self.0 = lcg_step(self.0);
        ((high as u64 * u64::from(high_bits(self.0))) >> 16) as usize
    }

    /// `seed_random`: the high half of the next seed.
    pub(super) fn bits(&mut self) -> u32 {
        self.0 = lcg_step(self.0);
        high_bits(self.0)
    }

    /// `seed_random_direction3d`: one step, and the entry of the geosphere
    /// table the high 16 bits times its length (shifted down 16) picks.
    pub(super) fn direction3d(&mut self) -> [f32; 3] {
        let table = &*RANDOM_DIRECTION_TABLE;
        table[self.index(table.len())]
    }
}

/// How many segments `random_math_initialize` (HCEX 0x83722E70, MCC
/// `sub_7B4880`) cuts each edge of the geosphere into.
const GEOSPHERE_SEGMENTS: usize = 16;

/// `random_direction_table`: the vertices of `geosphere_new(16)`, built
/// once as the game builds it at start-up. 1026 of them.
static RANDOM_DIRECTION_TABLE: LazyLock<Vec<[f32; 3]>> =
    LazyLock::new(|| geosphere_vertices(GEOSPHERE_SEGMENTS));

/// `geosphere_new`'s vertex list (`geometry.c`; Ares
/// `math/convex_hulls.cpp` `geosphere_new`): an octahedron whose faces
/// are cut into `segments` per edge, each new vertex the normalized blend of
/// its parents, in the order the game makes them.
fn geosphere_vertices(segments: usize) -> Vec<[f32; 3]> {
    const PRIMITIVE_VERTICES: [[f32; 3]; 6] = [
        [0.0, 0.0, 1.0],
        [0.0, 1.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, -1.0, 0.0],
        [-1.0, 0.0, 0.0],
        [0.0, 0.0, -1.0],
    ];
    const PRIMITIVE_TRIANGLES: [[usize; 3]; 8] = [
        [0, 1, 2],
        [0, 2, 3],
        [0, 3, 4],
        [0, 4, 1],
        [5, 1, 4],
        [5, 4, 3],
        [5, 3, 2],
        [5, 2, 1],
    ];
    let count = 12 * segments - 6 + 8 * (segments - 1) * (segments - 2) / 2;
    let mut sphere = Geosphere {
        segments,
        vertices: vec![[0.0; 3]; count],
        next: 0,
        edges: [None; 64],
    };
    for vertex in PRIMITIVE_VERTICES {
        sphere.vertices[sphere.next] = vertex;
        sphere.next += 1;
    }
    for [v1, v2, v3] in PRIMITIVE_TRIANGLES {
        sphere.subdivide_triangle(v1, v2, v3);
    }
    sphere.vertices.truncate(sphere.next);
    sphere.vertices
}

/// `geosphere_new`'s working state.
struct Geosphere {
    segments: usize,
    vertices: Vec<[f32; 3]>,
    /// The next vertex to make.
    next: usize,
    /// `vertex_subdivision_indices`: each primitive edge's first cut, at
    /// `8 * low + high`.
    edges: [Option<usize>; 64],
}

impl Geosphere {
    /// `subdivide_triangle`, keeping only the vertices it makes.
    fn subdivide_triangle(&mut self, v1: usize, v2: usize, v3: usize) {
        let side = self.segments + 1;
        let mut face = vec![None; side * side];
        for s1 in 1..=self.segments {
            for s2 in 1..=s1 {
                self.face_vertex(&mut face, [v1, v2, v3], s1 - 1, s2 - 1);
                self.face_vertex(&mut face, [v1, v2, v3], s1, s2 - 1);
                self.face_vertex(&mut face, [v1, v2, v3], s1, s2);
                if s2 < s1 {
                    self.face_vertex(&mut face, [v1, v2, v3], s1 - 1, s2);
                }
            }
        }
    }

    /// `get_face_vertex`.
    fn face_vertex(
        &mut self,
        face: &mut [Option<usize>],
        [v1, v2, v3]: [usize; 3],
        s1: usize,
        s2: usize,
    ) -> usize {
        let at = s2 + s1 * (self.segments + 1);
        if let Some(found) = face[at] {
            return found;
        }
        let made = if s2 == 0 {
            self.edge_vertex(v1, v3, s1)
        } else if s1 == self.segments {
            self.edge_vertex(v3, v2, s2)
        } else if s2 == s1 {
            self.edge_vertex(v1, v2, s1)
        } else {
            // The face vertex takes its index before its parents are made.
            let new = self.next;
            self.next += 1;
            let parent1 = self.edge_vertex(v1, v3, s1);
            let parent2 = self.edge_vertex(v1, v2, s1);
            self.calculate_vertex(new, parent1, parent2, s1, s2);
            new
        };
        face[at] = Some(made);
        made
    }

    /// `get_edge_vertex`.
    fn edge_vertex(&mut self, v1: usize, v2: usize, segment: usize) -> usize {
        if segment == 0 {
            return v1;
        }
        if segment == self.segments {
            return v2;
        }
        let (low, high) = (v1.min(v2), v1.max(v2));
        let slot = 8 * low + high;
        let first = match self.edges[slot] {
            Some(first) => first,
            None => {
                let first = self.next;
                self.edges[slot] = Some(first);
                for cut in 1..self.segments {
                    let new = self.next;
                    self.next += 1;
                    self.calculate_vertex(new, low, high, self.segments, cut);
                }
                first
            }
        };
        let along = if v1 > v2 { self.segments - segment } else { segment };
        along + first - 1
    }

    /// `calculate_vertex`: the blend of two parents, normalized as
    /// `normalize3d` does (times the reciprocal of the length).
    fn calculate_vertex(
        &mut self,
        new: usize,
        parent1: usize,
        parent2: usize,
        count: usize,
        index: usize,
    ) {
        let w2 = index as f32 / count as f32;
        let w1 = 1.0 - w2;
        let (a, b) = (self.vertices[parent1], self.vertices[parent2]);
        let mut point: [f32; 3] = std::array::from_fn(|axis| w1 * a[axis] + w2 * b[axis]);
        let length = (point[0] * point[0] + point[1] * point[1] + point[2] * point[2]).sqrt();
        if length.abs() >= f32::EPSILON {
            let inverse = 1.0 / length;
            point = point.map(|axis| axis * inverse);
        }
        self.vertices[new] = point;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_direction_table_is_a_sixteen_segment_geosphere() {
        let table = &*RANDOM_DIRECTION_TABLE;
        assert_eq!(table.len(), 1026);
        // The octahedron first, then the first edge's cuts from +z toward +x.
        assert_eq!(table[0], [0.0, 0.0, 1.0]);
        assert_eq!(table[5], [0.0, 0.0, -1.0]);
        assert!((table[6][0] - 0.066_519).abs() < 1e-6 && table[6][1] == 0.0);
        assert!((table[6][2] - 0.997_785).abs() < 1e-6);
        assert!((table[7][0] - 0.141_421).abs() < 1e-6);
        for direction in table {
            let length = direction.iter().map(|axis| axis * axis).sum::<f32>().sqrt();
            assert!((length - 1.0).abs() < 1e-5, "{direction:?}");
        }
    }

    #[test]
    fn a_direction_is_the_table_entry_the_next_seed_picks() {
        let mut random = CeRandom(0);
        let seed = lcg_step(0);
        let expected = RANDOM_DIRECTION_TABLE[((seed >> 16) as usize * 1026) >> 16];
        assert_eq!(random.direction3d(), expected);
        assert_eq!(random.0, seed);
    }

    #[test]
    fn a_real_draw_takes_sixteen_bits_and_reaches_one() {
        // A seed whose next step has all of its high bits set draws 1.0
        // (times the inverse's rounding), which a 2^24 divisor never did.
        let mut random = CeRandom(0);
        let draw = random.next();
        assert_eq!(draw.to_bits(), high16_times_inverse_65535(lcg_step(0)).to_bits());
        assert_eq!(CeRandom(0).range(2.0, 4.0), 2.0 + draw * 2.0);
    }

    #[test]
    fn an_integer_range_multiplies_in_integers() {
        let mut random = CeRandom(7);
        let seed = lcg_step(7);
        assert_eq!(random.index(10), (((seed >> 16) * 10) >> 16) as usize);
        for seed in 0..2000u32 {
            assert!(CeRandom(seed).index(3) < 3);
        }
    }
}
