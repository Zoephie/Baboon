//! Halo CE's `seed_random`: one linear congruential seed, and the draws its
//! effects, particle systems, contrails, flags and widgets make from it.
//!
//! Each draw follows the game's `random_math.c`: the real draws take the
//! seed's high 16 bits times the `f32` nearest 1/65535 (`real_seed_random`,
//! HCEX 0x83722F58, constant 0x37800080), the integer range multiplies those
//! 16 bits in integers (`seed_random_range`, HCEX 0x83723008), and a random
//! direction is one entry of a table of geosphere vertices
//! (`seed_random_direction3d`, HCEX 0x83723080, MCC tag_test `sub_7B42A0`).
//!
//! Moved to `blam_sim::effects::halo1::random`.

#[allow(unused_imports)]
pub use blam_sim::effects::halo1::random::*;
