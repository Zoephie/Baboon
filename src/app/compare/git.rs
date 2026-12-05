//! Running Git for Compare and Git Review: one launch rule (paths unquoted,
//! colours off, failures explained), the commit list parser, and reading a
//! tag's committed bytes.

use super::*;
use std::path::{Path, PathBuf};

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
