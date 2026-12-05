//! import info export operations.
//! It owns export transformation and file-output preparation; interactive UI and document lifecycle management belong elsewhere.

use super::*;
use flate2::read::ZlibDecoder;
use std::io::Read;

pub(in crate::app) fn extract_import_info_for_entry(
    source: &TagSource,
    entry: &TagEntry,
    output: &Path,
) -> anyhow::Result<String> {
    let tag = read_entry(source, entry)?;
    extract_import_info_from_tag(&tag, &entry.display_path, output)
}

/// Extract import-info streams from the render, physics, and collision tags
/// referenced by a Halo model (hlmt) tag.
pub(in crate::app) fn extract_import_info_for_model_entry(
    source: &TagSource,
    entry: &TagEntry,
    output: &Path,
) -> anyhow::Result<String> {
    let model = read_entry(source, entry)?;
    let root = model.root();
    let references = [
        (
            "render_model",
            tag_ref_path(&root, "render model"),
            "render_model",
            *b"mode",
        ),
        (
            "physics_model",
            tag_ref_path(&root, "physics_model").or_else(|| tag_ref_path(&root, "physics model")),
            "physics_model",
            *b"phmo",
        ),
        (
            "collision_model",
            tag_ref_path(&root, "collision model"),
            "collision_model",
            *b"coll",
        ),
    ];
    let mut extracted = 0usize;
    let mut failures = Vec::new();
    // Files a referenced tag could not write although it wrote others.
    let mut partial = Vec::new();

    for (folder, reference, extension, group_tag) in references {
        let Some(reference) = reference else {
            failures.push(format!("{folder}: no reference"));
            continue;
        };
        let target_output = output.join(folder);
        match load_referenced_tag_from_source(source, &reference, extension, group_tag)
            .and_then(|tag| write_import_info_files(&tag, &target_output))
        {
            Ok(written) => {
                extracted += 1;
                partial.extend(
                    written
                        .failures
                        .into_iter()
                        .map(|why| format!("{folder}: {why}")),
                );
            }
            Err(error) => failures.push(format!("{folder}: {error}")),
        }
    }

    if extracted == 0 {
        anyhow::bail!(
            "no referenced model import-info streams were extracted: {}",
            failures.join("; ")
        );
    }
    let mut message = format!(
        "Extracted import info from {extracted} referenced model tag(s) to {}",
        output.display()
    );
    if !failures.is_empty() {
        let _ = write!(message, "; skipped {}", failures.join("; "));
    }
    message.push_str(&listed_summary("file(s) failed", &partial));
    Ok(message)
}

fn extract_import_info_from_tag(
    tag: &TagFile,
    _display_path: &str,
    output: &Path,
) -> anyhow::Result<String> {
    write_import_info_files(tag, output).map(|written| written.message)
}

/// What [`write_import_info_files`] wrote: its status line, which names any
/// file it could not write, and those failures on their own.
struct ImportInfoWritten {
    message: String,
    failures: Vec<String>,
}

/// Write `tag`'s import-info files under `output`.
fn write_import_info_files(tag: &TagFile, output: &Path) -> anyhow::Result<ImportInfoWritten> {
    let root = tag.root();
    let import_info = resolve_import_info_struct(tag, root).ok_or_else(|| {
        anyhow::anyhow!(
            "tag has no import info stream or root `import info` block; there is no baked import source to extract"
        )
    })?;
    let files = import_info
        .field("files")
        .and_then(|field| field.as_block())
        .ok_or_else(|| anyhow::anyhow!("`info` stream is missing the `files` block"))?;
    if files.is_empty() {
        anyhow::bail!("import-info `files` block is empty");
    }

    fs::create_dir_all(output)?;
    let mut total_compressed = 0u64;
    let mut total_decompressed = 0u64;
    let mut written = 0usize;
    let mut failures = Vec::new();
    let mut used = std::collections::HashSet::new();
    let mut renamed = Vec::new();

    for (index, file) in files.iter().enumerate() {
        let source_path = read_import_info_string(&file, "path")
            .filter(|path| !path.trim().is_empty())
            .unwrap_or_else(|| format!("file_{index}"));
        let zipped = file
            .field("zipped data")
            .and_then(|field| field.as_data())
            .unwrap_or(&[]);
        total_compressed += zipped.len() as u64;

        let relative_path = match contained_path(&source_path) {
            Ok(relative) => relative,
            // The tag asked to write outside the folder the user chose. Report
            // it and keep going: silently rewriting a `..` would land this
            // entry on top of another one's bytes.
            Err(why) => {
                failures.push(format!("{source_path}: refused — {why}"));
                continue;
            }
        };
        let (relative_path, clashed) = unique_relative_path(relative_path, index, &mut used);
        if clashed {
            renamed.push(format!("{source_path} as {}", relative_path.display()));
        }
        let target = output.join(&relative_path);
        if let Some(parent) = target.parent()
            && let Err(error) = fs::create_dir_all(parent) {
                failures.push(format!(
                    "{}: create parent failed: {error}",
                    target.display()
                ));
                continue;
            }

        match decompress_import_info_file(zipped, &target) {
            Ok(size) => {
                total_decompressed += size;
                written += 1;
            }
            Err(error) => failures.push(format!("{}: {error}", target.display())),
        }
    }

    if written == 0 && !failures.is_empty() {
        anyhow::bail!("failed to extract import info: {}", failures.join("; "));
    }
    if written == 0 {
        anyhow::bail!("no import-info files were written");
    }

    let mut message = format!(
        "Extracted {written} import-info file(s) to {} ({} bytes compressed -> {} bytes decompressed)",
        output.display(),
        total_compressed,
        total_decompressed
    );
    if !renamed.is_empty() {
        let _ = write!(message, "; renamed {} to keep files apart", renamed.join(", "));
    }
    if !failures.is_empty() {
        let _ = write!(message, "; failed {}", failures.join("; "));
    }
    Ok(ImportInfoWritten { message, failures })
}

/// `relative`, made unique among the paths already in `used`, and whether it
/// had to change.
///
/// Two recorded files can name one path, or names a case-insensitive file
/// system treats as one, and the second would overwrite the first while both
/// were counted as written. A clash gets the entry's index added to its name,
/// which no other entry shares.
pub(super) fn unique_relative_path(
    relative: PathBuf,
    index: usize,
    used: &mut std::collections::HashSet<String>,
) -> (PathBuf, bool) {
    if used.insert(crate::core::tag_key::path_identity(&relative)) {
        return (relative, false);
    }
    let stem = relative
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    let extension = relative
        .extension()
        .map(|extension| format!(".{}", extension.to_string_lossy()))
        .unwrap_or_default();
    let mut attempt = 0usize;
    loop {
        let name = if attempt == 0 {
            format!("{stem}_{index}{extension}")
        } else {
            format!("{stem}_{index}_{attempt}{extension}")
        };
        let candidate = relative.with_file_name(name);
        if used.insert(crate::core::tag_key::path_identity(&candidate)) {
            return (candidate, true);
        }
        attempt += 1;
    }
}

pub(in crate::app) fn resolve_import_info_struct<'a>(
    tag: &'a TagFile,
    root: TagStruct<'a>,
) -> Option<TagStruct<'a>> {
    tag.import_info().or_else(|| {
        root.field("import info")
            .and_then(|field| field.as_block())
            .and_then(|block| block.element(0))
    })
}

fn read_import_info_string(tag_struct: &TagStruct<'_>, name: &str) -> Option<String> {
    tag_struct
        .field(name)
        .and_then(|field| field.value())
        .and_then(|value| match value {
            TagFieldData::String(text) | TagFieldData::LongString(text) => Some(text),
            _ => None,
        })
}

/// Decompress one recorded source file to `target`.
///
/// Decompressed in full before anything is written: a corrupt stream found
/// part-way through used to leave a truncated file behind, which looks like a
/// source file but is not one.
fn decompress_import_info_file(zipped: &[u8], target: &Path) -> anyhow::Result<u64> {
    let mut bytes = Vec::new();
    ZlibDecoder::new(zipped).read_to_end(&mut bytes)?;
    crate::core::keywords::write_bytes_atomic(target, &bytes)?;
    Ok(bytes.len() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::ZlibEncoder;
    use flate2::Compression;
    use std::io::Write;

    #[test]
    fn h2_render_model_import_info_resolves_from_root_block() {
        let mut tag = blam_tags::TagFile::new(crate::core::test_kits::test_definition_path(
            "halo2_mcc/render_model.json",
        ))
        .unwrap();
        {
            let mut root = tag.root_mut();
            let mut import_info_field = root.field_path_mut("import info").unwrap();
            let mut import_info = import_info_field.as_block_mut().unwrap();
            import_info.add_element();
        }

        let root = tag.root();
        let import_info = resolve_import_info_struct(&tag, root).expect("root import info block");

        assert!(import_info.field("files").is_some());
    }

    #[test]
    fn two_recorded_files_with_one_path_are_both_kept() {
        let mut used = std::collections::HashSet::new();
        let (first, first_renamed) = unique_relative_path(PathBuf::from("data/rock.jms"), 0, &mut used);
        let (second, second_renamed) = unique_relative_path(PathBuf::from("data/Rock.jms"), 1, &mut used);
        assert!(!first_renamed && second_renamed);
        assert_eq!(first, PathBuf::from("data/rock.jms"));
        assert_eq!(second, PathBuf::from("data/Rock_1.jms"));
    }

    #[test]
    fn a_corrupt_stream_leaves_no_truncated_file_behind() {
        let dir = std::env::temp_dir().join(format!("baboon-import-info-corrupt-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let target = dir.join("source.ass");
        assert!(decompress_import_info_file(b"not a zlib stream at all", &target).is_err());
        assert!(!target.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    /// An H2 `render_model` whose import-info stream records one source file per
    /// entry, each holding `text` zlib-compressed the way the importer did.
    fn tag_recording(entries: &[(&str, &str)]) -> TagFile {
        let mut tag = TagFile::new(test_definition_path("halo2_mcc/render_model.json")).unwrap();
        {
            let mut root = tag.root_mut();
            let mut stream = root.field_path_mut("import info").unwrap();
            let mut stream = stream.as_block_mut().unwrap();
            let row = stream.add_element();
            let mut info = stream.element_mut(row).unwrap();
            let mut files_field = info.field_mut("files").unwrap();
            let mut files = files_field.as_block_mut().unwrap();
            for (path, text) in entries {
                let row = files.add_element();
                let mut row = files.element_mut(row).unwrap();
                row.field_mut("path")
                    .unwrap()
                    .set(TagFieldData::LongString((*path).to_owned()))
                    .unwrap();
                let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
                encoder.write_all(text.as_bytes()).unwrap();
                row.field_mut("zipped data")
                    .unwrap()
                    .set(TagFieldData::Data(encoder.finish().unwrap()))
                    .unwrap();
            }
        }
        tag
    }

    fn output_folder(label: &str) -> PathBuf {
        std::env::temp_dir().join(format!("baboon-import-info-{label}-{}", uuid::Uuid::new_v4()))
    }

    /// Where a tag says to write is untrusted data. A recorded path that climbs
    /// out of the chosen folder is refused and reported — not rewritten into
    /// something that silently lands on another entry's bytes.
    #[test]
    fn extraction_refuses_a_recorded_path_that_climbs_out_of_the_output_folder() {
        let output = output_folder("escape");
        let tag = tag_recording(&[
            (r"c:\mcc\source\..\..\stolen.JMS", "not yours"),
            (r"data\ ..\padded.JMS", "not yours either"),
        ]);

        let message = extract_import_info_from_tag(&tag, "test.model", &output)
            .expect_err("a refused entry is not a successful extraction")
            .to_string();

        assert!(message.contains("refused"), "{message}");
        // The climb out, had it been taken, lands two levels above `output`.
        let outside = output.parent().unwrap();
        assert!(!outside.join("stolen.JMS").exists(), "wrote outside {output:?}");
        assert!(!outside.join("padded.JMS").exists(), "wrote outside {output:?}");
        // And the clamp that used to take its place is equally wrong: it merges
        // this entry with a `mcc\source\stolen.JMS` row from the same tag.
        assert!(!output.join("mcc").exists(), "clamped instead of refusing: {message}");
        let _ = fs::remove_dir_all(&output);
    }

    /// A tag that writes some of its files lists the ones it could not on
    /// their own, so a model's extract can name them instead of only
    /// counting the tag as extracted.
    #[test]
    fn a_partly_written_tag_lists_what_it_could_not_write() {
        let output = output_folder("partial");
        let tag = tag_recording(&[
            (r"data\good.JMS", "fine"),
            (r"c:\mcc\source\..\..\stolen.JMS", "not yours"),
        ]);
        let written = write_import_info_files(&tag, &output).expect("one file was written");
        assert_eq!(written.failures.len(), 1, "{}", written.message);
        assert!(written.failures[0].contains("refused"), "{:?}", written.failures);
        let _ = fs::remove_dir_all(&output);
    }

    /// The rule must not break the case it exists for: the authoring tool's
    /// absolute path becomes the same tree under the output folder.
    #[test]
    fn extraction_writes_a_recorded_authoring_path_inside_the_output_folder() {
        let output = output_folder("normal");
        let tag = tag_recording(&[(
            r"c:\mcc\release\h3\source\objects\brute\brute.JMS",
            "jms bytes",
        )]);

        let message = extract_import_info_from_tag(&tag, "test.model", &output).unwrap();

        let written = output
            .join("mcc")
            .join("release")
            .join("h3")
            .join("source")
            .join("objects")
            .join("brute")
            .join("brute.JMS");
        assert_eq!(fs::read(&written).unwrap(), b"jms bytes", "{message}");
        let _ = fs::remove_dir_all(&output);
    }
}
