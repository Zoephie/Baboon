//! The games' linear congruential generator, and the ways each turns a state
//! into a number. The maps are kept apart: they differ in which bits they take
//! and whether they divide or multiply, and so in the last bit of what comes
//! out.

/// One step of the generator every game uses.
pub(in crate::app::model_preview) fn lcg_step(state: u32) -> u32 {
    state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223)
}

/// The state's high 16 bits.
pub(in crate::app::model_preview) fn high_bits(state: u32) -> u32 {
    state >> 16
}

/// The high 16 bits over 65536: `[0, 1)`.
pub(in crate::app::model_preview) fn high16_over_65536(state: u32) -> f32 {
    high_bits(state) as f32 / 65_536.0
}

/// The high 16 bits over 65535: `[0, 1]`.
pub(in crate::app::model_preview) fn high16_over_65535(state: u32) -> f32 {
    high_bits(state) as f32 / 65_535.0
}

/// The high 16 bits times the `f32` nearest 1/65535: `[0, 1]`, but rounded
/// as a product rather than a quotient.
pub(in crate::app::model_preview) fn high16_times_inverse_65535(state: u32) -> f32 {
    high_bits(state) as f32 * 1.525_902_2e-5
}

/// The high 24 bits over 2^24: `[0, 1)`.
pub(in crate::app::model_preview) fn high24_over_2_24(state: u32) -> f32 {
    (state >> 8) as f32 / 16_777_216.0
}

/// A stand-in for `real_random`, new each frame and each call site: `time`'s
/// bits and `salt` hashed, then [`high24_over_2_24`]. Not a game generator;
/// the shield and Reach's composite use it for draws that change every frame.
pub(in crate::app::model_preview) fn hashed_real(time: f32, salt: u32) -> f32 {
    let mut bits = time.to_bits() ^ salt.wrapping_mul(0x9E37_79B9);
    bits ^= bits >> 16;
    bits = bits.wrapping_mul(0x7FEB_352D);
    bits ^= bits >> 15;
    bits = bits.wrapping_mul(0x846C_A68B);
    bits ^= bits >> 16;
    high24_over_2_24(bits)
}

/// The seeds of the `index`th strip or tracer: the generator seeded by a hash
/// of `index`, stepped once for each seed, each read by [`high24_over_2_24`].
pub(in crate::app::model_preview) fn indexed_seeds<const N: usize>(index: usize) -> [f32; N] {
    let mut random = (index as u32).wrapping_mul(2_654_435_761) | 1;
    std::array::from_fn(|_| {
        random = lcg_step(random);
        high24_over_2_24(random)
    })
}

/// `real_internal_random_range`'s generator, seeded so a preview repeats.
#[derive(Debug, Clone, Copy)]
pub(in crate::app::model_preview) struct Random(pub(in crate::app::model_preview) u32);

impl Random {
    pub(in crate::app::model_preview) fn next(&mut self) -> f32 {
        self.0 = lcg_step(self.0);
        high16_over_65535(self.0)
    }

    /// `_random`: the next state's high 16 bits, which [`Self::next`] scales.
    pub(in crate::app::model_preview) fn bits(&mut self) -> u32 {
        self.0 = lcg_step(self.0);
        high_bits(self.0)
    }

    pub(in crate::app::model_preview) fn range(&mut self, low: f32, high: f32) -> f32 {
        low + (high - low) * self.next()
    }

    /// A direction picked evenly over the sphere ([`random_direction3d`]).
    pub(in crate::app::model_preview) fn direction(&mut self) -> [f32; 3] {
        random_direction3d(|| self.next())
    }
}

/// `random_direction3d`: a direction picked evenly over the sphere from two of
/// `next`'s draws in `0..1`, a height and then a turn. `-1 + 2n` and `2n - 1`
/// (and `0 + τn` and `nτ`) round alike, so every game's draws go through it.
pub(in crate::app::model_preview) fn random_direction3d(mut next: impl FnMut() -> f32) -> [f32; 3] {
    let z = next() * 2.0 - 1.0;
    let (sin, cos) = (next() * std::f32::consts::TAU).sin_cos();
    let flat = (1.0 - z * z).max(0.0).sqrt();
    [flat * cos, flat * sin, z]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashed_real_moves_with_time_and_call() {
        let a = hashed_real(1.0, 0);
        assert!((0.0..1.0).contains(&a));
        assert_ne!(a, hashed_real(1.0, 1));
        assert_ne!(a, hashed_real(2.0, 0));
    }

    /// The shared sphere draw gives the bits each game's own spelling gave:
    /// `range(-1, 1)` and `range(0, τ)` against `2n - 1` and `nτ`.
    #[test]
    fn a_random_direction_rounds_as_the_ranges_did() {
        for seed in 0..4096 {
            let (mut shared, mut ranged) = (Random(seed), Random(seed));
            let z = ranged.range(-1.0, 1.0);
            let around = ranged.range(0.0, std::f32::consts::TAU);
            let ring = (1.0 - z * z).max(0.0).sqrt();
            let expected = [ring * around.cos(), ring * around.sin(), z];
            assert_eq!(shared.direction().map(f32::to_bits), expected.map(f32::to_bits), "seed {seed}");
        }
    }

    #[test]
    fn the_generator_steps_as_the_games_do() {
        assert_eq!(lcg_step(0), 1_013_904_223);
        assert_eq!(lcg_step(1), 1_015_568_748);
        assert_eq!(lcg_step(u32::MAX), 1_012_239_698);
    }

    #[test]
    fn each_map_keeps_its_bits_at_the_ends() {
        assert_eq!(
            high16_over_65536(0xFFFF_FFFF).to_bits(),
            (65_535.0f32 / 65_536.0).to_bits()
        );
        assert_eq!(high16_over_65535(0xFFFF_FFFF), 1.0);
        assert_eq!(
            high24_over_2_24(0xFFFF_FFFF).to_bits(),
            (16_777_215.0f32 / 16_777_216.0).to_bits()
        );
        assert_eq!(high24_over_2_24(0), 0.0);
        for map in [
            high16_over_65536,
            high16_over_65535,
            high16_times_inverse_65535,
        ] {
            assert_eq!(map(0), 0.0);
            assert_eq!(
                map(0xFFFF),
                0.0,
                "the low 16 bits never reach the 16-bit maps"
            );
        }
    }

    /// Maps that look alike give different bits, which is why they are kept.
    #[test]
    fn maps_that_look_alike_disagree() {
        let differs = (0..=u16::MAX)
            .map(|high| u32::from(high) << 16)
            .find(|&state| {
                high16_over_65535(state).to_bits() != high16_times_inverse_65535(state).to_bits()
            });
        assert!(
            differs.is_some(),
            "dividing by 65535 and multiplying by its inverse part somewhere"
        );
        assert_ne!(
            high16_over_65536(0x8000_0000),
            high16_over_65535(0x8000_0000)
        );
        assert_ne!(
            high24_over_2_24(0x0000_0100),
            high16_over_65536(0x0000_0100)
        );
    }
}
