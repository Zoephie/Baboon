//! Halo CE's transition functions, which lights and object functions evaluate.

use super::options::{CeOption, TransitionFunction};

/// `transition_function_build_table`: a byte per step of 1023.
fn transition_table(function: TransitionFunction) -> [u8; 1024] {
    std::array::from_fn(|at| {
        let x = at as f32 * 0.000_977_517_1;
        let y = match function {
            TransitionFunction::Early => x.powf(0.5),
            TransitionFunction::VeryEarly => x.powf(0.25),
            TransitionFunction::Late => x.powi(2),
            TransitionFunction::VeryLate => x.powi(4),
            // Linear has a table built as the game builds it, and never read.
            TransitionFunction::Linear | TransitionFunction::Cosine => ((x * std::f32::consts::PI - std::f32::consts::FRAC_PI_2).sin() + 1.0) * 0.5,
        };
        ((y * 255.0) as i32).clamp(0, 255) as u8
    })
}

/// `transition_function_evaluate`: linear as it is, the rest read from their
/// tables between neighbours.
pub(in crate::app::model_preview) fn transition_evaluate(
    function: TransitionFunction,
    value: f32,
) -> f32 {
    // NaN goes to zero as the game's comparisons send it.
    let value = if value >= 0.0 { value.min(1.0) } else { 0.0 };
    if function == TransitionFunction::Linear {
        return value;
    }
    static TABLES: std::sync::OnceLock<[[u8; 1024]; 6]> = std::sync::OnceLock::new();
    let table = &TABLES.get_or_init(|| {
        std::array::from_fn(|number| {
            transition_table(TransitionFunction::from_number(number).unwrap_or_default())
        })
    })[function.number()];
    let scaled = value * 1023.0;
    // MCC's `transition_function_evaluate` (tag_test `sub_7B4140`) takes the
    // index with x87 `fistp`, which rounds half to even, so `scaled - 0.5`
    // lands on the step below `scaled` and the fraction below matches it.
    let index = (scaled - 0.5).round_ties_even() as i32;
    let fraction = scaled % 1.0;
    let at = |index: i32| f32::from(table[index.clamp(0, 1023) as usize]) * 0.003_921_569;
    if index == 1023 {
        at(1023)
    } else {
        at(index) * (1.0 - fraction) + at(index + 1) * fraction
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use TransitionFunction::{Early, Late, Linear, VeryLate};

    fn table(function: TransitionFunction) -> [u8; 1024] {
        transition_table(function)
    }

    #[test]
    fn a_value_blends_the_step_it_lies_in() {
        // 10.3 steps along: table[10] to table[11], three tenths of the way.
        let value = 10.3 / 1023.0;
        let scaled = value * 1023.0;
        let fraction = scaled % 1.0;
        let t = table(Late);
        let expected = f32::from(t[10]) * 0.003_921_569 * (1.0 - fraction)
            + f32::from(t[11]) * 0.003_921_569 * fraction;
        assert!((transition_evaluate(Late, value) - expected).abs() < 1e-6);
    }

    #[test]
    fn a_value_moves_smoothly_across_half_a_step() {
        for (function, _) in &TransitionFunction::NAMED[1..] {
            let function = *function;
            for step in [10.0f32, 200.0, 700.0] {
                let below = (step + 0.5 - 1e-4) / 1023.0;
                let above = (step + 0.5 + 1e-4) / 1023.0;
                let jump =
                    (transition_evaluate(function, below) - transition_evaluate(function, above)).abs();
                assert!(jump < 1e-3, "function {function:?} at {step}: {jump}");
            }
        }
    }

    #[test]
    fn transitions_read_their_tables_and_linear_reads_none() {
        assert_eq!(transition_evaluate(Linear, 0.3), 0.3);
        assert_eq!(transition_evaluate(Linear, 1.7), 1.0);
        assert_eq!(transition_evaluate(Linear, f32::NAN), 0.0);
        // Squared, a byte to the step: near enough a quarter at a half.
        assert!((transition_evaluate(Late, 0.5) - 0.25).abs() < 0.01);
        assert!((transition_evaluate(Early, 0.25) - 0.5).abs() < 0.01);
        assert_eq!(transition_evaluate(VeryLate, 0.0), 0.0);
    }
}
