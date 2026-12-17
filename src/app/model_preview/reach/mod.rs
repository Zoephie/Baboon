//! Reach: its load rules, and test hosts for its engine halves (blam-sim) that still read through the preview's
//! kits. Its renderer is blam-render's `*_reach` modules.

#[cfg(test)]
mod ik;
#[cfg(test)]
mod lights;
pub(in crate::app::model_preview) mod rules;
#[cfg(test)]
mod shadow;

#[cfg(test)]
mod camo_tests;
