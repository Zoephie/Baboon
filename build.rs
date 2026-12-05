//! Build-time asset copying and Windows resource generation (icon and
//! application manifest).
//! It owns build-script side effects only; runtime asset behavior and application logic belong under `src`.

use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;
const RT_MANIFEST: u16 = 24;
/// `CREATEPROCESS_MANIFEST_RESOURCE_ID`: the manifest the loader reads for an
/// executable.
const PROCESS_MANIFEST_ID: u16 = 1;

/// Declares Baboon per-monitor DPI aware from the moment it starts.
///
/// winit only makes the process DPI aware when its event loop is created,
/// which is after the window state reads the monitors (to place the window).
/// Until then Windows reports work areas in scaled, logical units and every
/// monitor's DPI as 96, while the saved positions are physical pixels, so on
/// any display above 100% the window crept right and down at each launch.
/// `supportedOS` names Windows 10 and later, as an unmanifested executable
/// is otherwise treated as written for Vista.
const APPLICATION_MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
    </application>
  </compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2, PerMonitor</dpiAwareness>
    </windowsSettings>
  </application>
</assembly>
"#;
const MAIN_ICON_ID: u16 = 1;
const FIRST_IMAGE_ID: u16 = 2;
const ICON_MEMORY_FLAGS: u16 = 0x1030;
const LANG_EN_US: u16 = 0x0409;

#[derive(Clone)]
struct IconEntry {
    width: u8,
    height: u8,
    color_count: u8,
    reserved: u8,
    planes: u16,
    bit_count: u16,
    bytes_in_res: u32,
    image_offset: u32,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo:rerun-if-changed=icon/baboon.ico");

    let manifest_dir = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").ok_or("CARGO_MANIFEST_DIR unset")?);
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").ok_or("OUT_DIR unset")?);

    copy_definitions_for_build(&manifest_dir, &out_dir)
        .map_err(|error| format!("copy blam-tags definitions: {error}"))?;
    copy_docs_for_build(&manifest_dir, &out_dir).map_err(|error| format!("copy Baboon docs: {error}"))?;
    emit_build_commit(&manifest_dir);

    if env::var_os("CARGO_CFG_WINDOWS").is_none() {
        return Ok(());
    }

    let ico_path = manifest_dir.join("icon").join("baboon.ico");
    let res_path = out_dir.join("Baboon.res");

    write_icon_resource(&ico_path, &res_path)
        .map_err(|error| format!("write Baboon icon resource: {error}"))?;
    println!("cargo:rustc-link-arg-bin=Baboon={}", res_path.display());
    // The resource carries the application manifest; the linker must not
    // make one of its own (a second manifest resource fails the link).
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bin=Baboon=/MANIFEST:NO");
    }
    Ok(())
}

/// Bakes the commit this binary was built from into `BABOON_BUILD_COMMIT`.
///
/// The rolling development release is republished under the same `dev` tag on
/// every push, so its tag says nothing about which build it is — the commit is
/// the only identity it has. Comparing that against this value is how the
/// development update channel decides whether the running build is current.
///
/// A working tree with uncommitted changes gets a `-dirty` suffix, which marks
/// the build as local and unmanaged. It reflects the tree when this script
/// last ran: the script reruns when HEAD or a branch moves, not on every edit
/// to a tracked file (the index is not watched, as anything running
/// `git status` touches it and would rebuild the crate each time). Git being absent is not an error: the value
/// is left empty and the channel reports the local commit as unknown.
fn emit_build_commit(manifest_dir: &Path) {
    let commit = git_output(manifest_dir, &["rev-parse", "HEAD"]).unwrap_or_default();
    let commit = if commit.is_empty() {
        String::new()
    } else if git_output(manifest_dir, &["status", "--porcelain"]).is_some_and(|s| !s.is_empty()) {
        format!("{commit}-dirty")
    } else {
        commit
    };
    println!("cargo:rustc-env=BABOON_BUILD_COMMIT={commit}");

    // Watch what changes when HEAD moves. Only existing paths are listed:
    // naming a missing one makes Cargo rebuild on every invocation. Git
    // appends to the HEAD reflog (`logs/HEAD` in this worktree's own git
    // directory) on every commit, checkout, reset or merge here and on
    // nothing done in another worktree, so it is watched with HEAD itself.
    // The branches folder and `packed-refs` live in the common directory
    // every worktree shares: watching them reran this script (and relinked
    // the crate) in every worktree whenever any branch moved. They are only
    // the fallback where reflogs are off. A worktree keeps its HEAD and
    // index in its own git directory but its branches in the common one,
    // and a branch that lives in `packed-refs` gets a file of its own under
    // `refs/heads` at its next commit, so that whole folder is watched then
    // (Cargo scans a directory recursively).
    let Some(git_dir) = git_output(manifest_dir, &["rev-parse", "--absolute-git-dir"]) else {
        return;
    };
    let git_dir = PathBuf::from(git_dir);
    let head_log = git_dir.join("logs").join("HEAD");
    let mut watched = vec![git_dir.join("HEAD")];
    if head_log.exists() {
        watched.push(head_log);
    } else {
        let common_dir = git_output(manifest_dir, &["rev-parse", "--git-common-dir"])
            .map(|common| manifest_dir.join(common))
            .unwrap_or_else(|| git_dir.clone());
        watched.push(common_dir.join("packed-refs"));
        watched.push(common_dir.join("refs").join("heads"));
        if let Some(head_ref) = git_output(manifest_dir, &["symbolic-ref", "--quiet", "HEAD"]) {
            watched.push(common_dir.join(head_ref));
        }
    }
    for path in watched.iter().filter(|path| path.exists()) {
        println!("cargo:rerun-if-changed={}", path.display());
    }
}

/// Runs `git` in `dir` and returns its trimmed stdout, or `None` when git is
/// missing, the directory is not a repository, or the command failed.
fn git_output(dir: &Path, args: &[&str]) -> Option<String> {
    // No optional locks: `git status` would otherwise refresh and rewrite
    // the index (and each submodule's) under `index.lock`, racing the
    // user's own git commands while a build runs.
    let output = Command::new("git")
        .current_dir(dir)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .args(args)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn copy_definitions_for_build(manifest_dir: &Path, out_dir: &Path) -> io::Result<()> {
    let Some(definitions_root) = find_definitions_submodule_root(manifest_dir) else {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "could not locate definitions submodule; run `git submodule update --init`",
        ));
    };

    println!("cargo:rerun-if-changed={}", definitions_root.display());
    // The helper binaries (build_tag_compat) and their tests read the
    // definitions straight from the checkout, and must read the folder found
    // here rather than assume the submodule.
    println!("cargo:rustc-env=BABOON_DEFINITIONS_ROOT={}", definitions_root.display());
    // Only the profile directory's copy is read (`locate_definitions_root`
    // tries the folder beside the exe first); nothing reads one in OUT_DIR.
    if let Some(profile_dir) = target_profile_dir(out_dir) {
        mirror_dir(&definitions_root, &profile_dir.join("definitions"), &|relative| {
            has_runtime_extension(relative)
        })?;
    }
    Ok(())
}

fn copy_docs_for_build(manifest_dir: &Path, out_dir: &Path) -> io::Result<()> {
    let docs_root = manifest_dir.join("docs");
    println!("cargo:rerun-if-changed={}", docs_root.display());
    let help_markdown = help_markdown_files(&docs_root.join("help.json"))?;
    let shipped = |relative: &Path| is_shipped_doc(relative, &help_markdown);
    mirror_dir(&docs_root, &out_dir.join("docs"), &shipped)?;
    if let Some(profile_dir) = target_profile_dir(out_dir) {
        mirror_dir(&docs_root, &profile_dir.join("docs"), &shipped)?;
    }
    Ok(())
}

/// The Markdown files `help.json` names: every JSON string in it that is a
/// bare `*.md` file name. They are the only Markdown the app reads, so they
/// are the only Markdown that ships; the planning and research notes kept
/// beside them do not. (A whole JSON parser is not worth a build dependency:
/// a file name is a string with no quotes, escapes or spaces in it.)
fn help_markdown_files(help_json: &Path) -> io::Result<Vec<String>> {
    let text = fs::read_to_string(help_json)?;
    let mut names = Vec::new();
    for (end, _) in text.match_indices(".md\"") {
        let Some(start) = text[..end].rfind('"') else {
            continue;
        };
        let name = &text[start + 1..end + 3];
        if !name.is_empty() && !name.contains(|c: char| c.is_whitespace() || matches!(c, '/' | '\\')) {
            names.push(name.to_owned());
        }
    }
    Ok(names)
}

/// Whether a file under `docs/` (given relative to it) is one the app reads at
/// runtime. The release archive is staged from this copy, so the list here is
/// the whole of what ships: the help and tutorial catalogs with their
/// thumbnails, the theme examples, the bundled databases, the theme guide, and
/// the Markdown pages the help catalog names.
fn is_shipped_doc(relative: &Path, help_markdown: &[String]) -> bool {
    let parts: Vec<&str> = relative.iter().filter_map(|part| part.to_str()).collect();
    let extension = relative.extension().and_then(|ext| ext.to_str());
    match parts.as_slice() {
        ["help.json" | "tutorials.json" | "themes.md"] => true,
        [name] => {
            extension == Some("sqlite3") || help_markdown.iter().any(|shipped| shipped == name)
        }
        ["tutorials", _] => extension == Some("png"),
        ["theme-examples", _] => extension == Some("json"),
        _ => false,
    }
}

/// Definitions ship every file the engine and the app read from them.
fn has_runtime_extension(relative: &Path) -> bool {
    matches!(
        relative.extension().and_then(|ext| ext.to_str()),
        Some("json" | "sqlite3" | "png" | "md")
    )
}

fn find_definitions_submodule_root(manifest_dir: &Path) -> Option<PathBuf> {
    [
        manifest_dir.join("definitions"),
        manifest_dir.join("..").join("definitions"),
    ]
    .into_iter()
    .find(|candidate| candidate.join("halo2_mcc").join("shader.json").is_file())
}

fn target_profile_dir(out_dir: &Path) -> Option<PathBuf> {
    let profile = env::var_os("PROFILE")?;
    for ancestor in out_dir.ancestors() {
        if ancestor.file_name() == Some(profile.as_os_str()) {
            return Some(ancestor.to_path_buf());
        }
    }
    None
}

/// Which files of a mirrored folder are copied, by their path relative to it.
type Keep<'a> = &'a dyn Fn(&Path) -> bool;

/// Copy the files of `src` that `keep` accepts over `dst`, then remove from
/// `dst` whatever `src` no longer has or `keep` no longer accepts. A plain
/// copy only adds: a group JSON removed or renamed upstream would linger in
/// the copy the app reads first, and still load.
fn mirror_dir(src: &Path, dst: &Path, keep: Keep) -> io::Result<()> {
    copy_dir_recursive(src, dst, Path::new(""), keep)?;
    remove_missing(src, dst, Path::new(""), keep)
}

/// Remove every entry of `dst` that has no counterpart in `src`, or whose
/// counterpart `keep` refuses.
fn remove_missing(src: &Path, dst: &Path, relative: &Path, keep: Keep) -> io::Result<()> {
    for entry in fs::read_dir(dst)? {
        let entry = entry?;
        let target = entry.path();
        let source = src.join(entry.file_name());
        let relative = relative.join(entry.file_name());
        if target.is_dir() {
            if source.is_dir() {
                remove_missing(&source, &target, &relative, keep)?;
            } else {
                fs::remove_dir_all(&target)?;
            }
        } else if !source.is_file() || !keep(&relative) {
            fs::remove_file(&target)?;
        }
    }
    Ok(())
}

fn copy_dir_recursive(src: &Path, dst: &Path, relative: &Path, keep: Keep) -> io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let path = entry.path();
        if entry.file_name().to_string_lossy() == ".git" {
            continue;
        }
        let target = dst.join(entry.file_name());
        let relative = relative.join(entry.file_name());
        if path.is_dir() {
            copy_dir_recursive(&path, &target, &relative, keep)?;
        } else if path.is_file() && keep(&relative) {
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            copy_file_whole(&path, &target).map_err(|error| {
                io::Error::new(
                    error.kind(),
                    format!(
                        "failed to copy {} to {}: {error}",
                        path.display(),
                        target.display()
                    ),
                )
            })?;
        }
    }
    Ok(())
}

/// Copy `path` over `target` so a Baboon running from the target folder
/// reads the old file or the new one whole, never a truncated one: an
/// unchanged file is left alone (on Windows an open one can't be replaced),
/// and a changed one is written beside it and renamed over it.
fn copy_file_whole(path: &Path, target: &Path) -> io::Result<()> {
    if fs::metadata(target).is_ok_and(|existing| existing.len() == fs::metadata(path).map_or(u64::MAX, |source| source.len()))
        && fs::read(target)? == fs::read(path)?
    {
        return Ok(());
    }
    let mut temporary_name = target.file_name().unwrap_or_default().to_os_string();
    temporary_name.push(".copying");
    let temporary = target.with_file_name(temporary_name);
    fs::copy(path, &temporary)?;
    // Windows refuses to replace a read-only file. Only there is the mode
    // cleared: on Unix the rename doesn't care, and clearing it would make
    // the file writable by everyone.
    #[cfg(windows)]
    if let Ok(metadata) = fs::metadata(target) {
        let mut permissions = metadata.permissions();
        if permissions.readonly() {
            #[allow(clippy::permissions_set_readonly_false)]
            permissions.set_readonly(false);
            fs::set_permissions(target, permissions)?;
        }
    }
    fs::rename(&temporary, target)
}

fn write_icon_resource(ico_path: &Path, res_path: &Path) -> io::Result<()> {
    let ico = fs::read(ico_path)?;
    let entries = parse_ico_entries(&ico)?;
    let mut res = Vec::new();

    write_resource_record(&mut res, 0, 0, 0, 0, &[]);

    for (index, entry) in entries.iter().enumerate() {
        let image_id = FIRST_IMAGE_ID + index as u16;
        let start = entry.image_offset as usize;
        let end = start
            .checked_add(entry.bytes_in_res as usize)
            .ok_or_else(|| invalid_data("icon image range overflow"))?;
        let image = ico
            .get(start..end)
            .ok_or_else(|| invalid_data("icon image range is out of bounds"))?;
        write_resource_record(
            &mut res,
            RT_ICON,
            image_id,
            ICON_MEMORY_FLAGS,
            LANG_EN_US,
            image,
        );
    }

    let mut group = Vec::with_capacity(6 + entries.len() * 14);
    push_u16(&mut group, 0);
    push_u16(&mut group, 1);
    push_u16(&mut group, entries.len() as u16);
    for (index, entry) in entries.iter().enumerate() {
        group.push(entry.width);
        group.push(entry.height);
        group.push(entry.color_count);
        group.push(entry.reserved);
        push_u16(&mut group, entry.planes);
        push_u16(&mut group, entry.bit_count);
        push_u32(&mut group, entry.bytes_in_res);
        push_u16(&mut group, FIRST_IMAGE_ID + index as u16);
    }

    write_resource_record(
        &mut res,
        RT_GROUP_ICON,
        MAIN_ICON_ID,
        ICON_MEMORY_FLAGS,
        LANG_EN_US,
        &group,
    );

    write_resource_record(
        &mut res,
        RT_MANIFEST,
        PROCESS_MANIFEST_ID,
        ICON_MEMORY_FLAGS,
        LANG_EN_US,
        APPLICATION_MANIFEST.as_bytes(),
    );

    fs::write(res_path, res)
}

fn parse_ico_entries(ico: &[u8]) -> io::Result<Vec<IconEntry>> {
    if ico.len() < 6 {
        return Err(invalid_data("ICO header is too short"));
    }
    if read_u16(ico, 0)? != 0 || read_u16(ico, 2)? != 1 {
        return Err(invalid_data("file is not a Windows icon"));
    }
    let count = read_u16(ico, 4)? as usize;
    if count == 0 {
        return Err(invalid_data("ICO has no images"));
    }
    let table_len = 6usize
        .checked_add(
            count
                .checked_mul(16)
                .ok_or_else(|| invalid_data("ICO table overflow"))?,
        )
        .ok_or_else(|| invalid_data("ICO table overflow"))?;
    if ico.len() < table_len {
        return Err(invalid_data("ICO image table is truncated"));
    }

    let mut entries = Vec::with_capacity(count);
    for index in 0..count {
        let offset = 6 + index * 16;
        entries.push(IconEntry {
            width: ico[offset],
            height: ico[offset + 1],
            color_count: ico[offset + 2],
            reserved: ico[offset + 3],
            planes: read_u16(ico, offset + 4)?,
            bit_count: read_u16(ico, offset + 6)?,
            bytes_in_res: read_u32(ico, offset + 8)?,
            image_offset: read_u32(ico, offset + 12)?,
        });
    }
    Ok(entries)
}

fn write_resource_record(
    out: &mut Vec<u8>,
    type_id: u16,
    name_id: u16,
    memory_flags: u16,
    language_id: u16,
    data: &[u8],
) {
    align_to_dword(out);
    let start = out.len();
    push_u32(out, data.len() as u32);
    push_u32(out, 0);
    push_ordinal(out, type_id);
    push_ordinal(out, name_id);
    align_to_dword(out);
    push_u32(out, 0);
    push_u16(out, memory_flags);
    push_u16(out, language_id);
    push_u32(out, 0);
    push_u32(out, 0);

    let header_size = (out.len() - start) as u32;
    out[start + 4..start + 8].copy_from_slice(&header_size.to_le_bytes());
    out.extend_from_slice(data);
    align_to_dword(out);
}

fn push_ordinal(out: &mut Vec<u8>, value: u16) {
    push_u16(out, 0xffff);
    push_u16(out, value);
}

fn push_u16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn push_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn align_to_dword(out: &mut Vec<u8>) {
    while !out.len().is_multiple_of(4) {
        out.push(0);
    }
}

fn read_u16(bytes: &[u8], offset: usize) -> io::Result<u16> {
    let data = bytes
        .get(offset..offset + 2)
        .ok_or_else(|| invalid_data("unexpected end of file"))?;
    Ok(u16::from_le_bytes([data[0], data[1]]))
}

fn read_u32(bytes: &[u8], offset: usize) -> io::Result<u32> {
    let data = bytes
        .get(offset..offset + 4)
        .ok_or_else(|| invalid_data("unexpected end of file"))?;
    Ok(u32::from_le_bytes([data[0], data[1], data[2], data[3]]))
}

fn invalid_data(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}
