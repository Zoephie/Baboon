//! Baboon's key policy for blam-shade's disk cache of shader translations
//! (TAG-LOAD step 3): the files go in Baboon's data folder (tests: the temp
//! folder, so no test fills the developer's cache), and the translator's
//! version is this executable (its size and modification time), so a new
//! build of Baboon misses everything.

use blam_shade::translate::translation_cache::{CachePolicy, set_policy, stamp_of};

/// Install the policy, once a process: before anything translates.
pub(in crate::app::model_preview) fn install() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let translator_stamp = std::env::current_exe().map_or(0, |exe| stamp_of(&exe));
        set_policy(CachePolicy { folder: folder(), translator_stamp });
    });
}

fn folder() -> std::path::PathBuf {
    #[cfg(test)]
    {
        std::env::temp_dir().join("baboon-tests").join("shader_translations")
    }
    #[cfg(not(test))]
    {
        crate::core::storage::data_path("shader_translations")
    }
}
