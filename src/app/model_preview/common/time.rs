//! Game time: how many ticks a second the games' clocks count.

/// The games' 30 ticks a second, which their animations play at too: no tag
/// carries an animation rate, and the engine (and the JMA header the extractor
/// writes) is a fixed 30 Hz. Reach's cloth and antennas tick at it as well
/// \[inferred\]: the rate comes from `game_options +12` (the 360's
/// `game_time_initialize_for_new_map`, 0x82D7A998), which was not read for
/// MCC; 30 is the 360's, and the antennas' fixed step, 0.0333 a tick, is a
/// 30th of a second.
pub(in crate::app::model_preview) const TICKS_PER_SECOND: f32 = 30.0;
