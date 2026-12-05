//! Read-only Git repository discovery and semantic tag comparison state.

use super::*;
use crate::app::help::{GroupHierarchy, group_hierarchy};

pub(in crate::app) const GIT_REVIEW_KEY: &str = "tool:git_review";
pub(in crate::app) const GIT_REVIEW_TITLE: &str = "Git Review";
/// Git Review's full-colour app icon, everywhere Git Review is named: the
/// Shortcuts list, the shortcut editor, its pane header and its tab.
pub(in crate::app) const GIT_REVIEW_ICON_URI: &str = "bytes://baboon_app_icons/git-review.svg";
pub(in crate::app) const GIT_REVIEW_ICON_BYTES: &[u8] =
    include_root_bytes!("assets/App Icons/Git Review.svg");

pub(in crate::app) fn git_review_icon(size: f32) -> egui::Image<'static> {
    egui::Image::from_bytes(GIT_REVIEW_ICON_URI, GIT_REVIEW_ICON_BYTES)
        .fit_to_exact_size(egui::Vec2::splat(size))
}

/// Git always reports repository-relative paths with `/`. Build the working
/// tree path one component at a time so the filesystem receives native path
/// components without changing the string later passed back to Git.
fn git_worktree_path(repo: &Path, git_path: &str) -> PathBuf {
    git_path
        .split('/')
        .filter(|component| !component.is_empty())
        .fold(repo.to_path_buf(), |mut path, component| {
            path.push(component);
            path
        })
}

pub(in crate::app) fn native_git_display_path(git_path: &str) -> String {
    #[cfg(windows)]
    {
        git_path.replace('/', "\\")
    }
    #[cfg(not(windows))]
    {
        git_path.to_owned()
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
#[derive(Default)]
pub(in crate::app) enum GitReviewSelection {
    #[default]
    Local,
    Commit(String),
}


#[derive(Clone, Debug)]
pub(in crate::app) struct GitReviewCommit {
    pub(in crate::app) hash: String,
    pub(in crate::app) short_hash: String,
    pub(in crate::app) author: String,
    pub(in crate::app) date: String,
    pub(in crate::app) subject: String,
}

#[derive(Clone, Debug)]
pub(in crate::app) struct GitReviewFile {
    pub(in crate::app) status: String,
    pub(in crate::app) path: String,
    pub(in crate::app) group_tag: u32,
    /// Where a moved tag was before (status `R`), for its Before side.
    pub(in crate::app) from: Option<String>,
}

#[derive(Default)]
pub(in crate::app) struct GitReviewState {
    pub(in crate::app) repo_root: Option<PathBuf>,
    /// Where the kit's tags folder sits in the repository ([`git_tags_prefix`]).
    pub(in crate::app) tags_prefix: String,
    pub(in crate::app) branch: String,
    pub(in crate::app) commits: Vec<GitReviewCommit>,
    pub(in crate::app) local_files: Vec<GitReviewFile>,
    pub(in crate::app) files: Vec<GitReviewFile>,
    pub(in crate::app) selection: GitReviewSelection,
    pub(in crate::app) selected_path: Option<String>,
    pub(in crate::app) results: Option<TagDiffResults>,
    /// Which side is on the left, and which entries are open.
    pub(in crate::app) view: DiffViewState,
    pub(in crate::app) commit_filter: String,
    pub(in crate::app) filter: String,
    pub(in crate::app) error: Option<String>,
    /// The newest Git job started for this review; older results are dropped.
    pub(in crate::app) request: u64,
    /// A Git job is running.
    pub(in crate::app) loading: bool,
    /// Which panes the running job will replace, where the page shows it.
    pub(in crate::app) loading_panes: GitReviewPanes,
    /// The kit's files or the repository may have changed since the last
    /// refresh (the folder watch, or Baboon regaining focus after a commit
    /// elsewhere): refresh once no job is running, so a diff the user asked
    /// for is never dropped for it.
    pub(in crate::app) refresh_due: bool,
    /// The running job is such a refresh, which the page does not announce.
    pub(in crate::app) background: bool,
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
fn git_output_with_index(root: &Path, args: &[&str], index: Option<&Path>) -> Result<Vec<u8>, String> {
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
fn git_tags_prefix(source_root: &Path) -> Result<String, String> {
    // Not trimmed: a folder name may end in a space.
    git_text_untrimmed(source_root, &["rev-parse", "--show-prefix"])
        .map(|text| text.trim_end_matches(['\r', '\n']).to_owned())
}

/// The part of a repository path below the kit's tags folder, or `None`
/// for a file outside it. Letter case is ignored, as tag paths ignore it.
fn path_in_tags_folder<'a>(git_path: &'a str, tags_prefix: &str) -> Option<&'a str> {
    let head = git_path.get(..tags_prefix.len())?;
    head.eq_ignore_ascii_case(tags_prefix)
        .then(|| &git_path[tags_prefix.len()..])
}

/// The file a repository path names, spelled from the kit's own tags
/// folder, so its key is the one the kit's scan made.
/// Whether `path` is `root` or under it, with no `..` to climb back out.
fn path_stays_inside(root: &Path, path: &Path) -> bool {
    path.starts_with(root)
        && !path
            .components()
            .any(|component| matches!(component, std::path::Component::ParentDir))
}

fn kit_file_path(source_root: &Path, tags_prefix: &str, git_path: &str) -> Option<PathBuf> {
    path_in_tags_folder(git_path, tags_prefix).map(|rest| git_worktree_path(source_root, rest))
}

fn git_text(root: &Path, args: &[&str]) -> Result<String, String> {
    git_output(root, args).map(|bytes| String::from_utf8_lossy(&bytes).trim().to_owned())
}

fn git_text_untrimmed(root: &Path, args: &[&str]) -> Result<String, String> {
    git_output(root, args).map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
}

/// The group a changed file is a tag of, by what the kit's game names its
/// extension: `.shader` is a different group in Halo CE, Halo 2 and Halo 3.
/// `None` for a file that isn't a tag of this game.
fn tag_group_for_path(path: &str, groups: &GroupHierarchy) -> Option<u32> {
    Path::new(path)
        .extension()
        .and_then(|extension| extension.to_str())
        .and_then(|extension| groups.group_named(extension))
}

fn parse_commits(text: &str) -> Vec<GitReviewCommit> {
    text.lines()
        .filter_map(|line| {
            let mut fields = line.splitn(5, '\t');
            Some(GitReviewCommit {
                hash: fields.next()?.to_owned(),
                short_hash: fields.next()?.to_owned(),
                date: fields.next()?.to_owned(),
                author: fields.next()?.to_owned(),
                subject: fields.next()?.to_owned(),
            })
        })
        .collect()
}

fn parse_name_status(text: &str, groups: &GroupHierarchy) -> Vec<GitReviewFile> {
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
fn settled_move(status: String, path: &str, from: Option<&str>, groups: &GroupHierarchy) -> Option<GitReviewFile> {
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

fn parse_local_status(text: &str, groups: &GroupHierarchy) -> Vec<GitReviewFile> {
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
fn local_status(repo: &Path, groups: &GroupHierarchy) -> Result<Vec<GitReviewFile>, String> {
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
const SCRATCH_NO_SPLIT_INDEX: [&str; 2] = ["-c", "core.splitIndex=false"];

/// The throwaway index and its path list, deleted on drop so a failing or
/// panicking step never leaves them in the temp folder.
struct ScratchIndexFiles {
    index: PathBuf,
    list: PathBuf,
}

impl Drop for ScratchIndexFiles {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.index);
        let _ = std::fs::remove_file(&self.list);
    }
}

/// `(from, to)` for each unstaged move among `files`; none if Git can't say.
fn local_moves(repo: &Path, files: &[GitReviewFile]) -> Vec<(String, String)> {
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

/// Keep only the kit's own tags: a repository may hold more than one kit's
/// tags folder, or other files beside it. A tag moved out of the kit is
/// removed from it, and one moved in is added.
fn retain_source_tags(files: &mut Vec<GitReviewFile>, tags_prefix: &str, groups: &GroupHierarchy) {
    let inside = |path: &str| path_in_tags_folder(path, tags_prefix).is_some();
    files.retain_mut(|file| {
        // Taken rather than cloned, and put back where the move stays one.
        let Some(from) = file.from.take() else {
            return inside(&file.path);
        };
        match (inside(&from), inside(&file.path)) {
            (true, true) => {
                file.from = Some(from);
                true
            }
            (false, true) => {
                file.status = "A".to_owned();
                true
            }
            (true, false) => {
                file.group_tag = tag_group_for_path(&from, groups).unwrap_or(file.group_tag);
                file.status = "D".to_owned();
                file.path = from;
                true
            }
            (false, false) => false,
        }
    });
}

fn sort_files_by_full_path(files: &mut [GitReviewFile]) {
    files.sort_by(|left, right| left.path.cmp(&right.path));
}

fn can_restore_review_selection(
    previous_repo: Option<&Path>,
    previous_selection: &GitReviewSelection,
    repo: &Path,
    commits: &[GitReviewCommit],
) -> bool {
    previous_repo == Some(repo)
        && match previous_selection {
            GitReviewSelection::Local => true,
            GitReviewSelection::Commit(hash) => commits.iter().any(|commit| &commit.hash == hash),
        }
}

fn profile_has_git_tracking(
    identity: Option<&EditingKitProfileIdentity>,
    profiles: &[CustomEditingKitProfile],
) -> bool {
    identity
        .and_then(|identity| profiles.iter().find(|profile| profile.id == identity.id))
        .is_some_and(|profile| profile.git_tracked)
}

/// What a Git Review job needs from its kit, captured on the UI thread.
#[derive(Clone)]
pub(in crate::app) struct GitReviewKit {
    source_root: PathBuf,
    definitions_root: PathBuf,
    game: Option<GameId>,
    /// The kit's tag types, which name references by their extension.
    names: TagNameIndex,
}

impl GitReviewKit {
    /// The kit's game's groups, which say what each changed file is.
    fn groups(&self) -> std::sync::Arc<GroupHierarchy> {
        group_hierarchy(Some(&self.definitions_root), self.game)
    }
}

/// The part of [`GitReviewState`] that Git decides. A job takes a copy to a
/// worker, runs Git and the tag reads against it there, and the finished copy
/// replaces the state's in one go.
#[derive(Clone, Default)]
pub(in crate::app) struct GitReviewView {
    pub(in crate::app) repo_root: Option<PathBuf>,
    pub(in crate::app) tags_prefix: String,
    pub(in crate::app) branch: String,
    pub(in crate::app) commits: Vec<GitReviewCommit>,
    pub(in crate::app) local_files: Vec<GitReviewFile>,
    pub(in crate::app) files: Vec<GitReviewFile>,
    pub(in crate::app) selection: GitReviewSelection,
    pub(in crate::app) selected_path: Option<String>,
    pub(in crate::app) results: Option<TagDiffResults>,
    pub(in crate::app) error: Option<String>,
}

/// The panes a Git Review job replaces: its spinner sits in their middle
/// rather than above the page, which would push every pane down.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::app) struct GitReviewPanes {
    /// The changed tags of the selected revision.
    pub(in crate::app) changes: bool,
    /// The selected tag's field differences.
    pub(in crate::app) diff: bool,
}

/// A Git Review job for a worker.
pub(in crate::app) enum GitReviewJob {
    Refresh,
    SelectRevision(GitReviewSelection),
    SelectFile(String),
}

impl GitReviewView {
    fn run(&mut self, kit: &GitReviewKit, job: GitReviewJob) {
        match job {
            GitReviewJob::Refresh => self.refresh(kit),
            GitReviewJob::SelectRevision(selection) => self.select_revision(kit, selection),
            GitReviewJob::SelectFile(path) => self.select_file(kit, path),
        }
    }

    fn refresh(&mut self, kit: &GitReviewKit) {
        let source_root = kit.source_root.as_path();
        let previous_repo = self.repo_root.clone();
        let previous_selection = self.selection.clone();
        let previous_path = self.selected_path.clone();
        let result = (|| {
            // Git for Windows prints the worktree root with `/` separators.
            // Keep Git's relative file paths untouched, but store the root in
            // native form for shell handoffs such as File Explorer.
            let repo = PathBuf::from(native_git_display_path(&git_text(
                source_root,
                &["rev-parse", "--show-toplevel"],
            )?));
            let tags_prefix = git_tags_prefix(source_root)?;
            let branch = git_text(&repo, &["branch", "--show-current"])?;
            // A repository with no commits yet (just put under `git init`)
            // has no history to list, but its working copy still has local
            // changes; `log` itself refuses an unborn branch.
            let log = if git_text(&repo, &["rev-parse", "--verify", "--quiet", "HEAD"]).is_ok() {
                git_text(
                    &repo,
                    &["log", "-n", "100", "--format=%H%x09%h%x09%cs%x09%an%x09%s"],
                )?
            } else {
                String::new()
            };
            let groups = kit.groups();
            let mut files = local_status(&repo, &groups)?;
            retain_source_tags(&mut files, &tags_prefix, &groups);
            sort_files_by_full_path(&mut files);
            Ok::<_, String>((repo, tags_prefix, branch, parse_commits(&log), files))
        })();

        match result {
            Ok((repo, tags_prefix, branch, commits, files)) => {
                self.tags_prefix = tags_prefix;
                let restore_previous = can_restore_review_selection(
                    previous_repo.as_deref(),
                    &previous_selection,
                    &repo,
                    &commits,
                );
                let selection = if restore_previous {
                    previous_selection
                } else {
                    GitReviewSelection::Local
                };
                self.repo_root = Some(repo);
                self.branch = branch;
                self.commits = commits;
                self.local_files = files.clone();
                self.files = files;
                self.selection = GitReviewSelection::Local;
                self.selected_path = None;
                self.results = None;
                self.error = None;
                if selection != GitReviewSelection::Local {
                    self.select_revision(kit, selection);
                    if self.error.is_some() {
                        self.selection = GitReviewSelection::Local;
                        self.files = self.local_files.clone();
                        return;
                    }
                }
                if restore_previous
                    && let Some(path) = previous_path
                    && self.error.is_none()
                    && self.files.iter().any(|file| file.path == path)
                {
                    self.select_file(kit, path);
                }
            }
            Err(error) => {
                // Nothing from before survives a failed refresh: a commit or
                // file list under "No Git repository found" would still be
                // clickable, and belongs to a repository no longer read.
                self.repo_root = None;
                self.tags_prefix.clear();
                self.branch.clear();
                self.commits.clear();
                self.local_files.clear();
                self.files.clear();
                self.selection = GitReviewSelection::Local;
                self.selected_path = None;
                self.results = None;
                self.error = Some(error);
            }
        }
    }

    fn select_revision(&mut self, kit: &GitReviewKit, selection: GitReviewSelection) {
        let Some(repo) = self.repo_root.clone() else {
            return;
        };
        let groups = kit.groups();
        let mut files = match &selection {
            GitReviewSelection::Local => local_status(&repo, &groups),
            GitReviewSelection::Commit(hash) => git_text(
                &repo,
                // A merge lists nothing without `-m`; against its first
                // parent, as the comparison of a selected file is.
                &[
                    "diff-tree",
                    "--root",
                    "-m",
                    "--first-parent",
                    "--no-commit-id",
                    "--name-status",
                    "-M",
                    "-r",
                    hash,
                ],
            )
            .map(|text| parse_name_status(&text, &groups)),
        };
        if let Ok(files) = &mut files {
            retain_source_tags(files, &self.tags_prefix, &groups);
        }
        let local_selected = selection == GitReviewSelection::Local;
        if local_selected && let Ok(files) = &mut files {
            sort_files_by_full_path(files);
        }
        self.selected_path = None;
        self.results = None;
        // The list is titled by the selection, so the selection moves only
        // with a list to show under it.
        match files {
            Ok(files) => {
                if local_selected {
                    self.local_files.clone_from(&files);
                }
                self.selection = selection;
                self.files = files;
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
    }

    fn select_file(&mut self, kit: &GitReviewKit, path: String) {
        let result = self.comparison(kit, &path);
        self.selected_path = Some(path);
        match result {
            Ok(results) => {
                self.results = Some(results);
                self.error = None;
            }
            Err(error) => {
                self.results = None;
                self.error = Some(error);
            }
        }
    }

    fn comparison(&self, kit: &GitReviewKit, path: &str) -> Result<TagDiffResults, String> {
        let repo = self
            .repo_root
            .as_ref()
            .ok_or_else(|| "No Git repository is loaded.".to_owned())?;
        let file = self
            .files
            .iter()
            .find(|file| file.path == path)
            .ok_or_else(|| "The selected tag is no longer in this change set.".to_owned())?;
        let definitions_root = kit.definitions_root.as_path();
        let game = kit.game;
        // A moved tag's earlier version is under its old path, and read as
        // that path's type: Git pairs alike files of different types too.
        let before_path = file.from.as_deref().unwrap_or(path);
        let before_group = file
            .from
            .as_deref()
            .and_then(|from| tag_group_for_path(from, &kit.groups()))
            .unwrap_or(file.group_tag);
        let load_revision = |revision: &str, path: &str, group: u32| -> Result<Option<TagFile>, String> {
            let object = format!("{revision}:{path}");
            if !git_succeeds(repo, &["cat-file", "-e", &object])? {
                return Ok(None);
            }
            let bytes = git_output(repo, &["show", &object])?;
            crate::core::source::read_tag_from_bytes(&bytes, game, Some(definitions_root), group)
                .map(Some)
                .map_err(|error| format!("Could not parse {path} at {revision}: {error}"))
        };
        let load_working = || -> Result<Option<TagFile>, String> {
            let Some(absolute) = kit_file_path(&kit.source_root, &self.tags_prefix, path) else {
                return Ok(None);
            };
            if !absolute.is_file() {
                return Ok(None);
            }
            crate::core::source::read_tag_at_path(&absolute, game, Some(definitions_root), file.group_tag)
                .map(Some)
                .map_err(|error| format!("Could not parse working tag {path}: {error}"))
        };
        let (before, after) = match &self.selection {
            GitReviewSelection::Local => (load_revision("HEAD", before_path, before_group)?, load_working()?),
            GitReviewSelection::Commit(hash) => {
                let parent = git_text(repo, &["rev-list", "--parents", "-n", "1", hash])?
                    .split_whitespace()
                    .nth(1)
                    .map(str::to_owned);
                let before = parent
                    .as_deref()
                    .map(|parent| load_revision(parent, before_path, before_group))
                    .transpose()?
                    .flatten();
                (before, load_revision(hash, path, file.group_tag)?)
            }
        };
        let mut tree = crate::app::compare::tag_compare::comparison_tree_with_missing(
            before.as_ref(),
            after.as_ref(),
            &kit.names,
        );
        // A moved tag's first change is where it moved, as tag paths.
        if let Some(from) = &file.from {
            let tag_path = |git_path: &str| {
                path_in_tags_folder(git_path, &self.tags_prefix)
                    .unwrap_or(git_path)
                    .replace('/', "\\")
            };
            tree = tree.moved((before_group, tag_path(from)), (file.group_tag, tag_path(path)));
        }
        Ok(crate::app::compare::TagDiffResults::new(tree))
    }
}

impl GitReviewState {
    fn view(&self) -> GitReviewView {
        GitReviewView {
            repo_root: self.repo_root.clone(),
            tags_prefix: self.tags_prefix.clone(),
            branch: self.branch.clone(),
            commits: self.commits.clone(),
            local_files: self.local_files.clone(),
            files: self.files.clone(),
            selection: self.selection.clone(),
            selected_path: self.selected_path.clone(),
            results: self.results.clone(),
            error: self.error.clone(),
        }
    }

    fn apply(&mut self, view: GitReviewView) {
        self.repo_root = view.repo_root;
        self.tags_prefix = view.tags_prefix;
        self.branch = view.branch;
        self.commits = view.commits;
        self.local_files = view.local_files;
        self.files = view.files;
        self.selection = view.selection;
        self.selected_path = view.selected_path;
        self.results = view.results;
        self.error = view.error;
    }
}

impl Baboon {


    pub(in crate::app) fn open_git_review(&mut self, ctx: &egui::Context) {
        let kit = self.model.active;
        if !matches!(
            self.model.kits[kit].source.as_ref().map(|source| &source.source),
            Some(TagSource::LooseFolder { .. })
        ) {
            self.model.status = "Git Review is available for folder-based editing kits".to_owned();
            return;
        }
        if !self.model.git_review_enabled_for_kit(kit) {
            self.model.status =
                "Enable Tracked in Git in this editing kit's settings to use Git Review"
                    .to_owned();
            return;
        }
        self.kit_and_view(kit).open_tag_pane(GIT_REVIEW_KEY);
        self.run_git_review_job(kit, GitReviewJob::Refresh, ctx);
    }

    /// Run Git for the review on a worker: `status` over a whole kit, and the
    /// reads and diff behind a selected file, are too slow for a frame.
    ///
    /// Each job starts from the state as it stands and replaces it when it
    /// finishes. Only the newest job's result is applied, so a slow read for
    /// a file the user has already clicked past cannot land over a later one.
    pub(in crate::app) fn run_git_review_job(
        &mut self,
        kit_index: usize,
        job: GitReviewJob,
        ctx: &egui::Context,
    ) {
        let Some((source_root, definitions_root, game)) = self.model.kits[kit_index]
            .source
            .as_ref()
            .and_then(|source| match &source.source {
                TagSource::LooseFolder {
                    root,
                    definitions_root,
                    ..
                } => Some((root.clone(), definitions_root.clone(), source.game)),
                _ => None,
            })
        else {
            self.views[self.model.kits[kit_index].id].git_review.error =
                Some("Git Review requires a folder-based editing kit.".to_owned());
            return;
        };
        let review_kit = GitReviewKit {
            source_root,
            definitions_root,
            game,
            names: self.model.kits[kit_index].names.clone(),
        };
        let kit = self.model.kits[kit_index].id;
        let state = &mut self.views[self.model.kits[kit_index].id].git_review;
        // Numbered across the process, not per view: loading another source
        // into the kit replaces its view, whose own count started again at
        // zero, so a slow job for the old source could carry the number the
        // new source's first job was waiting for, and land over it.
        static NEXT_REQUEST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        state.request = NEXT_REQUEST.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        // A quiet refresh this job supersedes is dropped with its answer, so
        // it comes due again once this job is done. A refresh needs no
        // second one: it reads everything the dropped one would have.
        if state.loading && state.background && !matches!(job, GitReviewJob::Refresh) {
            state.refresh_due = true;
        }
        state.loading = true;
        state.background = false;
        state.loading_panes = match &job {
            // Refresh reselects the revision, and the tag if one is chosen.
            GitReviewJob::Refresh => GitReviewPanes { changes: true, diff: state.selected_path.is_some() },
            GitReviewJob::SelectRevision(_) => GitReviewPanes { changes: true, diff: false },
            GitReviewJob::SelectFile(_) => GitReviewPanes { changes: false, diff: true },
        };
        let request = state.request;
        let mut view = state.view();
        spawn_worker(
            &self.tx,
            ctx,
            move || {
                view.run(&review_kit, job);
                WorkerMessage::GitReviewUpdated {
                    kit,
                    request,
                    view: Ok(view),
                }
            },
            move |error| WorkerMessage::GitReviewUpdated {
                kit,
                request,
                view: Err(error),
            },
        );
    }

    /// Applies `WorkerMessage::GitReviewUpdated` if it is the newest job.
    pub(in crate::app) fn handle_git_review_updated(
        &mut self,
        kit: KitId,
        request: u64,
        view: Result<GitReviewView, String>,
    ) -> bool {
        let Some(kit_index) = self.model.kit_index(kit) else {
            return false;
        };
        let state = &mut self.views[self.model.kits[kit_index].id].git_review;
        if state.request != request {
            return false;
        }
        state.loading = false;
        state.background = false;
        match view {
            Ok(view) => state.apply(view),
            Err(error) => state.error = Some(error),
        }
        false
    }

    /// The kit's files or repository may have changed: an open Git Review
    /// refreshes when it is next idle. A closed one refreshes when opened.
    pub(in crate::app) fn git_review_refresh_due(&mut self, kit_index: usize) {
        let view = &mut self.views[self.model.kits[kit_index].id];
        // A review showing an error retries too: the repository may have
        // just been made, or had its first commit.
        if view.has_pane(GIT_REVIEW_KEY)
            && (view.git_review.repo_root.is_some() || view.git_review.error.is_some())
        {
            view.git_review.refresh_due = true;
        }
    }

    /// Start the refreshes [`Self::git_review_refresh_due`] asked for, in
    /// kits whose review has no job running.
    pub(in crate::app) fn run_due_git_review_refreshes(&mut self, ctx: &egui::Context) {
        for kit_index in 0..self.model.kits.len() {
            let state = &self.views[self.model.kits[kit_index].id].git_review;
            if !state.refresh_due || state.loading {
                continue;
            }
            self.views[self.model.kits[kit_index].id].git_review.refresh_due = false;
            self.run_git_review_job(kit_index, GitReviewJob::Refresh, ctx);
            self.views[self.model.kits[kit_index].id].git_review.background = true;
        }
    }

    pub(in crate::app) fn open_git_review_file(&mut self, kit: usize, path: &str, ctx: &egui::Context) {
        let state = &self.views[self.model.kits[kit].id].git_review;
        if state.repo_root.is_none() {
            return;
        }
        let Some(TagSource::LooseFolder { root, .. }) =
            self.model.kits[kit].source.as_ref().map(|source| &source.source)
        else {
            return;
        };
        // Spelled from the kit's tags folder, not the repository's top as Git
        // prints it, so this is the path the kit's own scan produced and its
        // key is the scan's key. This used to canonicalize the path against
        // every entry in the kit, twice, per click.
        let Some(absolute) = kit_file_path(root, &state.tags_prefix, path) else {
            return;
        };
        // Only a file inside this kit's tags folder is one of its tags; a
        // path climbing out of it would be added to the browser as one.
        if !path_stays_inside(root, &absolute) {
            self.model.status = format!(
                "{} is not in this editing kit's tags folder",
                native_git_display_path(path)
            );
            return;
        }
        if !absolute.is_file() {
            self.model.status = format!("Cannot open deleted tag {}", native_git_display_path(path));
            return;
        }
        let mut key = file_entry_key(&absolute);
        if self.model.kits[kit].entry_for_key(&key).is_none() {
            let new_entry = self.model.kits[kit].source.as_ref().and_then(|source| {
                let TagSource::LooseFolder { root, .. } = &source.source else {
                    return None;
                };
                loose_file_entry(root, &absolute, &source.names)
                    .ok()
                    .flatten()
            });
            let Some(entry) = new_entry else {
                self.model.status = format!(
                    "Cannot find tag {} in the loaded editing kit",
                    native_git_display_path(path)
                );
                return;
            };
            // The entry is keyed by the path as the disk spells it, which can
            // differ from Git's spelling (a case-only rename on a
            // case-insensitive disk). Open that key, not the one built from
            // Git's text, or the tab opens on a key with no entry; and if the
            // kit already has the disk-spelled entry, add no second one.
            key.clone_from(&entry.key);
            if self.model.kits[kit].entry_for_key(&key).is_none() {
                let folder_seeds = self.model.kits[kit].folder_seeds();
                if let Some(source) = self.model.kits[kit].source.as_mut() {
                    source.upsert_entry(entry, &folder_seeds);
                }
                self.model.kits[kit].generation = self.model.kits[kit].generation.wrapping_add(1);
            }
        }
        self.focus_kit(kit);
        self.select_entry(key, &ctx.clone());
    }
}

impl Model {
    pub(in crate::app) fn git_review_enabled_for_kit(&self, kit: usize) -> bool {
        self.kits.get(kit).is_some_and(|kit| {
            matches!(
                kit.source.as_ref().map(|source| &source.source),
                Some(TagSource::LooseFolder { .. })
            ) && profile_has_git_tracking(
                kit.profile.as_ref(),
                &self.prefs.custom_editing_kit_profiles,
            )
        })
    }
}

/// Git for a test's own repository, apart from the developer's global and
/// system settings: a `commit.gpgsign` there would ask for a key, and a
/// `core.hooksPath` hook would run on every test commit.
#[cfg(test)]
pub(super) fn isolated_test_git(root: &Path) -> std::process::Command {
    let empty = std::env::temp_dir().join(format!("baboon-test-gitconfig-{}", std::process::id()));
    if !empty.exists() {
        let _ = std::fs::write(&empty, b"");
    }
    let mut command = background_command("git");
    command
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", &empty)
        .arg("-C")
        .arg(root);
    command
}

/// Run Git for a test's repository at `root`, failing the test if it fails.
#[cfg(test)]
pub(super) fn run_test_git(root: &Path, args: &[&str]) {
    let output = isolated_test_git(root).args(args).output().unwrap();
    assert!(output.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&output.stderr));
}

/// Commit everything under `root` so far, as a test author.
#[cfg(test)]
pub(super) fn test_git_commit(root: &Path, message: &str) {
    run_test_git(root, &["add", "-A"]);
    run_test_git(
        root,
        &["-c", "user.name=Baboon Test", "-c", "user.email=test@example.com", "-c", "commit.gpgsign=false", "commit", "-qm", message],
    );
}

/// Make `root` a repository holding everything under it in one commit.
#[cfg(test)]
pub(super) fn test_git_repo(root: &Path) {
    run_test_git(root, &["init", "-q"]);
    test_git_commit(root, "kit");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::help::bundled_group_hierarchy;
    use crate::app::loose_fixture::{LooseKit, app, ctx, drain_messages};
    use std::time::{Duration, Instant};

    fn git(root: &Path, args: &[&str]) {
        run_test_git(root, args);
    }

    fn local_paths(app: &Baboon) -> Vec<String> {
        let state = &app.views[app.model.kits[0].id].git_review;
        state.local_files.iter().map(|file| file.path.clone()).collect()
    }

    /// Run frames' worth of the due-refresh logic until `done`.
    fn settle_until(app: &mut Baboon, what: &str, done: impl Fn(&Baboon) -> bool) {
        let ctx = ctx();
        let deadline = Instant::now() + Duration::from_secs(60);
        while !done(app) {
            assert!(Instant::now() < deadline, "timed out waiting for {what}; listed: {:?}", local_paths(app));
            app.check_open_tags_on_watch(&ctx);
            app.run_due_git_review_refreshes(&ctx);
            if let Ok(message) = app.rx.recv_timeout(Duration::from_millis(50)) {
                app.apply_worker_message(message, &ctx);
                app.process_worker_messages(&ctx);
            }
        }
    }

    /// An open Git Review follows the kit's folder on its own: a tag made
    /// outside Baboon shows up among the local changes, quietly.
    #[test]
    fn an_open_git_review_refreshes_when_the_folder_changes() {
        let fixture = LooseKit::new("git-review-watch", "halo3_mcc");
        fixture.write_mcc("vehicles\\warthog", "model", |_| {});
        test_git_repo(&fixture.root);
        let mut app = app();
        // The fixture's root is canonical, which on Windows is the `\\?\`
        // spelling Git never prints; a kit picked in the app is spelled plainly.
        let mut source = fixture.source();
        if let TagSource::LooseFolder { root, .. } = &mut source.source {
            *root = PathBuf::from(root.to_string_lossy().trim_start_matches(r"\\?\"));
        }
        app.install_loaded_source(source);
        app.kit_and_view(0).open_tag_pane(GIT_REVIEW_KEY);
        app.run_git_review_job(0, GitReviewJob::Refresh, &ctx());
        settle_until(&mut app, "the first refresh", |app| !app.views[app.model.kits[0].id].git_review.loading);
        assert!(local_paths(&app).is_empty(), "{:?}", local_paths(&app));

        fixture.write_mcc("vehicles\\ghost", "model", |_| {});
        settle_until(&mut app, "the review to list the new tag", |app| {
            local_paths(app).iter().any(|path| path.ends_with("ghost.model"))
        });
        // The OS may report the write in more than one burst, each a quiet
        // refresh of its own; once they are done, nothing is left waiting.
        settle_until(&mut app, "the refreshes to finish", |app| {
            let state = &app.views[app.model.kits[0].id].git_review;
            !state.loading && !state.refresh_due
        });
        assert!(!app.views[app.model.kits[0].id].git_review.background);
    }

    /// A refresh that comes due while the user's own Git job runs waits for
    /// it, so the diff they asked for is not dropped.
    #[test]
    fn a_due_git_review_refresh_waits_for_the_running_job() {
        let fixture = LooseKit::new("git-review-wait", "halo3_mcc");
        fixture.write_mcc("vehicles\\warthog", "model", |_| {});
        let mut app = app();
        fixture.install(&mut app);
        app.kit_and_view(0).open_tag_pane(GIT_REVIEW_KEY);
        let id = app.model.kits[0].id;
        app.views[id].git_review.repo_root = Some(fixture.root.clone());
        app.views[id].git_review.loading = true;
        app.views[id].git_review.request = 7;

        app.git_review_refresh_due(0);
        app.run_due_git_review_refreshes(&ctx());
        assert_eq!(app.views[id].git_review.request, 7, "nothing started over the running job");
        assert!(app.views[id].git_review.refresh_due);

        app.views[id].git_review.loading = false;
        app.run_due_git_review_refreshes(&ctx());
        let state = &app.views[id].git_review;
        assert_ne!(state.request, 7, "a new job, with a new number");
        assert!(state.background && !state.refresh_due);
    }

    fn review_kit(fixture: &LooseKit) -> GitReviewKit {
        GitReviewKit {
            source_root: fixture.root.clone(),
            definitions_root: crate::core::bundled::locate_definitions_root(),
            game: Some(GameId::Halo3),
            names: fixture.names(),
        }
    }

    /// A repository with no commits yet still lists its local changes: `log`
    /// refusing the unborn branch used to fail the whole refresh.
    #[test]
    fn a_repository_with_no_commits_lists_its_local_changes() {
        let fixture = LooseKit::new("git-review-unborn", "halo3_mcc");
        fixture.write_mcc("vehicles\\warthog", "model", |_| {});
        git(&fixture.root, &["init", "-q"]);
        let mut view = GitReviewView::default();
        view.run(&review_kit(&fixture), GitReviewJob::Refresh);
        assert_eq!(view.error, None);
        assert!(view.commits.is_empty());
        assert!(
            view.local_files.iter().any(|file| file.path.ends_with("warthog.model")),
            "{:?}",
            view.local_files.iter().map(|file| &file.path).collect::<Vec<_>>()
        );
    }

    /// A user's `color.status=always` would wrap every status line in escapes
    /// that the parser then reads as part of the path.
    #[test]
    fn local_changes_ignore_a_forced_colour_setting() {
        let fixture = LooseKit::new("git-review-colour", "halo3_mcc");
        fixture.write_mcc("vehicles\\warthog", "model", |_| {});
        git(&fixture.root, &["init", "-q"]);
        git(&fixture.root, &["config", "color.status", "always"]);
        git(&fixture.root, &["config", "color.ui", "always"]);
        let mut view = GitReviewView::default();
        view.run(&review_kit(&fixture), GitReviewJob::Refresh);
        assert_eq!(view.error, None);
        assert!(
            view.local_files.iter().any(|file| file.path == "vehicles/warthog.model"),
            "{:?}",
            view.local_files.iter().map(|file| &file.path).collect::<Vec<_>>()
        );
    }

    /// A failed refresh leaves no list from before under its error.
    #[test]
    fn a_failed_refresh_clears_the_previous_lists() {
        let fixture = LooseKit::new("git-review-failed", "halo3_mcc");
        let kit = review_kit(&fixture);
        // Not a repository, unless the temp folder sits inside one.
        if git_text(&fixture.root, &["rev-parse", "--show-toplevel"]).is_ok() {
            eprintln!("skipping: the temp folder is inside a Git repository");
            return;
        }
        let file = GitReviewFile {
            status: "M".to_owned(),
            path: "tags/old.model".to_owned(),
            group_tag: u32::from_be_bytes(*b"hlmt"),
            from: None,
        };
        let mut view = GitReviewView {
            commits: vec![GitReviewCommit {
                hash: "abc".to_owned(),
                short_hash: "abc".to_owned(),
                author: String::new(),
                date: String::new(),
                subject: String::new(),
            }],
            local_files: vec![file.clone()],
            files: vec![file],
            ..Default::default()
        };
        view.run(&kit, GitReviewJob::Refresh);
        assert!(view.error.is_some());
        assert!(view.commits.is_empty() && view.files.is_empty() && view.local_files.is_empty());
    }

    /// A merge commit lists the tags it changed against its first parent.
    #[test]
    fn a_merge_commit_lists_its_changed_tags() {
        let fixture = LooseKit::new("git-review-merge", "halo3_mcc");
        fixture.write_mcc("vehicles\\warthog", "model", |_| {});
        git(&fixture.root, &["init", "-q", "-b", "main"]);
        test_git_commit(&fixture.root, "kit");
        git(&fixture.root, &["checkout", "-q", "-b", "side"]);
        fixture.write_mcc("vehicles\\ghost", "model", |_| {});
        test_git_commit(&fixture.root, "ghost");
        git(&fixture.root, &["checkout", "-q", "main"]);
        git(
            &fixture.root,
            &["-c", "user.name=Baboon Test", "-c", "user.email=test@example.com", "-c", "commit.gpgsign=false", "merge", "-q", "--no-ff", "-m", "merge", "side"],
        );
        let kit = review_kit(&fixture);
        let mut view = GitReviewView::default();
        view.run(&kit, GitReviewJob::Refresh);
        assert_eq!(view.error, None);
        let merge = view.commits.first().expect("the merge commit").hash.clone();
        view.run(&kit, GitReviewJob::SelectRevision(GitReviewSelection::Commit(merge)));
        assert_eq!(view.error, None);
        assert!(
            view.files.iter().any(|file| file.path.ends_with("ghost.model")),
            "{:?}",
            view.files.iter().map(|file| &file.path).collect::<Vec<_>>()
        );
    }

    /// A user's job that supersedes a quiet refresh puts the refresh back on
    /// the list, rather than losing what it would have found.
    #[test]
    fn a_job_that_supersedes_a_quiet_refresh_brings_it_due_again() {
        let fixture = LooseKit::new("git-review-supersede", "halo3_mcc");
        fixture.write_mcc("vehicles\\warthog", "model", |_| {});
        let mut app = app();
        fixture.install(&mut app);
        app.kit_and_view(0).open_tag_pane(GIT_REVIEW_KEY);
        let id = app.model.kits[0].id;
        app.views[id].git_review.loading = true;
        app.views[id].git_review.background = true;
        app.run_git_review_job(0, GitReviewJob::SelectFile("tags/vehicles/warthog.model".to_owned()), &ctx());
        assert!(app.views[id].git_review.refresh_due);
        drain_messages(&mut app, Duration::from_millis(300));
    }

    /// A closed review is not refreshed; opening it reads Git anyway.
    #[test]
    fn a_closed_git_review_is_left_alone() {
        let fixture = LooseKit::new("git-review-closed", "halo3_mcc");
        fixture.write_mcc("vehicles\\warthog", "model", |_| {});
        let mut app = app();
        fixture.install(&mut app);
        let id = app.model.kits[0].id;
        app.views[id].git_review.repo_root = Some(fixture.root.clone());
        app.git_review_refresh_due(0);
        assert!(!app.views[id].git_review.refresh_due);
    }

    fn profile(id: &str, git_tracked: bool) -> CustomEditingKitProfile {
        CustomEditingKitProfile {
            recovery: Default::default(),
            read_only: false,
            git_tracked,
            id: id.to_owned(),
            name: id.to_owned(),
            game: "halo2_mcc".to_owned(),
            root: PathBuf::from(id),
            icon: None,
            tags_folder: None,
            data_folder: None,
        }
    }

    #[test]
    fn git_review_requires_the_matching_profile_to_be_git_tracked() {
        let identity = EditingKitProfileIdentity {
            id: "tracked".to_owned(),
            name: "Tracked".to_owned(),
        };
        let profiles = vec![profile("tracked", true), profile("other", false)];
        assert!(profile_has_git_tracking(Some(&identity), &profiles));

        let disabled = EditingKitProfileIdentity {
            id: "other".to_owned(),
            name: "Other".to_owned(),
        };
        assert!(!profile_has_git_tracking(Some(&disabled), &profiles));
        assert!(!profile_has_git_tracking(None, &profiles));
    }

    #[test]
    fn status_parsers_hide_non_tags_and_keep_tag_types() {
        let files = parse_local_status(
            " M tags/a.weapon\nR  old/path -> tags/b.weapon\n?? notes.txt\n",
            &bundled_group_hierarchy(Some(GameId::HaloReach)),
        );
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].status, "M");
        assert_eq!(files[0].path, "tags/a.weapon");
        assert_eq!(files[0].group_tag, u32::from_be_bytes(*b"weap"));
        assert_eq!(files[1].path, "tags/b.weapon");
    }

    /// A staged move settles as a commit's does: to another kind of file it is
    /// the tag removed, from one it is the tag added. Local Changes used to drop
    /// the first and keep the second as a move whose past could not be read.
    #[test]
    fn a_staged_move_to_or_from_another_kind_of_file_is_a_removal_or_an_addition() {
        let files = parse_local_status(
            "R  tags/rifle.weapon -> tags/rifle.weapon.bak\nR  tags/notes.txt -> tags/pistol.weapon\nR  tags/a.weapon -> tags/b.weapon\n",
            &bundled_group_hierarchy(Some(GameId::HaloReach)),
        );
        let summary: Vec<_> = files
            .iter()
            .map(|file| (file.status.as_str(), file.path.as_str(), file.from.as_deref()))
            .collect();
        assert_eq!(
            summary,
            [
                ("D", "tags/rifle.weapon", None),
                ("A", "tags/pistol.weapon", None),
                ("R", "tags/b.weapon", Some("tags/a.weapon")),
            ]
        );
    }

    /// A changed file's group is what its kit's game calls the extension:
    /// `.shader` is `shdr` in Halo CE, `shad` in Halo 2 and `rmsh` from Halo 3
    /// on, and a file the game has no group for is not a tag.
    #[test]
    fn a_changed_files_group_comes_from_its_kits_game() {
        let status = " M tags/a.shader\n M tags/b.model\n M tags/c.shader_screen\n";
        let groups_of = |game| {
            parse_local_status(status, &bundled_group_hierarchy(Some(game)))
                .into_iter()
                .map(|file| (file.path, format_group_tag(file.group_tag)))
                .collect::<Vec<_>>()
        };
        let owned = |pairs: &[(&str, &str)]| {
            pairs
                .iter()
                .map(|(path, group)| ((*path).to_owned(), (*group).to_owned()))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            groups_of(GameId::HaloCe),
            owned(&[("tags/a.shader", "shdr"), ("tags/b.model", "mode")])
        );
        assert_eq!(
            groups_of(GameId::Halo2),
            owned(&[("tags/a.shader", "shad"), ("tags/b.model", "hlmt")])
        );
        assert_eq!(
            groups_of(GameId::HaloReach),
            owned(&[
                ("tags/a.shader", "rmsh"),
                ("tags/b.model", "hlmt"),
                ("tags/c.shader_screen", "rmss"),
            ])
        );
    }

    #[test]
    fn parses_commit_name_status() {
        let files = parse_name_status(
            "M\ttags/a.weapon\nR100\told.weapon\tnew.weapon\nD\tREADME.md\n",
            &bundled_group_hierarchy(Some(GameId::HaloReach)),
        );
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].status, "M");
        assert_eq!(files[1].path, "new.weapon");
    }

    #[test]
    fn a_move_to_or_from_another_kind_of_file_is_a_removal_or_an_addition() {
        let groups = bundled_group_hierarchy(Some(GameId::HaloReach));
        let files = parse_name_status(
            "R100	tags/rifle.weapon	tags/rifle.weapon.bak
R095	tags/notes.txt	tags/pistol.weapon
             R090	tags/a.shader	tags/a.shader_screen
",
            &groups,
        );
        let summary: Vec<_> = files
            .iter()
            .map(|file| (file.status.as_str(), file.path.as_str(), file.from.as_deref()))
            .collect();
        assert_eq!(
            summary,
            [
                ("D", "tags/rifle.weapon", None),
                ("A", "tags/pistol.weapon", None),
                ("R", "tags/a.shader_screen", Some("tags/a.shader")),
            ]
        );
        assert_eq!(files[0].group_tag, u32::from_be_bytes(*b"weap"));
    }

    #[test]
    fn a_move_across_the_tags_folder_edge_is_a_removal_or_an_addition() {
        let groups = bundled_group_hierarchy(Some(GameId::HaloReach));
        let mut files = parse_name_status(
            "R100	tags/rifle.weapon	backup/rifle.weapon
R100	backup/pistol.weapon	tags/pistol.weapon
             R100	other/a.weapon	other/b.weapon
R100	tags/c.weapon	tags/d.weapon
",
            &groups,
        );
        retain_source_tags(&mut files, "tags/", &groups);
        let summary: Vec<_> = files
            .iter()
            .map(|file| (file.status.as_str(), file.path.as_str(), file.from.as_deref()))
            .collect();
        assert_eq!(
            summary,
            [
                ("D", "tags/rifle.weapon", None),
                ("A", "tags/pistol.weapon", None),
                ("R", "tags/d.weapon", Some("tags/c.weapon")),
            ]
        );
    }

    #[test]
    fn git_paths_become_native_worktree_paths_without_changing_git_strings() {
        let repo = Path::new("repo-root");
        let path = git_worktree_path(repo, "tags/objects/rifle.weapon");
        assert_eq!(path, repo.join("tags").join("objects").join("rifle.weapon"));
        #[cfg(windows)]
        assert_eq!(
            native_git_display_path("tags/objects/rifle.weapon"),
            r"tags\objects\rifle.weapon"
        );
        #[cfg(not(windows))]
        assert_eq!(
            native_git_display_path("tags/objects/rifle.weapon"),
            "tags/objects/rifle.weapon"
        );
    }

    #[test]
    fn git_repository_root_uses_native_separators_for_shell_handoffs() {
        let root = PathBuf::from(native_git_display_path("C:/Program Files/H2CE"));
        #[cfg(windows)]
        assert_eq!(root.to_string_lossy(), r"C:\Program Files\H2CE");
        #[cfg(not(windows))]
        assert_eq!(root.to_string_lossy(), "C:/Program Files/H2CE");
    }

    #[test]
    fn local_changes_sort_by_full_path_not_status() {
        let mut files = parse_local_status(
            "?? tags/z.weapon\n M tags/b.weapon\n?? tags/a.weapon\n D tags/c.weapon\n",
            &bundled_group_hierarchy(Some(GameId::HaloReach)),
        );
        sort_files_by_full_path(&mut files);
        assert_eq!(
            files
                .iter()
                .map(|file| file.path.as_str())
                .collect::<Vec<_>>(),
            [
                "tags/a.weapon",
                "tags/b.weapon",
                "tags/c.weapon",
                "tags/z.weapon"
            ]
        );
    }

    #[test]
    fn refresh_restores_only_revisions_still_in_the_same_repository() {
        let repo = Path::new("repo");
        let commit = GitReviewCommit {
            hash: "abc123".to_owned(),
            short_hash: "abc123".to_owned(),
            author: String::new(),
            date: String::new(),
            subject: String::new(),
        };
        assert!(can_restore_review_selection(
            Some(repo),
            &GitReviewSelection::Local,
            repo,
            &[],
        ));
        assert!(can_restore_review_selection(
            Some(repo),
            &GitReviewSelection::Commit(commit.hash.clone()),
            repo,
            &[commit],
        ));
        assert!(!can_restore_review_selection(
            Some(repo),
            &GitReviewSelection::Commit("missing".to_owned()),
            repo,
            &[],
        ));
        assert!(!can_restore_review_selection(
            Some(Path::new("other")),
            &GitReviewSelection::Local,
            repo,
            &[],
        ));
    }

    /// A view replaced by a new source starts with nothing running; two jobs
    /// started one after the other, in any view, never share a number, so an
    /// old source's job cannot pass for the new one's.
    #[test]
    fn git_review_jobs_are_numbered_across_views() {
        let fixture = LooseKit::new("git-review-numbers", "halo3_mcc");
        fixture.write_mcc("vehicles\\warthog", "model", |_| {});
        let mut app = app();
        fixture.install(&mut app);
        let id = app.model.kits[0].id;
        app.run_git_review_job(0, GitReviewJob::Refresh, &ctx());
        let first = app.views[id].git_review.request;
        // A new source replaces the view, and its count with it.
        app.views[id].git_review = Default::default();
        app.run_git_review_job(0, GitReviewJob::Refresh, &ctx());
        let second = app.views[id].git_review.request;
        assert_ne!(first, second);
        // The first job's result is not taken for the second's.
        assert!(!app.handle_git_review_updated(id, first, Err("old source".to_owned())));
        assert_eq!(app.views[id].git_review.error, None);
    }

    #[test]
    fn a_path_climbing_out_of_the_kit_is_not_inside_it() {
        let root = Path::new("kit").join("tags");
        assert!(path_stays_inside(&root, &root.join("objects").join("a.weapon")));
        assert!(!path_stays_inside(&root, &root.join("..").join("other").join("a.weapon")));
        assert!(!path_stays_inside(&root, &Path::new("elsewhere").join("a.weapon")));
    }

    /// Jobs finish in any order. A slow comparison for a file the user has
    /// already clicked past must not land over the newer one.
    #[test]
    fn an_older_git_review_result_is_dropped() {
        let mut app = Baboon::for_test();
        let kit = app.model.kits[0].id;
        app.views[app.model.kits[0].id].git_review.request = 2;
        app.views[app.model.kits[0].id].git_review.loading = true;
        let view = |path: &str| GitReviewView {
            selected_path: Some(path.to_owned()),
            ..Default::default()
        };

        app.handle_git_review_updated(kit, 1, Ok(view("first.weapon")));
        let state = &app.views[app.model.kits[0].id].git_review;
        assert_eq!(state.selected_path, None, "stale: not applied");
        assert!(state.loading, "the newer job is still running");

        app.handle_git_review_updated(kit, 2, Ok(view("second.weapon")));
        let state = &app.views[app.model.kits[0].id].git_review;
        assert_eq!(state.selected_path.as_deref(), Some("second.weapon"));
        assert!(!state.loading);
    }

    /// Opening a reviewed file finds the entry the kit's own scan made, by
    /// key, rather than adding a second one for the same file.
    #[test]
    fn opening_a_reviewed_file_finds_the_scanned_entry() {
        let root = crate::core::test_kits::unique_temp_dir("git-open");
        let tags = root.join("tags");
        let path = tags.join("objects").join("rifle.weapon");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut bytes = vec![0u8; 64];
        bytes[36..40].copy_from_slice(b"weap");
        fs::write(&path, &bytes).unwrap();
        let entry = TagEntry {
            key: file_entry_key(&path),
            display_path: "objects/rifle.weapon".to_owned(),
            group_tag: u32::from_be_bytes(*b"weap"),
            group_name: Some("weapon".to_owned()),
            location: TagEntryLocation::LooseFile(path.clone()),
        };
        let entries = vec![entry.clone()];

        let mut app = Baboon::for_test();
        app.model.kits[0].source = Some(LoadedSourceData {
            label: "test".to_owned(),
            source: TagSource::LooseFolder {
                root: tags,
                game: None,
                definitions_root: PathBuf::new(),
            },
            names: Default::default(),
            game: None,
            tree: crate::core::source::build_tree(&entries),
            group_tree: crate::core::source::build_tree(&entries),
            entries: entries.into(),
            all_entries: Vec::new(),
            reverse_dependencies: None,
            initial_tag: None,
            key_hints: Default::default(),
            complete_scan: false,
            chosen_kit_layout: None,
        });
        app.views[app.model.kits[0].id].git_review.repo_root = Some(root.clone());
        app.views[app.model.kits[0].id].git_review.tags_prefix = "tags/".to_owned();
        let generation = app.model.kits[0].generation;

        app.open_git_review_file(0, "tags/objects/rifle.weapon", &egui::Context::default());
        let _ = fs::remove_dir_all(&root);

        assert_eq!(app.model.kits[0].selected_key, Some(entry.key));
        assert_eq!(app.model.kits[0].generation, generation, "no entry was added");
        assert_eq!(app.model.kits[0].source.as_ref().unwrap().entries.len(), 1);
    }

    #[test]
    fn a_tag_git_spells_in_other_letter_case_opens_on_the_kits_own_entry() {
        use crate::app::loose_fixture::{LooseKit, app as test_app};
        let kit = LooseKit::new("git-review-case", "halo3_mcc");
        kit.write_mcc("objects\\rifle", "weapon", |_| {});
        if !kit.root.join("OBJECTS").join("RIFLE.weapon").is_file() {
            eprintln!("skipping: the temp folder's disk is case-sensitive");
            return;
        }
        let mut app = test_app();
        kit.install(&mut app);
        let root = kit.root.parent().expect("the kit folder").to_path_buf();
        app.views[app.model.kits[0].id].git_review.repo_root = Some(root);
        app.views[app.model.kits[0].id].git_review.tags_prefix = "tags/".to_owned();

        app.open_git_review_file(0, "tags/OBJECTS/RIFLE.weapon", &egui::Context::default());

        let selected = app.model.kits[0].selected_key.clone().expect("the tag opened");
        assert!(
            app.model.kits[0].entry_for_key(&selected).is_some(),
            "the opened key {selected} must name an entry the kit has"
        );
        assert_eq!(app.model.kits[0].source.as_ref().unwrap().entries.len(), 1, "no second entry");
    }

    #[test]
    fn the_scratch_index_files_are_removed_when_their_guard_drops() {
        let base = crate::core::test_kits::unique_temp_path("scratch-guard").with_extension("index");
        let guard = ScratchIndexFiles { index: base.clone(), list: base.with_extension("paths") };
        fs::write(&guard.index, b"index").unwrap();
        fs::write(&guard.list, b"paths").unwrap();
        drop(guard);
        assert!(!base.exists());
        assert!(!base.with_extension("paths").exists());
        assert_eq!(SCRATCH_NO_SPLIT_INDEX, ["-c", "core.splitIndex=false"]);
    }

    #[test]
    fn only_paths_under_the_tags_folder_belong_to_the_kit() {
        let prefix = "monaco/tags/";
        assert_eq!(path_in_tags_folder("monaco/tags/a/b.weapon", prefix), Some("a/b.weapon"));
        assert_eq!(path_in_tags_folder("Monaco/TAGS/a.weapon", prefix), Some("a.weapon"), "case is ignored");
        assert_eq!(path_in_tags_folder("other/tags/a.weapon", prefix), None);
        assert_eq!(path_in_tags_folder("monaco/tags_old/a.weapon", prefix), None);
        assert_eq!(path_in_tags_folder("monaco", prefix), None);
        // The tags folder is the repository's top: everything is the kit's.
        assert_eq!(path_in_tags_folder("a/b.weapon", ""), Some("a/b.weapon"));

        let root = Path::new("kit-tags");
        assert_eq!(
            kit_file_path(root, prefix, "monaco/tags/objects/rifle.weapon"),
            Some(root.join("objects").join("rifle.weapon"))
        );
    }

    #[test]
    fn gits_setup_errors_are_explained() {
        let dubious = "fatal: detected dubious ownership in repository at 'D:/Kits/chelan/monaco'\n\
                       To add an exception for this directory, call:\n\n\
                       \tgit config --global --add safe.directory D:/Kits/chelan/monaco";
        let explained = explain_git_error(dubious);
        assert!(explained.contains("another user account"), "{explained}");
        assert!(
            explained.contains("git config --global --add safe.directory \"D:/Kits/chelan/monaco\""),
            "{explained}"
        );
        let missing = "fatal: not a git repository (or any of the parent directories): .git";
        assert!(explain_git_error(missing).contains("No Git repository was found"));
        assert_eq!(explain_git_error("fatal: something else"), "fatal: something else");

        // GitHub Desktop's own copy of Git doesn't give other programs a
        // `git` command, so Git Review can't start it.
        let not_found = std::io::Error::from(std::io::ErrorKind::NotFound);
        let explained = explain_git_launch_error(&not_found);
        assert!(explained.contains("GitHub Desktop") && explained.contains("git-scm.com"), "{explained}");
    }

    /// Commit everything under `repo` so far, so the log has a commit.
    fn commit_all(repo: &Path) {
        test_git_commit(repo, "kit");
    }

    fn review_kit_at(source_root: PathBuf) -> GitReviewKit {
        GitReviewKit {
            source_root,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            game: GameId::from_id("halo3_mcc"),
            names: TagNameIndex::default(),
        }
    }

    /// The fixture's root without Windows' `\\?\` prefix, as a kit picked
    /// in the app is spelled.
    fn plain(path: &Path) -> PathBuf {
        PathBuf::from(path.to_string_lossy().trim_start_matches(r"\\?\"))
    }

    /// A repository a few folders above the tags folder, holding other tags
    /// too (one repository for several tag sets): the review finds it and
    /// lists only this kit's tags.
    #[test]
    fn a_repository_above_the_tags_folder_lists_only_the_kits_tags() {
        let fixture = LooseKit::new("git-review-above", "halo3_mcc");
        let warthog = fixture.write_mcc("vehicles\\warthog", "model", |_| {});
        let other_tags = fixture.base.join("other").join("tags").join("vehicles");
        fs::create_dir_all(&other_tags).unwrap();
        git(&fixture.base, &["init", "-q"]);
        commit_all(&fixture.base);
        fs::copy(&warthog, other_tags.join("mongoose.model")).unwrap();
        let ghost = fixture.write_mcc("vehicles\\ghost", "model", |_| {});

        let kit = review_kit_at(plain(&fixture.root));
        let mut view = GitReviewView::default();
        view.run(&kit, GitReviewJob::Refresh);
        assert_eq!(view.error, None);
        let paths: Vec<_> = view.local_files.iter().map(|file| file.path.as_str()).collect();
        assert_eq!(paths.len(), 1, "{paths:?}");
        assert!(paths[0].ends_with("/tags/vehicles/ghost.model"), "{paths:?}");
        assert_eq!(
            kit_file_path(&kit.source_root, &view.tags_prefix, paths[0]),
            Some(plain(&ghost))
        );

        // Its working copy reads, against the commit's missing one.
        view.run(&kit, GitReviewJob::SelectFile(paths[0].to_owned()));
        assert_eq!(view.error, None);
        assert!(view.results.is_some());
    }

    /// A tag moved and not yet staged lists as one move, not a removed tag
    /// and a new one, compares against its old version, and leaves the
    /// repository's staging area as it was. Committed, the move shows too.
    #[test]
    fn an_unstaged_move_lists_as_a_move() {
        let fixture = LooseKit::new("git-review-move", "halo3_mcc");
        let warthog = fixture.write_mcc("vehicles\\warthog", "model", |_| {});
        test_git_repo(&fixture.root);
        let hog = warthog.with_file_name("hog.model");
        fs::rename(&warthog, &hog).unwrap();

        let kit = review_kit_at(plain(&fixture.root));
        let mut view = GitReviewView::default();
        view.run(&kit, GitReviewJob::Refresh);
        assert_eq!(view.error, None);
        let [file] = view.local_files.as_slice() else {
            panic!("one moved tag: {:?}", view.local_files);
        };
        assert_eq!(file.status, "R");
        assert!(file.path.ends_with("vehicles/hog.model"), "{file:?}");
        assert!(file.from.as_deref().is_some_and(|from| from.ends_with("vehicles/warthog.model")), "{file:?}");
        let staged = std::process::Command::new("git")
            .arg("-C")
            .arg(&fixture.root)
            .args(["diff", "--cached", "--name-only"])
            .output()
            .unwrap();
        assert!(staged.stdout.is_empty(), "nothing was staged");

        // Unchanged but for its path: that is its one change, as tag paths.
        let path = file.path.clone();
        view.run(&kit, GitReviewJob::SelectFile(path));
        assert_eq!(view.error, None);
        let tree = &view.results.as_ref().expect("a comparison").tree;
        assert_eq!(tree.changes, 1, "{tree:#?}");
        let [crate::app::compare::DiffNode::Field(field)] = tree.nodes.as_slice() else {
            panic!("only the path: {tree:#?}");
        };
        assert_eq!(field.label, "tag path");
        let text = |value: &Option<crate::app::compare::DiffValue>| value.as_ref().map(|value| value.text());
        assert_eq!(text(&field.before).as_deref(), Some("vehicles\\warthog.model"));
        assert_eq!(text(&field.after).as_deref(), Some("vehicles\\hog.model"));

        commit_all(&fixture.root);
        view.run(&kit, GitReviewJob::Refresh);
        let hash = view.commits[0].hash.clone();
        view.run(&kit, GitReviewJob::SelectRevision(GitReviewSelection::Commit(hash)));
        assert_eq!(view.error, None);
        let statuses: Vec<_> = view.files.iter().map(|file| file.status.as_str()).collect();
        assert_eq!(statuses, ["R"], "{:?}", view.files);
    }

    /// A staged move from a tag to another kind of file is that tag
    /// removed, not a move and not nothing.
    #[test]
    fn a_staged_move_from_a_tag_to_another_kind_of_file_lists_the_tag_removed() {
        let fixture = LooseKit::new("git-review-move-to-non-tag", "halo3_mcc");
        fixture.write_mcc("vehicles\\warthog", "model", |_| {});
        test_git_repo(&fixture.root);
        git(&fixture.root, &["mv", "vehicles/warthog.model", "vehicles/warthog.model.bak"]);

        let kit = review_kit_at(plain(&fixture.root));
        let mut view = GitReviewView::default();
        view.run(&kit, GitReviewJob::Refresh);
        assert_eq!(view.error, None);
        let [file] = view.local_files.as_slice() else {
            panic!("one removed tag: {:?}", view.local_files);
        };
        assert_eq!(file.status, "D", "{file:?}");
        assert!(file.path.ends_with("vehicles/warthog.model"), "{file:?}");
        assert_eq!(file.from, None);
    }

    /// Finding unstaged moves in a repository with `core.splitIndex` on
    /// writes nothing into it: no shared index file is added to `.git`, and
    /// its own index is left as it was.
    #[test]
    fn finding_moves_under_a_split_index_leaves_the_repository_alone() {
        let fixture = LooseKit::new("git-review-split-index", "halo3_mcc");
        let warthog = fixture.write_mcc("vehicles\\warthog", "model", |_| {});
        git(&fixture.root, &["init", "-q"]);
        git(&fixture.root, &["config", "core.splitIndex", "true"]);
        commit_all(&fixture.root);
        fs::rename(&warthog, warthog.with_file_name("hog.model")).unwrap();
        let shared_indexes = || -> std::collections::BTreeSet<String> {
            fs::read_dir(fixture.root.join(".git"))
                .unwrap()
                .filter_map(|entry| entry.ok())
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .filter(|name| name.starts_with("sharedindex."))
                .collect()
        };
        let index_before = fs::read(fixture.root.join(".git").join("index")).unwrap();
        let shared_before = shared_indexes();
        let file = |status: &str, path: &str| GitReviewFile {
            status: status.to_owned(),
            path: path.to_owned(),
            group_tag: u32::from_be_bytes(*b"hlmt"),
            from: None,
        };
        let files = [file("D", "vehicles/warthog.model"), file("?", "vehicles/hog.model")];

        let moves = local_moves(&fixture.root, &files);

        assert_eq!(moves, [("vehicles/warthog.model".to_owned(), "vehicles/hog.model".to_owned())]);
        assert_eq!(shared_indexes(), shared_before, "no shared index written into the repository");
        assert_eq!(fs::read(fixture.root.join(".git").join("index")).unwrap(), index_before, "its index untouched");
    }

    /// A move whose new file was staged and then edited (`AM`) is still a move.
    #[test]
    fn a_move_whose_new_file_was_staged_then_edited_lists_as_a_move() {
        let fixture = LooseKit::new("git-review-move-am", "halo3_mcc");
        let warthog = fixture.write_mcc("vehicles\\warthog", "model", |_| {});
        test_git_repo(&fixture.root);
        let hog = warthog.with_file_name("hog.model");
        fs::rename(&warthog, &hog).unwrap();
        git(&fixture.root, &["add", "--", "vehicles/hog.model"]);
        // Edited after staging: one byte past the header, still mostly the same file.
        let mut bytes = fs::read(&hog).unwrap();
        bytes.push(0);
        fs::write(&hog, bytes).unwrap();

        let kit = review_kit_at(plain(&fixture.root));
        let mut view = GitReviewView::default();
        view.run(&kit, GitReviewJob::Refresh);
        assert_eq!(view.error, None);
        let [file] = view.local_files.as_slice() else {
            panic!("one moved tag: {:?}", view.local_files);
        };
        assert_eq!(file.status, "R", "{file:?}");
        assert!(file.from.as_deref().is_some_and(|from| from.ends_with("vehicles/warthog.model")), "{file:?}");
    }

    /// A kit with folders named outside plain ASCII still lists its
    /// changes: Git would otherwise quote and escape those paths.
    #[test]
    fn a_kit_under_a_non_ascii_folder_lists_its_changes() {
        let fixture = LooseKit::new("git-review-hálo", "halo3_mcc");
        fixture.write_mcc("vehicles\\warthog", "model", |_| {});
        git(&fixture.base, &["init", "-q"]);
        commit_all(&fixture.base);
        let ghost = fixture.write_mcc("véhicules\\ghost", "model", |_| {});

        let kit = review_kit_at(plain(&fixture.root));
        let mut view = GitReviewView::default();
        view.run(&kit, GitReviewJob::Refresh);
        assert_eq!(view.error, None);
        let paths: Vec<_> = view.local_files.iter().map(|file| file.path.as_str()).collect();
        assert_eq!(paths.len(), 1, "{paths:?}");
        assert!(paths[0].ends_with("/tags/véhicules/ghost.model"), "{paths:?}");
        assert_eq!(
            kit_file_path(&kit.source_root, &view.tags_prefix, paths[0]),
            Some(plain(&ghost))
        );
        view.run(&kit, GitReviewJob::SelectFile(paths[0].to_owned()));
        assert_eq!(view.error, None);
        assert!(view.results.is_some());
    }

    /// A kit's tags folder typed in other letter case than the disk has
    /// still lists its changes. Git prints the repository's top as the disk
    /// spells it, which never matched a differently typed kit folder.
    /// (Linux file systems tell the two spellings apart, so the kit could
    /// not be typed that way there.)
    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn a_tags_folder_typed_in_other_case_still_lists_its_changes() {
        let fixture = LooseKit::new("git-review-case", "halo3_mcc");
        fixture.write_mcc("vehicles\\warthog", "model", |_| {});
        let kit_folder = fixture.root.parent().unwrap();
        git(kit_folder, &["init", "-q"]);
        commit_all(kit_folder);
        fixture.write_mcc("vehicles\\ghost", "model", |_| {});

        let folder_name = kit_folder.file_name().unwrap().to_string_lossy().to_uppercase();
        let typed = plain(&fixture.base).join(folder_name).join("TAGS");
        let kit = review_kit_at(typed.clone());
        let mut view = GitReviewView::default();
        view.run(&kit, GitReviewJob::Refresh);
        assert_eq!(view.error, None);
        let paths: Vec<_> = view.local_files.iter().map(|file| file.path.as_str()).collect();
        assert_eq!(paths, ["tags/vehicles/ghost.model"]);
        assert_eq!(
            kit_file_path(&kit.source_root, &view.tags_prefix, paths[0]),
            Some(typed.join("vehicles").join("ghost.model")),
            "spelled as the kit is, so it opens the kit's own entry"
        );
    }
}
