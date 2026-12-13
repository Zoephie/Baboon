//! Halo CE: firing a weapon's trigger from the preview panel, as
//! `weapon_trigger_fire` does to the weapon. A shot plays one of the
//! trigger's firing effects and lights the inputs `weapon_export_function_values`
//! gives the weapon's functions: its rate of fire, the ejection port, the
//! illumination, heat, and `firing` for the tick it fires and the next.
//!
//! Each tick `weapon_update` cools the heat, then runs each trigger: the
//! ejection port and illumination fall by the rates tool bakes (`sub_4A5930`:
//! a tick over the recovery time, or the whole of it in a tick when the time is
//! under 0.0001), and a shot then sets them back to 1, so the shot's own tick
//! ends at 1. The preview holds the weapon as the game holds an actor's (no
//! player owns it): heat stops at the overheated threshold, so it never
//! overheats, and it never ages. The rate of fire is the panel's scale A,
//! which is also what the firing effect is played at, falling by the
//! trigger's deceleration once it stops.
//!
//! Moved to `blam_sim::effects::halo1::firing`.

#[allow(unused_imports)]
pub use blam_sim::effects::halo1::firing::*;
