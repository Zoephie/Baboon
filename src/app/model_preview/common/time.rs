//! Game time: how many ticks a second the games' clocks count.

/// The games' 30 ticks a second, which their animations play at too: no tag
/// carries an animation rate, and the engine (and the JMA header the extractor
/// writes) is a fixed 30 Hz. Reach's cloth and antennas tick at it as well
/// \[inferred\]: the rate comes from `game_options +12` (the 360's
/// `game_time_initialize_for_new_map`, 0x82D7A998), which was not read for
/// MCC; 30 is the 360's, and the antennas' fixed step, 0.0333 a tick, is a
/// 30th of a second.
pub(in crate::app::model_preview) const TICKS_PER_SECOND: f32 = 30.0;

/// With `BABOON_TIMING_LOG=1`: the 20 slowest of `timed`, by name, under
/// `label`, and their total. Nothing otherwise.
#[cfg(test)]
pub(in crate::app::model_preview) fn timing_log(label: &str, timed: &mut [(String, std::time::Duration)]) {
    if std::env::var_os("BABOON_TIMING_LOG").is_none() {
        return;
    }
    let total: std::time::Duration = timed.iter().map(|(_, time)| *time).sum();
    timed.sort_by_key(|(_, time)| std::cmp::Reverse(*time));
    eprintln!("TIMING {label}: {} items, {:.3} ms in all; the slowest:", timed.len(), total.as_secs_f64() * 1000.0);
    for (name, time) in timed.iter().take(20) {
        eprintln!("TIMING {label}   {:.3} ms  {name}", time.as_secs_f64() * 1000.0);
    }
}
