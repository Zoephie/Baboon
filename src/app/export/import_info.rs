//! import info export operations.
//! It owns export transformation and file-output preparation; interactive UI and document lifecycle management belong elsewhere.

use super::*;
use flate2::read::ZlibDecoder;
use std::io::{BufWriter, Read, Write};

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

    for (folder, reference, extension, group_tag) in references {
        let Some(reference) = reference else {
            failures.push(format!("{folder}: no reference"));
            continue;
        };
        let target_output = output.join(folder);
        match load_referenced_tag_from_source(source, &reference, extension, &group_tag).and_then(
            |tag| {
                extract_import_info_from_tag(
                    &tag,
                    &format!("{reference}.{extension}"),
                    &target_output,
                )
            },
        ) {
            Ok(_) => extracted += 1,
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
        message.push_str(&format!("; skipped {}", failures.join("; ")));
    }
    Ok(message)
}

fn extract_import_info_from_tag(
    tag: &TagFile,
    _display_path: &str,
    output: &Path,
) -> anyhow::Result<String> {
    let root = tag.root();
    let import_info = resolve_import_info_struct(&tag, root).ok_or_else(|| {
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
        let target = output.join(&relative_path);
        if let Some(parent) = target.parent() {
            if let Err(error) = fs::create_dir_all(parent) {
                failures.push(format!(
                    "{}: create parent failed: {error}",
                    target.display()
                ));
                continue;
            }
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
    if !failures.is_empty() {
        message.push_str(&format!("; {} failed", failures.len()));
    }
    Ok(message)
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

fn decompress_import_info_file(zipped: &[u8], target: &Path) -> anyhow::Result<u64> {
    let mut decoder = ZlibDecoder::new(zipped);
    let file = fs::File::create(target)?;
    let mut writer = BufWriter::new(file);
    let mut buffer = [0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let read = decoder.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        writer.write_all(&buffer[..read])?;
        total += read as u64;
    }
    writer.flush()?;
    Ok(total)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::ZlibEncoder;
    use flate2::Compression;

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
