//! What one preview load reads tags through: the engine's per-load reader
//! ([`TagLoader`]), with what the preview still keeps beside it: the source
//! it reads (for the preview's own reads of it), the kit's root folder, and
//! the material resolver's caches, held as the loader's host state.

use std::cell::RefCell;
use std::sync::Arc;

#[cfg(test)]
use blam_tags::TagFile;
use blam_sim::tag_files::tag_loader::TagLoader;
use crate::core::source::TagSource;

/// The source a preview load reads from: the engine's [`TagLoader`], which
/// keeps the tags the load has read, its notes and its render method and
/// bitmap caches, over the preview's own state ([`Preview`]). Made when a
/// load starts and dropped when it ends, so an edit or a reload never sees a
/// tag read before it.
///
/// A loader the simulation hands back answers the preview's own questions
/// through [`PreviewLoader`].
pub(in crate::app) struct TagReader(TagLoader);

/// The preview's half of a load's reader, kept as the loader's host state:
/// the source, the kit's root and the material resolver's caches.
struct Preview {
    source: TagSource,
    /// See [`TagReader::kit_root`].
    kit_root: Option<std::path::PathBuf>,
    /// See [`TagReader::with_resolve_caches`]; made on first use (a
    /// `Gen3Sources` holds a reader of its own, and the caches hold one).
    resolve_caches: RefCell<Option<Box<crate::app::model_preview::materials::ResolveCaches>>>,
}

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

    /// The engine's loader this reader wraps, its preview state kept as the
    /// loader's host state (for a renderer that takes a [`TagLoader`]).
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
        let preview = Preview { source: source.clone(), kit_root: None, resolve_caches: RefCell::new(None) };
        let loader = TagLoader::new(
            Arc::new(source.clone()),
            crate::core::game_cache::bundled_definitions_root(),
            &super::rules(source.game()).sim,
            game_shaders,
        )
        .with_host_state(Box::new(preview))
        .with_instances(crate::core::source::store::instances().clone(), crate::core::source::store::current);
        Self(loader)
    }

    /// The source the load reads ([`PreviewLoader::source`]).
    pub(in crate::app::model_preview) fn source(&self) -> &TagSource {
        PreviewLoader::source(&self.0)
    }

    /// The reader, for a source whose editing kit's root is `kit_root`: the
    /// folder its tools and source files live in, which the kit names when
    /// its tags folder isn't the root's own `tags`.
    pub(in crate::app::model_preview) fn with_kit_root(mut self, kit_root: Option<std::path::PathBuf>) -> Self {
        let preview: &mut Preview =
            self.0.host_state_mut().and_then(|state| state.downcast_mut()).expect("a preview loader's host state is the preview");
        preview.kit_root = kit_root;
        self
    }

    /// [`PreviewLoader::kit_root`].
    pub(in crate::app::model_preview) fn kit_root(&self) -> Option<std::path::PathBuf> {
        PreviewLoader::kit_root(&self.0)
    }

    /// [`PreviewLoader::with_resolve_caches`].
    pub(in crate::app::model_preview) fn with_resolve_caches<R>(
        &self,
        use_caches: impl FnOnce(&mut crate::app::model_preview::materials::ResolveCaches) -> R,
    ) -> R {
        PreviewLoader::with_resolve_caches(&self.0, use_caches)
    }

    /// The kit's game's load rules: the simulation's
    /// ([`TagLoader::rules`]) with the preview's own.
    pub(in crate::app::model_preview) fn rules(&self) -> &'static super::GameRules {
        self.0.game_rules()
    }
}

/// What the preview keeps beside a loader it made ([`TagReader`]), asked of
/// the loader itself: a loader the simulation hands back (Halo 4's particle
/// material and light volume readers are its `SimRules`' entries) is one the
/// preview made, whose host state is the preview's.
pub(in crate::app::model_preview) trait PreviewLoader {
    /// The source the load reads.
    fn source(&self) -> &TagSource;

    /// The editing kit's root folder: the one the kit names, or else its tags
    /// folder's parent, as a kit is laid out by default. `None` for a source
    /// that isn't a loose folder.
    fn kit_root(&self) -> Option<std::path::PathBuf>;

    /// `use_caches` over the caches this load's effect materials and
    /// explicit shaders share ([`ResolveCaches`](crate::app::model_preview::materials::ResolveCaches)),
    /// so a shader every particle, tracer or light volume names is read and
    /// parsed once per load. A use inside another (which nothing does) gets
    /// fresh caches rather than a borrow panic.
    fn with_resolve_caches<R>(
        &self,
        use_caches: impl FnOnce(&mut crate::app::model_preview::materials::ResolveCaches) -> R,
    ) -> R;

    /// The kit's game's load rules: the simulation's
    /// ([`TagLoader::rules`]) with the preview's own.
    fn game_rules(&self) -> &'static super::GameRules;
}

fn preview(loader: &TagLoader) -> &Preview {
    loader.host_state().and_then(|state| state.downcast_ref()).expect("a preview loader's host state is the preview")
}

impl PreviewLoader for TagLoader {
    fn source(&self) -> &TagSource {
        &preview(self).source
    }

    fn kit_root(&self) -> Option<std::path::PathBuf> {
        let preview = preview(self);
        let root = preview.source.loose_root()?;
        preview.kit_root.clone().or_else(|| root.parent().map(std::path::Path::to_path_buf))
    }

    fn with_resolve_caches<R>(
        &self,
        use_caches: impl FnOnce(&mut crate::app::model_preview::materials::ResolveCaches) -> R,
    ) -> R {
        match preview(self).resolve_caches.try_borrow_mut() {
            Ok(mut caches) => use_caches(caches.get_or_insert_with(Default::default)),
            Err(_) => use_caches(&mut Default::default()),
        }
    }

    fn game_rules(&self) -> &'static super::GameRules {
        super::rules(PreviewLoader::source(self).game())
    }
}

/// blam-shade reads a kit's shader source through the reader: the
/// `hlsl_include` tags, the sources a `material_shader` embeds, and the
/// loose kit's tags folder that keys the memo and the disk cache.
impl blam_shade::ShaderSources for TagReader {
    fn hlsl_include(&self, path: &str) -> Option<Vec<u8>> {
        let tag = self.load(path, "hlsl_include", *b"hlsl").ok()?;
        Some(tag.root().field("include file")?.as_data()?.to_vec())
    }

    fn render_method_definition(&self, path: &str) -> Option<blam_tags::render_method::RenderMethodDefinition> {
        crate::app::model_preview::gen3::shaders::read_h3_definition(self, path)
    }

    fn material_shader_files(&self, path: &str) -> Result<Vec<(String, Vec<u8>)>, String> {
        let tag = self.load(path, "material_shader", *b"mats").map_err(|error| error.to_string())?;
        Ok(blam_sim::tag_files::tag_fields::elements(tag.root(), "source shader files")
            .into_iter()
            .filter_map(|file| {
                let name = file.read_long_string("shader path")?;
                let data = file
                    .field("shader data")
                    .and_then(|field| field.as_data().map(<[u8]>::to_vec))
                    .unwrap_or_default();
                Some((name, data))
            })
            .collect())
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
