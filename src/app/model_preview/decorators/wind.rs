//! The wind a decorator sways in: a `.wind` tag, of which the preview's
//! decorator material reads the gust noise its shader samples (the wgpu
//! decorator draws run the wind themselves, `next::games::halo4::decorators`).
//!
//! A level names its wind; a set on its own has none, so the preview blows
//! the globals' `default wind settings`.

use crate::app::model_preview::load::TagReader;
use blam_tags::TagFile;

/// A `.wind` tag's path and gust noise.
#[derive(Debug, Clone)]
pub(crate) struct WindDefinition {
    pub path: String,
    /// The gust noise the vertex shader samples; empty for the
    /// rasterizer globals' default.
    pub gust_bitmap: String,
}

impl WindDefinition {
    /// The globals' default wind, if the kit has one that reads.
    pub(in crate::app::model_preview) fn default_for(reader: &TagReader) -> Option<Self> {
        let globals = reader.load("globals\\globals", "globals", *b"matg").ok()?;
        let path = globals
            .root()
            .read_tag_ref_path("default wind settings")?
            .trim()
            .to_owned();
        let wind = reader.load(&path, "wind", *b"wind").ok()?;
        Some(Self::read(&wind, path))
    }

    fn read(tag: &TagFile, path: String) -> Self {
        Self {
            path,
            gust_bitmap: tag
                .root()
                .read_tag_ref_path("gust noise bitmap")
                .map(|path| path.trim().to_owned())
                .unwrap_or_default(),
        }
    }
}
