//! HaloScript source export/import for scenario tags.
//! It owns the `source files` block <-> `.hsc` folder mapping; interactive UI and
//! document lifecycle management belong elsewhere.

use super::*;

/// Extension used for HaloScript source on disk, both directions.
const HSC_EXTENSION: &str = "hsc";

pub(in crate::app) fn is_scenario_group(group_tag: u32) -> bool {
    group_tag == u32::from_be_bytes(*b"scnr")
}

/// Write every element of the scenario's `source files` block into `output` as a
/// `.hsc` file.
pub(in crate::app) fn extract_scenario_scripts(
    source: &TagSource,
    entry: &TagEntry,
    output: &Path,
) -> anyhow::Result<String> {
    if !is_scenario_group(entry.group_tag) {
        anyhow::bail!(
            "Script extraction is only available for scenario tags, got {}",
            format_group_tag(entry.group_tag)
        );
    }
    let tag = read_entry(source, entry)?;
    write_source_files(&tag, output, &entry.display_path)
}

/// The half of the extract that works on a parsed tag — shared with the
/// round-trip test, which has no `TagSource` to read through.
fn write_source_files(tag: &TagFile, output: &Path, label: &str) -> anyhow::Result<String> {
    let files = read_source_files(tag)?;
    if files.is_empty() {
        anyhow::bail!("{label} has no script source files");
    }

    fs::create_dir_all(output)?;
    let mut written = 0usize;
    let mut empty = 0usize;
    let mut used = std::collections::HashSet::new();
    let mut renamed = Vec::new();
    for (index, (name, body)) in files.iter().enumerate() {
        // A source blob is stored NUL-terminated (the engine concatenates the
        // terminators too). Editors should not see the terminator, so cut it
        // here and put exactly one back on import.
        let text = source_text(body);
        if text.is_empty() {
            empty += 1;
            continue;
        }
        let (file_name, clashed) = unique_hsc_file_name(name, index, &mut used);
        if clashed {
            renamed.push(format!("{name} as {file_name}"));
        }
        fs::write(output.join(file_name), text)?;
        written += 1;
    }
    if written == 0 {
        anyhow::bail!("{label} has no non-empty script source files");
    }

    let mut message = format!("Extracted {written} script file(s) to {}", output.display());
    if empty > 0 {
        let _ = write!(message, "; skipped {empty} empty");
    }
    if !renamed.is_empty() {
        let _ = write!(message, "; renamed {} to keep names apart", renamed.join(", "));
    }
    Ok(message)
}

/// Replace the scenario's whole `source files` block with the `.hsc` files in
/// `folder`.
///
/// Deliberately touches nothing else: `scripts`, `globals` and `hs syntax
/// datums` still hold the *previously compiled* form of the old source, and the
/// engine runs those, not this text. Clearing them is left to the user.
pub(in crate::app) fn replace_scenario_scripts(
    tag: &mut TagFile,
    folder: &Path,
) -> anyhow::Result<String> {
    let files = read_hsc_folder(folder)?;
    if files.is_empty() {
        anyhow::bail!("No .hsc files found in {}", folder.display());
    }

    let previous = read_source_files(tag).unwrap_or_default();
    // The block is cleared before it is filled, so a value refused part-way
    // (a name too long for its field, say) would leave the open document half
    // rewritten. Put the old elements back on failure: they came out of this
    // block, so they go back in.
    if let Err(error) = fill_source_files(tag, &files) {
        let _ = fill_source_files(tag, &previous);
        return Err(error);
    }

    Ok(format!(
        "Imported {} script file(s) from {} (replacing {}); \
         compiled scripts were left as they were",
        files.len(),
        folder.display(),
        previous.len()
    ))
}

/// Replace the `source files` block's elements with `files`, as `(name, source)`.
fn fill_source_files(tag: &mut TagFile, files: &[(String, Vec<u8>)]) -> anyhow::Result<()> {
    // Each handle borrows the one above it, so they have to stay in scope
    // rather than being chained into a single expression.
    let mut root = tag.root_mut();
    let mut field = root
        .field_mut("source files")
        .ok_or_else(|| anyhow::anyhow!("Tag has no 'source files' block"))?;
    let mut block = field
        .as_block_mut()
        .ok_or_else(|| anyhow::anyhow!("'source files' is not a block"))?;
    block.clear();
    for (name, text) in files {
        let index = block.add_element();
        let mut element = block
            .element_mut(index)
            .ok_or_else(|| anyhow::anyhow!("Could not address new source file element"))?;
        if let Some(mut field) = element.field_mut("name") {
            field
                .set(TagFieldData::String(name.clone()))
                .map_err(|error| anyhow::anyhow!("Could not set source file name: {error:?}"))?;
        }
        // The blob the engine reads is NUL-terminated, so make sure there is a
        // terminator — but only add one if the file does not already end in it
        // (a folder extracted by some other tool may keep it).
        let mut body = text.clone();
        if body.last() != Some(&0) {
            body.push(0);
        }
        element
            .field_mut("source")
            .ok_or_else(|| anyhow::anyhow!("'source files' element has no 'source' field"))?
            .set(TagFieldData::Data(body))
            .map_err(|error| anyhow::anyhow!("Could not set source file body: {error:?}"))?;
    }
    Ok(())
}

/// `(name, source bytes)` per element of the scenario's `source files` block.
fn read_source_files(tag: &TagFile) -> anyhow::Result<Vec<(String, Vec<u8>)>> {
    crate::core::script_tags::scenario_source_files(tag)
        .ok_or_else(|| anyhow::anyhow!("Tag has no 'source files' block"))
}

/// Read every `.hsc` in `folder` (non-recursive), sorted by file name so a
/// re-import of the same folder produces the same block order every time.
fn read_hsc_folder(folder: &Path) -> anyhow::Result<Vec<(String, Vec<u8>)>> {
    let mut files = Vec::new();
    for entry in fs::read_dir(folder)? {
        let path = entry?.path();
        if !path.is_file() {
            continue;
        }
        let is_hsc = path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case(HSC_EXTENSION));
        if !is_hsc {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        files.push((stem.to_owned(), fs::read(&path)?));
    }
    files.sort_by_key(|(name, _)| name.to_ascii_lowercase());
    Ok(files)
}

/// The text of a source blob: everything up to the first NUL.
///
/// The engine tokenizes each blob as its own C string — a `;` line comment ends
/// at `\0` as well as at `\n` — so the terminator bounds the file and anything
/// after it is padding, not source. Cutting here (rather than trimming a
/// trailing run) is both what the engine reads and the only rule that
/// guarantees no NUL is ever written into a text file.
fn source_text(body: &[u8]) -> &[u8] {
    let end = body
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(body.len());
    &body[..end]
}

/// File name for a source-file element. Falls back to the element index when the
/// element has no name, so an unnamed file still round-trips instead of
/// colliding on an empty name.
///
/// The name is made writable by the shared rule for one untrusted name
/// ([`blam_tags::paths::safe_file_name`]): separators, characters Windows
/// refuses and control characters become `_`, outer dots and spaces go, and a
/// reserved device name gets a leading `_`.
fn hsc_file_name(name: &str, index: usize) -> String {
    let stem = blam_tags::paths::safe_file_name(name, &format!("source_{index}"));
    format!("{stem}.{HSC_EXTENSION}")
}

/// [`hsc_file_name`], made unique among the names already in `used`, and
/// whether it had to change.
///
/// Two elements can sanitize to one name (`solo/a30` and `solo_a30`), or differ
/// only in letter case, which a case-insensitive file system treats as one
/// file; the second would silently overwrite the first.
fn unique_hsc_file_name(
    name: &str,
    index: usize,
    used: &mut std::collections::HashSet<String>,
) -> (String, bool) {
    let (path, clashed) =
        super::import_info::unique_relative_path(PathBuf::from(hsc_file_name(name, index)), index, used);
    (path.to_string_lossy().into_owned(), clashed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_source_files_that_sanitize_alike_get_separate_files() {
        let mut used = std::collections::HashSet::new();
        let (first, first_renamed) = unique_hsc_file_name("solo/a30", 0, &mut used);
        let (second, second_renamed) = unique_hsc_file_name("solo_a30", 1, &mut used);
        let (third, third_renamed) = unique_hsc_file_name("SOLO_A30", 2, &mut used);
        assert_eq!(first, "solo_a30.hsc");
        assert!(!first_renamed);
        assert!(second_renamed && third_renamed);
        let distinct: std::collections::HashSet<String> =
            [&first, &second, &third].iter().map(|name| name.to_lowercase()).collect();
        assert_eq!(distinct.len(), 3, "{first}, {second}, {third}");
    }

    #[test]
    fn source_text_cuts_at_the_first_terminator() {
        assert_eq!(source_text(b"(script foo)\0"), b"(script foo)");
        assert_eq!(source_text(b"(script foo)\0\0\0"), b"(script foo)");
        // Everything past the first NUL is padding the engine never reads, so
        // it must not reach the text file either.
        assert_eq!(source_text(b"a\0b\0"), b"a");
        assert_eq!(source_text(b"a\0\0b"), b"a");
        // No NUL at all (a blob written by something else) is still just text.
        assert_eq!(source_text(b"(script foo)"), b"(script foo)");
        assert_eq!(source_text(b""), b"");
        assert_eq!(source_text(b"\0\0"), b"");
    }

    /// Whatever the blob held, the bytes written to disk are NUL-free.
    #[test]
    fn extracted_text_never_contains_a_nul() {
        for blob in [
            b"(script foo)\0".as_slice(),
            b"a\0b\0".as_slice(),
            b"\0".as_slice(),
            b"plain".as_slice(),
        ] {
            assert!(
                !source_text(blob).contains(&0),
                "{blob:?} produced text with a NUL"
            );
        }
    }

    /// Import Scripts is one undo step: undoing it gives back the tag as it
    /// was, old source files and all. It was applied with only the dirty
    /// mark, so it could not be undone.
    #[test]
    fn importing_scripts_is_one_undo_step_back_to_the_old_source() {
        const KEY: &str = "file:levels\\a10\\a10.scenario";
        let old = scratch("undo-old", &[("old.hsc", b"(script old)".as_slice())]);
        let new = scratch("undo-new", &[("new.hsc", b"(script new)".as_slice())]);
        let mut tag = TagFile::new(test_definition_path("haloce_evolved/scenario.json")).unwrap();
        replace_scenario_scripts(&mut tag, &old).expect("the old source goes in");
        let group_tag = tag.group().tag;
        let mut app = crate::app::Baboon::for_test();
        app.model.kits[0].parsed_tags.insert(KEY.to_owned(), crate::core::document::TagDocument::clean(tag));

        app.import_scenario_scripts_from(0, KEY, &new);

        let doc = &app.model.kits[0].parsed_tags[KEY];
        assert_eq!(read_source_files(&doc.tag).unwrap()[0].0, "new");
        assert!(doc.dirty.is_set());
        assert_eq!(doc.journal.stacks().0.len(), 1, "one step");
        let before = doc.journal.peek_undo().expect("the import can be undone");
        let restored = crate::core::source::read_tag_from_bytes(before, None, None, group_tag).unwrap();
        assert_eq!(
            read_source_files(&restored).unwrap(),
            [("old".to_owned(), b"(script old)\0".to_vec())],
            "undo gives back the old source"
        );

        // A folder with nothing to import changes nothing and records nothing.
        let empty = scratch("undo-empty", &[]);
        app.import_scenario_scripts_from(0, KEY, &empty);
        assert_eq!(app.model.kits[0].parsed_tags[KEY].journal.stacks().0.len(), 1);
        for dir in [old, new, empty] {
            let _ = fs::remove_dir_all(dir);
        }
    }

    /// A `.hsc` that already carries a terminator must not get a second one.
    #[test]
    fn import_does_not_double_the_terminator() {
        let dir = scratch(
            "term",
            &[
                ("plain.hsc", b"(script foo)".as_slice()),
                ("already.hsc", b"(script bar)\0".as_slice()),
            ],
        );
        let mut tag = TagFile::new(test_definition_path("haloce_evolved/scenario.json")).unwrap();
        replace_scenario_scripts(&mut tag, &dir).expect("import");
        let files = read_source_files(&tag).unwrap();
        assert_eq!(files.len(), 2);
        for (name, body) in &files {
            assert_eq!(body.last(), Some(&0), "{name} should be terminated");
            assert_eq!(
                body.iter().filter(|byte| **byte == 0).count(),
                1,
                "{name} should carry exactly one terminator, got {body:?}"
            );
        }
        // Both bodies are the same script text plus one terminator, so the file
        // that arrived with a terminator and the one without land identically.
        assert_eq!(files[0].1, b"(script bar)\0");
        assert_eq!(files[1].1, b"(script foo)\0");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn file_names_are_sanitised_and_never_empty() {
        assert_eq!(hsc_file_name("a30", 0), "a30.hsc");
        // A path separator in a source-file name must not escape the folder.
        assert_eq!(hsc_file_name("solo/a30", 3), "solo_a30.hsc");
        assert_eq!(hsc_file_name("   ", 7), "source_7.hsc");
        assert_eq!(hsc_file_name("", 2), "source_2.hsc");
        // The shared rule's cases: names Windows can't write as given.
        assert_eq!(hsc_file_name("con", 0), "_con.hsc", "a reserved device name");
        assert_eq!(hsc_file_name("a30. ", 0), "a30.hsc", "a trailing dot and space Windows drops");
        assert_eq!(hsc_file_name("a30:b\u{1}", 0), "a30_b_.hsc", "a colon and a control character");
        assert_eq!(hsc_file_name("..", 4), "source_4.hsc", "dots alone are no name");
    }

    #[test]
    fn only_scenario_tags_are_accepted() {
        assert!(is_scenario_group(u32::from_be_bytes(*b"scnr")));
        assert!(!is_scenario_group(u32::from_be_bytes(*b"bipd")));
    }

    /// Build a scratch folder of `.hsc` files under a unique name.
    fn scratch(tag: &str, files: &[(&str, &[u8])]) -> PathBuf {
        let dir = crate::core::test_kits::unique_temp_dir(&format!("hsc-test-{tag}"));
        for (name, body) in files {
            fs::write(dir.join(name), body).unwrap();
        }
        dir
    }

    /// The always-runs gate: import a folder of `.hsc` into a real (schema-built)
    /// CE scenario, extract it back out, and require the files to come back byte
    /// for byte — then require a perturbed file to be detected.
    ///
    /// Built from the shipped schema rather than a scenario corpus so this runs
    /// everywhere. The corpus test below is an *additional* check, and it skips
    /// when the corpus is absent — which is why this one must not.
    #[test]
    fn hsc_folder_round_trips_through_a_scenario_tag() {
        let mut tag = TagFile::new(test_definition_path("haloce_evolved/scenario.json"))
            .expect("CE scenario schema builds a default tag");

        // Content chosen to break naive handling: CRLF, a trailing newline, a
        // `;*  *;` block comment, and a body that is already NUL-free.
        let source = scratch(
            "in",
            &[
                (
                    "a30.hsc",
                    b"(script static void foo\r\n\t(print \"hi\")\r\n)\r\n".as_slice(),
                ),
                (
                    "b_globals.hsc",
                    b";* commented\nout *;\n(global short g 1)\n".as_slice(),
                ),
                ("c_empty_ish.hsc", b"; only a comment\n".as_slice()),
                ("ignored.txt", b"not haloscript".as_slice()),
            ],
        );

        let message = replace_scenario_scripts(&mut tag, &source).expect("import");
        assert!(message.contains("Imported 3 script file(s)"), "{message}");
        let imported = read_source_files(&tag).expect("source files");
        assert_eq!(imported.len(), 3, "the .txt must not be imported");
        // Sorted by name, and each body carries exactly one terminator.
        assert_eq!(
            imported
                .iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>(),
            ["a30", "b_globals", "c_empty_ish"]
        );
        for (name, body) in &imported {
            assert_eq!(body.last(), Some(&0), "{name} should be NUL-terminated");
            assert_eq!(
                body.iter().filter(|byte| **byte == 0).count(),
                1,
                "{name} should carry exactly one terminator"
            );
        }

        let out = crate::core::test_kits::unique_temp_path("hsc-test-out");
        write_source_files(&tag, &out, "fixture").expect("extract");

        // Every .hsc must come back byte-identical to what went in.
        for name in ["a30.hsc", "b_globals.hsc", "c_empty_ish.hsc"] {
            let before = fs::read(source.join(name)).unwrap();
            let after = fs::read(out.join(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(after, before, "{name} did not round-trip");
        }
        assert!(!out.join("ignored.txt").exists());

        // Re-importing the extracted folder must land on the same block.
        replace_scenario_scripts(&mut tag, &out).expect("re-import");
        assert_eq!(
            read_source_files(&tag).unwrap(),
            imported,
            "second pass diverged"
        );

        // Negative control: the comparison above has to be capable of failing.
        fs::write(out.join("a30.hsc"), b"(script static void changed)\n").unwrap();
        replace_scenario_scripts(&mut tag, &out).expect("import perturbed");
        assert_ne!(
            read_source_files(&tag).unwrap(),
            imported,
            "a changed .hsc produced an identical block — this test proves nothing"
        );

        let _ = fs::remove_dir_all(&source);
        let _ = fs::remove_dir_all(&out);
    }

    /// Same round-trip against real shipped scenarios. Additional coverage over
    /// the schema-built fixture above; skips loudly when the corpus is absent.
    #[test]
    fn extract_then_import_round_trips_shipped_scenarios() {
        let dir = crate::core::test_kits::ce_scenarios();
        if !dir.is_dir() {
            eprintln!("skipping: set BLAM_TEST_CE_SCENARIOS to a folder of .scenario tags");
            return;
        }
        let scenarios: Vec<PathBuf> = fs::read_dir(&dir)
            .expect("BLAM_TEST_CE_SCENARIOS is readable")
            .filter_map(|entry| {
                let path = entry.ok()?.path();
                (path.extension()?.eq_ignore_ascii_case("scenario")).then_some(path)
            })
            .collect();
        assert!(!scenarios.is_empty(), "no .scenario tags in {}", dir.display());

        for path in &scenarios {
            let label = path.display().to_string();
            let mut tag = TagFile::read(path).expect("scenario reads");
            let before = read_source_files(&tag).expect("has source files");
            if before.is_empty() {
                continue;
            }

            let out = crate::core::test_kits::unique_temp_path(&format!(
                "hsc-{}",
                path.file_stem().unwrap().to_string_lossy()
            ));
            write_source_files(&tag, &out, &label).expect("extract");
            replace_scenario_scripts(&mut tag, &out).expect("import");
            let after = read_source_files(&tag).expect("still has source files");

            // Extraction skips empty bodies, so compare against what was written.
            let expected: Vec<(String, Vec<u8>)> = {
                let mut kept: Vec<(String, Vec<u8>)> = before
                    .iter()
                    .enumerate()
                    .filter(|(_, (_, body))| !source_text(body).is_empty())
                    .map(|(index, (name, body))| {
                        let mut normalised = source_text(body).to_vec();
                        normalised.push(0);
                        // The name survives only as far as the file name does.
                        let stem = hsc_file_name(name, index)
                            .trim_end_matches(".hsc")
                            .to_owned();
                        (stem, normalised)
                    })
                    .collect();
                kept.sort_by_key(|(a, _)| a.to_ascii_lowercase());
                kept
            };
            assert_eq!(after.len(), expected.len(), "{label}: element count");
            for (index, ((got_name, got), (want_name, want))) in
                after.iter().zip(expected.iter()).enumerate()
            {
                assert_eq!(got_name, want_name, "{label}: name of element {index}");
                assert_eq!(got, want, "{label}: body of element {index}");
            }

            // Negative control: the comparison above must be capable of failing.
            // Perturb one byte on disk and confirm the re-import no longer matches.
            let first = fs::read_dir(&out)
                .unwrap()
                .filter_map(|e| e.ok())
                .map(|e| e.path())
                .find(|p| p.extension().is_some_and(|x| x == "hsc"))
                .expect("at least one .hsc was written");
            let mut perturbed = fs::read(&first).unwrap();
            perturbed.extend_from_slice(b"\n; control\n");
            fs::write(&first, &perturbed).unwrap();
            replace_scenario_scripts(&mut tag, &out).expect("re-import");
            let control = read_source_files(&tag).expect("source files");
            assert_ne!(
                control, expected,
                "{label}: control did not diverge — the round-trip check proves nothing"
            );

            let _ = fs::remove_dir_all(&out);
        }
    }
}
