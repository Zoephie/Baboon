//! The app's preview load jobs and the versions each page asks them to read.

pub(in crate::app) mod changes;
pub(in crate::app) mod job;
pub(in crate::app::model_preview) mod jobs;
pub(in crate::app) mod live;
pub(in crate::app) mod settings;

#[cfg(test)]
mod tests;
