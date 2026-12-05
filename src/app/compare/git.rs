//! Running Git for Compare and Git Review: one launch rule (paths unquoted,
//! colours off, failures explained), the commit list parser, and reading a
//! tag's committed bytes.

use super::*;
use std::path::{Path, PathBuf};
use crate::app::help::GroupHierarchy;

/// One commit as `git log --format=%H%x09%h%x09%cs%x09%an%x09%s` prints it,
/// for Git Review's list and Tag Compare's history alike.
#[derive(Clone, Debug)]
pub(in crate::app) struct GitCommit {
    pub(in crate::app) hash: String,
    pub(in crate::app) short_hash: String,
    pub(in crate::app) author: String,
    pub(in crate::app) date: String,
    pub(in crate::app) subject: String,
}

/// Why Git could not be started, in words a user can act on.
pub(in crate::app) fn explain_git_launch_error(error: &std::io::Error) -> String {
    if error.kind() == std::io::ErrorKind::NotFound {
        "Git isn't installed, or Baboon can't find it. Git must be installed on its \
         own: GitHub Desktop keeps a private copy of Git that other programs can't \
         use. Install Git from git-scm.com, then restart Baboon."
            .to_owned()
    } else {
        format!("Could not run Git: {error}")
    }
}

/// Git's own error, explained where it is one users meet setting a kit up.
///
/// Git refuses a repository whose folder belongs to another user account
/// ("dubious ownership"), which is common for kits under Program Files, or
/// on another drive. Git's message names the fix but buries it.
pub(in crate::app) fn explain_git_error(message: &str) -> String {
    if message.contains("dubious ownership") {
        let reason = "the folder belongs to another user account";
        let folder = message
            .split_once("repository at '")
            .and_then(|(_, rest)| rest.split_once('\''))
            .map(|(folder, _)| folder);
        return match folder {
            Some(folder) => format!(
                "Git won't open the repository at {folder} because {reason}. If you \
                 trust it, run this in a terminal, then refresh:\n\n\
                 git config --global --add safe.directory \"{folder}\""
            ),
            None => format!("Git won't open this repository because {reason}.\n\n{message}"),
        };
    }
    if message.contains("not a git repository") {
        return "No Git repository was found in this kit's folders or any folder \
                above them."
            .to_owned();
    }
    message.to_owned()
}

/// Git's output, with launch failures and errors explained. Every Git call
/// in Compare and Git Review goes through here or [`git_succeeds`], so they
/// all read paths unquoted and explain failures the same way.
pub(super) fn git_output(root: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    git_output_with_index(root, args, None)
}

/// Whether Git answers yes: for questions such as `cat-file -e`, whose
/// failure is an answer rather than an error. Only a Git that cannot run is
/// an error.
pub(super) fn git_succeeds(root: &Path, args: &[&str]) -> Result<bool, String> {
    let status = background_command("git")
        .arg("-C")
        .arg(root)
        .args(["-c", "core.quotePath=false"])
        .args(args)
        .output()
        .map_err(|error| explain_git_launch_error(&error))?
        .status;
    Ok(status.success())
}

/// Git, optionally reading and writing `index` in place of the
/// repository's own staging area.
pub(super) fn git_output_with_index(root: &Path, args: &[&str], index: Option<&Path>) -> Result<Vec<u8>, String> {
    let mut command = background_command("git");
    if let Some(index) = index {
        command.env("GIT_INDEX_FILE", index);
    }
    let output = command
        .arg("-C")
        .arg(root)
        // Paths as they are, not C-quoted: otherwise a folder named outside
        // plain ASCII ("Hálo") prints quoted and escaped and matches no tag.
        .args(["-c", "core.quotePath=false"])
        // Plain text whatever the user's colour settings: `always` colours
        // even through a pipe, and the escapes would land in every parsed
        // status letter and path.
        .args(["-c", "color.ui=never", "-c", "color.status=never", "-c", "color.diff=never"])
        .args(args)
        .output()
        .map_err(|error| explain_git_launch_error(&error))?;
    if output.status.success() {
        Ok(output.stdout)
    } else {
        let message = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        Err(if message.is_empty() {
            format!("Git exited with {}", output.status)
        } else {
            explain_git_error(&message)
        })
    }
}

pub(super) fn git_text(root: &Path, args: &[&str]) -> Result<String, String> {
    git_output(root, args).map(|bytes| String::from_utf8_lossy(&bytes).trim().to_owned())
}

pub(super) fn git_text_untrimmed(root: &Path, args: &[&str]) -> Result<String, String> {
    git_output(root, args).map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
}

pub(super) fn parse_commits(text: &str) -> Vec<GitCommit> {
    text.lines()
        .filter_map(|line| {
            let mut fields = line.splitn(5, '\t');
            Some(GitCommit {
                hash: fields.next()?.to_owned(),
                short_hash: fields.next()?.to_owned(),
                date: fields.next()?.to_owned(),
                author: fields.next()?.to_owned(),
                subject: fields.next()?.to_owned(),
            })
        })
        .collect()
}

pub(super) fn git_relative_tag_path(kit_root: &Path, tag_path: &Path) -> Result<String, String> {
    let root_output = background_command("git")
        .arg("-C")
        .arg(kit_root)
        .args(["rev-parse", "--show-toplevel"])
        .output()
        .map_err(|error| explain_git_launch_error(&error))?;
    if !root_output.status.success() {
        return Err(explain_git_error(
            String::from_utf8_lossy(&root_output.stderr).trim(),
        ));
    }
    let repo_root = PathBuf::from(String::from_utf8_lossy(&root_output.stdout).trim());
    let repo_root = repo_root
        .canonicalize()
        .map_err(|error| format!("Could not resolve Git repository path: {error}"))?;
    // A deleted tag kept open with its Missing banner is exactly when its
    // committed copy matters, so a missing file is resolved by its folder.
    let tag_path = match tag_path.canonicalize() {
        Ok(path) => path,
        Err(error) => match (tag_path.parent(), tag_path.file_name()) {
            (Some(folder), Some(name)) => folder
                .canonicalize()
                .map(|folder| folder.join(name))
                .map_err(|_| format!("Could not resolve current tag path: {error}"))?,
            _ => return Err(format!("Could not resolve current tag path: {error}")),
        },
    };
    let relative = tag_path
        .strip_prefix(&repo_root)
        .map_err(|_| "The current tag is outside this editing kit's Git repository.".to_owned())?;
    let relative = relative
        .components()
        .map(|component| component.as_os_str().to_str())
        .collect::<Option<Vec<_>>>()
        .ok_or("Git cannot address a tag path containing invalid Unicode.")?
        .join("/");
    Ok(relative)
}

pub(super) fn git_tag_bytes(kit_root: &Path, tag_path: &Path, revision: &str) -> Result<Vec<u8>, String> {
    git_object_bytes(kit_root, &git_relative_tag_path(kit_root, tag_path)?, revision)
}

/// The bytes of `relative` (a path from the repository's top) at `revision`.
pub(super) fn git_object_bytes(kit_root: &Path, relative: &str, revision: &str) -> Result<Vec<u8>, String> {
    if revision != "HEAD"
        && (revision.len() < 40
            || revision.len() > 64
            || !revision.bytes().all(|byte| byte.is_ascii_hexdigit()))
    {
        return Err("Invalid Git commit selection.".to_owned());
    }
    git_output(kit_root, &["show", &format!("{revision}:{relative}")])
        .map_err(|error| format!("Could not read this tag from Git {revision}: {error}"))
}

pub(super) fn git_commit_parent(kit_root: &Path, revision: &str) -> Result<Option<String>, String> {
    let output = git_output(kit_root, &["rev-list", "--parents", "-n", "1", revision])
        .map_err(|error| format!("Could not read the selected commit's parent: {error}"))?;
    Ok(String::from_utf8_lossy(&output)
        .split_whitespace()
        .nth(1)
        .map(str::to_owned))
}

/// [`git_tag_bytes`], or `None` where `revision` has no such file. The
/// comparison resolves the path once and calls the object form instead.
#[cfg(test)]
pub(super) fn git_tag_bytes_if_present(
    kit_root: &Path,
    tag_path: &Path,
    revision: &str,
) -> Result<Option<Vec<u8>>, String> {
    git_object_bytes_if_present(kit_root, &git_relative_tag_path(kit_root, tag_path)?, revision)
}

/// [`git_object_bytes`], or `None` where `revision` has no such file.
pub(super) fn git_object_bytes_if_present(kit_root: &Path, relative: &str, revision: &str) -> Result<Option<Vec<u8>>, String> {
    let object = format!("{revision}:{relative}");
    if !git_succeeds(kit_root, &["cat-file", "-e", &object])? {
        return Ok(None);
    }
    git_object_bytes(kit_root, relative, revision).map(Some)
}

/// Where the kit's tags folder sits in its repository, as Git names it:
/// `monaco/tags/` for a repository two folders up, empty when the tags
/// folder is the repository's top.
///
/// Git works this out itself, so it holds however the kit's folder is
/// spelled. Git prints the repository's top as the disk spells it (and
/// through a substituted drive, as its real path), so comparing that with
/// the kit's folder as typed in its settings, in other letter case or
/// through another drive letter, matched nothing and the review looked
/// empty.
pub(super) fn git_tags_prefix(source_root: &Path) -> Result<String, String> {
    // Not trimmed: a folder name may end in a space.
    git_text_untrimmed(source_root, &["rev-parse", "--show-prefix"])
        .map(|text| text.trim_end_matches(['\r', '\n']).to_owned())
}

pub(super) fn parse_name_status(text: &str, groups: &GroupHierarchy) -> Vec<GitReviewFile> {
    text.lines()
        .filter_map(|line| {
            let mut fields = line.split('\t');
            let status = fields.next()?.trim();
            let first = fields.next()?;
            let second = fields.next();
            let path = second.unwrap_or(first);
            let status = status.chars().next().unwrap_or('?');
            let from = (status == 'R' && second.is_some()).then_some(first);
            settled_move(status.to_string(), path, from, groups)
        })
        .collect()
}

/// A changed file as Git Review lists it, if it is a tag on either side. A
/// move is only a move between two tags: one from a tag to another kind of
/// file (`rifle.weapon` to `rifle.weapon.bak`) is the tag removed, and one
/// the other way is a tag added.
pub(super) fn settled_move(status: String, path: &str, from: Option<&str>, groups: &GroupHierarchy) -> Option<GitReviewFile> {
    let group = tag_group_for_path(path, groups);
    let from_group = from.and_then(|from| tag_group_for_path(from, groups));
    match (group, from, from_group) {
        (Some(group_tag), Some(from), Some(_)) => Some(GitReviewFile {
            status,
            path: path.to_owned(),
            group_tag,
            from: Some(from.to_owned()),
        }),
        (Some(group_tag), Some(_), None) => Some(GitReviewFile {
            status: "A".to_owned(),
            path: path.to_owned(),
            group_tag,
            from: None,
        }),
        (Some(group_tag), None, _) => Some(GitReviewFile { status, path: path.to_owned(), group_tag, from: None }),
        (None, Some(from), Some(group_tag)) => Some(GitReviewFile {
            status: "D".to_owned(),
            path: from.to_owned(),
            group_tag,
            from: None,
        }),
        (None, _, _) => None,
    }
}

pub(super) fn parse_local_status(text: &str, groups: &GroupHierarchy) -> Vec<GitReviewFile> {
    text.lines()
        .filter_map(|line| {
            if line.len() < 4 {
                return None;
            }
            let status = line[..2].trim();
            let raw_path = line[3..].trim();
            let (from, path) = match raw_path.rsplit_once(" -> ") {
                Some((from, to)) => (Some(from.trim_matches('"')), to),
                None => (None, raw_path),
            };
            let path = path.trim_matches('"');
            let status = if status == "??" { "?" } else { status };
            // A staged move goes through the same settling as a commit's: one
            // to or from another kind of file is the tag removed or added.
            let from = from.filter(|_| status.starts_with('R'));
            settled_move(status.to_owned(), path, from, groups)
        })
        .collect()
}

/// The working copy's changes, with moves found as Git finds them in a
/// commit: a removed file and a new one at least half alike. Git only pairs
/// files it knows, and a new tag nobody has staged isn't one, so an
/// unstaged move would list as removed and new. The new tags are marked
/// "intent to add" in a throwaway copy of the staging area for the one
/// question; the repository's own is never touched.
pub(super) fn local_status(repo: &Path, groups: &GroupHierarchy) -> Result<Vec<GitReviewFile>, String> {
    let mut files = parse_local_status(
        &git_text_untrimmed(repo, &["status", "--short", "--untracked-files=all"])?,
        groups,
    );
    for (from, to) in local_moves(repo, &files) {
        // Only a move between two tags: `files` lists tags alone, so a removed
        // tag at `from` is the proof that the old side was one. Without it, a
        // committed non-tag that looks like the new tag was taken as its past.
        if !files.iter().any(|file| file.path == from && file.status.starts_with('D')) {
            continue;
        }
        // New, whether untracked (`?`) or staged and edited since (`AM`).
        let Some(moved) = files.iter_mut().find(|file| file.path == to && (file.status == "?" || file.status.starts_with('A'))) else {
            continue;
        };
        moved.status = "R".to_owned();
        moved.from = Some(from.clone());
        files.retain(|file| !(file.path == from && file.status.starts_with('D')));
    }
    Ok(files)
}

/// Passed to Git for the throwaway index. With `core.splitIndex` on, Git
/// writing the scratch index could write a new `sharedindex.*` file into the
/// repository's own `.git`; with it off, the whole index goes into the file
/// `GIT_INDEX_FILE` names and the repository stays untouched.
pub(super) const SCRATCH_NO_SPLIT_INDEX: [&str; 2] = ["-c", "core.splitIndex=false"];

/// The throwaway index and its path list, deleted on drop so a failing or
/// panicking step never leaves them in the temp folder.
pub(super) struct ScratchIndexFiles {
    pub(super) index: PathBuf,
    pub(super) list: PathBuf,
}

impl Drop for ScratchIndexFiles {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.index);
        let _ = std::fs::remove_file(&self.list);
    }
}

/// `(from, to)` for each unstaged move among `files`; none if Git can't say.
pub(super) fn local_moves(repo: &Path, files: &[GitReviewFile]) -> Vec<(String, String)> {
    let removed = files.iter().any(|file| file.status.starts_with('D'));
    // Staged new tags are already in the index; untracked ones are marked.
    let staged = files.iter().any(|file| file.status.starts_with('A'));
    let new: Vec<&str> = files
        .iter()
        .filter(|file| file.status == "?")
        .map(|file| file.path.as_str())
        .collect();
    if !removed || (new.is_empty() && !staged) {
        return Vec::new();
    }
    let Ok(index) = git_text(repo, &["rev-parse", "--git-path", "index"]) else {
        return Vec::new();
    };
    // Unique per process by a counter, not only by the clock: two kits refreshing
    // together could read the same stamp (Windows' clock ticks in 100 ns), and
    // one would delete the other's index.
    static SCRATCH: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let serial = SCRATCH.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.as_nanos());
    let scratch = std::env::temp_dir()
        .join(format!("baboon-git-review-{}-{serial}-{stamp}.index", std::process::id()));
    // Both scratch files go when this returns, panics included.
    let guard = ScratchIndexFiles { index: scratch.clone(), list: scratch.with_extension("paths") };
    if std::fs::copy(repo.join(index), &scratch).is_err() {
        return Vec::new();
    }
    // The paths go in a file, as a command line can't hold thousands.
    let list = guard.list.clone();
    let found = (|| {
        if !new.is_empty() {
            let mut paths = Vec::new();
            for path in &new {
                paths.extend_from_slice(path.as_bytes());
                paths.push(0);
            }
            std::fs::write(&list, paths).map_err(|error| error.to_string())?;
            let from_file = format!("--pathspec-from-file={}", list.display());
            git_output_with_index(
                repo,
                &[SCRATCH_NO_SPLIT_INDEX[0], SCRATCH_NO_SPLIT_INDEX[1], "add", "--intent-to-add", &from_file, "--pathspec-file-nul"],
                Some(&scratch),
            )?;
        }
        git_output_with_index(
            repo,
            &[SCRATCH_NO_SPLIT_INDEX[0], SCRATCH_NO_SPLIT_INDEX[1], "diff", "--name-status", "-M", "HEAD"],
            Some(&scratch),
        )
    })();
    drop(guard);
    let Ok(text) = found else {
        return Vec::new();
    };
    String::from_utf8_lossy(&text)
        .lines()
        .filter_map(|line| {
            let mut fields = line.split('\t');
            fields.next()?.starts_with('R').then_some(())?;
            Some((fields.next()?.to_owned(), fields.next()?.to_owned()))
        })
        .collect()
}
