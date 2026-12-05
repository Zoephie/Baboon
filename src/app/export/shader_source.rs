//! shader source export operations.
//! It owns export transformation and file-output preparation; interactive UI and document lifecycle management belong elsewhere.

use super::*;

pub(in crate::app) fn extract_material_shader_sources(
    source: &TagSource,
    entry: &TagEntry,
    output: &Path,
) -> anyhow::Result<String> {
    let (written, skipped) = write_material_shader_sources(source, entry, output, &mut Default::default())?;
    let mut message = format!(
        "Extracted {written} source shader file(s) to {}",
        output.display()
    );
    // Once one file is written the extract has succeeded, but the ones it
    // left out still need saying.
    if !skipped.is_empty() {
        let _ = write!(message, "; skipped {}", skipped.join("; "));
    }
    Ok(message)
}

pub(in crate::app) fn extract_material_shader_source_entries(
    source: &TagSource,
    entries: &[TagEntry],
    output: &Path,
) -> anyhow::Result<String> {
    fs::create_dir_all(output)?;
    // Every tag's sources share one folder, keyed by the path each element
    // names, so two tags can name the same file.
    let mut claimed = std::collections::HashSet::new();
    // What each tag that did write left out, named by its tag: a folder
    // extract that only counted files hid them.
    let mut skipped = Vec::new();
    let line = export_each(
        entries
            .iter()
            .filter(|entry| crate::app::editor::is_material_shader_tag(entry)),
        |entry| {
            let (written, left_out) =
                write_material_shader_sources(source, entry, output, &mut claimed)?;
            skipped.extend(
                left_out
                    .into_iter()
                    .map(|why| format!("{}: {why}", entry.display_path)),
            );
            Ok(written)
        },
    )
    .finish(
        "no material shader sources found",
        "failed to extract material shader sources",
        |written, tags| {
            format!(
                "Extracted {written} source shader file(s) from {tags} material shader tag(s) \
                 to {}",
                output.display()
            )
        },
    )?;
    Ok(line + &listed_summary("skipped", &skipped))
}

/// Write a material shader's source files under `output`: how many were
/// written, and why any were left out.
///
/// `claimed` holds the files already written by the same extract. One with the
/// same contents is not written or counted again; one with different contents
/// is given its element's index rather than replacing the other.
fn write_material_shader_sources(
    source: &TagSource,
    entry: &TagEntry,
    output: &Path,
    claimed: &mut std::collections::HashSet<String>,
) -> anyhow::Result<(usize, Vec<String>)> {
    // The browser's own test, so whatever its menus offer this for is taken.
    if !crate::app::editor::is_material_shader_tag(entry) {
        anyhow::bail!(
            "source shader extraction is only available for material_shader tags, got {}",
            format_group_tag(entry.group_tag)
        );
    }

    let tag = read_entry(source, entry)?;
    let source_files = field_by_clean_key(tag.root(), "source shader files")
        .and_then(|field| field.as_block())
        .ok_or_else(|| anyhow::anyhow!("material_shader has no source shader files block"))?;
    if source_files.is_empty() {
        anyhow::bail!("material_shader has no source shader files");
    }

    fs::create_dir_all(output)?;
    let mut written = 0usize;
    // Already on disk from another tag in the same extract, byte for byte.
    let mut shared = 0usize;
    let mut skipped = Vec::new();
    for (index, element) in source_files.iter().enumerate() {
        let shader_path = match long_string_by_clean_key(element, "shader path") {
            Some(path) if !path.trim().is_empty() => path,
            _ => {
                skipped.push(format!("source shader {index}: missing shader path"));
                continue;
            }
        };
        let Some(shader_data) = data_by_clean_key(element, "shader data") else {
            skipped.push(format!("{shader_path}: missing shader data"));
            continue;
        };
        if shader_data.is_empty() {
            skipped.push(format!("{shader_path}: empty shader data"));
            continue;
        }

        let relative_path = match material_shader_source_relative_path(&shader_path, index) {
            Ok(path) => path,
            Err(refused) => {
                skipped.push(format!("{shader_path}: {refused}"));
                continue;
            }
        };
        let output_path = output.join(relative_path);
        if claimed.contains(&crate::core::tag_key::path_identity(&output_path))
            && fs::read(&output_path).is_ok_and(|existing| existing == shader_data)
        {
            shared += 1;
            continue;
        }
        let (output_path, _) = super::import_info::unique_relative_path(output_path, index, claimed);
        if let Some(parent) = output_path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&output_path, shader_data)?;
        written += 1;
    }

    if written == 0 && shared == 0 && !skipped.is_empty() {
        anyhow::bail!(
            "source shader extraction emitted nothing: {}",
            skipped.join("; ")
        );
    }
    if written == 0 && shared == 0 {
        anyhow::bail!("source shader extraction emitted nothing");
    }

    Ok((written, skipped))
}

pub(in crate::app) fn extract_hlsl_include_source(
    source: &TagSource,
    entry: &TagEntry,
    output: &Path,
) -> anyhow::Result<String> {
    let output_path = write_hlsl_include_source(source, entry, output, &Default::default())?;
    Ok(format!("Extracted HLSL include {}", output_path.display()))
}

pub(in crate::app) fn extract_hlsl_include_entries(
    source: &TagSource,
    entries: &[TagEntry],
    output: &Path,
) -> anyhow::Result<String> {
    fs::create_dir_all(output)?;
    // The source files the dotted names stand for; an older unsuffixed tag
    // that would land on one of them keeps its own name instead.
    let named: std::collections::HashSet<PathBuf> = entries
        .iter()
        .filter(|entry| is_hlsl_include_tag(entry))
        .filter(|entry| hlsl_include_names_its_source(&entry.display_path))
        .filter_map(|entry| hlsl_include_source_relative_path(&entry.display_path).ok())
        .collect();
    export_each(
        entries.iter().filter(|entry| is_hlsl_include_tag(entry)),
        |entry| write_hlsl_include_source(source, entry, output, &named).map(|_| 1),
    )
    .finish(
        "no HLSL includes found",
        "failed to extract HLSL includes",
        |written, _| {
            format!(
                "Extracted {written} HLSL include file(s) to {}",
                output.display()
            )
        },
    )
}

fn write_hlsl_include_source(
    source: &TagSource,
    entry: &TagEntry,
    output: &Path,
    named: &std::collections::HashSet<PathBuf>,
) -> anyhow::Result<PathBuf> {
    if !is_hlsl_include_tag(entry) {
        anyhow::bail!(
            "HLSL include extraction is only available for hlsl_include tags, got {}",
            format_group_tag(entry.group_tag)
        );
    }

    let tag = read_entry(source, entry)?;
    let include_file = data_by_clean_key(tag.root(), "include file")
        .ok_or_else(|| anyhow::anyhow!("hlsl_include has no include file data"))?;
    if include_file.is_empty() {
        anyhow::bail!("hlsl_include include file data is empty");
    }

    let mut relative_path = hlsl_include_source_relative_path(&entry.display_path)
        .map_err(|refused| anyhow::anyhow!("{}: {refused}", entry.display_path))?;
    if !hlsl_include_names_its_source(&entry.display_path) && named.contains(&relative_path) {
        relative_path.set_extension("hlsl_include");
    }
    let output_path = output.join(relative_path);
    if let Some(parent) = output_path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&output_path, include_file)?;
    Ok(output_path)
}

fn field_by_clean_key<'a>(tag_struct: TagStruct<'a>, key: &str) -> Option<TagField<'a>> {
    tag_struct
        .fields()
        .find(|field| clean_field_key(field.name()) == key)
}

fn long_string_by_clean_key(tag_struct: TagStruct<'_>, key: &str) -> Option<String> {
    match field_by_clean_key(tag_struct, key)?.value()? {
        TagFieldData::LongString(value) | TagFieldData::String(value) => Some(value),
        _ => None,
    }
}

fn data_by_clean_key<'a>(tag_struct: TagStruct<'a>, key: &str) -> Option<&'a [u8]> {
    field_by_clean_key(tag_struct, key)?.as_data()
}

fn material_shader_source_relative_path(
    shader_path: &str,
    index: usize,
) -> Result<PathBuf, UnsafePath> {
    shader_source_relative_path(shader_path, index, "fx")
}

/// The source-file extensions shipped `hlsl_include` tags carry in their
/// names, with the dot turned into an underscore: `global_fx` is `global.fx`,
/// `decorators_hlsl` is `decorators.hlsl`, `postprocess_registers_h` is
/// `postprocess_registers.h`.
const HLSL_INCLUDE_SOURCE_SUFFIXES: [&str; 3] = ["fx", "hlsl", "h"];

/// The source file name a tag's stem stands for, if it ends in one of
/// [`HLSL_INCLUDE_SOURCE_SUFFIXES`] after an underscore.
fn hlsl_include_source_file_name(stem: &str) -> Option<String> {
    let (base, suffix) = stem.rsplit_once('_')?;
    (!base.is_empty()
        && HLSL_INCLUDE_SOURCE_SUFFIXES
            .iter()
            .any(|known| known.eq_ignore_ascii_case(suffix)))
    .then(|| format!("{base}.{suffix}"))
}

/// Whether a tag path names its source file through a known suffix.
fn hlsl_include_names_its_source(display_path: &str) -> bool {
    let name = crate::core::tag_path::name(display_path);
    match crate::core::tag_path::split_extension(name) {
        Some((stem, extension)) if extension.eq_ignore_ascii_case("hlsl_include") => {
            hlsl_include_source_file_name(stem).is_some()
        }
        _ => false,
    }
}

/// Where an `hlsl_include` tag's source goes: under the file name the tag was
/// built from, so the `#include` lines in the extracted files find each other.
/// A name with no known source suffix gets `.hlsl`.
fn hlsl_include_source_relative_path(display_path: &str) -> Result<PathBuf, UnsafePath> {
    let mut relative = shader_source_relative_path(display_path, 0, "hlsl")?;
    if relative
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("hlsl_include"))
    {
        let source_name = relative
            .file_stem()
            .and_then(|stem| stem.to_str())
            .and_then(hlsl_include_source_file_name);
        match source_name {
            Some(name) => relative.set_file_name(name),
            None => {
                relative.set_extension("hlsl");
            }
        }
    }
    Ok(relative)
}

/// Where a shader source file goes under the output folder: the tag's recorded
/// path, made safe by the engine's one rule ([`contained_path`]), less a leading
/// `data` folder, with `default_extension` if it has none. A path the rule refuses
/// (a `..`, padded or not, or a character Windows will not write) is refused here
/// too rather than rewritten -- dropping a `..` would merge two different paths
/// onto one file. A path with nothing left after the `data` folder is named by its
/// index, as it always was.
fn shader_source_relative_path(
    source_path: &str,
    index: usize,
    default_extension: &str,
) -> Result<PathBuf, UnsafePath> {
    // Long strings can carry their terminator.
    let cleaned = source_path.replace('\0', "");
    let contained = match contained_path(&cleaned) {
        Ok(path) => path,
        Err(UnsafePath::Empty) => PathBuf::new(),
        Err(refused) => return Err(refused),
    };
    let mut components = contained.components().peekable();
    if components
        .peek()
        .is_some_and(|part| part.as_os_str().eq_ignore_ascii_case("data"))
    {
        components.next();
    }
    let mut relative: PathBuf = components.collect();
    if relative.as_os_str().is_empty() {
        relative.push(format!("shader_{index:03}"));
    }
    if relative.extension().is_none() {
        relative.set_extension(default_extension);
    }
    Ok(relative)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build an expected relative path from components, so the comparison uses
    /// the native separator on any platform (the function joins via `PathBuf`).
    fn rel(parts: &[&str]) -> PathBuf {
        parts.iter().collect()
    }

    #[test]
    fn material_shader_source_path_strips_data_and_adds_fx() {
        assert_eq!(
            material_shader_source_relative_path(r"data\shaders\material_shaders\decals\base", 0),
            Ok(rel(&["shaders", "material_shaders", "decals", "base.fx"]))
        );
    }

    /// A recorded path whose only folder is `data` (or nothing at all past a drive)
    /// is still named, by its index.
    #[test]
    fn material_shader_source_path_with_nothing_past_data_is_named_by_index() {
        assert_eq!(material_shader_source_relative_path(r"data\", 4), Ok(rel(&["shader_004.fx"])));
        assert_eq!(material_shader_source_relative_path(r"c:\", 5), Ok(rel(&["shader_005.fx"])));
    }

    #[test]
    fn material_shader_source_path_preserves_existing_extension() {
        assert_eq!(
            material_shader_source_relative_path(
                r"data\shaders\material_shaders\include\core\lighting.hlsli",
                1
            ),
            Ok(rel(&[
                "shaders",
                "material_shaders",
                "include",
                "core",
                "lighting.hlsli"
            ]))
        );
    }

    /// The exporter refuses what the engine's rule refuses rather than rewriting
    /// it: dropping the `..` would write `data\..\shaders\base` and
    /// `shaders\base` onto one file. A padded `" .."` is the case the old filter
    /// missed -- it tested for `..` before trimming, and Windows trims the
    /// trailing space when it creates the folder, putting the `..` back.
    #[test]
    fn material_shader_source_path_cannot_escape_output_folder() {
        assert_eq!(
            material_shader_source_relative_path(r"C:\data\..\shaders\base", 2),
            Err(UnsafePath::ParentDirectory)
        );
        assert_eq!(
            material_shader_source_relative_path("data\\shaders\\ ..\\ ..\\escaped", 3),
            Err(UnsafePath::ParentDirectory)
        );
        assert_eq!(
            material_shader_source_relative_path(r"data\shaders\bad:name\base", 2),
            Err(UnsafePath::InvalidCharacter)
        );
    }

    #[test]
    fn hlsl_include_source_path_preserves_hlsl_extension() {
        assert_eq!(
            hlsl_include_source_relative_path(r"rasterizer\hlsl\ssao.hlsl"),
            Ok(rel(&["rasterizer", "hlsl", "ssao.hlsl"]))
        );
    }

    #[test]
    fn hlsl_include_source_path_replaces_friendly_tag_extension() {
        assert_eq!(
            hlsl_include_source_relative_path(r"rasterizer\hlsl\ssao.hlsl_include"),
            Ok(rel(&["rasterizer", "hlsl", "ssao.hlsl"]))
        );
    }

    #[test]
    fn hlsl_include_source_path_adds_hlsl_extension() {
        assert_eq!(
            hlsl_include_source_relative_path(r"rasterizer\hlsl\ssao"),
            Ok(rel(&["rasterizer", "hlsl", "ssao.hlsl"]))
        );
    }

    #[test]
    fn a_shipped_hlsl_include_is_written_under_its_source_file_name() {
        for (tag, file) in [
            (r"shaders\global_fx.hlsl_include", "global.fx"),
            (r"shaders\decorators_hlsl.hlsl_include", "decorators.hlsl"),
            (r"shaders\postprocess_registers_h.hlsl_include", "postprocess_registers.h"),
        ] {
            assert_eq!(hlsl_include_source_relative_path(tag), Ok(rel(&["shaders", file])));
            assert!(hlsl_include_names_its_source(tag));
        }
        assert!(!hlsl_include_names_its_source(r"shaders\albedo.hlsl_include"));
    }
}
