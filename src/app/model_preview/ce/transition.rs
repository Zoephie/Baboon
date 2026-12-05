//! Halo CE's transition functions, which lights and object functions evaluate.

/// `transition_function_build_table`: a byte per step of 1023.
fn transition_table(function: i32) -> [u8; 1024] {
    std::array::from_fn(|at| {
        let x = at as f32 * 0.000_977_517_1;
        let y = match function {
            1 => x.powf(0.5),
            2 => x.powf(0.25),
            3 => x.powi(2),
            4 => x.powi(4),
            _ => ((x * std::f32::consts::PI - std::f32::consts::FRAC_PI_2).sin() + 1.0) * 0.5,
        };
        ((y * 255.0) as i32).clamp(0, 255) as u8
    })
}

/// `transition_function_evaluate`: linear as it is, the rest read from their
/// tables between neighbours.
pub(in crate::app::model_preview) fn transition_evaluate(function: i32, value: f32) -> f32 {
    // NaN goes to zero as the game's comparisons send it.
    let value = if value >= 0.0 { value.min(1.0) } else { 0.0 };
    if !(1..=5).contains(&function) {
        return value;
    }
    static TABLES: std::sync::OnceLock<[[u8; 1024]; 6]> = std::sync::OnceLock::new();
    let table = &TABLES
        .get_or_init(|| std::array::from_fn(|function| transition_table(function as i32)))
        [function as usize];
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

    fn table(function: i32) -> [u8; 1024] {
        transition_table(function)
    }

    #[test]
    fn a_value_blends_the_step_it_lies_in() {
        // 10.3 steps along: table[10] to table[11], three tenths of the way.
        let value = 10.3 / 1023.0;
        let scaled = value * 1023.0;
        let fraction = scaled % 1.0;
        let t = table(3);
        let expected = f32::from(t[10]) * 0.003_921_569 * (1.0 - fraction)
            + f32::from(t[11]) * 0.003_921_569 * fraction;
        assert!((transition_evaluate(3, value) - expected).abs() < 1e-6);
    }

    #[test]
    fn a_value_moves_smoothly_across_half_a_step() {
        for function in 1..=5 {
            for step in [10.0f32, 200.0, 700.0] {
                let below = (step + 0.5 - 1e-4) / 1023.0;
                let above = (step + 0.5 + 1e-4) / 1023.0;
                let jump =
                    (transition_evaluate(function, below) - transition_evaluate(function, above)).abs();
                assert!(jump < 1e-3, "function {function} at {step}: {jump}");
            }
        }
    }

    #[test]
    fn transitions_read_their_tables_and_linear_reads_none() {
        assert_eq!(transition_evaluate(0, 0.3), 0.3);
        assert_eq!(transition_evaluate(0, 1.7), 1.0);
        assert_eq!(transition_evaluate(0, f32::NAN), 0.0);
        // Squared, a byte to the step: near enough a quarter at a half.
        assert!((transition_evaluate(3, 0.5) - 0.25).abs() < 0.01);
        assert!((transition_evaluate(1, 0.25) - 0.5).abs() < 0.01);
        assert_eq!(transition_evaluate(4, 0.0), 0.0);
    }
}
