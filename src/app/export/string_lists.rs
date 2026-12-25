//! Editable string-list text files and the plans used to import them atomically.

#[cfg(test)]
use super::*;
use blam_tags::string_list::{self as strings, Storage, StringList, StringListEdit, TextSyntax};
use std::collections::BTreeSet;

/// Labels and file choices are application presentation, not engine storage rules.
pub(in crate::app) trait StringStoragePresentation {
    fn identity_label(self) -> &'static str;
    fn text_label(self) -> &'static str;
    fn text_extension(self) -> &'static str;
}

impl StringStoragePresentation for Storage {
    fn identity_label(self) -> &'static str {
        match self {
            Self::HudMessages => "Name",
            Self::Multilingual | Self::Classic => "String ID",
        }
    }

    fn text_label(self) -> &'static str {
        match self {
            Self::HudMessages => "Text",
            Self::Multilingual | Self::Classic => "String Text",
        }
    }

    fn text_extension(self) -> &'static str {
        match self {
            Self::HudMessages => "hmt",
            Self::Multilingual | Self::Classic => "txt",
        }
    }
}

pub(in crate::app) fn string_file_name(stem: &str, list: &StringList, language: usize) -> String {
    if list.storage == Storage::HudMessages { return format!("{stem}.hmt"); }
    if list.storage == Storage::Classic { return format!("{stem}.txt"); }
    let language = list.languages[language].name.to_ascii_lowercase().replace(' ', "_");
    format!("{stem}.{language}.txt")
}

/// Tool-readable files use UTF-16 LE with a BOM; ordinary editors also save UTF-8.
pub(super) fn encode_text(text: &str) -> Vec<u8> {
    [0xff, 0xfe].into_iter().chain(text.encode_utf16().flat_map(u16::to_le_bytes)).collect()
}

pub(super) fn decode_text(bytes: &[u8]) -> Result<String, String> {
    let utf16 = if let Some(body) = bytes.strip_prefix(&[0xff, 0xfe]) {
        Some((body, true))
    } else { bytes.strip_prefix(&[0xfe, 0xff]).map(|body| (body, false)) };
    if let Some((body, little)) = utf16 {
        if body.len() % 2 != 0 { return Err("UTF-16 file ends with an incomplete character".to_owned()); }
        let units: Vec<_> = body.as_chunks::<2>().0.iter().map(|pair| {
            if little { u16::from_le_bytes([pair[0], pair[1]]) } else { u16::from_be_bytes([pair[0], pair[1]]) }
        }).collect();
        let text = String::from_utf16(&units).map_err(|error| format!("Invalid UTF-16: {error}"))?;
        if text.contains('\0') { return Err("Strings files cannot contain NUL characters".to_owned()); }
        Ok(text)
    } else {
        let text = std::str::from_utf8(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes))
            .map_err(|_| "Save the file as UTF-8 or UTF-16 with a byte-order mark".to_owned())?;
        if text.contains('\0') { return Err("Save UTF-16 files with a byte-order mark".to_owned()); }
        Ok(text.to_owned())
    }
}

pub(super) fn export_text(list: &StringList, language: usize, syntax: &TextSyntax) -> Result<String, String> {
    if list.storage == Storage::HudMessages { return strings::hud_messages_file(&list.entries, syntax); }
    if language >= list.languages.len() { return Err("That language is no longer available".to_owned()); }
    if list.storage == Storage::Classic {
        // The engine refuses text the file format cannot carry back.
        return strings::ce_strings_file(list.entries.iter().map(|entry| entry.texts[0].as_deref().unwrap_or_default()));
    }
    let mut ids = BTreeSet::new();
    let mut text = "[Strings]\r\n".to_owned();
    for entry in &list.entries {
        let id = entry.id.as_deref().unwrap_or_default();
        if id.is_empty() || id.trim() != id || id.contains(['=', '\r', '\n']) {
            return Err(format!("String ID {id:?} cannot be represented in a strings text file"));
        }
        if !ids.insert(id) { return Err(format!("String ID {id:?} is duplicated; give each string a unique ID before exporting")); }
        text.push_str(&strings::strings_file_line(id, entry.texts[language].as_deref().unwrap_or_default(), syntax));
        text.push_str("\r\n");
    }
    Ok(text)
}

pub(in crate::app) struct StringImportPlan {
    pub(in crate::app) edits: Vec<StringListEdit>,
    pub(in crate::app) updated: usize,
    pub(in crate::app) added: usize,
    pub(in crate::app) removed: usize,
    pub(in crate::app) files: usize,
    pub(in crate::app) cleared: usize,
    pub(in crate::app) reordered: usize,
    pub(in crate::app) notes: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::document::apply::{DeferredOps, apply_deferred_ops};
    use crate::core::document::ops::StringListOp;

    fn scratch() -> PathBuf {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target").join(format!("test-string-files-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&path).unwrap();
        path
    }

    fn fixture(game: GameId) -> (TagFile, TextSyntax) {
        let group = if game == GameId::HaloCe { "unicode_string_list" } else { "multilingual_unicode_string_list" };
        let root = crate::core::bundled::locate_definitions_root();
        let mut tag = TagFile::new(root.join(game.as_str()).join(format!("{group}.json"))).unwrap();
        let list = strings::read_string_list(&tag).unwrap();
        let entries = (0..3).map(|index| StringEntry {
            id: (game != GameId::HaloCe).then(|| format!("s{index}")),
            texts: (0..list.languages.len()).map(|language| {
                (language == 0 || (index + language) % 3 != 0).then(|| format!("{index}:{language} 日本語 \u{E156} & \"quote\"\r\nnext"))
            }).collect(),
        }).collect();
        strings::apply_string_list_edits(&mut tag, Some(game), &[StringListEdit::Insert { at: 0, entries }]).unwrap();
        (tag, TextSyntax::load(root.join(game.as_str())).unwrap())
    }

    use super::super::string_transfer::{
        transfer_import_plan, transfer_paths, write_text_files, ImportMode, StringDestination,
        StringFormat, StringTransferOptions,
    };
    use blam_tags::string_list::StringEntry;

    // These go through the same path the String Transfer window does:
    // `transfer_paths` names the files, `write_text_files` writes them and
    // `transfer_import_plan` plans the import.
    fn text_options(mode: Option<ImportMode>) -> StringTransferOptions {
        StringTransferOptions { format: StringFormat::Text, mode, destination: StringDestination::Custom }
    }

    fn text_paths(list: &StringList, language: Option<usize>, stem: &str, path: &Path) -> Vec<(usize, PathBuf)> {
        transfer_paths(list, language, super::string_transfer::TransferTag { stem, relative: Path::new("strings") }, path, None, None, text_options(None)).unwrap()
    }

    fn plan(list: &StringList, paths: &[(usize, PathBuf)], mode: ImportMode, syntax: &TextSyntax) -> Result<StringImportPlan, String> {
        transfer_import_plan(list, paths, text_options(Some(mode)), syntax)
    }

    #[test]
    fn string_files_round_trip_every_language_in_every_engine() {
        let folder = scratch();
        for game in GameId::ALL {
            let (tag, syntax) = fixture(game);
            let list = strings::read_string_list(&tag).unwrap();
            let directory = folder.join(game.as_str());
            fs::create_dir_all(&directory).unwrap();
            let paths = text_paths(&list, None, "messages", &directory);
            assert_eq!(write_text_files(&list, &paths, &syntax).unwrap(), list.languages.len());
            for language in 0..list.languages.len() {
                let bytes = fs::read(directory.join(string_file_name("messages", &list, language))).unwrap();
                assert!(bytes.starts_with(&[0xff, 0xfe]));
            }
            let plan = plan(&list, &paths, ImportMode::Replace, &syntax).unwrap();
            assert!(plan.edits.is_empty(), "{game:?}: exported files must not change anything on import");
            assert_eq!(plan.files, list.languages.len());
        }
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn string_file_import_merges_ids_preserves_translations_saves_and_undoes() {
        let folder = scratch();
        for game in GameId::ALL.into_iter().filter(|game| *game != GameId::HaloCe) {
            let (tag, syntax) = fixture(game);
            let before_list = strings::read_string_list(&tag).unwrap();
            let path = folder.join(format!("{}.txt", game.as_str()));
            fs::write(&path, "[Strings]\ns0 = \"Edited 日本語\\r\\n&U+E156\"\nnew_string = \"New translation\"\n").unwrap();
            let paths = text_paths(&before_list, Some(1), "unused", &path);
            let plan = plan(&before_list, &paths, ImportMode::Amend, &syntax).unwrap();
            assert_eq!((plan.updated, plan.added, plan.removed), (1, 1, 0));
            let mut doc = TagDocument::clean(tag);
            let before = doc.tag().write_to_bytes().unwrap();
            apply_deferred_ops(&mut doc, DeferredOps {
                string_list_ops: plan.edits.into_iter().map(|edit| StringListOp { game: Some(game), edit }).collect(),
                ..Default::default()
            }, "Import strings", Some(game));
            let bytes = doc.tag().write_to_bytes().unwrap();
            let reopened = TagFile::read_from_bytes(&bytes).unwrap();
            let after = strings::read_string_list(&reopened).unwrap();
            assert_eq!(after.entries.len(), 4);
            assert_eq!(after.entries[0].texts[1].as_deref(), Some("Edited 日本語\r\n\u{E156}"));
            assert_eq!(after.entries[0].texts[0], before_list.entries[0].texts[0]);
            assert_eq!(after.entries[1..3], before_list.entries[1..3]);
            assert_eq!(after.damaged_offsets, 0);
            for (language, text) in after.entries[3].texts.iter().enumerate().take(after.languages.len()) {
                if language != 1 { assert_eq!(*text, None); }
            }
            doc.journal.end_edit_window();
            let _ = doc.step(false, |bytes| TagFile::read_from_bytes(bytes).map_err(|error| error.to_string())).unwrap().unwrap();
            assert_eq!(doc.tag().write_to_bytes().unwrap(), before);
        }
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn classic_string_file_import_replaces_in_file_order() {
        let folder = scratch();
        let (mut tag, syntax) = fixture(GameId::HaloCe);
        let list = strings::read_string_list(&tag).unwrap();
        let path = folder.join("ce.txt");
        fs::write(&path, encode_text(&strings::ce_strings_file(["Second 日本語", "First |n line"]).unwrap()) ).unwrap();
        let paths = text_paths(&list, Some(0), "unused", &path);
        let plan = plan(&list, &paths, ImportMode::Replace, &syntax).unwrap();
        assert_eq!((plan.updated, plan.added, plan.removed), (2, 0, 1));
        strings::apply_string_list_edits(&mut tag, Some(GameId::HaloCe), &plan.edits).unwrap();
        let after = strings::read_string_list(&tag).unwrap();
        assert_eq!(after.entries.iter().map(|entry| entry.texts[0].as_deref().unwrap()).collect::<Vec<_>>(), vec!["Second 日本語", "First |n line"]);
        fs::remove_dir_all(folder).unwrap();
    }

    /// Classic text has no identity column, so Amend has nothing to match a
    /// line to and appends every string, as CSV without an Index does.
    #[test]
    fn classic_string_file_amend_appends_in_file_order() {
        let folder = scratch();
        let (mut tag, syntax) = fixture(GameId::HaloCe);
        let list = strings::read_string_list(&tag).unwrap();
        let path = folder.join("ce.txt");
        fs::write(&path, encode_text(&strings::ce_strings_file(["Appended one", "Appended two"]).unwrap())).unwrap();
        let paths = text_paths(&list, Some(0), "unused", &path);
        let plan = plan(&list, &paths, ImportMode::Amend, &syntax).unwrap();
        assert_eq!((plan.updated, plan.added, plan.removed), (0, 2, 0));
        strings::apply_string_list_edits(&mut tag, Some(GameId::HaloCe), &plan.edits).unwrap();
        let after = strings::read_string_list(&tag).unwrap();
        assert_eq!(after.entries.len(), list.entries.len() + 2);
        assert_eq!(after.entries[..list.entries.len()], list.entries[..]);
        assert_eq!(after.entries.last().and_then(|entry| entry.texts[0].as_deref()), Some("Appended two"));
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn string_files_accept_utf8_and_both_utf16_orders_and_reject_bad_input() {
        let text = "日本語 🙂";
        assert_eq!(decode_text(text.as_bytes()).unwrap(), text);
        assert_eq!(decode_text(&encode_text(text)).unwrap(), text);
        let big: Vec<_> = [0xfe, 0xff].into_iter().chain(text.encode_utf16().flat_map(u16::to_be_bytes)).collect();
        assert_eq!(decode_text(&big).unwrap(), text);
        assert!(decode_text(&[0xff, 0xfe, 0]).is_err());
        assert!(decode_text(&[0xff, 0xfe, 0, 0xd8]).is_err());
        assert!(decode_text(b"s0\0").is_err());
        let folder = scratch();
        let (tag, syntax) = fixture(GameId::Halo3);
        let list = strings::read_string_list(&tag).unwrap();
        let file = folder.join("broken.txt");
        let paths = text_paths(&list, Some(0), "unused", &file);
        for contents in ["s0 = \"Valid\"\nthis line is broken", "s0 = \"First\"\ns0 = \"Duplicate\"", "s0 = \"&unknown_glyph\""] {
            fs::write(&file, contents).unwrap();
            assert!(plan(&list, &paths, ImportMode::Amend, &syntax).is_err());
        }
        // Missing languages are left alone; an invalid present language rejects the whole batch.
        let all = text_paths(&list, None, "messages", &folder);
        fs::write(folder.join(string_file_name("messages", &list, 0)), "s0 = \"Valid\"").unwrap();
        let plan_one = plan(&list, &all, ImportMode::Amend, &syntax).unwrap();
        assert_eq!(plan_one.files, 1);
        fs::write(folder.join(string_file_name("messages", &list, 1)), "malformed").unwrap();
        assert!(plan(&list, &all, ImportMode::Amend, &syntax).is_err());
        fs::remove_dir_all(folder).unwrap();
    }
}
