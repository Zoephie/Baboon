//! A material's animated values and the clocks that drive them.

use super::FunctionValues;
use blam_tags::tag_function::FunctionType;

/// Which part of a constant an animation writes, as `update_constants` does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Gen3Animated {
    First,
    Second,
    ScaleUniform,
    Third,
    Fourth,
    Color,
    /// Which of a bitmap's images binds.
    Frame,
}

/// One of a shader's `animated parameters`.
#[derive(Debug)]
pub(crate) struct Gen3Animation {
    pub(crate) uniform: String,
    pub(crate) writes: Gen3Animated,
    pub(crate) function: blam_tags::TagFunction,
    pub(crate) input: String,
    pub(crate) range: String,
    pub(crate) period: f32,
    /// Which input names run on the clock, by game and shader.
    pub(crate) clock: Gen3Clock,
}

/// How `evaluate_function` reads an animated parameter's input when it names
/// the clock rather than an object function.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Gen3Clock {
    /// Halo 3 (`evaluate_function`, March 2007 build): `unique_id` is time
    /// shifted by the object's index, so like objects run out of step.
    #[default]
    IndexShift,
    /// ODST (`sub_140946C30`): `unique_id` shifted by the object's index
    /// times 1.37317.
    ScaledIndexShift,
    /// An ODST screen shader (`sub_14096D0E0`): `time` and `render_time` are
    /// the clock as well.
    ScaledIndexScreen,
    /// Reach (MCC `sub_140816D50`, the 360's `evaluate_function`
    /// 0x826d8ce0): `unique_id` is the object's index times 1.37317, which
    /// only a periodic function adds to the clock; any other holds it still.
    PeriodicIndexShift,
}

impl Gen3Clock {
    /// Seconds `unique_id` runs ahead for the object of `owner`, or none if
    /// `input` is not a clock here. The game uses the object's datum index;
    /// the preview's owner (0 the opened object) stands in for it.
    fn phase(self, input: &str, owner: u16) -> Option<f32> {
        let owner = f32::from(owner);
        match (self, input) {
            (Self::IndexShift, "unique_id") => Some(owner),
            (
                Self::ScaledIndexShift | Self::ScaledIndexScreen | Self::PeriodicIndexShift,
                "unique_id",
            ) => Some(owner * 1.37317),
            (Self::ScaledIndexScreen, "time" | "render_time") => Some(0.0),
            _ => None,
        }
    }
}

impl Gen3Animation {
    /// `evaluate_function`: an object's named values, or else time around a
    /// period, which only a periodic function runs past 1.
    pub(super) fn sample(
        &self,
        time: f32,
        owner: u16,
        values: Option<&FunctionValues>,
    ) -> (f32, f32) {
        // `object_get_function_value`: no name at all reads full, so a parameter
        // with an input and no range runs on its function's upper curve.
        let named = |name: &str| {
            if name.is_empty() {
                return 1.0;
            }
            values
                .and_then(|values| values.get(name))
                .copied()
                .unwrap_or(0.0)
        };
        let phase = self.clock.phase(&self.input, owner);
        if phase.is_none() && (!self.input.is_empty() || !self.range.is_empty()) {
            return (named(&self.input), named(&self.range));
        }
        let periodic = self.function.function_type() == FunctionType::Periodic;
        let input = match (self.clock, phase) {
            (Gen3Clock::PeriodicIndexShift, Some(phase))
                if self.input == "unique_id" && !periodic =>
            {
                phase
            }
            _ => (time + phase.unwrap_or(0.0)) / self.period,
        };
        if periodic {
            (input, 0.0)
        } else {
            (input.rem_euclid(1.0), 0.0)
        }
    }

    /// Write this into `value`, the constant as it stands.
    pub(crate) fn apply(
        &self,
        value: &mut [f32; 4],
        time: f32,
        owner: u16,
        values: Option<&FunctionValues>,
    ) {
        let (input, range) = self.sample(time, owner, values);
        if self.writes == Gen3Animated::Color {
            let color = self.function.evaluate_color(input, range);
            value[..3].copy_from_slice(&[color.red, color.green, color.blue]);
            return;
        }
        let output = self.function.evaluate(input, range);
        match self.writes {
            Gen3Animated::ScaleUniform => value[..2].fill(output),
            Gen3Animated::First => value[0] = output,
            Gen3Animated::Second => value[1] = output,
            Gen3Animated::Third => value[2] = output,
            Gen3Animated::Fourth => value[3] = output,
            // Written above; and a frame picks an image, no constant.
            Gen3Animated::Color | Gen3Animated::Frame => {}
        }
    }

    /// `render_method_submit_volatile_per_node`'s choice among `count` images.
    pub(crate) fn frame(
        &self,
        count: usize,
        time: f32,
        owner: u16,
        values: Option<&FunctionValues>,
    ) -> usize {
        // A bitmap with no images has only the first to name.
        if count == 0 {
            return 0;
        }
        let (input, range) = self.sample(time, owner, values);
        let frame = (self.function.evaluate(input, range) % count as f32).floor() as isize;
        frame.clamp(0, count as isize - 1) as usize
    }

    /// Whether this moves with no one touching the object: as [`Self::sample`]
    /// reads it, when it runs on the clock, because it names nothing or its
    /// input is one of the clock's names here. Reach's `unique_id` on a
    /// function that is not periodic is a fixed phase, which holds still.
    pub(crate) fn moves(&self) -> bool {
        if self.function.as_constant().is_some() {
            return false;
        }
        // The owner only shifts the phase; whether the input is a clock
        // does not depend on it.
        if self.clock.phase(&self.input, 0).is_some() {
            let periodic = self.function.function_type() == FunctionType::Periodic;
            return !(self.clock == Gen3Clock::PeriodicIndexShift && self.input == "unique_id" && !periodic);
        }
        self.input.is_empty() && self.range.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A bitmap with no images names the first rather than clamping into an
    /// empty range, which panics.
    #[test]
    fn a_frame_among_no_images_is_the_first() {
        use blam_tags::tag_function::{FunctionEncoding, H2Function};
        let function = H2Function::new(FunctionType::Identity);
        let animation = Gen3Animation {
            uniform: String::new(),
            writes: Gen3Animated::Frame,
            function: blam_tags::TagFunction::parse_encoded(
                FunctionEncoding::H2,
                &function.to_bytes(),
            )
            .unwrap(),
            input: String::new(),
            range: String::new(),
            period: 1.0,
            clock: Gen3Clock::IndexShift,
        };
        assert_eq!(animation.frame(0, 0.5, 0, None), 0);
    }
}

#[cfg(test)]
mod sample_tests {
    use crate::app::model_preview::gen3::shaders::*;

    fn animation(input: &str, range: &str) -> Gen3Animation {
        Gen3Animation {
            uniform: String::new(),
            writes: Gen3Animated::First,
            function: blam_tags::TagFunction::parse(&[0; 32]).unwrap(),
            input: input.to_owned(),
            range: range.to_owned(),
            period: 1.0,
            clock: Gen3Clock::IndexShift,
        }
    }

    #[test]
    fn an_empty_name_beside_a_named_one_reads_full() {
        let values = FunctionValues::from([("power".to_owned(), 0.25), ("heat".to_owned(), 0.5)]);
        let values = Some(&values);
        assert_eq!(animation("power", "").sample(0.0, 0, values), (0.25, 1.0));
        assert_eq!(animation("", "heat").sample(0.0, 0, values), (1.0, 0.5));
        assert_eq!(
            animation("power", "heat").sample(0.0, 0, values),
            (0.25, 0.5)
        );
        assert_eq!(animation("missing", "").sample(0.0, 0, values), (0.0, 1.0));
    }

    #[test]
    fn render_time_is_the_clock_only_in_odst_screen_shaders() {
        let values = FunctionValues::new();
        let mut timed = animation("render_time", "");
        assert_eq!(
            timed.sample(0.25, 0, Some(&values)),
            (0.0, 1.0),
            "an object function, and none is set"
        );
        timed.clock = Gen3Clock::ScaledIndexShift;
        assert_eq!(timed.sample(0.25, 0, Some(&values)), (0.0, 1.0));
        timed.clock = Gen3Clock::ScaledIndexScreen;
        assert_eq!(timed.sample(0.25, 0, Some(&values)), (0.25, 0.0));
    }

    #[test]
    fn unique_id_runs_each_object_out_of_step() {
        let mut unique = animation("unique_id", "");
        unique.period = 4.0;
        assert_eq!(unique.sample(1.0, 0, None), (0.25, 0.0));
        assert_eq!(
            unique.sample(1.0, 2, None),
            (0.75, 0.0),
            "Halo 3: time plus the object's index"
        );
        unique.clock = Gen3Clock::ScaledIndexShift;
        assert_eq!(unique.sample(1.0, 2, None).0, (1.0 + 2.0 * 1.37317) / 4.0);
    }

    #[test]
    fn reachs_unique_id_holds_still_unless_the_function_is_periodic() {
        let mut unique = animation("unique_id", "");
        unique.period = 4.0;
        unique.clock = Gen3Clock::PeriodicIndexShift;
        let held = (2.0f32 * 1.37317).rem_euclid(1.0);
        assert_eq!(unique.sample(1.0, 2, None), (held, 0.0));
        assert_eq!(unique.sample(3.0, 2, None), (held, 0.0), "no time in it");
        unique.clock = Gen3Clock::ScaledIndexShift;
        assert_ne!(
            unique.sample(1.0, 2, None),
            unique.sample(3.0, 2, None),
            "ODST's runs on"
        );
    }

    /// A Reach structure instance's draw reads its own index (masked to 12
    /// bits by the caller), well past a byte: forge_halo's pine, instance
    /// 1386, holds its tint at `frac(1386 × 1.37317)`.
    #[test]
    fn reachs_unique_id_reads_a_structure_instance_index() {
        let mut unique = animation("unique_id", "");
        unique.period = 4.0;
        unique.clock = Gen3Clock::PeriodicIndexShift;
        let held = (1386.0f32 * 1.37317).rem_euclid(1.0);
        assert_eq!(unique.sample(1.0, 1386, None), (held, 0.0));
        assert_ne!(unique.sample(1.0, 1386, None), unique.sample(1.0, 0, None), "instances differ");
    }

    /// Whatever `sample` runs on the clock moves, so the viewport keeps
    /// repainting it; an object function's input waits on the object.
    #[test]
    fn a_parameter_moves_exactly_when_it_runs_on_the_clock() {
        assert!(animation("", "").moves(), "nothing named");
        assert!(!animation("power", "").moves(), "an object function");
        let mut unique = animation("unique_id", "");
        for (clock, moves) in [
            (Gen3Clock::IndexShift, true),
            (Gen3Clock::ScaledIndexShift, true),
            (Gen3Clock::ScaledIndexScreen, true),
            (Gen3Clock::PeriodicIndexShift, false),
        ] {
            unique.clock = clock;
            assert_eq!(unique.moves(), moves, "unique_id on {clock:?}");
        }
        let mut timed = animation("time", "");
        for (clock, moves) in [
            (Gen3Clock::IndexShift, false),
            (Gen3Clock::ScaledIndexShift, false),
            (Gen3Clock::ScaledIndexScreen, true),
            (Gen3Clock::PeriodicIndexShift, false),
        ] {
            timed.clock = clock;
            assert_eq!(timed.moves(), moves, "time on {clock:?}");
        }
    }

    #[test]
    fn nothing_named_runs_on_time() {
        assert_eq!(animation("", "").sample(0.25, 0, None), (0.25, 0.0));
    }
}
