//! Spreadsheet/text codecs and one import policy shared by both formats.
use super::*;
use super::string_lists::{self, StringImportPlan, StringStoragePresentation};
use blam_tags::string_list::{self as strings, Storage, StringEntry, StringList, StringListEdit, TextSyntax};
use std::collections::{BTreeSet, HashMap};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::app) enum ImportMode { Amend, Replace }
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::app) enum StringFormat { Text, Csv }
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::app) enum StringMethod { Baboon, Tool }
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::app) enum StringDestination { Kit, Custom }
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::app) struct StringTransferOptions {
    pub format: StringFormat,
    pub mode: Option<ImportMode>,
    pub destination: StringDestination,
}

struct ImportRow { id: Option<String>, index: Option<usize>, texts: Vec<Option<String>> }

/// Strict CSV reader: quoted commas, doubled quotes and multiline fields.
fn csv_rows(text: &str) -> Result<Vec<Vec<String>>, String> {
    delimited_rows(text, ',')
}

/// Rows of `text` split at `delimiter`, with CSV's quoting.
///
/// A comma file is read strictly. Tab-separated text is clipboard data from
/// other applications, where a quote is usually just a character
/// (`Press "A" to continue`), so there a quote only quotes when it opens a
/// field and the whole field follows the quoting rules; otherwise the field's
/// raw text is taken as it is.
///
/// Blank lines are skipped, except in a file of one column: there a blank line
/// is an empty string, and in Replace, which goes by file order, dropping it
/// would move every later string up one index.
pub(in crate::app) fn delimited_rows(text: &str, delimiter: char) -> Result<Vec<Vec<String>>, String> {
    let lenient = delimiter == '\t';
    let kind = if delimiter == ',' { "CSV" } else { "Pasted" };
    // Each row with whether it was a blank line, decided once the column count
    // is known.
    let mut lines: Vec<(Vec<String>, bool)> = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    // The field's characters exactly as they appeared, quotes included, for
    // the lenient fallback.
    let mut raw = String::new();
    let mut quoted = false;
    let mut closed = false;
    let mut chars = text.trim_start_matches('\u{feff}').chars().peekable();
    while let Some(c) = chars.next() {
        if quoted {
            raw.push(c);
            if c == '"' {
                if chars.peek() == Some(&'"') { chars.next(); raw.push('"'); field.push('"'); }
                else { quoted = false; closed = true; }
            } else { field.push(c); }
        } else {
            match c {
                '"' if field.is_empty() && !closed => { raw.push(c); quoted = true; }
                _ if closed && lenient && c != delimiter && c != '\r' && c != '\n' => {
                    // Text after a closing quote: the quote was never quoting.
                    raw.push(c);
                    field.clone_from(&raw);
                    closed = false;
                }
                '"' if lenient => { raw.push(c); field.push(c); }
                '"' => return Err(format!("Unexpected quote in {kind} field")),
                c if c == delimiter => { row.push(std::mem::take(&mut field)); raw.clear(); closed = false; }
                '\r' | '\n' => {
                    if c == '\r' && chars.peek() == Some(&'\n') { chars.next(); }
                    row.push(std::mem::take(&mut field));
                    raw.clear();
                    let blank = !lenient && !closed && row.len() == 1 && row[0].is_empty();
                    lines.push((std::mem::take(&mut row), blank));
                    closed = false;
                }
                _ if closed => return Err(format!("Unexpected text after a closing {kind} quote")),
                _ => { raw.push(c); field.push(c); }
            }
        }
    }
    if quoted {
        if !lenient { return Err(format!("{kind} text ends inside a quoted field")); }
        field.clone_from(&raw);
    }
    if closed || !field.is_empty() || !row.is_empty() {
        row.push(field);
        let blank = !lenient && !closed && row.len() == 1 && row[0].is_empty();
        lines.push((row, blank));
    }
    // Leading and trailing blank lines are never strings.
    let first = lines.iter().position(|(_, blank)| !blank).unwrap_or(lines.len());
    let last = lines.iter().rposition(|(_, blank)| !blank).map_or(first, |last| last + 1);
    let lines = &mut lines[first..last.max(first)];
    let single_column = lines.first().is_some_and(|(header, _)| header.len() == 1);
    Ok(lines
        .iter_mut()
        .filter(|(_, blank)| single_column || !*blank)
        .map(|(row, _)| std::mem::take(row))
        .collect())
}

pub(in crate::app) fn export_csv(list: &StringList, language: Option<usize>, syntax: &TextSyntax) -> Result<Vec<u8>, String> {
    let languages: Vec<_> = language.map_or_else(|| (0..list.languages.len()).collect(), |index| vec![index]);
    if languages.iter().any(|&index| index >= list.languages.len()) { return Err("Language no longer exists".to_owned()); }
    let mut header = vec![if list.storage == Storage::Classic { "Index".to_owned() } else { list.storage.identity_label().to_owned() }];
    header.extend(languages.iter().map(|&index| match list.storage {
        Storage::Multilingual => format!("{} Text", list.languages[index].name),
        Storage::Classic | Storage::HudMessages => list.storage.text_label().to_owned(),
    }));
    let mut text = format!("\u{feff}{}\r\n", header.iter().map(|value| crate::core::artifacts::csv_field(value)).collect::<Vec<_>>().join(","));
    let mut ids = BTreeSet::new();
    for (index, entry) in list.entries.iter().enumerate() {
        let identity = if list.storage == Storage::Classic { index.to_string() } else {
            let id = entry.id.clone().unwrap_or_default();
            if id.trim().is_empty() || !ids.insert(id.clone()) { return Err("CSV export requires unique, nonempty String IDs".to_owned()); }
            id
        };
        let mut row = vec![identity];
        row.extend(languages.iter().map(|&language| strings::format_shown(entry.texts[language].as_deref().unwrap_or_default(), syntax)));
        text.push_str(&row.iter().map(|value| crate::core::artifacts::csv_field(value)).collect::<Vec<_>>().join(","));
        text.push_str("\r\n");
    }
    Ok(text.into_bytes())
}

pub(in crate::app) fn plan_csv_import(list: &StringList, bytes: &[u8], mode: ImportMode, syntax: &TextSyntax) -> Result<StringImportPlan, String> {
    let text = string_lists::decode_text(bytes)?;
    let mut records = csv_rows(&text)?.into_iter();
    let header = records.next().ok_or("CSV has no header")?;
    let mut names = BTreeSet::new();
    let mut id_column = None;
    let mut index_column = None;
    let mut columns = Vec::new();
    for (column, name) in header.iter().enumerate() {
        let normalized = name.trim().to_lowercase();
        if !names.insert(normalized.clone()) { return Err(format!("Duplicate CSV column: {name}")); }
        match normalized.as_str() {
            "name" | "message name" | "string id" | "string_id" => {
                if id_column.replace(column).is_some() {
                    return Err("Multiple String ID columns".to_owned());
                }
            }
            "index" => index_column = Some(column),
            _ => {
                let language = if list.storage != Storage::Multilingual && matches!(normalized.as_str(), "string text" | "text") { Some(0) }
                else { list.languages.iter().position(|language| {
                    normalized == language.name.to_lowercase() || normalized == format!("{} text", language.name.to_lowercase())
                }) };
                let language = language.ok_or_else(|| format!("Unknown CSV column: {name}"))?;
                if columns.iter().any(|&(_, index)| index == language) { return Err(format!("Multiple columns for {}", list.languages[language].name)); }
                columns.push((column, language));
            }
        }
    }
    if list.storage.has_ids() && id_column.is_none() { return Err("CSV requires a String ID column".to_owned()); }
    if columns.is_empty() { return Err("CSV has no language text columns".to_owned()); }
    let mut rows = Vec::new();
    for (number, record) in records.enumerate() {
        if record.len() != header.len() { return Err(format!("CSV row {} has {} fields; expected {}", number + 2, record.len(), header.len())); }
        let index = index_column.filter(|&column| list.storage == Storage::Classic && mode == ImportMode::Amend && !record[column].trim().is_empty())
            .map(|column| record[column].trim().parse::<usize>().map_err(|_| format!("Invalid Index on CSV row {}", number + 2))).transpose()?;
        let mut texts = vec![None; list.languages.len()];
        for &(column, language) in &columns {
            let parsed = strings::parse_shown(&record[column], syntax).map_err(|error| {
                format!("CSV row {}, {} contains invalid glyph/escape notation at {error:?}", number + 2, list.languages[language].name)
            })?;
            if parsed.encode_utf16().count() > list.max_text_units() {
                return Err(format!("CSV row {} exceeds this engine's string length limit", number + 2));
            }
            texts[language] = (!parsed.is_empty()).then_some(parsed);
        }
        rows.push(ImportRow { id: id_column.map(|column| record[column].clone()), index, texts });
    }
    plan_rows(list, rows, columns.iter().map(|&(_, language)| language).collect(), mode, 1)
}

fn plan_rows(list: &StringList, rows: Vec<ImportRow>, mut languages: BTreeSet<usize>, mode: ImportMode, files: usize) -> Result<StringImportPlan, String> {
    let mut notes = Vec::new();
    languages.retain(|&language| {
        let used = rows.iter().any(|row| row.texts[language].is_some());
        if !used { notes.push(format!("{} ignored: column is empty", list.languages[language].name)); }
        used
    });
    let mut seen = BTreeSet::new();
    let mut existing = HashMap::new();
    if list.storage.has_ids() {
        for (index, entry) in list.entries.iter().enumerate() {
            let id = entry.id.as_deref().unwrap_or_default();
            if existing.insert(id.to_owned(), index).is_some() { return Err(format!("Duplicate String ID in tag: {id}")); }
        }
    }
    let mut after = if mode == ImportMode::Amend { list.entries.clone() } else { Vec::new() };
    // The old index of each entry in `after`, or `None` for one this import adds.
    let mut origin: Vec<Option<usize>> = if mode == ImportMode::Amend { (0..list.entries.len()).map(Some).collect() } else { Vec::new() };
    let mut updated = 0;
    let mut added = 0;
    let mut cleared = 0;
    // The old index of each row Replace keeps, in file order.
    let mut kept_order = Vec::new();
    for row in rows {
        let old = if list.storage.has_ids() {
            let id = row.id.as_deref().unwrap_or_default();
            if list.storage == Storage::HudMessages { strings::validate_hud_name(id)?; }
            if id.trim().is_empty() || id.trim() != id || id.chars().any(char::is_control) {
                return Err("String IDs must be nonempty and cannot contain surrounding whitespace or control characters".to_owned());
            }
            if !seen.insert(id.to_owned()) { return Err(format!("Duplicate String ID in file: {id}")); }
            existing.get(id).copied()
        } else if mode == ImportMode::Amend {
            if let Some(index) = row.index {
                if index >= list.entries.len() { return Err(format!("Index {index} does not exist; leave Index blank to append a string")); }
                if !seen.insert(index.to_string()) { return Err(format!("Duplicate Index in file: {index}")); }
            }
            row.index
        } else { (after.len() < list.entries.len()).then_some(after.len()) };
        let mut entry = old.map_or_else(|| StringEntry { id: row.id.clone(), texts: vec![None; list.languages.len()] }, |index| list.entries[index].clone());
        if list.storage == Storage::Classic { entry.id = None; }
        for &language in &languages {
            if row.texts[language].is_some() || mode == ImportMode::Replace {
                if entry.texts[language].is_some() && row.texts[language].is_none() { cleared += 1; }
                entry.texts[language].clone_from(&row.texts[language]);
            }
        }
        if let Some(index) = old {
            if entry != list.entries[index] { updated += 1; }
            if mode == ImportMode::Amend { after[index] = entry; }
            else { kept_order.push(index); after.push(entry); origin.push(Some(index)); }
        } else { added += 1; after.push(entry); origin.push(None); }
    }
    let reordered = moved_rows(&kept_order);
    let removed = if mode == ImportMode::Replace {
        if list.storage == Storage::Classic { list.entries.len().saturating_sub(after.len()) }
        else { existing.keys().filter(|id| !seen.contains(*id)).count() }
    } else { 0 };
    let edits = if after == list.entries { Vec::new() } else { list_edits(&list.entries, after, &origin) };
    Ok(StringImportPlan { edits, updated, added, removed, files, cleared, reordered, notes })
}

/// The edits that turn `before` into `after`, where `origin[i]` is the index in
/// `before` that `after[i]` came from (`None` for a new entry).
///
/// When the kept entries stay at their own indices, ahead of every new one,
/// each changed cell is one `SetText` (or `SetId`), the dropped tail one
/// `Remove`, and the new entries one `Insert` at the end: the journal holds what
/// changed, and every entry keeps whatever the tag stores beside its texts.
/// Anything else (a reorder, a removal in the middle, a new entry between kept
/// ones) is the whole list removed and inserted again. Journals written in that
/// shape by older versions, for every edit, still apply as they did: this only
/// changes what new edits record.
fn list_edits(before: &[StringEntry], after: Vec<StringEntry>, origin: &[Option<usize>]) -> Vec<StringListEdit> {
    let kept = origin.iter().take_while(|old| old.is_some()).count();
    let in_place = origin[..kept].iter().enumerate().all(|(at, old)| *old == Some(at))
        && origin[kept..].iter().all(Option::is_none)
        // `SetId` cannot take an id away; Classic entries have none to take.
        && (0..kept).all(|at| after[at].id == before[at].id || after[at].id.is_some());
    if !in_place {
        let mut edits = Vec::new();
        if !before.is_empty() { edits.push(StringListEdit::Remove { indices: (0..before.len()).collect() }); }
        if !after.is_empty() { edits.push(StringListEdit::Insert { at: 0, entries: after }); }
        return edits;
    }
    let mut edits = Vec::new();
    for (index, (old, new)) in before.iter().zip(&after).enumerate() {
        if let Some(id) = new.id.as_ref().filter(|id| old.id.as_ref() != Some(*id)) {
            edits.push(StringListEdit::SetId { index, id: id.clone() });
        }
        for (language, text) in new.texts.iter().enumerate() {
            let text = text.as_deref().unwrap_or_default();
            // Empty and absent are one state to the engine (`SetText` with "" clears).
            if old.texts.get(language).and_then(Option::as_deref).unwrap_or_default() != text {
                edits.push(StringListEdit::SetText { index, language, text: text.to_owned() });
            }
        }
    }
    if kept < before.len() { edits.push(StringListEdit::Remove { indices: (kept..before.len()).collect() }); }
    let added = after.into_iter().skip(kept).collect::<Vec<_>>();
    if !added.is_empty() { edits.push(StringListEdit::Insert { at: kept, entries: added }); }
    edits
}

/// How many of the kept rows changed their order relative to each other.
///
/// Everything outside the longest run already in order has moved. Comparing
/// each row's old index with its new position instead counted every row after
/// a removed one as reordered, though none of them had moved.
fn moved_rows(old_indices: &[usize]) -> usize {
    // Patience sorting: `tails[n]` is the smallest last index of any in-order
    // run of length `n + 1` seen so far.
    let mut tails: Vec<usize> = Vec::new();
    for &index in old_indices {
        let at = tails.partition_point(|&tail| tail < index);
        if at == tails.len() { tails.push(index); } else { tails[at] = index; }
    }
    old_indices.len() - tails.len()
}

/// Text files participate in the same Amend/Replace policy as CSV.
pub(in crate::app) fn plan_text_import(
    list: &StringList,
    paths: &[(usize, PathBuf)],
    mode: ImportMode,
    syntax: &TextSyntax,
) -> Result<StringImportPlan, String> {
    let mut rows: Vec<ImportRow> = Vec::new();
    let mut by_id = HashMap::new();
    let mut languages = BTreeSet::new();
    let mut files = 0;
    for (language, path) in paths {
        if paths.len() > 1 && !path.exists() { continue; }
        let text = string_lists::decode_text(&fs::read(path).map_err(|error| format!("{}: {error}", path.display()))?)?;
        files += 1;
        languages.insert(*language);
        if list.storage == Storage::Classic {
            for (index, text) in strings::parse_ce_strings_file(&text).into_iter().enumerate() {
                if text.encode_utf16().count() > list.max_text_units() { return Err("An imported string exceeds this engine's length limit".to_owned()); }
                rows.push(ImportRow { id: None, index: Some(index), texts: vec![(!text.is_empty()).then_some(text)] });
            }
        } else {
            let mut seen = BTreeSet::new();
            let parsed = match list.storage {
                Storage::HudMessages => strings::parse_hud_messages_file(&text, syntax)?,
                Storage::Multilingual | Storage::Classic => strings::parse_strings_file(&text, syntax)?,
            };
            for (id, text) in parsed {
                if !seen.insert(id.clone()) { return Err(format!("Duplicate String ID in {}: {id}", path.display())); }
                if text.encode_utf16().count() > list.max_text_units() { return Err("An imported string exceeds this engine's length limit".to_owned()); }
                let index = *by_id.entry(id.clone()).or_insert_with(|| {
                    rows.push(ImportRow { id: Some(id), index: None, texts: vec![None; list.languages.len()] });
                    rows.len() - 1
                });
                rows[index].texts[*language] = (!text.is_empty()).then_some(text);
            }
        }
    }
    if files == 0 { return Err("No matching strings files found".to_owned()); }
    // Classic text has no identity column: Amend appends, like CSV without Index.
    if list.storage == Storage::Classic { for row in &mut rows { row.index = None; } }
    plan_rows(list, rows, languages, mode, files)
}

/// Replace an exported strings file, in the error wording the export reports.
pub(super) fn write_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    crate::core::fs_atomic::write_atomic(path, bytes).map_err(|error| format!("{}: {error}", path.display()))
}

/// Canonical source paths, preserving the tag's relative tree.
pub(in crate::app) fn kit_text_paths(
    layout: &crate::core::source::KitLayout,
    game: Option<GameId>,
    relative: &Path,
    list: &StringList,
    language: Option<usize>,
) -> Result<Vec<(usize, PathBuf)>, String> {
    let mut paths = Vec::new();
    for index in language.map_or_else(|| (0..list.languages.len()).collect(), |index| vec![index]) {
        let name = list.languages.get(index).ok_or("Language no longer exists")?.name.to_lowercase();
        let suffix = match name.as_str() {
            "english" => None,
            "japanese" => Some("jpn"), "german" => Some("de"), "french" => Some("fr"),
            "spanish" => Some("sp"), "italian" => Some("it"), "korean" => Some("kor"),
            "chinese" | "traditional chinese" | "chinese (traditional)" => Some("cht"),
            "simplified chinese" | "chinese (simplified)" => Some("chs"),
            "portuguese" => Some("pt"), "polish" => Some("pl"), "russian" => Some("ru"),
            "mexican" | "spanish (mexican)" | "mexican spanish" | "spanish (latin america)" => Some("mx"),
            _ if list.storage != Storage::Multilingual => None,
            _ => return Err(format!("No verified data-folder mapping for {}", list.languages[index].name)),
        };
        let directory = if matches!(game, Some(GameId::Halo3 | GameId::Halo3Odst)) && suffix.is_some() {
            let long = match suffix {
                Some("mx") => "mexican", Some("cht") => "chinese", Some("chs") => "chinese_simplified", _ => &name,
            };
            layout.data_for_language(Some(long))
        } else { layout.data_for_language(suffix) };
        // Appended, not swapped in: the relative path is a tag name with its
        // extension already gone, so a dot left in it (`msg_1.5`) is part of
        // the name.
        paths.push((index, crate::app::import::append_extension(directory.join(relative), list.storage.text_extension())));
    }
    Ok(paths)
}

/// The string list tag a transfer names its files after: its file stem, and
/// its path relative to the tags folder without the extension.
#[derive(Clone, Copy)]
pub(in crate::app) struct TransferTag<'a> {
    pub(in crate::app) stem: &'a str,
    pub(in crate::app) relative: &'a Path,
}

pub(in crate::app) fn transfer_paths(
    list: &StringList,
    language: Option<usize>,
    tag: TransferTag<'_>,
    path: &Path,
    layout: Option<&crate::core::source::KitLayout>,
    game: Option<GameId>,
    options: StringTransferOptions,
) -> Result<Vec<(usize, PathBuf)>, String> {
    let TransferTag { stem, relative } = tag;
    if relative.is_absolute() || relative.components().any(|part| !matches!(part, std::path::Component::Normal(_))) {
        return Err("Invalid tag-relative source path".to_owned());
    }
    if options.format == StringFormat::Csv {
        let path = if options.destination == StringDestination::Kit {
            crate::app::import::append_extension(layout.ok_or("No editing kit data folder")?.data.join(relative), "csv")
        } else {
            path.to_owned()
        };
        return Ok(vec![(0, path)]);
    }
    if options.destination == StringDestination::Kit { return kit_text_paths(layout.ok_or("No editing kit data folder")?, game, relative, list, language); }
    let mut paths = Vec::new();
    for index in language.map_or_else(|| (0..list.languages.len()).collect(), |index| vec![index]) {
        if index >= list.languages.len() { return Err("Language no longer exists".to_owned()); }
        paths.push((index, if language.is_some() { path.to_owned() } else { path.join(string_lists::string_file_name(stem, list, index)) }));
    }
    Ok(paths)
}

/// Write one strings text file per `(language, path)`. Every language is
/// rendered before the first file is written, so a string that cannot be
/// represented leaves no partial set behind.
pub(in crate::app) fn write_text_files(list: &StringList, paths: &[(usize, PathBuf)], syntax: &TextSyntax) -> Result<usize, String> {
    let files: Vec<_> = paths.iter().map(|(language, path)| {
        string_lists::export_text(list, *language, syntax).map(|text| (path, string_lists::encode_text(&text)))
    }).collect::<Result<_, _>>()?;
    for (path, bytes) in &files { write_file(path, bytes)?; }
    Ok(files.len())
}

pub(in crate::app) fn transfer_import_plan(
    list: &StringList,
    paths: &[(usize, PathBuf)],
    options: StringTransferOptions,
    syntax: &TextSyntax,
) -> Result<StringImportPlan, String> {
    let mode = options.mode.ok_or("Choose Amend or Replace before importing")?;
    match options.format {
        StringFormat::Csv => plan_csv_import(list, &fs::read(&paths[0].1).map_err(|error| error.to_string())?, mode, syntax),
        StringFormat::Text => plan_text_import(list, paths, mode, syntax),
    }
}

/// Only commands documented for the engine are offered. Shell metacharacters
/// are refused because the existing terminal runner accepts a command line.
pub(in crate::app) fn tool_string_command(game: Option<GameId>, import: bool, relative: &Path) -> Result<String, String> {
    let path = relative.to_string_lossy().replace('/', "\\");
    let unsafe_char = path.chars().any(|c| c.is_control() || "\"&|<>^%!`$".contains(c));
    let escapes = relative.is_absolute() || relative.components().any(|part| !matches!(part, std::path::Component::Normal(_)));
    if unsafe_char || escapes {
        return Err("This tag path cannot be safely passed to tool.exe".to_owned());
    }
    let parent = path.rsplit_once('\\').map_or("", |(parent, _)| parent);
    // Both import verbs take a folder; for a tag at the top of the tags
    // folder that is the whole data folder, which is not what was asked for.
    if import && parent.is_empty() && matches!(game, Some(GameId::Halo2 | GameId::HaloCe)) {
        return Err("tool.exe imports strings a folder at a time, and this tag is not in one. Use Baboon instead.".to_owned());
    }
    let (verb, argument) = match (game, import) {
        (Some(GameId::Halo2), false) => ("extract-unicode-strings", path.as_str()),
        (Some(GameId::Halo2), true) => ("new-strings", parent),
        (Some(GameId::HaloCe), true) => ("unicode-strings", parent),
        _ => return Err("No verified Unicode-string tool command is available for this engine and operation. Use Baboon instead.".to_owned()),
    };
    Ok(format!("tool {verb} \"{argument}\""))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dropping_an_early_row_does_not_count_the_rest_as_reordered() {
        let kept: Vec<usize> = (1..100).collect();
        assert_eq!(moved_rows(&kept), 0);
        assert_eq!(moved_rows(&[1, 0, 2, 3]), 1);
        assert_eq!(moved_rows(&[3, 2, 1, 0]), 3);
    }

    #[test]
    fn a_blank_line_in_a_one_column_csv_is_an_empty_string() {
        let rows = csv_rows("String Text\nOne\n\nTwo\n\n").unwrap();
        assert_eq!(rows, [vec!["String Text"], vec!["One"], vec![""], vec!["Two"]]);
        // Blank lines still separate nothing in a file of several columns.
        assert_eq!(csv_rows("A,B\n1,2\n\n3,4\n").unwrap().len(), 3);
    }

    #[test]
    fn pasted_text_with_quotes_in_it_is_taken_as_written() {
        assert_eq!(delimited_rows("Press \"A\" to continue", '\t').unwrap(), [vec!["Press \"A\" to continue"]]);
        assert_eq!(delimited_rows("\"Hi\" he said\tnext", '\t').unwrap(), [vec!["\"Hi\" he said", "next"]]);
        // A properly quoted cell still unquotes.
        assert_eq!(delimited_rows("\"a\tb\"\tc", '\t').unwrap(), [vec!["a\tb", "c"]]);
    }

    #[test]
    fn a_dotted_string_list_name_keeps_its_dot_in_the_data_folder() {
        let layout = crate::core::source::KitLayout::from_tags_folder(Path::new("kit/tags")).unwrap();
        let list = StringList { storage: Storage::Classic, languages: Vec::new(), entries: Vec::new(), damaged_offsets: 0, pairs: Vec::new() };
        let options = StringTransferOptions { format: StringFormat::Csv, mode: None, destination: StringDestination::Kit };
        let paths = transfer_paths(&list, None, TransferTag { stem: "msg_1.5", relative: Path::new("ui/hud/msg_1.5") }, Path::new(""), Some(&layout), None, options).unwrap();
        assert!(paths[0].1.to_string_lossy().ends_with("msg_1.5.csv"), "{}", paths[0].1.display());
    }

    #[test]
    fn a_root_level_string_list_is_not_imported_with_tool() {
        assert!(tool_string_command(Some(GameId::Halo2), true, Path::new("messages")).is_err());
        assert!(tool_string_command(Some(GameId::HaloCe), true, Path::new("messages")).is_err());
        assert!(tool_string_command(Some(GameId::Halo2), false, Path::new("messages")).is_ok());
    }

    fn fixture(game: GameId) -> (TagFile, TextSyntax) {
        let root = crate::core::bundled::locate_definitions_root();
        let group = if game == GameId::HaloCe { "unicode_string_list" } else { "multilingual_unicode_string_list" };
        let mut tag = TagFile::new(root.join(game.as_str()).join(format!("{group}.json"))).unwrap();
        let list = strings::read_string_list(&tag).unwrap();
        let entries = (0..3).map(|row| StringEntry {
            id: (game != GameId::HaloCe).then(|| format!("s{row}")),
            texts: (0..list.languages.len()).map(|language| {
                (language == 0 || row % 2 == 0).then(|| format!("{row}:{language} 日本語 한글 中文 , \"quoted\"\r\nnext \u{e156}"))
            }).collect(),
        }).collect();
        strings::apply_string_list_edits(&mut tag, Some(game), &[StringListEdit::Insert { at: 0, entries }]).unwrap();
        (tag, TextSyntax::load(root.join(game.as_str())).unwrap())
    }

    fn imported(mut tag: TagFile, game: GameId, csv: &str, mode: ImportMode) -> (StringList, StringImportPlan) {
        let syntax = crate::app::strings_syntax::text_syntax(None, Some(game));
        let before = strings::read_string_list(&tag).unwrap();
        let plan = plan_csv_import(&before, csv.as_bytes(), mode, &syntax).unwrap();
        strings::apply_string_list_edits(&mut tag, Some(game), &plan.edits).unwrap();
        let bytes = tag.write_to_bytes().unwrap();
        let reopened = TagFile::read_from_bytes(&bytes).unwrap();
        let list = strings::read_string_list(&reopened).unwrap();
        assert_eq!(list.damaged_offsets, 0);
        (list, plan)
    }

    #[test]
    fn csv_round_trips_all_engines_languages_quotes_and_unicode() {
        for game in GameId::ALL {
            let (tag, syntax) = fixture(game);
            let list = strings::read_string_list(&tag).unwrap();
            for language in std::iter::once(None).chain((0..list.languages.len()).map(Some)) {
                let bytes = export_csv(&list, language, &syntax).unwrap();
                assert!(bytes.starts_with(&[0xef, 0xbb, 0xbf]));
                for mode in [ImportMode::Amend, ImportMode::Replace] {
                    let plan = plan_csv_import(&list, &bytes, mode, &syntax).unwrap();
                    assert!(plan.edits.is_empty(), "{game:?} {language:?} {mode:?}");
                }
            }
        }
    }

    /// An import that changes cells in place journals one `SetText` per
    /// changed cell (and appends with one `Insert`), not the whole list
    /// removed and inserted again; one that reorders still does the latter.
    /// Either shape, and the old remove-all/insert-all shape older versions
    /// journalled for every import, lands on the same list.
    #[test]
    fn an_in_place_import_journals_only_the_changed_cells() {
        let (tag, _) = fixture(GameId::Halo3);
        let before = strings::read_string_list(&tag).unwrap();
        let csv = "String ID,English Text\r\ns1,Changed\r\nnew_id,Added\r\n";
        let syntax = crate::app::strings_syntax::text_syntax(None, Some(GameId::Halo3));
        let plan = plan_csv_import(&before, csv.as_bytes(), ImportMode::Amend, &syntax).unwrap();
        assert!(matches!(plan.edits.as_slice(), [
            StringListEdit::SetText { index: 1, language: 0, text },
            StringListEdit::Insert { at: 3, entries },
        ] if text == "Changed" && entries.len() == 1), "{:?}", plan.edits);
        let (tag, _) = fixture(GameId::Halo3);
        let (amend, _) = imported(tag, GameId::Halo3, csv, ImportMode::Amend);

        // The shape older versions journalled for the same import still applies
        // to the same result, so undo steps and recovery journals they wrote
        // replay unchanged.
        let (mut old_shape, _) = fixture(GameId::Halo3);
        let mut after = before.entries.clone();
        after[1].texts[0] = Some("Changed".to_owned());
        let mut added = StringEntry { id: Some("new_id".to_owned()), texts: vec![None; before.languages.len()] };
        added.texts[0] = Some("Added".to_owned());
        after.push(added);
        strings::apply_string_list_edits(&mut old_shape, Some(GameId::Halo3), &[
            StringListEdit::Remove { indices: (0..before.entries.len()).collect() },
            StringListEdit::Insert { at: 0, entries: after },
        ]).unwrap();
        assert_eq!(strings::read_string_list(&old_shape).unwrap().entries, amend.entries);

        // The disagreeing case: a Replace that reorders rewrites the list.
        let plan = plan_csv_import(&before, b"String ID,English Text\ns2,x\ns0,y\n", ImportMode::Replace, &syntax).unwrap();
        assert!(matches!(plan.edits.first(), Some(StringListEdit::Remove { indices }) if indices.len() == before.entries.len()), "{:?}", plan.edits);
        // A Replace that keeps the leading rows in order drops only the tail.
        let plan = plan_csv_import(&before, b"String ID,English Text\ns0,x\n", ImportMode::Replace, &syntax).unwrap();
        assert!(plan.edits.iter().all(|edit| !matches!(edit, StringListEdit::Insert { .. })), "{:?}", plan.edits);
        assert!(matches!(plan.edits.last(), Some(StringListEdit::Remove { indices }) if *indices == (1..before.entries.len()).collect::<Vec<_>>()), "{:?}", plan.edits);
    }

    #[test]
    fn csv_amend_keeps_order_and_blanks_replace_deletes_reorders_and_preserves_other_languages() {
        let (tag, _) = fixture(GameId::Halo3);
        let before = strings::read_string_list(&tag).unwrap();
        let csv = "String ID,English Text,Japanese Text\r\ns2,Changed,\r\ns0,,\r\nnew_id,新しい\u{e156},\r\n";
        let (amend, plan) = imported(tag, GameId::Halo3, csv, ImportMode::Amend);
        assert_eq!(amend.entries.iter().map(|entry| entry.id.as_deref().unwrap()).collect::<Vec<_>>(), ["s0", "s1", "s2", "new_id"]);
        assert_eq!(amend.entries[0], before.entries[0]);
        assert_eq!(amend.entries[1], before.entries[1]);
        assert_eq!(amend.entries[2].texts[0].as_deref(), Some("Changed"));
        assert_eq!(amend.entries[2].texts[1], before.entries[2].texts[1]);
        assert_eq!((plan.added, plan.removed, plan.cleared), (1, 0, 0));
        assert!(plan.notes.iter().any(|note| note.contains("Japanese ignored")));
        let (tag, _) = fixture(GameId::Halo3);
        let (replace, plan) = imported(tag, GameId::Halo3, csv, ImportMode::Replace);
        assert_eq!(replace.entries.iter().map(|entry| entry.id.as_deref().unwrap()).collect::<Vec<_>>(), ["s2", "s0", "new_id"]);
        assert_eq!(replace.entries[1].texts[0], None);
        assert_eq!(replace.entries[0].texts[1..], before.entries[2].texts[1..]);
        assert_eq!(replace.entries[1].texts[1..], before.entries[0].texts[1..]);
        assert_eq!((plan.added, plan.removed, plan.cleared), (1, 1, 1));
        assert!(plan.reordered > 0);
        let (tag, _) = fixture(GameId::Halo3);
        let (replace, plan) = imported(tag, GameId::Halo3, "String ID,Japanese Text\ns0,\ns2,翻訳\n", ImportMode::Replace);
        assert_eq!(replace.entries[0].texts[0], before.entries[0].texts[0]);
        assert_eq!(replace.entries[0].texts[1], None);
        assert_eq!(plan.cleared, 1);
    }

    #[test]
    fn hud_csv_and_hmt_share_named_amend_replace_and_lossless_exports() {
        let root=crate::core::bundled::locate_definitions_root();
        let mut tag=TagFile::new(root.join("haloce_mcc/hud_message_text.json")).unwrap();
        let entries=vec![StringEntry {id:Some("one".into()),texts:vec![Some("First %{18}".into())]},StringEntry {id:Some("two".into()),texts:vec![Some("Second %{32}".into())]}];
        strings::apply_string_list_edits(&mut tag,Some(GameId::HaloCe),&[StringListEdit::Insert {at:0,entries}]).unwrap();
        let list=strings::read_string_list(&tag).unwrap();
        let syntax=list.storage.text_syntax(TextSyntax::load(root.join("haloce_mcc")).unwrap());
        let csv=export_csv(&list,None,&syntax).unwrap();
        assert!(String::from_utf8(csv.clone()).unwrap().starts_with("\u{feff}Name,Text\r\n"));
        assert!(plan_csv_import(&list,&csv,ImportMode::Replace,&syntax).unwrap().edits.is_empty());
        let amend=plan_csv_import(&list,b"Name,Text\ntwo,Changed %jump\nthree,New\n",ImportMode::Amend,&syntax).unwrap();
        strings::apply_string_list_edits(&mut tag,Some(GameId::HaloCe),&amend.edits).unwrap();
        let amended=strings::read_string_list(&tag).unwrap();
        assert_eq!(amended.entries[0],list.entries[0]); assert_eq!(amended.entries.len(),3);
        assert_eq!(amended.entries[1].texts[0].as_deref(),Some("Changed %{22}"));
        let native=super::string_lists::export_text(&amended,0,&syntax).unwrap();
        let folder=std::env::temp_dir().join(format!("baboon-hud-{}",uuid::Uuid::new_v4())); fs::create_dir_all(&folder).unwrap();
        let source=folder.join("messages.hmt"); fs::write(&source,super::string_lists::encode_text(&native)).unwrap();
        assert!(plan_text_import(&amended,&[(0,source.clone())],ImportMode::Replace,&syntax).unwrap().edits.is_empty());
        let replaced=plan_csv_import(&amended,b"Name,Text\nthree,%zoom\none,\n",ImportMode::Replace,&syntax).unwrap();
        assert_eq!((replaced.removed,replaced.cleared),(1,1));
        strings::apply_string_list_edits(&mut tag,Some(GameId::HaloCe),&replaced.edits).unwrap();
        let replaced=strings::read_string_list(&tag).unwrap(); assert_eq!(replaced.entries[0].id.as_deref(),Some("three")); assert_eq!(replaced.entries[1].texts[0],None);
        assert!(plan_csv_import(&replaced,b"Name,Text\nthree,%unknown",ImportMode::Replace,&syntax).is_err());
        let layout=crate::core::source::KitLayout::from_tags_folder(Path::new("kit/tags")).unwrap();
        assert_eq!(kit_text_paths(&layout,Some(GameId::HaloCe),Path::new("ui/hud/messages"),&list,Some(0)).unwrap()[0].1,PathBuf::from("kit/data/ui/hud/messages.hmt"));
        fs::remove_file(source).unwrap(); fs::remove_dir(folder).unwrap();
    }

    #[test]
    fn classic_csv_indices_and_indexless_modes() {
        let (tag, _) = fixture(GameId::HaloCe);
        let before = strings::read_string_list(&tag).unwrap();
        let (amend, _) = imported(tag, GameId::HaloCe, "Index,String Text\n1,Changed\n,Added\n", ImportMode::Amend);
        assert_eq!(amend.entries.len(), 4);
        assert_eq!(amend.entries[0], before.entries[0]);
        assert_eq!(amend.entries[1].texts[0].as_deref(), Some("Changed"));
        assert_eq!(amend.entries[3].texts[0].as_deref(), Some("Added"));
        let (tag, _) = fixture(GameId::HaloCe);
        let (amend, _) = imported(tag, GameId::HaloCe, "String Text\nOne\nTwo\n", ImportMode::Amend);
        assert_eq!(amend.entries.len(), 5);
        assert_eq!(amend.entries[..3], before.entries);
        for csv in ["String Text\nOne\nTwo\n", "Index,String Text\n999,One\n0,Two\n"] {
            let (tag, _) = fixture(GameId::HaloCe);
            let (replace, _) = imported(tag, GameId::HaloCe, csv, ImportMode::Replace);
            assert_eq!(replace.entries.iter().map(|entry| entry.texts[0].as_deref().unwrap()).collect::<Vec<_>>(), ["One", "Two"]);
        }
    }

    #[test]
    fn csv_parser_handles_spreadsheet_quotes_multiline_and_rejects_invalid_input() {
        assert_eq!(csv_rows("A,B\r\n\"comma, quote \"\" and\r\nline\",value\r\n").unwrap()[1], ["comma, quote \" and\r\nline", "value"]);
        assert_eq!(csv_rows("A\n\"\"\n").unwrap().len(), 2);
        for text in ["A\n\"unfinished", "A\n\"closed\"junk", "A\nnot\"quoted"] { assert!(csv_rows(text).is_err()); }
        let (tag, syntax) = fixture(GameId::Halo3);
        let list = strings::read_string_list(&tag).unwrap();
        for csv in [
            "String ID,English Text\ns0,One\ns0,Two", "String ID,English Text\n,Text",
            "String ID,English Text\ns0,Too,many", "String ID,Unknown Text\ns0,Text",
            "String ID,English Text\ns0,&unknown_glyph", "String ID,English Text,english text\ns0,One,Two",
        ] { assert!(plan_csv_import(&list, csv.as_bytes(), ImportMode::Replace, &syntax).is_err(), "{csv}"); }
    }

    #[test]
    fn tool_commands_are_engine_specific_and_reject_shell_paths() {
        let relative = Path::new("ui/hud/messages");
        assert_eq!(tool_string_command(Some(GameId::Halo2), false, relative).unwrap(), "tool extract-unicode-strings \"ui\\hud\\messages\"");
        assert_eq!(tool_string_command(Some(GameId::Halo2), true, relative).unwrap(), "tool new-strings \"ui\\hud\"");
        assert_eq!(tool_string_command(Some(GameId::HaloCe), true, relative).unwrap(), "tool unicode-strings \"ui\\hud\"");
        assert!(tool_string_command(Some(GameId::Halo3), true, relative).is_err());
        for path in ["../outside", "ui/a&b", "ui/quoted\"", "ui/%temp%"] { assert!(tool_string_command(Some(GameId::Halo2), true, Path::new(path)).is_err()); }
    }

    #[test]
    fn kit_paths_use_halo2_language_folders_and_preserve_the_tag_tree() {
        let (tag, _) = fixture(GameId::Halo2);
        let list = strings::read_string_list(&tag).unwrap();
        let layout = crate::core::source::KitLayout::from_tags_folder(Path::new("kit/tags")).unwrap();
        let paths = kit_text_paths(&layout, Some(GameId::Halo2), Path::new("ui/hud/messages"), &list, None).unwrap();
        assert!(paths.iter().any(|(_, path)| path == &PathBuf::from("kit/data/ui/hud/messages.txt")));
        assert!(paths.iter().any(|(_, path)| path == &PathBuf::from("kit/data_fr/ui/hud/messages.txt")));
        assert!(paths.iter().any(|(_, path)| path == &PathBuf::from("kit/data_jpn/ui/hud/messages.txt")));
    }
}
