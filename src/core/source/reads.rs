//! Which loose tag files a piece of background work read, so it can be done
//! again when one of them changes. Work turns recording on for its thread
//! with [`record_reads`]; every loose tag read through [`super::read_entry`]
//! is then noted in the shared [`ReadFiles`], with the file as it was when
//! read. A Model Preview keeps one for all the jobs behind it (the model, its
//! textures, overlays, weapons and clips), and reloads when Baboon saves, or
//! the folder watch sees, a file in it that has since changed.
//!
//! A [`ReadFiles`] can also carry open tags ([`OpenTag`]), shared rather
//! than copied: a read of one of those files gets the document's tag instead
//! of parsing the file, and is noted as read from that version of the
//! document (unsaved edits) or from the file it matches (a clean document).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;
use std::sync::{Arc, Mutex};

use blam_tags::tag_files::tag_files_sync::{TagFileCheck, TagFileStamp};
use blam_tags::tag_files::tag_groups::tag_group_loading_interceptor::{LoadTagFlags, LoadedInstance, TagInstanceLoader};
use blam_tags::tag_files::{TagFileName, TagFilesBackend, TagFilesError};

/// How a file was read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReadAs {
    /// From disk, as stamped then (`None` for a file missing then, which
    /// counts as changed once it appears).
    Disk(Option<TagFileStamp>),
    /// From an open document's unsaved edits, at its content stamp.
    Edits(crate::core::document::ContentStamp),
    /// A file the work keeps up to date itself, whatever it holds: a shader
    /// a Model Preview's Material Editor holds, which the preview resolves
    /// again on each edit. Neither a change on disk nor an edit makes the
    /// work stale.
    Live,
}

/// An open document handed to background work to read in place of its
/// file: its tag as shared by `TagDocument::share`, and what it is to the
/// file. Shared, as several jobs of one preview read the same file and a
/// render model runs to megabytes; and dropped with the work, as an edit
/// while it is held copies the document's tag (see
/// [`ReadFiles::without_tags`]).
pub(crate) struct OpenTag {
    /// `None` once the work it was handed to has it ([`ReadFiles::without_tags`]):
    /// the file is still known to be taken from the document.
    pub(crate) tag: Option<Arc<blam_tags::TagFile>>,
    pub(crate) state: OpenTagState,
}

/// What an [`OpenTag`] holds against its file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OpenTagState {
    /// Unsaved edits, at the document's content stamp when they were taken.
    /// Read whether or not they would serialize: a document that cannot be
    /// saved is still drawn as edited.
    Edits(crate::core::document::ContentStamp),
    /// A clean document, which matched its file as stamped. Read in place
    /// of the file only while the file still looks that way; noted as read
    /// from the file, so a change on disk makes the work stale as before.
    Clean(TagFileStamp),
}

impl OpenTag {
    /// The document's unsaved edits.
    pub(crate) fn edits(tag: Arc<blam_tags::TagFile>, stamp: crate::core::document::ContentStamp) -> Self {
        Self { tag: Some(tag), state: OpenTagState::Edits(stamp) }
    }

    /// A clean document that matched its file as `disk` describes it.
    pub(crate) fn clean(tag: Arc<blam_tags::TagFile>, disk: TagFileStamp) -> Self {
        Self { tag: Some(tag), state: OpenTagState::Clean(disk) }
    }
}

/// An open tag document as [`ReadFiles::edits_out_of_date`] compares it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct OpenDocument {
    pub(crate) stamp: crate::core::document::ContentStamp,
    pub(crate) dirty: bool,
}

/// The files read, by [`file_key`], and how; with the unsaved edits reads
/// take in place of their files.
#[derive(Clone, Default)]
pub(crate) struct ReadFiles {
    read: Arc<Mutex<HashMap<String, ReadAs>>>,
    edits: Arc<HashMap<String, OpenTag>>,
}

thread_local! {
    static RECORDING: RefCell<Option<ReadFiles>> = const { RefCell::new(None) };
}

/// Recording on this thread until dropped, when what was recording before
/// (if anything) resumes.
pub(crate) struct Recording(Option<ReadFiles>);

impl Drop for Recording {
    fn drop(&mut self) {
        let previous = self.0.take();
        RECORDING.with(|recording| *recording.borrow_mut() = previous);
    }
}

/// Note every loose tag this thread reads in `files`, until the result drops.
pub(crate) fn record_reads(files: &ReadFiles) -> Recording {
    Recording(RECORDING.with(|recording| recording.borrow_mut().replace(files.clone())))
}

/// The open document the recording on this thread carries for `path`, to
/// read instead of the file, shared: its unsaved edits, or a clean document
/// whose file still looks as it did when the document last matched it.
fn open_document(path: &Path) -> Option<Arc<blam_tags::TagFile>> {
    RECORDING.with(|recording| {
        let recording = recording.borrow();
        let open = recording.as_ref()?.edits.get(&file_key(path))?;
        let tag = open.tag.as_ref()?;
        // A clean document stands in for its file only while the file is as
        // the document last matched it: otherwise the file is read, and the
        // work noted as drawn from it as it is now.
        match open.state {
            OpenTagState::Edits(_) => Some(Arc::clone(tag)),
            OpenTagState::Clean(disk) => (disk.check(path) == TagFileCheck::Same).then(|| Arc::clone(tag)),
        }
    })
}

/// Note `path` as read by the work recording on this thread, if any:
/// `from_document` when its open document was read in its place. The first
/// read is the one the work was built from.
fn record_read(path: &Path, from_document: bool) {
    RECORDING.with(|recording| {
        let Some(files) = recording.borrow().as_ref().map(ReadFiles::clone) else {
            return;
        };
        let key = file_key(path);
        let open = files.edits.get(&key).map(|open| open.state);
        // The UI also consults this list. Never keep it locked across a
        // filesystem operation: Tool can have this bitmap open for writing.
        if files.read.lock().is_ok_and(|read| read.contains_key(&key)) {
            return;
        }
        let how = match (from_document, open) {
            (true, Some(OpenTagState::Clean(disk))) => ReadAs::Disk(Some(disk)),
            // Edits read, or whose tag has been let go, are still the document's.
            (_, Some(OpenTagState::Edits(stamp))) => ReadAs::Edits(stamp),
            _ => ReadAs::Disk(TagFileStamp::of_file(path).ok()),
        };
        if let Ok(mut read) = files.read.lock() {
            read.entry(key).or_insert(how);
        }
    });
}

/// Baboon's open documents as a loader of tag instances (the engine's
/// `TagInstanceLoader`), above every other: work drawing from open tags reads
/// the document instead of its file. Record the read here, before another
/// loader or the instance table reads the file. If Tool finishes replacing
/// the file during a read, stamping afterwards would record the replacement
/// even if the read used the previous bytes or failed on a partial write.
pub(crate) struct OpenDocuments;

impl TagInstanceLoader for OpenDocuments {
    fn name(&self) -> &'static str {
        "open documents"
    }

    fn load_tag_instance(
        &self,
        _backend: &dyn TagFilesBackend,
        _tag: &TagFileName,
        path: Option<&Path>,
        _flags: LoadTagFlags,
    ) -> Option<Result<LoadedInstance, TagFilesError>> {
        let tag = note_read(path?)?;
        Some(Ok(LoadedInstance { tag, read_only: false, stamp: None }))
    }
}

/// Note a read before loading a file and return the open document to use
/// instead, if the recording carries one.
pub(crate) fn note_read(path: &Path) -> Option<Arc<blam_tags::TagFile>> {
    let taken = open_document(path);
    record_read(path, taken.is_some());
    taken
}

/// How two spellings of one file compare: the file system is not case
/// sensitive on Windows, and references, saves and the OS each spell paths
/// their own way.
pub(crate) fn file_key(path: &Path) -> String {
    let text = path.to_string_lossy();
    if cfg!(windows) {
        text.replace('/', "\\").to_lowercase()
    } else {
        text.into_owned()
    }
}

/// Which files have changed, among those a piece of work may have read.
pub(crate) enum Changed<'a> {
    /// These, which the folder watch named or Baboon just saved.
    Files(&'a [&'a Path]),
    /// Unknown: the watch dropped events, or there is no watch.
    Anything,
}

impl ReadFiles {
    /// A new list whose reads take `open` (by [`file_key`]) in place of
    /// their files.
    pub(crate) fn with_edits(open: HashMap<String, OpenTag>) -> Self {
        Self { read: Arc::default(), edits: Arc::new(open) }
    }

    /// The same list, noting reads in the same place, but holding none of
    /// the open documents' tags: what a Model Preview keeps once it has
    /// handed the full list to its load, so a document edited later is not
    /// copied for a version nothing will read again, nor kept alive. The
    /// files and how they stand stay known, for [`Self::with_tags_from`] to
    /// hand later work the documents as they are then.
    pub(crate) fn without_tags(&self) -> Self {
        let edits = self
            .edits
            .iter()
            .map(|(file, open)| (file.clone(), OpenTag { tag: None, state: open.state }))
            .collect();
        Self { read: Arc::clone(&self.read), edits: Arc::new(edits) }
    }

    /// The same list, noting reads in the same place, with the files it takes
    /// from open documents taken from `current` (by [`file_key`]) as they
    /// stand now: later work of a preview (overlays, weapons, clips, a
    /// Material Editor resolve) reads what the editor holds, as its own
    /// document is read anew for each job. A file whose document has closed
    /// is read from disk.
    /// `current` is asked for each file with how the list took it.
    pub(crate) fn with_tags_from(&self, mut current: impl FnMut(&str, OpenTagState) -> Option<OpenTag>) -> Self {
        let edits = self
            .edits
            .iter()
            .filter_map(|(file, open)| Some((file.clone(), current(file, open.state)?)))
            .collect();
        Self { read: Arc::clone(&self.read), edits: Arc::new(edits) }
    }

    /// The files whose reads take unsaved edits, by [`file_key`].
    #[cfg(test)]
    pub(crate) fn edited_files(&self) -> Vec<String> {
        let mut files: Vec<String> = self
            .edits
            .iter()
            .filter(|(_, open)| matches!(open.state, OpenTagState::Edits(_)))
            .map(|(file, _)| file.clone())
            .collect();
        files.sort();
        files
    }

    /// Note `path` as [`ReadAs::Live`], read or not: the work keeps it up
    /// to date itself from now on. A read of it later keeps that.
    pub(crate) fn mark_live(&self, path: &Path) {
        if let Ok(mut read) = self.read.lock() {
            read.insert(file_key(path), ReadAs::Live);
        }
    }

    /// The work no longer keeps `path` up to date: it is noted as the file
    /// is now, so a later change makes the work stale again.
    pub(crate) fn unmark_live(&self, path: &Path) {
        let stamp = TagFileStamp::of_file(path).ok();
        if let Ok(mut read) = self.read.lock()
            && let Some(read_as) = read.get_mut(&file_key(path))
            && *read_as == ReadAs::Live
        {
            *read_as = ReadAs::Disk(stamp);
        }
    }

    /// The preview installs a fresh recording on every load, even when
    /// reopening the same tag. An earlier check belongs to that load alone.
    pub(crate) fn same_recording(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.read, &other.read)
    }

    /// How many files have been read so far.
    pub(crate) fn len(&self) -> usize {
        self.read.lock().map(|read| read.len()).unwrap_or_default()
    }

    /// The files read so far, by [`file_key`].
    pub(crate) fn keys(&self) -> Vec<String> {
        self.read.lock().map(|read| read.keys().cloned().collect()).unwrap_or_default()
    }

    /// Whether a file read from disk is no longer as it was then. `Anything`
    /// looks at every file read, which costs a disk lookup each. Files read
    /// from unsaved edits are [`Self::edits_out_of_date`]'s to judge, and
    /// `skip` (by [`file_key`]) is left out.
    pub(crate) fn any_changed(&self, changed: &Changed, skip: Option<&str>) -> bool {
        let named: Option<HashSet<String>> = match changed {
            Changed::Files(paths) => Some(paths.iter().map(|path| file_key(path)).collect()),
            Changed::Anything => None,
        };
        let Ok(read) = self.read.lock() else { return false };
        let candidates: Vec<_> = read.iter()
            .filter(|(key, how)| matches!(how, ReadAs::Disk(_)) && Some(key.as_str()) != skip)
            // A folder renamed or deleted whole is named alone, not the
            // files in it: a file read under it counts as named too.
            .filter(|(key, _)| {
                named.as_ref().is_none_or(|named| {
                    Path::new(key.as_str()).ancestors().any(|path| path.to_str().is_some_and(|path| named.contains(path)))
                })
            })
            .map(|(key, how)| (key.clone(), *how))
            .collect();
        drop(read);
        candidates.into_iter().any(|(key, how)| {
            let path = Path::new(&key);
            let changed = match how {
                ReadAs::Disk(None) => path.is_file(),
                ReadAs::Disk(Some(stamp)) => !matches!(stamp.check(path), TagFileCheck::Same | TagFileCheck::Unreadable(_)),
                ReadAs::Edits(_) | ReadAs::Live => false,
            };
            // A material could have gone live while the disk was checked.
            changed && self.read.lock().is_ok_and(|read| read.get(&key) == Some(&how))
        })
    }

    /// Whether the open documents, by [`file_key`], now differ from what was
    /// read: a file read from disk whose document now has unsaved edits, or
    /// edits read from a document that has since changed, been reverted,
    /// reloaded or closed. `own` (the previewed tag) is left out. `Some`
    /// names the difference, so a caller can wait for edits to settle.
    pub(crate) fn edits_out_of_date(&self, open: &HashMap<String, OpenDocument>, own: Option<&str>) -> Option<u64> {
        let read = self.read.lock().ok()?;
        let mut differences = 0_u64;
        let mut differs = false;
        for (key, read_as) in read.iter() {
            if Some(key.as_str()) == own {
                continue;
            }
            let document = open.get(key);
            let same = match (read_as, document) {
                (ReadAs::Edits(stamp), Some(document)) => document.stamp == *stamp,
                (ReadAs::Edits(_), None) => false,
                (ReadAs::Disk(_), document) => !document.is_some_and(|document| document.dirty),
                (ReadAs::Live, _) => true,
            };
            if !same {
                differs = true;
                let mut hasher = DefaultHasher::new();
                (key, document.map(|document| document.stamp)).hash(&mut hasher);
                // Order-free: the map's iteration order is not the point.
                differences ^= hasher.finish();
            }
        }
        differs.then_some(differences)
    }

    /// Whether any file read ends in `.extension`.
    #[cfg(all(test, any(target_os = "macos", windows)))]
    pub(crate) fn contains_extension(&self, extension: &str) -> bool {
        let suffix = format!(".{extension}");
        self.read.lock().is_ok_and(|read| read.keys().any(|key| key.ends_with(&suffix)))
    }

    #[cfg(test)]
    pub(crate) fn contains(&self, path: &Path) -> bool {
        self.read.lock().is_ok_and(|read| read.contains_key(&file_key(path)))
    }

    #[cfg(test)]
    pub(crate) fn while_recording_is_busy(&self, run: impl FnOnce()) {
        let _held = self.read.lock().unwrap();
        run();
    }

    /// How `path` was read, if it was.
    #[cfg(test)]
    pub(crate) fn read_as(&self, path: &Path) -> Option<ReadAs> {
        self.read.lock().ok()?.get(&file_key(path)).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> std::path::PathBuf {
        let dir = crate::core::test_kits::unique_temp_dir(&format!("reads-{name}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn only_reads_made_while_recording_are_noted() {
        let dir = temp("recording");
        let (shader, bitmap) = (dir.join("rock.shader"), dir.join("rock.bitmap"));
        std::fs::write(&shader, b"shader").unwrap();
        std::fs::write(&bitmap, b"bitmap").unwrap();
        let files = ReadFiles::default();
        note_read(&bitmap);
        {
            let _recording = record_reads(&files);
            note_read(&shader);
        }
        note_read(&bitmap);
        assert!(files.contains(&shader));
        assert!(!files.contains(&bitmap));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_read_file_counts_as_changed_only_once_it_changes() {
        let dir = temp("changed");
        let shader = dir.join("Rock.shader");
        let missing = dir.join("moss.bitmap");
        let other = dir.join("other.shader");
        std::fs::write(&shader, b"shader").unwrap();
        let files = ReadFiles::default();
        {
            let _recording = record_reads(&files);
            note_read(&shader);
            note_read(&missing);
        }
        let spelled_otherwise = dir.join("rock.shader");
        assert!(!files.any_changed(&Changed::Files(&[&spelled_otherwise]), None), "nothing changed yet");
        assert!(!files.any_changed(&Changed::Anything, None));
        std::fs::write(&other, b"other").unwrap();
        assert!(!files.any_changed(&Changed::Files(&[&other]), None), "a file it never read");

        std::fs::write(&shader, b"shader, saved again").unwrap();
        if cfg!(windows) {
            assert!(files.any_changed(&Changed::Files(&[&spelled_otherwise]), None), "the same file in other letter case");
        }
        assert!(files.any_changed(&Changed::Files(&[&shader]), None));

        std::fs::write(&missing, b"bitmap").unwrap();
        assert!(files.any_changed(&Changed::Files(&[&missing]), None), "a file that was missing appeared");
        assert!(files.any_changed(&Changed::Anything, None));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_file_replaced_during_a_failed_load_still_invalidates_the_read() {
        use blam_tags::tag_files::tag_groups::tag_instances::TagInstances;

        struct FinishWrite;

        impl TagInstanceLoader for FinishWrite {
            fn name(&self) -> &'static str {
                "finish write"
            }

            fn load_tag_instance(
                &self,
                _backend: &dyn TagFilesBackend,
                _tag: &TagFileName,
                path: Option<&Path>,
                _flags: LoadTagFlags,
            ) -> Option<Result<LoadedInstance, TagFilesError>> {
                std::fs::write(path.unwrap(), b"replacement bytes").unwrap();
                Some(Err(TagFilesError::Unreadable("short bitmap read".into())))
            }
        }

        let dir = temp("changed-during-read");
        let path = dir.join("rock.bitmap");
        std::fs::write(&path, b"partial").unwrap();
        let source = crate::core::source::TagSource::LooseFolder {
            root: dir.clone(),
            game: None,
            definitions_root: dir.clone(),
        };
        let instances = TagInstances::default();
        instances.register_instance_loader(100, Arc::new(OpenDocuments));
        instances.register_instance_loader(0, Arc::new(FinishWrite));
        let files = ReadFiles::default();
        let _recording = record_reads(&files);
        let tag = TagFileName::new(u32::from_be_bytes(*b"bitm"), "bitmap", "rock");
        assert!(matches!(instances.tag_load(&source, &tag, LoadTagFlags::NONE, None), Err(TagFilesError::Unreadable(_))));
        assert!(files.any_changed(&Changed::Files(&[&path]), None));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_read_of_an_edited_file_takes_the_edits_and_notes_them() {
        let dir = temp("edits");
        let (shader, bitmap) = (dir.join("rock.shader"), dir.join("rock.bitmap"));
        std::fs::write(&shader, b"saved").unwrap();
        std::fs::write(&bitmap, b"bitmap").unwrap();
        let edits = HashMap::from([(file_key(&shader), OpenTag::edits(test_tag(), crate::core::document::ContentStamp { document: 7, revision: 3 }))]);
        let files = ReadFiles::with_edits(edits);
        let _recording = record_reads(&files);
        let first = note_read(&shader).unwrap();
        assert!(Arc::ptr_eq(&first, &note_read(&shader).unwrap()), "every read shares the edits, uncopied");
        assert!(note_read(&bitmap).is_none(), "no edits: the file is read");
        assert_eq!(files.read_as(&shader), Some(ReadAs::Edits(crate::core::document::ContentStamp { document: 7, revision: 3 })));
        assert!(matches!(files.read_as(&bitmap), Some(ReadAs::Disk(Some(_)))));
        std::fs::write(&shader, b"saved again elsewhere").unwrap();
        assert!(!files.any_changed(&Changed::Files(&[&shader]), None), "edits read are judged by their document");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn edits_out_of_date_follows_the_open_documents() {
        let dir = temp("out-of-date");
        let (shader, bitmap, own) = (dir.join("rock.shader"), dir.join("rock.bitmap"), dir.join("rock.render_model"));
        for path in [&shader, &bitmap, &own] {
            std::fs::write(path, b"tag").unwrap();
        }
        let edits = HashMap::from([(file_key(&shader), OpenTag::edits(test_tag(), crate::core::document::ContentStamp { document: 7, revision: 3 }))]);
        let files = ReadFiles::with_edits(edits);
        {
            let _recording = record_reads(&files);
            for path in [&shader, &bitmap, &own] {
                note_read(path);
            }
        }
        let document = |stamp, dirty| OpenDocument { stamp, dirty };
        let open = |documents: &[(&std::path::PathBuf, OpenDocument)]| -> HashMap<String, OpenDocument> {
            documents.iter().map(|(path, document)| (file_key(path), *document)).collect()
        };
        let own_key = file_key(&own);
        let own = Some(own_key.as_str());

        // As drawn: the shader at its stamp, the bitmap clean, the previewed
        // tag itself edited (its own document's business).
        let drawn = open(&[(&shader, document(crate::core::document::ContentStamp { document: 7, revision: 3 }, true)), (&bitmap, document(crate::core::document::ContentStamp { document: 9, revision: 0 }, false)), (&own.map(std::path::PathBuf::from).unwrap(), document(crate::core::document::ContentStamp { document: 1, revision: 5 }, true))]);
        assert_eq!(files.edits_out_of_date(&drawn, own), None);
        // Saved: same stamp, no longer dirty, still what was drawn.
        assert_eq!(files.edits_out_of_date(&open(&[(&shader, document(crate::core::document::ContentStamp { document: 7, revision: 3 }, false))]), own), None);

        let edited_again = files.edits_out_of_date(&open(&[(&shader, document(crate::core::document::ContentStamp { document: 7, revision: 4 }, true))]), own);
        let edited_more = files.edits_out_of_date(&open(&[(&shader, document(crate::core::document::ContentStamp { document: 7, revision: 5 }, true))]), own);
        assert!(edited_again.is_some() && edited_again != edited_more, "each edit is a new difference");
        assert!(files.edits_out_of_date(&open(&[]), own).is_some(), "closed, its edits discarded");
        assert!(files.edits_out_of_date(&open(&[(&shader, document(crate::core::document::ContentStamp { document: 8, revision: 0 }, false))]), own).is_some(), "reloaded from disk");
        let bitmap_edited = open(&[(&shader, document(crate::core::document::ContentStamp { document: 7, revision: 3 }, true)), (&bitmap, document(crate::core::document::ContentStamp { document: 9, revision: 1 }, true))]);
        assert!(files.edits_out_of_date(&bitmap_edited, own).is_some(), "a file read from disk now has edits");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Explorer names only the folder when one is renamed or sent to the
    /// Recycle Bin whole: the files read inside it count as named.
    #[test]
    fn a_folder_named_alone_stands_for_the_files_read_inside_it() {
        let dir = temp("folder");
        let shaders = dir.join("objects").join("rock").join("shaders");
        std::fs::create_dir_all(&shaders).unwrap();
        let (shader, own) = (shaders.join("rock.shader"), shaders.join("rock.render_model"));
        std::fs::write(&shader, b"shader").unwrap();
        std::fs::write(&own, b"model").unwrap();
        let files = ReadFiles::default();
        {
            let _recording = record_reads(&files);
            note_read(&shader);
            note_read(&own);
        }
        let sibling = dir.join("objects").join("rock").join("shaders2");
        std::fs::create_dir_all(&sibling).unwrap();
        assert!(!files.any_changed(&Changed::Files(&[&shaders]), None), "named, but nothing in it changed");

        std::fs::write(&own, b"model, saved").unwrap();
        let own_key = file_key(&own);
        assert!(!files.any_changed(&Changed::Files(&[&shaders]), Some(&own_key)), "the skipped file is left out");

        std::fs::remove_file(&shader).unwrap();
        assert!(!files.any_changed(&Changed::Files(&[&sibling]), None), "a folder whose name only starts the same");
        assert!(files.any_changed(&Changed::Files(&[&shaders]), None), "its shader is gone");
        assert!(files.any_changed(&Changed::Files(&[&dir.join("objects")]), None), "and so is a grandparent named");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Edits whose tag the list no longer holds ([`ReadFiles::without_tags`])
    /// are read from the file, but noted at the document's stamp, so the work
    /// is not redone until it changes.
    #[test]
    fn edits_let_go_read_the_file_but_note_the_document() {
        let dir = temp("unwritable");
        let shader = dir.join("rock.shader");
        std::fs::write(&shader, b"saved").unwrap();
        let held = ReadFiles::with_edits(HashMap::from([(file_key(&shader), OpenTag::edits(test_tag(), crate::core::document::ContentStamp { document: 7, revision: 3 }))]));
        let files = held.without_tags();
        drop(held);
        let _recording = record_reads(&files);
        assert!(note_read(&shader).is_none(), "the file is read");
        assert_eq!(files.read_as(&shader), Some(ReadAs::Edits(crate::core::document::ContentStamp { document: 7, revision: 3 })));
        let open = HashMap::from([(file_key(&shader), OpenDocument { stamp: crate::core::document::ContentStamp { document: 7, revision: 3 }, dirty: true })]);
        assert_eq!(files.edits_out_of_date(&open, None), None, "as drawn: nothing to load again");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A clean open document stands in for its file while the file is as the
    /// document matched it, noted as read from the file; once the file
    /// changes, the file is read.
    #[test]
    fn a_clean_document_stands_in_for_its_file_until_the_file_changes() {
        let dir = temp("clean");
        let shader = dir.join("rock.shader");
        std::fs::write(&shader, b"saved").unwrap();
        let disk = TagFileStamp::of_written(&shader).unwrap();
        let tag = test_tag();
        let files = ReadFiles::with_edits(HashMap::from([(file_key(&shader), OpenTag::clean(Arc::clone(&tag), disk))]));
        {
            let _recording = record_reads(&files);
            assert!(Arc::ptr_eq(&note_read(&shader).expect("the document is read"), &tag), "shared, uncopied");
        }
        assert_eq!(files.read_as(&shader), Some(ReadAs::Disk(Some(disk))), "noted as read from the file it matched");
        std::fs::write(&shader, b"changed outside Baboon").unwrap();
        let files = ReadFiles::with_edits(HashMap::from([(file_key(&shader), OpenTag::clean(tag, disk))]));
        let _recording = record_reads(&files);
        assert!(note_read(&shader).is_none(), "the changed file is read");
        assert!(matches!(files.read_as(&shader), Some(ReadAs::Disk(Some(stamp))) if stamp != disk));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Later work takes the documents as they stand now, for the same files.
    #[test]
    fn later_work_takes_the_documents_as_they_are_now() {
        let shader = std::path::Path::new("rock.shader");
        let stamp = crate::core::document::ContentStamp { document: 7, revision: 3 };
        let files = ReadFiles::with_edits(HashMap::from([(file_key(shader), OpenTag::edits(test_tag(), stamp))])).without_tags();
        let now = test_tag();
        let later = files.with_tags_from(|file, _| {
            (file == file_key(shader)).then(|| OpenTag::edits(Arc::clone(&now), crate::core::document::ContentStamp { document: 7, revision: 4 }))
        });
        assert!(Arc::ptr_eq(later.edits[&file_key(shader)].tag.as_ref().unwrap(), &now));
        assert!(Arc::ptr_eq(&later.read, &files.read), "noted in the same list");
        assert!(files.with_tags_from(|_, _| None).edits.is_empty(), "a closed document's file is read from disk");
    }

    fn test_tag() -> Arc<blam_tags::TagFile> {
        Arc::new(
            blam_tags::TagFile::new(crate::core::bundled::locate_definitions_root().join("halo3_mcc/sound_mix.json"))
                .unwrap(),
        )
    }
}
