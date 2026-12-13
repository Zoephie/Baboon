//! Halo CE's enum options, read by the name the tag stores, never by number.
//!
//! [`ce_options!`] declares a fieldless enum with each variant's option name,
//! in the definition's list order; [`CeOption::read`] resolves a tag's option
//! by that name, and [`CeOption::number`] gives back its place in the list,
//! which is what the game's tables and the shaders' macros switch on.
//!
//! Moved to `blam_sim::effects::halo1::options`.

#[allow(unused_imports)]
pub use blam_sim::effects::halo1::options::*;
