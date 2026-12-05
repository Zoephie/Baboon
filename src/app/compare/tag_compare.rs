//! Source selection and results for comparing a tag with another tag.

use super::*;
use std::path::{Path, PathBuf};
use crate::app::compare::git_review::{git_output, git_succeeds};

/// `text`, cut from the start with an ellipsis until `measure` says it fits.
pub(in crate::app) fn truncate_start(text: &str, max_width: f32, measure: impl Fn(&str) -> f32) -> String {
    if measure(text) <= max_width {
        return text.to_owned();
    }
    // Candidates are slices of `text` at character boundaries, written into
    // one reused buffer rather than a new string per probe.
    let starts: Vec<usize> = text.char_indices().map(|(at, _)| at).collect();
    let suffix = |count: usize| &text[if count == 0 { text.len() } else { starts[starts.len() - count] }..];
    let mut probe = String::with_capacity(text.len() + '…'.len_utf8());
    let mut low = 0;
    let mut high = starts.len();
    while low < high {
        let mid = (low + high).div_ceil(2);
        probe.clear();
        probe.push('…');
        probe.push_str(suffix(mid));
        if measure(&probe) <= max_width {
            low = mid;
        } else {
            high = mid - 1;
        }
    }
    format!("…{}", suffix(low))
}

/// Paint a path with a muted parent and a full-opacity name, preserving the name when space is tight.
pub(in crate::app) fn paint_path_label(ui: &Ui, display_path: &str, text_rect: egui::Rect) -> bool {
    let (prefix, name) = display_path
        .rfind(['/', '\\'])
        .map_or(("", display_path), |split| display_path.split_at(split + 1));
    let font = TextStyle::Body.resolve(ui.style());
    let text_pos = egui::pos2(text_rect.left(), text_rect.center().y);
    let available = text_rect.width().max(0.0);
    let name_width = ui
        .painter()
        .layout_no_wrap(name.to_owned(), font.clone(), text_dark())
        .size()
        .x;
    let (shown_prefix, shown_name) = if name_width >= available {
        (
            String::new(),
            truncate_path_start_to_width(ui, name, &font, text_dark(), available),
        )
    } else {
        (
            truncate_path_start_to_width(
                ui,
                prefix,
                &font,
                text_dark().gamma_multiply(0.5),
                available - name_width,
            ),
            name.to_owned(),
        )
    };
    let truncated = shown_prefix != prefix || shown_name != name;
    let prefix_width = ui
        .painter()
        .layout_no_wrap(
            shown_prefix.clone(),
            font.clone(),
            text_dark().gamma_multiply(0.5),
        )
        .size()
        .x;
    let painter = ui.painter().with_clip_rect(text_rect);
    painter.text(
        text_pos,
        Align2::LEFT_CENTER,
        shown_prefix,
        font.clone(),
        text_dark().gamma_multiply(0.5),
    );
    painter.text(
        text_pos + egui::vec2(prefix_width, 0.0),
        Align2::LEFT_CENTER,
        shown_name,
        font,
        text_dark(),
    );
    truncated
}

fn truncate_path_start_to_width(
    ui: &Ui,
    text: &str,
    font: &FontId,
    color: Color32,
    max_width: f32,
) -> String {
    truncate_start(text, max_width, |candidate| {
        ui.painter()
            .layout_no_wrap(candidate.to_owned(), font.clone(), color)
            .size()
            .x
    })
}

/// `text`, cut from the end with an ellipsis until `measure` says it fits.
pub(in crate::app) fn truncate_end(text: &str, max_width: f32, measure: impl Fn(&str) -> f32) -> String {
    if measure(text) <= max_width {
        return text.to_owned();
    }
    // As in `truncate_start`: boundary slices into one reused buffer.
    let starts: Vec<usize> = text.char_indices().map(|(at, _)| at).collect();
    let prefix = |count: usize| &text[..starts.get(count).copied().unwrap_or(text.len())];
    let mut probe = String::with_capacity(text.len() + '…'.len_utf8());
    let mut low = 0;
    let mut high = starts.len();
    while low < high {
        let mid = (low + high).div_ceil(2);
        probe.clear();
        probe.push_str(prefix(mid));
        probe.push('…');
        if measure(&probe) <= max_width {
            low = mid;
        } else {
            high = mid - 1;
        }
    }
    format!("{}…", prefix(low))
}

fn commit_text(commit: &GitHistoryCommit) -> String {
    format!(
        "{} · {} · {} · {}",
        commit.short_hash, commit.date, commit.author, commit.subject
    )
}

fn path_text(ui: &Ui, path: &str, width: f32, font: &egui::FontId) -> String {
    truncate_start(path, width, |text| {
        ui.painter()
            .layout_no_wrap(text.to_owned(), font.clone(), text_dark())
            .size()
            .x
    })
}

fn path_label(ui: &mut Ui, full: &str, width: f32) {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let short = path_text(ui, full, width - 4.0, &font);
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(width, BUTTON_HEIGHT), egui::Sense::hover());
    ui.painter().text(
        egui::pos2(rect.left(), rect.center().y),
        egui::Align2::LEFT_CENTER,
        short,
        font,
        text_dark(),
    );
    response.on_hover_text(full);
}

pub(in crate::app) struct ComparisonKit {
    name: String,
    tags: PathBuf,
}

/// What [`comparison_kits`] depends on: the kits' validation, the profiles
/// listed, the game and the current kit's tags root. Hashed by reference.
fn comparison_kits_key(
    model: &Model,
    validation: &EditingKitValidationCache,
    game: GameId,
    current_root: &Path,
) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    validation.generation().hash(&mut hasher);
    game.as_str().hash(&mut hasher);
    current_root.hash(&mut hasher);
    for profile in &model.prefs.custom_editing_kit_profiles {
        (&profile.id, &profile.name, &profile.game).hash(&mut hasher);
    }
    hasher.finish()
}

struct OpenTagGroup {
    kit: KitId,
    name: String,
    location: String,
    tags: Vec<(String, String)>,
}

fn matching_tag_path(current_key: &str, current_root: &Path, other_root: &Path) -> Option<PathBuf> {
    let current = file_key_path(current_key)?;
    let relative = current.strip_prefix(current_root).ok()?;
    Some(other_root.join(relative))
}

fn git_relative_tag_path(kit_root: &Path, tag_path: &Path) -> Result<String, String> {
    let root_output = background_command("git")
        .arg("-C")
        .arg(kit_root)
        .args(["rev-parse", "--show-toplevel"])
        .output()
        .map_err(|error| crate::app::compare::git_review::explain_git_launch_error(&error))?;
    if !root_output.status.success() {
        return Err(crate::app::compare::git_review::explain_git_error(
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

fn git_tag_bytes(kit_root: &Path, tag_path: &Path, revision: &str) -> Result<Vec<u8>, String> {
    git_object_bytes(kit_root, &git_relative_tag_path(kit_root, tag_path)?, revision)
}

/// The bytes of `relative` (a path from the repository's top) at `revision`.
fn git_object_bytes(kit_root: &Path, relative: &str, revision: &str) -> Result<Vec<u8>, String> {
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

fn git_commit_parent(kit_root: &Path, revision: &str) -> Result<Option<String>, String> {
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
fn git_tag_bytes_if_present(
    kit_root: &Path,
    tag_path: &Path,
    revision: &str,
) -> Result<Option<Vec<u8>>, String> {
    git_object_bytes_if_present(kit_root, &git_relative_tag_path(kit_root, tag_path)?, revision)
}

/// [`git_object_bytes`], or `None` where `revision` has no such file.
fn git_object_bytes_if_present(kit_root: &Path, relative: &str, revision: &str) -> Result<Option<Vec<u8>>, String> {
    let object = format!("{revision}:{relative}");
    if !git_succeeds(kit_root, &["cat-file", "-e", &object])? {
        return Ok(None);
    }
    git_object_bytes(kit_root, relative, revision).map(Some)
}

const GIT_HISTORY_PAGE: usize = 10;

fn git_tag_history(
    kit_root: &Path,
    tag_path: &Path,
    skip: usize,
) -> Result<(Vec<GitHistoryCommit>, bool), String> {
    let relative = git_relative_tag_path(kit_root, tag_path)?;
    let output = git_output(
        kit_root,
        &[
            "log",
            &format!("--max-count={}", GIT_HISTORY_PAGE + 1),
            &format!("--skip={skip}"),
            "--format=%H%x09%h%x09%cs%x09%an%x09%s",
            "HEAD",
            "--",
            &format!(":(top,literal){relative}"),
        ],
    )
    .map_err(|error| format!("Could not load Git history: {error}"))?;
    let mut commits: Vec<GitHistoryCommit> = String::from_utf8_lossy(&output)
        .lines()
        .filter_map(|line| {
            let mut fields = line.splitn(5, '\t');
            Some(GitHistoryCommit {
                hash: fields.next()?.to_owned(),
                short_hash: fields.next()?.to_owned(),
                date: fields.next()?.to_owned(),
                author: fields.next()?.to_owned(),
                subject: fields.next()?.to_owned(),
            })
        })
        .collect();
    let has_more = commits.len() > GIT_HISTORY_PAGE;
    commits.truncate(GIT_HISTORY_PAGE);
    Ok((commits, has_more))
}

/// The diff between a commit's copy of a tag and its parent's. Either side
/// may be missing: the commit added or removed the tag. Runs on a worker.
fn git_revision_comparison(
    tags_root: &Path,
    path: &Path,
    revision: &str,
    game: Option<GameId>,
    definitions_root: Option<&Path>,
    group: u32,
    names: &TagNameIndex,
) -> Result<TagDiffResults, String> {
    // Resolved once for both sides: each resolve runs Git and canonicalizes.
    let relative = git_relative_tag_path(tags_root, path)?;
    let load_tag = |revision: &str| -> Result<Option<TagFile>, String> {
        git_object_bytes_if_present(tags_root, &relative, revision)?
            .map(|bytes| {
                let tag = crate::core::source::read_tag_from_bytes(&bytes, game, definitions_root, group)
                    .map_err(|error| {
                        format!("Could not load tag from commit {revision}: {error}")
                    })?;
                if tag.group().tag != group {
                    return Err(format!(
                        "The tag in commit {revision} has a different tag type."
                    ));
                }
                Ok(tag)
            })
            .transpose()
    };
    let parent = git_commit_parent(tags_root, revision)?;
    let before = parent.as_deref().map(&load_tag).transpose()?.flatten();
    let after = load_tag(revision)?;
    Ok(comparison_results_with_missing(
        before.as_ref(),
        after.as_ref(),
        names,
    ))
}

/// What a Compare window Git job read, for the UI thread to apply.
pub(in crate::app) enum TagCompareGitUpdate {
    /// A page of the tag's history; `append` for "Load older commits".
    History {
        append: bool,
        result: Result<(Vec<GitHistoryCommit>, bool), String>,
    },
    /// The tag as committed at HEAD, to diff against the open document —
    /// which stays on the UI thread, so the diff is done there.
    Head(Result<Box<TagFile>, String>),
    /// A commit against its parent, diffed already.
    Revision(Result<TagDiffResults, String>),
}

/// Which of a Compare window's two Git reads a job is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TagCompareGitSlot {
    /// A page of the tag's history.
    History,
    /// A comparison: HEAD, or a commit against its parent.
    Compare,
}

/// Run a Compare window Git read on a worker. A new job supersedes the one
/// before it in its slot, whose result is then dropped when it lands; a
/// history page and a comparison do not supersede each other.
fn run_tag_compare_git(
    cx: &Ctx,
    state: &mut TagDiffState,
    slot: TagCompareGitSlot,
    job: impl FnOnce() -> TagCompareGitUpdate + Send + 'static,
) {
    // Numbered across windows, so a window closed and reopened on another
    // tag cannot take the previous one's result.
    static REQUESTS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let request = REQUESTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
    match slot {
        TagCompareGitSlot::History => state.git_history.pending = Some(request),
        TagCompareGitSlot::Compare => state.git_pending = Some(request),
    }
    cx.spawn(
        move || WorkerMessage::TagCompareGit {
            request,
            update: Ok(job()),
        },
        move |error| WorkerMessage::TagCompareGit {
            request,
            update: Err(error),
        },
    );
}

impl Baboon {
    /// Applies `WorkerMessage::TagCompareGit` to the window that asked for it.
    pub(in crate::app) fn handle_tag_compare_git(
        &mut self,
        request: u64,
        update: Result<TagCompareGitUpdate, String>,
    ) -> bool {
        let Some(state) = self.dialogs.get_mut::<TagDiffState>() else {
            return false;
        };
        if state.git_history.pending == Some(request) {
            state.git_history.pending = None;
        } else if state.git_pending == Some(request) {
            state.git_pending = None;
        } else {
            return false;
        }
        let update = match update {
            Ok(update) => update,
            Err(error) => {
                state.error = Some(error);
                return false;
            }
        };
        match update {
            TagCompareGitUpdate::History { append, result } => match result {
                Ok((commits, has_more)) => {
                    if append {
                        state.git_history.commits.extend(commits);
                    } else {
                        state.git_history.commits = commits;
                    }
                    state.git_history.has_more = has_more;
                    state.git_history.error = None;
                }
                Err(error) => state.git_history.error = Some(error),
            },
            TagCompareGitUpdate::Head(result) => {
                // The kit with the open tag: its names are borrowed, not
                // copied out of an `Option` that is `Some` whenever the tag is.
                let current = self
                    .model
                    .kits
                    .iter()
                    .find(|kit| kit.id == state.kit)
                    .and_then(|kit| Some((kit, kit.parsed_tags.get(&state.a_key)?)));
                match (result, current) {
                    (_, None) => {
                        state.error = Some("The tag is no longer open.".to_owned());
                    }
                    (Ok(head), Some((kit, current))) if head.group().tag == current.tag.group().tag => {
                        state.results = Some(comparison_results(&head, &current.tag, &kit.names));
                        state.error = None;
                    }
                    (Ok(_), Some(_)) => {
                        state.error =
                            Some("The tag in Git HEAD has a different tag type.".to_owned());
                    }
                    (Err(error), Some(_)) => state.error = Some(error),
                }
            }
            TagCompareGitUpdate::Revision(result) => match result {
                Ok(results) => {
                    state.results = Some(results);
                    state.error = None;
                }
                Err(error) => state.error = Some(error),
            },
        }
        false
    }
}

fn selected_open_tag<'a>(
    kits: &'a [Kit],
    kit: Option<KitId>,
    key: Option<&str>,
) -> Option<&'a TagFile> {
    let kit = kit?;
    let key = key?;
    kits.iter()
        .find(|candidate| candidate.id == kit)?
        .parsed_tags
        .get(key)
        .map(|document| &document.tag)
}

/// Compare `before` with `after`. `names` are the kit's tag types, which
/// name references by their extension.
fn comparison_results(before: &TagFile, after: &TagFile, names: &TagNameIndex) -> TagDiffResults {
    TagDiffResults::new(DiffTree::between(before, after, names))
}

/// Compare two versions of a tag, either of which may be missing: a tag
/// added or removed is listed whole, on its side.
pub(in crate::app) fn comparison_results_with_missing(
    before: Option<&TagFile>,
    after: Option<&TagFile>,
    names: &TagNameIndex,
) -> TagDiffResults {
    TagDiffResults::new(comparison_tree_with_missing(before, after, names))
}

pub(in crate::app) fn comparison_tree_with_missing(
    before: Option<&TagFile>,
    after: Option<&TagFile>,
    names: &TagNameIndex,
) -> DiffTree {
    match (before, after) {
        (Some(before), Some(after)) => DiffTree::between(before, after, names),
        (Some(tag), None) => DiffTree::one_sided(tag, DiffSide::Before, names),
        (None, Some(tag)) => DiffTree::one_sided(tag, DiffSide::After, names),
        (None, None) => DiffTree::default(),
    }
}

/// The editing kits of `game` other than the one at `current_root` that a tag
/// can be compared against: custom profiles first, then the built-in kits.
fn comparison_kits(
    model: &Model,
    validation: &EditingKitValidationCache,
    game: GameId,
    current_root: &Path,
) -> Vec<ComparisonKit> {
    let mut kits = Vec::new();
    for profile in &model.prefs.custom_editing_kit_profiles {
        if profile.game != game.as_str() {
            continue;
        }
        if let Ok(layout) = validation.custom(&profile.id)
            && !same_recent_path(&layout.tags, current_root)
                && !kits
                    .iter()
                    .any(|kit: &ComparisonKit| same_recent_path(&kit.tags, &layout.tags))
            {
                kits.push(ComparisonKit {
                    name: profile.name.clone(),
                    tags: layout.tags,
                });
            }
    }
    for shortcut in EDITING_KIT_SHORTCUTS {
        if shortcut.game != game {
            continue;
        }
        if let Some(layout) = validation.builtin(shortcut).layout()
            && !same_recent_path(&layout.tags, current_root)
                && !kits
                    .iter()
                    .any(|kit| same_recent_path(&kit.tags, &layout.tags))
            {
                kits.push(ComparisonKit {
                    name: game.display_name().to_owned(),
                    tags: layout.tags.clone(),
                });
            }
    }
    kits
}

/// The Compare Tags window, while one is open.
impl Dialog for TagDiffState {
    fn show(&mut self, cx: &Ctx, app: &AppReads) -> bool {
        let state = &mut *self;
        let ctx = cx.egui;
        // A closed kit closes the comparison: another kit's tag under the same
        // key, or its git history, is not what was being compared.
        let Some(diff_kit) = cx.model.kit_index(state.kit) else {
            return false;
        };
        let current = cx.model.kits[diff_kit].parsed_tags.get(&state.a_key);
        let group = current.map(|doc| doc.tag.group().tag);
        let source = cx.model.kits[diff_kit].source.as_ref();
        let game = source.and_then(|source| source.game);
        let (tags_root, definitions_root) = source
            .and_then(|source| match &source.source {
                TagSource::LooseFolder {
                    root,
                    definitions_root,
                    ..
                } => Some((root.as_path(), Some(definitions_root.as_path()))),
                _ => None,
            })
            .unwrap_or((Path::new(""), None));
        let git_tracked = cx.model.kits[diff_kit]
            .profile
            .as_ref()
            .and_then(|identity| {
                cx.model
                    .prefs
                    .custom_editing_kit_profiles
                    .iter()
                    .find(|profile| profile.id == identity.id)
            })
            .is_some_and(|profile| profile.git_tracked);
        let current_path = file_key_path(&state.a_key).map(Path::to_path_buf);
        let git_available =
            git_tracked && current_path.is_some() && !tags_root.as_os_str().is_empty();
        if state.source == TagCompareSource::GitHistory
            && git_available
            && !state.git_history.loaded
        {
            state.git_history.loaded = true;
            if let Some(path) = current_path.clone() {
                let tags_root = tags_root.to_path_buf();
                run_tag_compare_git(cx, state, TagCompareGitSlot::History, move || TagCompareGitUpdate::History {
                    append: false,
                    result: git_tag_history(&tags_root, &path, 0),
                });
            }
        }
        let kits: std::sync::Arc<[ComparisonKit]> = match game.filter(|_| !tags_root.as_os_str().is_empty()) {
            Some(game) => {
                let validation = &app.kit_tools.editing_kit_validation;
                let key = comparison_kits_key(cx.model, validation, game, tags_root);
                match &state.comparison_kits {
                    Some((known, kits)) if *known == key => kits.clone(),
                    _ => {
                        let kits: std::sync::Arc<[ComparisonKit]> =
                            comparison_kits(cx.model, validation, game, tags_root).into();
                        state.comparison_kits = Some((key, kits.clone()));
                        kits
                    }
                }
            }
            None => std::sync::Arc::from(Vec::new()),
        };
        if state
            .comparison_kit_root
            .as_ref()
            .is_some_and(|root| !kits.iter().any(|kit| same_recent_path(root, &kit.tags)))
        {
            state.comparison_kit_root = None;
            state.results = None;
        }
        let current_game = current.map(|doc| blam_tags::game::Game::of(&doc.tag));
        // Only the Open Tag source lists other kits' open tabs. Walking every
        // kit's tabs, labels and locations each frame for the other sources
        // built a list nothing read.
        let open_tags: Vec<OpenTagGroup> = if state.source != TagCompareSource::OpenTag {
            Vec::new()
        } else {
            cx
            .model
            .kits
            .iter()
            .filter_map(|kit| {
                let other_source = kit.source.as_ref()?;
                if game.zip(other_source.game).is_some_and(|(a, b)| a != b) {
                    return None;
                }
                let mut tags: Vec<(String, String)> = kit
                    .open_tabs
                    .iter()
                    .filter_map(|key| {
                        if kit.id == state.kit && *key == state.a_key {
                            return None;
                        }
                        let doc = kit.parsed_tags.get(key)?;
                        if Some(doc.tag.group().tag) != group
                            || Some(blam_tags::game::Game::of(&doc.tag)) != current_game
                        {
                            return None;
                        }
                        let label = kit
                            .entry_for_key(key)
                            .map(|entry| entry.display_path.clone())
                            .unwrap_or_else(|| key_label(key).to_owned());
                        Some((key.clone(), label))
                    })
                    .collect();
                if tags.is_empty() {
                    return None;
                }
                tags.sort_by(|a, b| a.1.cmp(&b.1));
                let name = kit
                    .profile
                    .as_ref()
                    .map(|profile| profile.name.clone())
                    .unwrap_or_else(|| native_display_path(&other_source.label));
                let location = native_display_path(&match &other_source.source {
                    TagSource::LooseFolder { root, .. } => root.display().to_string(),
                    _ => kit
                        .requested_path
                        .as_ref()
                        .map(|path| path.display().to_string())
                        .unwrap_or_else(|| other_source.label.clone()),
                });
                Some(OpenTagGroup {
                    kit: kit.id,
                    name,
                    location,
                    tags,
                })
            })
            .collect()
        };

        let matched = state
            .comparison_kit_root
            .as_ref()
            .and_then(|root| matching_tag_path(&state.a_key, tags_root, root));
        let selected_path = match state.source {
            TagCompareSource::OpenTag => None,
            TagCompareSource::File => state.b_path.clone(),
            TagCompareSource::EditingKit => matched.clone(),
            TagCompareSource::GitHead => None,
            TagCompareSource::GitHistory => None,
        };
        let can_compare = match state.source {
            TagCompareSource::OpenTag => {
                state
                    .b_kit
                    .zip(state.b_key.as_ref())
                    .is_some_and(|(id, key)| {
                        open_tags.iter().any(|group| {
                            group.kit == id && group.tags.iter().any(|(tag, _)| tag == key)
                        })
                    })
            }
            TagCompareSource::File | TagCompareSource::EditingKit => {
                selected_path.as_ref().is_some_and(|path| state.selected_file_exists(path))
            }
            TagCompareSource::GitHead => git_available,
            TagCompareSource::GitHistory => {
                git_available
                    && state.git_history.selected.as_ref().is_some_and(|selected| {
                        state
                            .git_history
                            .commits
                            .iter()
                            .any(|commit| &commit.hash == selected)
                    })
            }
        } && current.is_some();
        let comparison_label = match state.source {
            TagCompareSource::OpenTag => "Open tag".to_owned(),
            TagCompareSource::File => "Selected file".to_owned(),
            TagCompareSource::EditingKit => kits
                .iter()
                .find(|kit| {
                    state
                        .comparison_kit_root
                        .as_ref()
                        .is_some_and(|root| same_recent_path(root, &kit.tags))
                })
                .map(|kit| kit.name.clone())
                .unwrap_or_else(|| "Editing kit".to_owned()),
            TagCompareSource::GitHead => "Git HEAD".to_owned(),
            TagCompareSource::GitHistory => "After".to_owned(),
        };
        let current_label = if state.source == TagCompareSource::GitHistory {
            "Before".to_owned()
        } else if state.source == TagCompareSource::EditingKit {
            cx.model.kits[diff_kit]
                .profile
                .as_ref()
                .map(|profile| profile.name.clone())
                .or_else(|| source.map(|source| native_display_path(&source.label)))
                .unwrap_or_else(|| "This tag".to_owned())
        } else {
            "This tag".to_owned()
        };
        let mut open = true;
        let mut browse = false;
        let mut compare = false;
        let had_results = state.results.is_some();
        let mut older_commits: Option<(usize, PathBuf)> = None;
        let mut selection_changed = false;
        let mut help = false;
        egui::Window::new("Compare Tags")
            .constrain_to(window_work_area(ctx))
            .id(egui::Id::unique("tag_diff_window"))
            .title_bar(false)
            .collapsible(false)
            .default_width(window_width(ctx, 620.0))
            .resizable(true)
            .show(ctx, |ui| {
                help = crate::app::search::draw_icon_window_header_with_help(
                    ui,
                    "Compare Tags",
                    ButtonIcon::Compare,
                    &mut open,
                    ("About Comparing Tags", egui::Id::unique("tag_diff_help")),
                );
                // The tag being compared, on the band the Content Explorer
                // shows its tag on: its path in the kit, or the file's.
                let current = match file_key_path(&state.a_key) {
                    Some(path) => match path.strip_prefix(tags_root) {
                        Ok(relative) if !tags_root.as_os_str().is_empty() => {
                            relative.to_string_lossy().replace('/', "\\")
                        }
                        _ => native_display_path(&path.display().to_string()),
                    },
                    None => key_label(&state.a_key).to_owned(),
                };
                if let Some(group) = group {
                    crate::app::browser::bulk_rename::draw_tag_band(ui, group, game, &current);
                } else {
                    crate::app::browser::bulk_rename::draw_folder_band(ui, &current);
                }
                ui.add_space(10.0);
                let label_width = ui
                    .painter()
                    .layout_no_wrap(
                        "Compare Source:".to_owned(),
                        egui::TextStyle::Body.resolve(ui.style()),
                        text_dark(),
                    )
                    .size()
                    .x;
                let field_width = (ui.available_width() - label_width - 22.0).max(120.0);
                let menu_path_width = (field_width - 24.0).max(40.0);
                egui::Grid::new("tag_compare_source_grid")
                    .num_columns(2)
                    .spacing([14.0, 10.0])
                    .show(ui, |ui| {
                        ui.label(RichText::new("Compare Source:").strong());
                        let source_name = match state.source {
                            TagCompareSource::OpenTag => "Open Tag",
                            TagCompareSource::File => "Browse for Tag",
                            TagCompareSource::EditingKit => "Matching Tag in Another Kit",
                            TagCompareSource::GitHead => "Git HEAD",
                            TagCompareSource::GitHistory => "Git History…",
                        };
                        crate::app::ui_kit::ValueComboBox::from_id_salt("tag_compare_source")
                            .selected_text(source_name)
                            .width(field_width)
                            .truncate()
                            .show_ui(ui, |ui| {
                                for (source, label) in [
                                    (TagCompareSource::OpenTag, "Open Tag"),
                                    (TagCompareSource::File, "Browse for Tag"),
                                    (TagCompareSource::EditingKit, "Matching Tag in Another Kit"),
                                    (TagCompareSource::GitHead, "Git HEAD"),
                                    (TagCompareSource::GitHistory, "Git History…"),
                                ] {
                                    let mut text = egui::text::LayoutJob::default();
                                    text.append(
                                        label,
                                        0.0,
                                        egui::TextFormat {
                                            font_id: egui::TextStyle::Body.resolve(ui.style()),
                                            color: text_dark(),
                                            ..Default::default()
                                        },
                                    );
                                    if source == TagCompareSource::EditingKit {
                                        text.append(
                                            "\nSame path and tag in another editing kit",
                                            0.0,
                                            egui::TextFormat {
                                                font_id: egui::TextStyle::Small.resolve(ui.style()),
                                                color: subtle_dark(),
                                                ..Default::default()
                                            },
                                        );
                                    } else if source == TagCompareSource::GitHead {
                                        text.append(
                                            "\nSame tag in the current Git commit",
                                            0.0,
                                            egui::TextFormat {
                                                font_id: egui::TextStyle::Small.resolve(ui.style()),
                                                color: subtle_dark(),
                                                ..Default::default()
                                            },
                                        );
                                    } else if source == TagCompareSource::GitHistory {
                                        text.append(
                                            "\nChanges introduced by a selected commit",
                                            0.0,
                                            egui::TextFormat {
                                                font_id: egui::TextStyle::Small.resolve(ui.style()),
                                                color: subtle_dark(),
                                                ..Default::default()
                                            },
                                        );
                                    }
                                    let changed = if matches!(
                                        source,
                                        TagCompareSource::GitHead | TagCompareSource::GitHistory
                                    ) && !git_available
                                    {
                                        ui.add_enabled_ui(false, |ui| {
                                            ui.selectable_value(&mut state.source, source, text)
                                        })
                                        .inner
                                        .changed()
                                    } else {
                                        ui.selectable_value(&mut state.source, source, text)
                                            .changed()
                                    };
                                    if changed {
                                        state.results = None;
                                        state.error = None;
                                        // A comparison still reading was asked
                                        // for under the old source; landing
                                        // now it would show under the new one.
                                        state.git_pending = None;
                                    }
                                }
                            });
                        ui.end_row();

                        match state.source {
                            TagCompareSource::OpenTag => {
                                ui.label(RichText::new("Open Tag:").strong());
                                let selected =
                                    state.b_kit.zip(state.b_key.as_ref()).and_then(|(id, key)| {
                                        open_tags.iter().find(|group| group.kit == id).and_then(
                                            |group| {
                                                group.tags.iter().find(|(tag, _)| tag == key).map(
                                                    |(_, label)| {
                                                        let prefix = format!("{} — ", group.name);
                                                        let font = egui::TextStyle::Button
                                                            .resolve(ui.style());
                                                        let prefix_width = ui
                                                            .painter()
                                                            .layout_no_wrap(
                                                                prefix.clone(),
                                                                font.clone(),
                                                                text_dark(),
                                                            )
                                                            .size()
                                                            .x;
                                                        let path = path_text(
                                                            ui,
                                                            label,
                                                            (field_width - 40.0 - prefix_width)
                                                                .max(20.0),
                                                            &font,
                                                        );
                                                        format!("{prefix}{path}")
                                                    },
                                                )
                                            },
                                        )
                                    });
                                crate::app::ui_kit::ValueComboBox::from_id_salt("tag_diff_open_tag")
                                    .selected_text(
                                        selected.as_deref().unwrap_or("Select an open tag"),
                                    )
                                    .width(field_width)
                                    .truncate()
                                    .show_ui(ui, |ui| {
                                        for (index, group) in open_tags.iter().enumerate() {
                                            if index > 0 {
                                                ui.separator();
                                            }
                                            ui.label(RichText::new(&group.name).strong())
                                                .on_hover_text(&group.location);
                                            let location = path_text(
                                                ui,
                                                &group.location,
                                                menu_path_width,
                                                &egui::TextStyle::Small.resolve(ui.style()),
                                            );
                                            ui.label(
                                                RichText::new(location)
                                                    .small()
                                                    .color(subtle_dark()),
                                            )
                                            .on_hover_text(&group.location);
                                            for (key, label) in &group.tags {
                                                let selected = state.b_kit == Some(group.kit)
                                                    && state.b_key.as_ref() == Some(key);
                                                let shown = path_text(
                                                    ui,
                                                    label,
                                                    menu_path_width,
                                                    &egui::TextStyle::Body.resolve(ui.style()),
                                                );
                                                if ui
                                                    .selectable_label_with_search(selected, shown, label)
                                                    .on_hover_text(label)
                                                    .clicked()
                                                {
                                                    state.b_kit = Some(group.kit);
                                                    state.b_key = Some(key.clone());
                                                    state.results = None;
                                                    state.error = None;
                                                    selection_changed = true;
                                                }
                                            }
                                        }
                                    });
                                ui.end_row();
                            }
                            TagCompareSource::File => {
                                ui.label(RichText::new("Compare With:").strong());
                                ui.horizontal(|ui| {
                                    let path = state
                                        .b_path
                                        .as_ref()
                                        .map(|path| native_display_path(&path.display().to_string()))
                                        .unwrap_or_else(|| "No tag selected".to_owned());
                                    path_label(ui, &path, (field_width - 90.0).max(80.0));
                                    if ui.button("Browse…").clicked() {
                                        browse = true;
                                    }
                                });
                                ui.end_row();
                            }
                            TagCompareSource::EditingKit => {
                                ui.label(RichText::new("Editing Kit:").strong());
                                let chosen = kits.iter().find(|kit| {
                                    state
                                        .comparison_kit_root
                                        .as_ref()
                                        .is_some_and(|root| same_recent_path(root, &kit.tags))
                                });
                                crate::app::ui_kit::ValueComboBox::from_id_salt("tag_compare_kit")
                                    .selected_text(
                                        chosen
                                            .map(|kit| kit.name.as_str())
                                            .unwrap_or("Select an editing kit"),
                                    )
                                    .width(field_width)
                                    .truncate()
                                    .show_ui(ui, |ui| {
                                        for kit in kits.iter() {
                                            let selected =
                                                state.comparison_kit_root.as_ref().is_some_and(
                                                    |root| same_recent_path(root, &kit.tags),
                                                );
                                            if ui
                                                .selectable_label(selected, &kit.name)
                                                .on_hover_text(native_display_path(
                                                    &kit.tags.display().to_string(),
                                                ))
                                                .clicked()
                                            {
                                                state.comparison_kit_root = Some(kit.tags.clone());
                                                state.results = None;
                                                state.error = None;
                                                selection_changed = true;
                                            }
                                        }
                                    });
                                ui.end_row();
                                ui.label(RichText::new("Compare With:").strong());
                                let path = matched
                                    .as_ref()
                                    .map(|path| native_display_path(&path.display().to_string()))
                                    .unwrap_or_else(|| "Select an editing kit".to_owned());
                                path_label(ui, &path, field_width);
                                ui.end_row();
                            }
                            TagCompareSource::GitHead => {
                                ui.label(RichText::new("Compare With:").strong());
                                let label = current_path
                                    .as_ref()
                                    .map(|path| {
                                        format!("HEAD: {}", native_display_path(&path.display().to_string()))
                                    })
                                    .unwrap_or_else(|| "No loose tag selected".to_owned());
                                path_label(ui, &label, field_width);
                                ui.end_row();
                            }
                            TagCompareSource::GitHistory => {
                                ui.label(RichText::new("Commit:").strong());
                                let selected = state
                                    .git_history
                                    .selected
                                    .as_ref()
                                    .and_then(|hash| {
                                        state
                                            .git_history
                                            .commits
                                            .iter()
                                            .find(|commit| &commit.hash == hash)
                                    })
                                    .map(commit_text)
                                    .unwrap_or_else(|| "Select a commit".to_owned());
                                crate::app::ui_kit::ValueComboBox::from_id_salt("tag_compare_git_history")
                                    .selected_text(selected)
                                    .width(field_width)
                                    .truncate()
                                    .show_ui(ui, |ui| {
                                        for commit in &state.git_history.commits {
                                            let selected = state.git_history.selected.as_deref()
                                                == Some(commit.hash.as_str());
                                            let label = commit_text(commit);
                                            let font = egui::TextStyle::Button.resolve(ui.style());
                                            let shown =
                                                truncate_end(&label, menu_path_width, |text| {
                                                    ui.painter()
                                                        .layout_no_wrap(
                                                            text.to_owned(),
                                                            font.clone(),
                                                            text_dark(),
                                                        )
                                                        .size()
                                                        .x
                                                });
                                            if ui
                                                .selectable_label_with_search(selected, shown, &label)
                                                .on_hover_text(format!("{label}\n{}", commit.hash))
                                                .clicked()
                                            {
                                                state.git_history.selected =
                                                    Some(commit.hash.clone());
                                                state.results = None;
                                                state.error = None;
                                                selection_changed = true;
                                            }
                                        }
                                        if state.git_history.has_more {
                                            ui.separator();
                                            if ui.button("Load older commits…").clicked() {
                                                let skip = state.git_history.commits.len();
                                                if let Some(path) = current_path.clone() {
                                                    older_commits = Some((skip, path));
                                                }
                                            }
                                        }
                                    });
                                ui.end_row();
                                ui.label(RichText::new("Comparing:").strong());
                                ui.label("Before commit → After commit");
                                ui.end_row();
                            }
                        }
                    });
                if state.source == TagCompareSource::OpenTag && open_tags.is_empty() {
                    ui.label(
                        RichText::new("No other open tags of this type in a matching engine.")
                            .color(subtle_dark()),
                    );
                }
                if state.source == TagCompareSource::EditingKit {
                    if tags_root.as_os_str().is_empty() || file_key_path(&state.a_key).is_none() {
                        ui.label(
                            RichText::new("Matching tags require a loose editing kit tag.")
                                .color(subtle_dark()),
                        );
                    } else if kits.is_empty() {
                        ui.label(
                            RichText::new("No other configured editing kit uses this engine.")
                                .color(subtle_dark()),
                        );
                    } else if let Some(path) = &matched
                        && !path.is_file() {
                            ui.label(
                                RichText::new("No matching tag at this path and tag type.")
                                    .color(subtle_dark()),
                            );
                        }
                }
                if matches!(
                    state.source,
                    TagCompareSource::GitHead | TagCompareSource::GitHistory
                ) && !git_available
                {
                    ui.label(
                        RichText::new(if git_tracked {
                            "Git comparison requires a loose editing kit tag."
                        } else {
                            "Enable Tracked in Git in this editing kit's settings."
                        })
                        .color(subtle_dark()),
                    );
                }
                if state.source == TagCompareSource::GitHistory {
                    if let Some(error) = &state.git_history.error {
                        ui.label(RichText::new(error).color(ui.visuals().error_fg_color));
                    } else if state.git_history.loaded
                        && state.git_history.pending.is_none()
                        && state.git_history.commits.is_empty()
                    {
                        ui.label(
                            RichText::new("No commits have changed this tag at its current path.")
                                .color(subtle_dark()),
                        );
                    }
                }
                if state.git_pending.is_some() || state.git_history.pending.is_some() {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(RichText::new("Reading Git…").color(subtle_dark()));
                    });
                }
                if let Some(error) = &state.error {
                    ui.label(RichText::new(error).color(ui.visuals().error_fg_color));
                }
                ui.separator();
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        compare = icon_text_button(ui, ButtonIcon::Compare, "Compare", can_compare)
                            .clicked();
                    });
                });

                if let Some(results) = &state.results {
                    ui.separator();
                    // The older version on the left: a commit's parent, or
                    // the tag being compared against this one.
                    let (before_label, after_label) =
                        if state.source == TagCompareSource::GitHistory {
                            (current_label.as_str(), comparison_label.as_str())
                        } else {
                            (comparison_label.as_str(), current_label.as_str())
                        };
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(diff_summary(results)).small().color(subtle_dark()),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            diff_menu(ui, results, &mut state.view, before_label, after_label);
                        });
                    });
                    draw_diff(
                        ui,
                        results,
                        &mut state.view,
                        before_label,
                        after_label,
                        game,
                        "tag_diff_table",
                        Some(460.0),
                    );
                }
            });

        if browse
            && let Some(group) = group {
                // The kit's own name for the group first: the merged table
                // names some groups as another game does (Halo 4's `ldsc`),
                // and the dialog's one filter would hide the real files.
                let ext = cx.model.kits[diff_kit]
                    .names
                    .name_for(group)
                    .or_else(|| group_tag_to_extension(group))
                    .unwrap_or("");
                let mut dialog = rfd::FileDialog::new().set_title("Select tag to compare");
                if !ext.is_empty() {
                    dialog = dialog.add_filter(ext, &[ext]);
                }
                if !tags_root.as_os_str().is_empty() {
                    dialog = dialog.set_directory(tags_root);
                }
                if let Some(path) = dialog.pick_file() {
                    state.b_path = Some(path);
                    state.results = None;
                    state.error = None;
                    selection_changed = true;
                }
            }
        if let Some((skip, path)) = older_commits {
            let tags_root = tags_root.to_path_buf();
            run_tag_compare_git(cx, state, TagCompareGitSlot::History, move || TagCompareGitUpdate::History {
                append: true,
                result: git_tag_history(&tags_root, &path, skip),
            });
        }
        compare |= had_results && selection_changed;
        // A comparison asked for under the old selection would land under
        // the new one's labels.
        if selection_changed {
            state.git_pending = None;
        }
        if compare {
            state.results = None;
            // A comparison asked for afresh starts with its entries closed.
            state.view.clear();
            let selected_path = match state.source {
                TagCompareSource::File => state.b_path.clone(),
                TagCompareSource::EditingKit => state
                    .comparison_kit_root
                    .as_ref()
                    .and_then(|root| matching_tag_path(&state.a_key, tags_root, root)),
                _ => selected_path,
            };
            let a = cx.model.kits[diff_kit].parsed_tags.get(&state.a_key);
            let b = match state.source {
                TagCompareSource::OpenTag => {
                    selected_open_tag(&cx.model.kits, state.b_kit, state.b_key.as_deref())
                }
                _ => None,
            };
            if let (Some(a), Some(b)) = (a, b) {
                state.results = Some(comparison_results(b, &a.tag, &cx.model.kits[diff_kit].names));
                state.error = None;
            } else if state.source == TagCompareSource::GitHead {
                if let (Some(_), Some(path), Some(group)) = (a, current_path, group) {
                    let tags_root = tags_root.to_path_buf();
                    let definitions_root = definitions_root.map(Path::to_path_buf);
                    run_tag_compare_git(cx, state, TagCompareGitSlot::Compare, move || {
                        TagCompareGitUpdate::Head(
                            git_tag_bytes(&tags_root, &path, "HEAD").and_then(|bytes| {
                                crate::core::source::read_tag_from_bytes(
                                    &bytes,
                                    game,
                                    definitions_root.as_deref(),
                                    group,
                                )
                                .map(Box::new)
                                .map_err(|error| {
                                    format!("Could not load tag from Git HEAD: {error}")
                                })
                            }),
                        )
                    });
                }
            } else if state.source == TagCompareSource::GitHistory {
                if let (Some(path), Some(group), Some(revision)) = (
                    current_path,
                    group,
                    state.git_history.selected.clone(),
                ) {
                    let tags_root = tags_root.to_path_buf();
                    let definitions_root = definitions_root.map(Path::to_path_buf);
                    let names = cx.model.kits[diff_kit].names.clone();
                    run_tag_compare_git(cx, state, TagCompareGitSlot::Compare, move || {
                        TagCompareGitUpdate::Revision(git_revision_comparison(
                            &tags_root,
                            &path,
                            &revision,
                            game,
                            definitions_root.as_deref(),
                            group,
                            &names,
                        ))
                    });
                }
            } else if let (Some(a), Some(group), Some(path)) = (a, group, selected_path) {
                match crate::core::source::read_tag_at_path(&path, game, definitions_root, group) {
                    Ok(b) if b.group().tag == group => {
                        state.results = Some(comparison_results(&b, &a.tag, &cx.model.kits[diff_kit].names));
                        state.error = None;
                    }
                    Ok(_) => {
                        state.error = Some("The selected tag has a different tag type.".to_owned())
                    }
                    Err(error) => {
                        state.error = Some(format!("Could not load comparison tag: {error}"))
                    }
                }
            }
            ctx.request_repaint();
        }
        if help {
            cx.send(crate::app::help::HelpCommand::ShowDocSection(
                crate::app::help::COMPARING_TAGS_HELP_SECTION,
            ));
        }
        open
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The selected file is checked when the selection changes, not every
    /// frame: the answer holds for its path until another path is chosen.
    #[test]
    fn the_selected_comparison_file_is_checked_once_per_path() {
        let dir = crate::core::test_kits::unique_temp_dir("compare-selected-file");
        let file = dir.join("a.weapon");
        std::fs::write(&file, b"tag").unwrap();
        let mut state = TagDiffState::new(KitId(1), "file:a.weapon".to_owned(), TagCompareSource::File);
        assert!(state.selected_file_exists(&file));
        std::fs::remove_file(&file).unwrap();
        assert!(state.selected_file_exists(&file), "kept for the same path");
        assert!(!state.selected_file_exists(&dir.join("b.weapon")), "checked again for another");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The other kits are listed again when their validation moves, and
    /// kept while it does not.
    #[test]
    fn the_comparison_kit_list_is_keyed_on_the_kits_validation() {
        let app = Baboon::for_test();
        let mut validation = EditingKitValidationCache::default();
        let root = Path::new("C:/kit/tags");
        let before = comparison_kits_key(&app.model, &validation, GameId::Halo3, root);
        assert_eq!(before, comparison_kits_key(&app.model, &validation, GameId::Halo3, root));
        validation.refresh(&std::collections::HashMap::new(), &[]);
        assert_ne!(before, comparison_kits_key(&app.model, &validation, GameId::Halo3, root));
    }

    #[test]
    fn git_head_reads_committed_tag_instead_of_working_copy() {
        let root = crate::core::test_kits::unique_temp_dir("git-head");
        let kit = root.join("kit");
        let tag = kit.join("tags").join("objects").join("example.model");
        std::fs::create_dir_all(tag.parent().unwrap()).unwrap();
        std::fs::write(&tag, b"committed tag").unwrap();
        crate::app::compare::git_review::test_git_repo(&root);
        std::fs::write(&tag, b"edited tag").unwrap();
        assert_eq!(
            git_tag_bytes(&kit.join("tags"), &tag, "HEAD").unwrap(),
            b"committed tag"
        );
        // Deleted on disk, the tag still has its committed copy.
        std::fs::remove_file(&tag).unwrap();
        let deleted = git_tag_bytes(&kit.join("tags"), &tag, "HEAD");
        std::fs::remove_dir_all(root).unwrap();
        assert_eq!(deleted.unwrap(), b"committed tag", "a missing file is read from Git");
    }

    #[test]
    fn git_history_pages_only_commits_that_changed_the_tag() {
        use crate::app::compare::git_review::{run_test_git, test_git_commit};
        let root = crate::core::test_kits::unique_temp_dir("git-history");
        let tag = root.join("kit/tags/objects/example.model");
        std::fs::create_dir_all(tag.parent().unwrap()).unwrap();
        run_test_git(&root, &["init", "-q"]);
        for index in 0..12 {
            std::fs::write(&tag, format!("version {index}")).unwrap();
            test_git_commit(&root, &format!("Tag revision {index}"));
        }
        std::fs::write(root.join("unrelated.txt"), b"unrelated").unwrap();
        test_git_commit(&root, "Unrelated change");
        let tags_root = root.join("kit/tags");
        std::fs::write(&tag, b"uncommitted local version").unwrap();
        let (first, has_more) = git_tag_history(&tags_root, &tag, 0).unwrap();
        assert_eq!(first.len(), 10);
        assert!(has_more);
        assert_eq!(first[0].subject, "Tag revision 11");
        assert_eq!(first[0].author, "Baboon Test");
        let latest_parent = git_commit_parent(&tags_root, &first[0].hash)
            .unwrap()
            .unwrap();
        assert_eq!(
            git_tag_bytes_if_present(&tags_root, &tag, &latest_parent).unwrap(),
            Some(b"version 10".to_vec())
        );
        assert_eq!(
            git_tag_bytes_if_present(&tags_root, &tag, &first[0].hash).unwrap(),
            Some(b"version 11".to_vec())
        );
        assert_eq!(first[9].subject, "Tag revision 2");
        let (older, has_more) = git_tag_history(&tags_root, &tag, first.len()).unwrap();
        assert_eq!(older.len(), 2);
        assert!(!has_more);
        assert_eq!(older[0].subject, "Tag revision 1");
        assert_eq!(older[1].subject, "Tag revision 0");
        assert_eq!(
            git_tag_bytes(&tags_root, &tag, &older[0].hash).unwrap(),
            b"version 1"
        );
        let parent = git_commit_parent(&tags_root, &older[0].hash)
            .unwrap()
            .unwrap();
        assert_eq!(
            git_tag_bytes_if_present(&tags_root, &tag, &parent).unwrap(),
            Some(b"version 0".to_vec())
        );
        assert_eq!(git_commit_parent(&tags_root, &older[1].hash).unwrap(), None);
        assert_eq!(
            git_tag_bytes_if_present(&tags_root, &tag, &older[1].hash).unwrap(),
            Some(b"version 0".to_vec())
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn missing_tag_is_shown_as_added_or_removed() {
        let tag = TagFile::new("definitions/halo3_mcc/sound_classes.json").unwrap();
        let names = TagNameIndex::default();
        let added = comparison_results_with_missing(None, Some(&tag), &names);
        assert_eq!(added.tree.whole_tag_shown(false), Some(DiffSide::After));
        // Swapped, the one tree is read the other way round: no second
        // copy of it is made, and a clone shares it.
        let copy = added.clone();
        assert_eq!(added.tree.whole_tag_shown(true), Some(DiffSide::Before));
        assert!(std::sync::Arc::ptr_eq(&added.tree, &copy.tree));
        let removed = comparison_results_with_missing(Some(&tag), None, &names);
        assert_eq!(removed.tree.whole_tag_shown(false), Some(DiffSide::Before));
    }

    #[test]
    fn long_paths_keep_the_filename_visible() {
        let full = "C:/long/folder/example.model";
        let shown = truncate_start(full, 18.0, |text| text.chars().count() as f32);
        assert!(shown.starts_with('…'));
        assert!(shown.ends_with("example.model"));
        assert!(shown.chars().count() as f32 <= 18.0);
        assert_eq!(
            truncate_start(full, 40.0, |text| text.chars().count() as f32),
            full
        );
    }

    #[test]
    fn matching_tag_keeps_path_and_type_below_tags_root() {
        let base = std::env::temp_dir();
        let current_root = base.join("H2R").join("tags");
        let reference_root = base.join("H2EK").join("tags");
        let relative = Path::new("objects")
            .join("characters")
            .join("brute")
            .join("brute.model");
        let key = file_entry_key(&current_root.join(&relative));
        assert_eq!(
            matching_tag_path(&key, &current_root, &reference_root),
            Some(reference_root.join(relative))
        );
        let elsewhere = format!(
            "file:{}",
            base.join("Elsewhere").join("brute.model").display()
        );
        assert_eq!(
            matching_tag_path(&elsewhere, &current_root, &reference_root),
            None
        );
    }

    /// A Git read the window has moved past — the history page it asked for
    /// before a compare — is dropped; the one it is waiting on applies.
    #[test]
    fn a_superseded_compare_git_read_is_dropped() {
        let mut app = Baboon::for_test();
        app.dialogs.open(TagDiffState {
            git_pending: Some(2),
            ..TagDiffState::new(app.model.kits[0].id, "file:a.weapon".to_owned(), TagCompareSource::GitHistory)
        });
        let page = |subject: &str| TagCompareGitUpdate::History {
            append: false,
            result: Ok((
                vec![GitHistoryCommit {
                    hash: subject.to_owned(),
                    short_hash: subject.to_owned(),
                    date: String::new(),
                    author: String::new(),
                    subject: subject.to_owned(),
                }],
                false,
            )),
        };

        app.handle_tag_compare_git(1, Ok(page("old")));
        let state = app.dialogs.get::<TagDiffState>().unwrap();
        assert!(state.git_history.commits.is_empty(), "superseded: dropped");
        assert_eq!(state.git_pending, Some(2));

        app.handle_tag_compare_git(2, Ok(page("new")));
        let state = app.dialogs.get::<TagDiffState>().unwrap();
        assert_eq!(state.git_history.commits[0].subject, "new");
        assert_eq!(state.git_pending, None);
    }

    /// A history page and a comparison wait in slots of their own: a page
    /// that lands while a comparison is reading is still shown, and the
    /// comparison is still awaited.
    #[test]
    fn a_history_page_and_a_comparison_do_not_supersede_each_other() {
        let mut app = Baboon::for_test();
        app.dialogs.open(TagDiffState {
            git_history: GitHistoryState { pending: Some(3), ..GitHistoryState::default() },
            git_pending: Some(4),
            ..TagDiffState::new(app.model.kits[0].id, "file:a.weapon".to_owned(), TagCompareSource::GitHistory)
        });
        app.handle_tag_compare_git(3, Ok(TagCompareGitUpdate::History {
            append: true,
            result: Ok((
                vec![GitHistoryCommit {
                    hash: "older".to_owned(),
                    short_hash: "older".to_owned(),
                    date: String::new(),
                    author: String::new(),
                    subject: "older".to_owned(),
                }],
                false,
            )),
        }));
        let state = app.dialogs.get::<TagDiffState>().unwrap();
        assert_eq!(state.git_history.commits.len(), 1, "the page was not dropped");
        assert_eq!(state.git_history.pending, None);
        assert_eq!(state.git_pending, Some(4), "the comparison is still awaited");
    }

    #[test]
    fn open_tag_selection_uses_its_owning_kit() {
        let key = "same-key".to_owned();
        let mut first = Kit::empty(KitId(1), Default::default());
        let mut second = Kit::empty(KitId(2), Default::default());
        first.parsed_tags.insert(
            key.clone(),
            TagDocument::clean(TagFile::new("definitions/halo3_mcc/sound_classes.json").unwrap()),
        );
        second.parsed_tags.insert(
            key.clone(),
            TagDocument::clean(TagFile::new("definitions/halo3_mcc/sound_classes.json").unwrap()),
        );
        let kits = [first, second];
        let selected = selected_open_tag(&kits, Some(KitId(2)), Some(&key)).unwrap();
        assert!(std::ptr::eq(selected, &kits[1].parsed_tags[&key].tag));
        assert!(selected_open_tag(&kits, Some(KitId(3)), Some(&key)).is_none());
    }

    #[test]
    fn numeric_changes_are_precise_and_signed() {
        use std::cmp::Ordering;
        assert_eq!(numeric_change("3", "4.5"), Some((Ordering::Greater, "+1.5".to_owned())));
        assert_eq!(numeric_change("-2", "-3"), Some((Ordering::Less, "−1".to_owned())));
        assert_eq!(numeric_change("0.2", "0.3"), Some((Ordering::Greater, "+0.1".to_owned())));
        assert_eq!(numeric_change("1e-3", "2e-3"), Some((Ordering::Greater, "+0.001".to_owned())));
        assert_eq!(numeric_change("0", "1e-16"), Some((Ordering::Greater, "+1e-16".to_owned())));
        assert_eq!(numeric_change("1e2", "100"), None);
        assert_eq!(numeric_change("", "3"), None);
        assert_eq!(numeric_change("1", "NaN"), None);
        assert_eq!(numeric_change("1 red", "2 blue"), None);
    }

    /// Swapping shows the same comparison the other way round: an added
    /// entry reads as removed.
    #[test]
    fn swap_shows_an_added_entry_as_removed() {
        let a = TagFile::new("definitions/halo3_mcc/sound_classes.json").unwrap();
        let mut b = TagFile::new("definitions/halo3_mcc/sound_classes.json").unwrap();
        crate::core::document::apply::add_block_element(&mut b, "sound classes").unwrap();
        let results = comparison_results(&a, &b, &TagNameIndex::default());
        let side = |tree: &DiffTree, swapped: bool| {
            let DiffNode::Group(group) = &tree.nodes[0] else {
                panic!("a block heading first");
            };
            let DiffNode::Entry(entry) = &group.children[0] else {
                panic!("an entry under it");
            };
            entry.only_side_shown(swapped)
        };
        assert_eq!(side(&results.tree, false), Some(DiffSide::After));
        assert_eq!(side(&results.tree, true), Some(DiffSide::Before));
    }
}
