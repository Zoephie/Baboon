//! What one preview load reads tags through: the engine's per-load reader
//! ([`TagLoader`]) as blam-render makes it (`blam_render::host::loader_for`:
//! the tag store's instance table through Baboon's render host, with the
//! renderer's load state: the source, the kit's root and the material
//! resolver's caches).

#[cfg(test)]
use std::sync::Arc;

#[cfg(test)]
use blam_tags::TagFile;
use blam_render::host::RenderLoader as _;
use blam_sim::tag_files::tag_loader::TagLoader;
use crate::core::source::TagSource;

/// The source a preview load reads from: the engine's [`TagLoader`], which
/// keeps the tags the load has read, its notes and its render method and
/// bitmap caches, over the renderer's load state. Made when a load starts
/// and dropped when it ends, so an edit or a reload never sees a tag read
/// before it.
///
/// A loader the simulation hands back answers the preview's own questions
/// through [`PreviewLoader`].
pub(in crate::app) struct TagReader(TagLoader);

impl std::ops::Deref for TagReader {
    type Target = TagLoader;

    fn deref(&self) -> &TagLoader {
        &self.0
    }
}

/// What the engine's feature readers read through
/// ([`LoadCx`](blam_sim::tag_files::object_load::load_cx::LoadCx)): the load's
/// own [`TagLoader`].
impl std::borrow::Borrow<TagLoader> for TagReader {
    fn borrow(&self) -> &TagLoader {
        &self.0
    }
}

impl TagReader {
    /// A reader for everything a preview reads, Game Shaders' share too.
    pub(in crate::app::model_preview) fn new(source: &TagSource) -> Self {
        Self::with_game_shaders(source, true)
    }

    /// The engine's loader this reader wraps (for a renderer that takes a
    /// [`TagLoader`]).
    #[cfg(test)]
    pub(in crate::app::model_preview) fn into_loader(self) -> TagLoader {
        self.0
    }

    /// A reader for a preview with Game Shaders as `game_shaders` says
    /// ([`TagLoader::game_shaders`]): through the tag store's instance table,
    /// in the load scope of the thread reading.
    pub(in crate::app::model_preview) fn with_game_shaders(
        source: &TagSource,
        game_shaders: bool,
    ) -> Self {
        // Before anything translates through this reader (Halo 4's passes,
        // now blam-render's, no longer install it themselves).
        crate::app::model_preview::common::shader_cache_policy::install();
        super::render_host::install_render_host();
        Self(blam_render::host::loader_for(source, game_shaders))
    }

    /// The source the load reads ([`PreviewLoader::source`]).
    pub(in crate::app::model_preview) fn source(&self) -> &TagSource {
        self.0.source()
    }

    /// The reader, for a source whose editing kit's root is `kit_root`: the
    /// folder its tools and source files live in, which the kit names when
    /// its tags folder isn't the root's own `tags`.
    pub(in crate::app::model_preview) fn with_kit_root(mut self, kit_root: Option<std::path::PathBuf>) -> Self {
        blam_render::host::set_kit_root(&mut self.0, kit_root);
        self
    }

    /// [`PreviewLoader::kit_root`].
    #[cfg(test)]
    pub(in crate::app::model_preview) fn kit_root(&self) -> Option<std::path::PathBuf> {
        self.0.kit_root()
    }

    /// [`PreviewLoader::with_resolve_caches`].
    #[cfg(test)]
    pub(in crate::app::model_preview) fn with_resolve_caches<R>(
        &self,
        use_caches: impl FnOnce(&mut crate::app::model_preview::materials::ResolveCaches) -> R,
    ) -> R {
        self.0.with_resolve_caches(use_caches)
    }

    /// The kit's game's load rules: the simulation's
    /// ([`TagLoader::rules`]) with the preview's own.
    pub(in crate::app::model_preview) fn rules(&self) -> &'static super::GameRules {
        self.0.game_rules()
    }
}

/// What the preview keeps beside a loader, asked of the loader itself: a
/// loader the simulation hands back (Halo 4's particle material and light
/// volume readers are its `SimRules`' entries) is one blam-render made, with
/// its load state. The source, kit root and resolve caches are blam-render's
/// ([`blam_render::host::RenderLoader`]); the preview adds its game rules.
pub(in crate::app::model_preview) trait PreviewLoader {
    /// The kit's game's load rules: the simulation's
    /// ([`TagLoader::rules`]) with the preview's own.
    fn game_rules(&self) -> &'static super::GameRules;
}

impl PreviewLoader for TagLoader {
    fn game_rules(&self) -> &'static super::GameRules {
        super::rules(self.source().game())
    }
}

/// blam-shade reads a kit's shader source through the reader, as through
/// any loader blam-render made ([`blam_render::host::LoaderSources`]).
impl blam_shade::ShaderSources for TagReader {
    fn hlsl_include(&self, path: &str) -> Option<Vec<u8>> {
        blam_render::host::LoaderSources(&self.0).hlsl_include(path)
    }

    fn render_method_definition(&self, path: &str) -> Option<blam_tags::render_method::RenderMethodDefinition> {
        blam_render::host::LoaderSources(&self.0).render_method_definition(path)
    }

    fn material_shader_files(&self, path: &str) -> Result<Vec<(String, Vec<u8>)>, String> {
        blam_render::host::LoaderSources(&self.0).material_shader_files(path)
    }

    fn loose_root(&self) -> Option<std::path::PathBuf> {
        self.source().loose_root().map(std::path::Path::to_path_buf)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::harness::kit::kit_root;
    use crate::core::game::GameId;

    fn reader() -> TagReader {
        TagReader::new(&TagSource::LooseFolder {
            root: std::env::temp_dir().join("baboon-tag-reader-test-missing-root"),
            game: None,
            definitions_root: crate::core::bundled::locate_definitions_root(),
        })
    }

    #[test]
    fn a_gen3_bitmap_asked_for_again_is_not_decoded_again() {
        let reader = reader();
        let decodes = std::cell::Cell::new(0);
        let decode = || {
            decodes.set(decodes.get() + 1);
            None
        };
        for _ in 0..3 {
            assert!(reader.gen3_bitmap("bitmaps\\flare", 0, 0, decode).is_none());
        }
        assert_eq!(decodes.get(), 1, "a failed decode is kept too");
        reader.gen3_bitmap("bitmaps\\flare", 1, 0, decode);
        reader.gen3_bitmap("bitmaps\\flare", 0, 1, decode);
        assert_eq!(decodes.get(), 3, "another image or shape decodes anew");
    }

    #[test]
    fn a_failure_is_read_once_and_fails_the_same_again() {
        let reader = reader();
        let first = reader
            .load("objects\\missing\\missing", "biped", *b"bipd")
            .unwrap_err()
            .to_string();
        assert_eq!(reader.read_count(), 1, "the failure is kept");
        let again = reader
            .load("objects\\missing\\missing", "biped", *b"bipd")
            .unwrap_err()
            .to_string();
        assert_eq!(first, again);
        assert_eq!(
            format!(
                "{:#}",
                reader
                    .load("objects\\missing\\missing", "biped", *b"bipd")
                    .unwrap_err()
            ),
            first
        );
    }

    /// A note a deep reader records reaches the load once, however often
    /// it is said, and is gone once taken (owner answer 10: dropped H4 and
    /// Reach failures become panel notes).
    #[test]
    fn a_note_is_kept_once_and_taken_once() {
        let reader = reader();
        reader.note("the lens flare pass did not translate");
        reader.note("the lens flare pass did not translate");
        reader.note("the shield pass did not translate");
        assert_eq!(
            reader.take_notes(),
            [
                "the lens flare pass did not translate",
                "the shield pass did not translate"
            ]
        );
        assert!(reader.take_notes().is_empty(), "a taken note came back");
    }

    /// What one use of the load's resolve caches keeps, the next sees; a use
    /// inside another gets its own and leaves the outer one's alone
    /// (WP17a-21).
    #[test]
    fn the_resolve_caches_last_the_load() {
        let reader = reader();
        reader.with_resolve_caches(|caches| {
            caches.h4.bitmap_kinds.insert("a".to_owned(), Some(true));
        });
        reader.with_resolve_caches(|caches| {
            assert_eq!(caches.h4.bitmap_kinds.get("a"), Some(&Some(true)), "the first use's entry went");
            let inner = reader.with_resolve_caches(|inner| inner.h4.bitmap_kinds.len());
            assert_eq!(inner, 0, "a nested use shares the outer borrow");
        });
    }

    /// A one-shot read keeps nothing, but still reads a seeded copy.
    #[test]
    fn a_one_shot_read_is_not_kept_but_reads_a_seeded_copy() {
        let reader = reader();
        assert!(reader.load_once("levels\\test\\test", "scenario_structure_bsp", *b"sbsp").is_err());
        assert_eq!(reader.read_count(), 0, "a one-shot read was kept");
        let definitions = crate::core::bundled::locate_definitions_root();
        let seeded = Arc::new(TagFile::new(definitions.join("halo3_mcc/scenario_structure_bsp.json")).unwrap());
        reader.seed("levels\\test\\test", "scenario_structure_bsp", *b"sbsp", Arc::clone(&seeded));
        let read = reader.load_once("levels\\test\\test", "scenario_structure_bsp", *b"sbsp").unwrap();
        assert!(Arc::ptr_eq(&read, &seeded), "the seeded copy was passed over");
    }

    #[test]
    fn a_tag_read_twice_is_the_same_tag() {
        let Some(root) = kit_root(GameId::Halo2) else {
            return;
        };
        let reader = TagReader::new(&TagSource::LooseFolder {
            root,
            game: Some(crate::core::game::GameId::Halo2),
            definitions_root: crate::core::bundled::locate_definitions_root(),
        });
        let path = "objects\\characters\\masterchief\\masterchief";
        let first = reader.load(path, "biped", *b"bipd").unwrap();
        let again = reader.load(path, "biped", *b"bipd").unwrap();
        assert!(Arc::ptr_eq(&first, &again), "read once, handed out twice");
        assert_eq!(reader.read_count(), 1);
    }
}
