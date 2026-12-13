//! What one preview load reads tags through: the source, and every tag it has
//! read so far, so a tag named again (a particle render method's definition by
//! each system, a shared bitmap by each material) is parsed once per load.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use blam_tags::TagFile;
use blam_tags::render_method::{RenderMethodDefinition, RenderMethodOption};

use crate::app::model_preview::gen3::materials::Gen3Bitmap;
use crate::core::source::TagSource;

/// A tag as one load asked for it: the reference exactly as given, its
/// extension and its group.
type TagKey = (String, String, [u8; 4]);

/// Reference shaders by path, each read and brought up to one definition.
pub(in crate::app::model_preview) type ReferenceShaders =
    HashMap<String, Option<Arc<blam_tags::render_method::RenderMethod>>>;

/// The source a preview load reads from, with the tags it has read. Made when
/// a load starts and dropped when it ends, so an edit or a reload never sees a
/// tag read before it. A load reads on one thread, hence the `RefCell`.
pub(in crate::app) struct TagReader {
    pub(in crate::app::model_preview) source: TagSource,
    read: RefCell<HashMap<TagKey, Result<Arc<TagFile>, String>>>,
    /// The render methods' definitions and options parsed so far, as the
    /// shader editor's own caches keep them.
    definitions: RefCell<HashMap<String, Option<Arc<RenderMethodDefinition>>>>,
    options: RefCell<HashMap<String, Option<Arc<RenderMethodOption>>>>,
    /// See [`TagReader::embedded_reference_shaders`].
    reference_shaders: RefCell<HashMap<String, ReferenceShaders>>,
    /// See [`TagReader::gen3_bitmap`].
    gen3_bitmaps: RefCell<HashMap<(String, i16, usize), Option<Gen3Bitmap>>>,
    /// See [`TagReader::game_shaders`].
    game_shaders: bool,
    /// See [`TagReader::kit_root`].
    kit_root: Option<std::path::PathBuf>,
    /// See [`TagReader::note`].
    notes: RefCell<Vec<String>>,
    /// See [`TagReader::with_resolve_caches`]; made on first use (a
    /// `Gen3Sources` holds a reader of its own, and the caches hold one).
    resolve_caches: RefCell<Option<Box<crate::app::model_preview::materials::ResolveCaches>>>,
}

impl TagReader {
    /// A reader for everything a preview reads, Game Shaders' share too.
    pub(in crate::app::model_preview) fn new(source: &TagSource) -> Self {
        Self::with_game_shaders(source, true)
    }

    /// A reader for a preview with Game Shaders as `game_shaders` says.
    pub(in crate::app::model_preview) fn with_game_shaders(
        source: &TagSource,
        game_shaders: bool,
    ) -> Self {
        Self {
            source: source.clone(),
            read: RefCell::new(HashMap::new()),
            definitions: RefCell::new(HashMap::new()),
            options: RefCell::new(HashMap::new()),
            reference_shaders: RefCell::new(HashMap::new()),
            gen3_bitmaps: RefCell::new(HashMap::new()),
            game_shaders,
            kit_root: None,
            notes: RefCell::new(Vec::new()),
            resolve_caches: RefCell::new(None),
        }
    }

    /// The reader, for a source whose editing kit's root is `kit_root`: the
    /// folder its tools and source files live in, which the kit names when
    /// its tags folder isn't the root's own `tags`.
    pub(in crate::app::model_preview) fn with_kit_root(mut self, kit_root: Option<std::path::PathBuf>) -> Self {
        self.kit_root = kit_root;
        self
    }

    /// The editing kit's root folder: the one the kit names, or else its tags
    /// folder's parent, as a kit is laid out by default. `None` for a source
    /// that isn't a loose folder.
    pub(in crate::app::model_preview) fn kit_root(&self) -> Option<std::path::PathBuf> {
        let root = self.source.loose_root()?;
        self.kit_root.clone().or_else(|| root.parent().map(std::path::Path::to_path_buf))
    }

    /// Whether the preview reads for Game Shaders. Off, the readers leave out
    /// what only they draw or drive: every effect, light, flare and widget,
    /// the objects' functions and change colors, and the materials'
    /// translated passes. Cloth, Halo CE's flags, held weapons and IK still
    /// read, as the plain draw shows them.
    pub(in crate::app::model_preview) fn game_shaders(&self) -> bool {
        self.game_shaders
    }

    /// Record what a reader deep in the load left out and why (a pass that
    /// did not translate, a material that did not resolve), for the panel:
    /// a reader that has no notes of its own to push to says it here, once
    /// for each distinct note, and the load hands them on
    /// ([`Self::take_notes`]).
    pub(in crate::app::model_preview) fn note(&self, note: impl Into<String>) {
        let note = note.into();
        let mut notes = self.notes.borrow_mut();
        if !notes.contains(&note) {
            notes.push(note);
        }
    }

    /// `use_caches` over the caches this load's effect materials and
    /// explicit shaders share ([`ResolveCaches`](crate::app::model_preview::materials::ResolveCaches)),
    /// so a shader every particle, tracer or light volume names is read and
    /// parsed once per load. A use inside another (which nothing does) gets
    /// fresh caches rather than a borrow panic.
    pub(in crate::app::model_preview) fn with_resolve_caches<R>(
        &self,
        use_caches: impl FnOnce(&mut crate::app::model_preview::materials::ResolveCaches) -> R,
    ) -> R {
        match self.resolve_caches.try_borrow_mut() {
            Ok(mut caches) => use_caches(caches.get_or_insert_with(Default::default)),
            Err(_) => use_caches(&mut Default::default()),
        }
    }

    /// The notes recorded so far ([`Self::note`]), taken.
    pub(in crate::app::model_preview) fn take_notes(&self) -> Vec<String> {
        std::mem::take(&mut self.notes.borrow_mut())
    }

    /// The kit's game's load rules.
    pub(in crate::app::model_preview) fn rules(&self) -> &'static super::GameRules {
        super::rules(self.source.game())
    }

    /// A render method's definition, parsed once per load.
    pub(in crate::app::model_preview) fn render_method_definition(
        &self,
        reference: &str,
    ) -> Option<Arc<RenderMethodDefinition>> {
        crate::app::editor::cached_render_method_definition(
            &self.source,
            reference,
            &mut self.definitions.borrow_mut(),
        )
    }

    /// The reference shaders embedded render methods of definition
    /// `definition_path` have read so far this load, for
    /// `reference_shader`'s cache: a light volume's every element and a
    /// particle's two shader reads name the same few, and each read parses
    /// and updates one.
    pub(in crate::app::model_preview) fn embedded_reference_shaders(
        &self,
        definition_path: &str,
    ) -> std::cell::RefMut<'_, ReferenceShaders> {
        std::cell::RefMut::map(self.reference_shaders.borrow_mut(), |by_definition| {
            by_definition.entry(definition_path.to_owned()).or_default()
        })
    }

    /// A render method's option, parsed once per load.
    pub(in crate::app::model_preview) fn render_method_option(
        &self,
        reference: &str,
    ) -> Option<Arc<RenderMethodOption>> {
        crate::app::editor::cached_render_method_option(
            &self.source,
            reference,
            &mut self.options.borrow_mut(),
        )
    }

    /// Image `index` of the gen3 bitmap at `path`, sampled as `kind`, as
    /// `decode` makes it, decoded once per load: materials, flares and light
    /// volumes ask for the same maps again and again, and handing back the
    /// one `Arc` each time also lets the upload pool make one texture of it.
    pub(in crate::app::model_preview) fn gen3_bitmap(
        &self,
        path: &str,
        index: i16,
        kind: usize,
        decode: impl FnOnce() -> Option<Gen3Bitmap>,
    ) -> Option<Gen3Bitmap> {
        let key = (path.to_owned(), index, kind);
        if let Some(found) = self.gen3_bitmaps.borrow().get(&key) {
            return found.clone();
        }
        // Not borrowed while decoding: the decode reads tags through `self`.
        let found = decode();
        self.gen3_bitmaps.borrow_mut().insert(key, found.clone());
        found
    }

    /// Take `tag` as `reference`'s, read in place of its file: a document's
    /// unsaved edits, as the Material Editor holds them.
    pub(in crate::app::model_preview) fn seed(&self, reference: &str, extension: &str, group: [u8; 4], tag: Arc<TagFile>) {
        self.read
            .borrow_mut()
            .insert((reference.to_owned(), extension.to_owned(), group), Ok(tag));
    }

    /// `reference`'s tag, read the first time it is asked for. A failure is
    /// kept too: asked again, it fails with the same message.
    pub(in crate::app::model_preview) fn load(
        &self,
        reference: &str,
        extension: &str,
        group: [u8; 4],
    ) -> anyhow::Result<Arc<TagFile>> {
        let key = (reference.to_owned(), extension.to_owned(), group);
        if let Some(read) = self.read.borrow().get(&key) {
            return read.clone().map_err(|message| anyhow::anyhow!(message));
        }
        // Every error the loader makes is one message with no cause behind
        // it, so its text is all there is to keep.
        let read = self.read_tag(reference, extension, group).map_err(|error| error.to_string());
        self.read.borrow_mut().insert(key, read.clone());
        read.map_err(|message| anyhow::anyhow!(message))
    }

    /// `reference`'s tag for a read nothing else in the load repeats, such as
    /// a scenario's BSPs: a seeded or already-read copy if there is one, but a
    /// fresh read is not kept, so the caller's drop frees it rather than the
    /// load's end. Kept, every BSP checked stayed parsed until the last was
    /// built, and each can run to hundreds of megabytes.
    pub(in crate::app::model_preview) fn load_once(
        &self,
        reference: &str,
        extension: &str,
        group: [u8; 4],
    ) -> anyhow::Result<Arc<TagFile>> {
        let key = (reference.to_owned(), extension.to_owned(), group);
        if let Some(read) = self.read.borrow().get(&key) {
            return read.clone().map_err(|message| anyhow::anyhow!(message));
        }
        self.read_tag(reference, extension, group)
            .map_err(|error| anyhow::anyhow!(error.to_string()))
    }

    /// `reference`'s tag, read afresh: an open document the load was handed
    /// (its unsaved edits, or a clean document matching its file) shared as
    /// it is, else the file read and parsed.
    fn read_tag(&self, reference: &str, extension: &str, group: [u8; 4]) -> anyhow::Result<Arc<TagFile>> {
        if let TagSource::LooseFolder { root, .. } = &self.source
            && let Some(open) = crate::core::source::reads::note_read(&crate::core::tag_path::resolve_tag_path(root, reference, extension))
        {
            return Ok(open);
        }
        crate::app::export::load_referenced_tag_shared(&self.source, reference, extension, group)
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
        assert_eq!(reader.read.borrow().len(), 1, "the failure is kept");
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
        assert!(reader.read.borrow().is_empty(), "a one-shot read was kept");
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
        assert_eq!(reader.read.borrow().len(), 1);
    }
}

/// The simulation's view of the reader (`blam_sim::tag_files::tag_loader`).
impl blam_sim::tag_files::tag_loader::TagLoader for TagReader {
    fn game(&self) -> Option<crate::core::game::GameId> {
        self.source.game()
    }

    fn load(&self, reference: &str, extension: &str, group: [u8; 4]) -> anyhow::Result<Arc<TagFile>> {
        TagReader::load(self, reference, extension, group)
    }

    fn rules(&self) -> &'static crate::app::model_preview::load::SimRules {
        &TagReader::rules(self).sim
    }

    fn note(&self, note: String) {
        TagReader::note(self, note);
    }

    fn decode_image(
        &self,
        path: &str,
        kind: crate::core::shader_translate::SamplerKind,
        index: usize,
    ) -> Option<crate::app::model_preview::common::image::Image> {
        crate::app::model_preview::materials::decode_image(self, path, kind, index)
    }

    fn read_gen3_bitmap(&self, path: &str, index: i16, kind: crate::core::shader_translate::SamplerKind) -> Option<Gen3Bitmap> {
        crate::app::model_preview::gen3::materials::read_gen3_bitmap(self, path, index, kind)
    }

    fn read_sprite_shader(&self, shader: blam_tags::TagStruct<'_>) -> Option<crate::app::model_preview::particles::SpriteShader> {
        crate::app::model_preview::gen3::materials::read_sprite_shader(self, shader)
    }

    fn group_is_a(&self, game: crate::core::game::GameId, group: u32, ancestor: u32) -> bool {
        crate::core::group_hierarchy::bundled_group_hierarchy(Some(game)).is_a(group, ancestor)
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

