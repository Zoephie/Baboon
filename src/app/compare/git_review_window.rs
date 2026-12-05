//! The Git Review pane: tag-only working-tree changes and commit history.

use super::*;
use crate::app::ui_kit::file_cache::recheck_cached;
use crate::app::ui_kit::search_field::browser_search_field;
use crate::app::shell::frame::pane_header::{
    PANE_HEADER_ACTION_GAP, PANE_HEADER_ICON_SIZE, PANE_HEADER_SECTION_GAP,
};

pub(in crate::app) enum GitReviewAction {
    Refresh,
    OpenGitHubDesktop,
    OpenRepositoryFolder,
    SelectRevision(GitReviewSelection),
    SelectFile(String),
    OpenFile(String),
}

fn repository_folder_button_label() -> &'static str {
    #[cfg(target_os = "windows")]
    {
        "File Explorer"
    }
    #[cfg(target_os = "macos")]
    {
        "Finder"
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        "File Manager"
    }
}

fn git_review_header_actions(
    ui: &mut Ui,
    has_repo: bool,
    has_github_desktop: bool,
    action: &mut Option<GitReviewAction>,
) {
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = PANE_HEADER_ACTION_GAP;
        if icon_text_button(
            ui,
            ButtonIcon::Refresh,
            "Refresh Changes & Commits",
            has_repo,
        )
        .clicked()
        {
            *action = Some(GitReviewAction::Refresh);
        }
        ui.add_space(PANE_HEADER_SECTION_GAP);
        if icon_text_button(
            ui,
            ButtonIcon::FileExplorer,
            repository_folder_button_label(),
            has_repo,
        )
        .clicked()
        {
            *action = Some(GitReviewAction::OpenRepositoryFolder);
        }
        if has_github_desktop
            && icon_text_button(ui, ButtonIcon::GitHub, "GitHub Desktop", has_repo).clicked()
        {
            *action = Some(GitReviewAction::OpenGitHubDesktop);
        }
        ui.label(RichText::new("Open In:").color(subtle_dark()));
    });
}

#[derive(Clone)]
struct GitHubDesktopLauncher {
    program: PathBuf,
    arguments: Vec<&'static str>,
}

impl GitHubDesktopLauncher {
    fn open(&self, repo: &Path) -> std::io::Result<()> {
        // Detached, so the launcher is reaped when it exits rather than left
        // a zombie until Baboon quits.
        crate::app::shell::worker::spawn_detached(Command::new(&self.program).args(&self.arguments).arg(repo))
            .map(|_| ())
    }
}

fn github_desktop_launcher() -> Option<GitHubDesktopLauncher> {
    #[cfg(target_os = "windows")]
    {
        // GitHub Desktop's stable per-user executable forwards to its current
        // version. Launch it directly rather than passing a repo path through
        // its batch wrapper (which would involve cmd.exe quoting).
        let executable = PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
            .join("GitHubDesktop")
            .join("GitHubDesktop.exe");
        executable.is_file().then_some(GitHubDesktopLauncher {
            program: executable,
            arguments: vec!["--cli-open"],
        })
    }
    #[cfg(target_os = "macos")]
    {
        let system_app = Path::new("/Applications/GitHub Desktop.app");
        let user_app = std::env::var_os("HOME")
            .map(PathBuf::from)
            .map(|home| home.join("Applications/GitHub Desktop.app"));
        if system_app.is_dir() || user_app.is_some_and(|app| app.is_dir()) {
            return Some(GitHubDesktopLauncher {
                program: PathBuf::from("open"),
                arguments: vec!["-a", "GitHub Desktop"],
            });
        }
        std::env::var_os("PATH")
            .into_iter()
            .flat_map(|path| std::env::split_paths(&path).collect::<Vec<_>>())
            .map(|directory| directory.join("github"))
            .find(|candidate| candidate.is_file())
            .map(|program| GitHubDesktopLauncher {
                program,
                arguments: Vec::new(),
            })
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        None
    }
}

fn change_icon(kind: Option<GitChangeKind>) -> ButtonIcon {
    match kind {
        Some(GitChangeKind::Added) => ButtonIcon::ChangeAdded,
        Some(GitChangeKind::Removed) => ButtonIcon::ChangeRemoved,
        Some(GitChangeKind::Moved) => ButtonIcon::ChangeMoved,
        Some(GitChangeKind::Modified) => ButtonIcon::ChangeModified,
        None => ButtonIcon::ChangeSame,
    }
}

#[derive(Default)]
struct ChangeCounts {
    added: usize,
    modified: usize,
    moved: usize,
    removed: usize,
}

fn change_counts<'a>(files: impl IntoIterator<Item = &'a GitReviewFile>) -> ChangeCounts {
    let mut counts = ChangeCounts::default();
    for file in files {
        match file.change_kind() {
            Some(GitChangeKind::Added) => counts.added += 1,
            Some(GitChangeKind::Removed) => counts.removed += 1,
            Some(GitChangeKind::Moved) => counts.moved += 1,
            Some(GitChangeKind::Modified) => counts.modified += 1,
            None => {}
        }
    }
    counts
}

fn selected_revision_title(selection: &GitReviewSelection, commits: &[GitCommit]) -> String {
    match selection {
        GitReviewSelection::Local => "Local Changes".to_owned(),
        GitReviewSelection::Commit(hash) => commits
            .iter()
            .find(|commit| &commit.hash == hash)
            .map(|commit| commit.subject.clone())
            .unwrap_or_else(|| format!("Commit {}", &hash[..hash.len().min(7)])),
    }
}

fn pane_title(ui: &mut Ui, title: &str) {
    let (rect, _) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), BUTTON_HEIGHT),
        Sense::hover(),
    );
    let font = bold_font(12.0);
    let shown = truncate_end_to_width(ui, title, &font, text_dark(), rect.width());
    ui.painter().with_clip_rect(rect).text(
        rect.left_center(),
        Align2::LEFT_CENTER,
        shown,
        font,
        text_dark(),
    );
}

fn compare_pane_title(ui: &mut Ui, path: Option<&str>, width: f32) {
    let (row, _) = ui.allocate_exact_size(Vec2::new(width, BUTTON_HEIGHT), Sense::hover());
    let icon = egui::Rect::from_center_size(
        egui::pos2(row.left() + BUTTON_ICON_SIZE * 0.5, row.center().y),
        Vec2::splat(BUTTON_ICON_SIZE),
    );
    paint_button_icon_at(ui, ButtonIcon::Compare, icon, text_dark());
    let rect = egui::Rect::from_min_max(egui::pos2(icon.right() + 6.0, row.top()), row.max);
    let font = bold_font(12.0);
    let Some(path) = path else {
        ui.painter().with_clip_rect(rect).text(
            rect.left_center(),
            Align2::LEFT_CENTER,
            truncate_end_to_width(ui, "Compare - Select a changed tag", &font, text_dark(), rect.width()),
            font,
            text_dark(),
        );
        return;
    };
    let path = native_git_display_path(path);
    let prefix = "Compare - ";
    let prefix_width = ui
        .painter()
        .layout_no_wrap(prefix.to_owned(), font.clone(), text_dark())
        .size()
        .x;
    let shown_path = truncate_start_to_width(
        ui,
        &path,
        &font,
        text_dark(),
        (rect.width() - prefix_width).max(0.0),
    );
    ui.painter().with_clip_rect(rect).text(
        rect.left_center(),
        Align2::LEFT_CENTER,
        format!("{prefix}{shown_path}"),
        font,
        text_dark(),
    );
}

fn change_list_header(
    ui: &mut Ui,
    rect: egui::Rect,
    files: &[&GitReviewFile],
    total_count: usize,
    filtered: bool,
    revision_title: &str,
) {
    let counts = change_counts(files.iter().copied());
    let font = bold_font(12.0);
    let text_width = |text: &str| {
        ui.painter()
            .layout_no_wrap(text.to_owned(), font.clone(), text_dark())
            .size()
            .x
    };
    let mut count_title = if filtered {
        format!("{} of {total_count} changed tags", files.len())
    } else {
        format!("{} changed tags", files.len())
    };
    let mut statuses = Vec::new();
    if counts.added > 0 {
        statuses.push((ButtonIcon::ChangeAdded, counts.added, "new"));
    }
    if counts.modified > 0 {
        statuses.push((ButtonIcon::ChangeModified, counts.modified, "modified"));
    }
    if counts.moved > 0 {
        statuses.push((ButtonIcon::ChangeMoved, counts.moved, "moved"));
    }
    if counts.removed > 0 {
        statuses.push((ButtonIcon::ChangeRemoved, counts.removed, "removed"));
    }
    let statuses_width = |compact: bool, dots: bool| {
        statuses
            .iter()
            .enumerate()
            .map(|(index, (_, count, label))| {
                let value = if compact {
                    count.to_string()
                } else {
                    format!("{count} {label}")
                };
                (if index > 0 {
                    8.0 + if dots { text_width("•") + 8.0 } else { 0.0 }
                } else {
                    0.0
                }) + BUTTON_ICON_SIZE
                    + 4.0
                    + text_width(&value)
            })
            .sum::<f32>()
    };
    let fits = |title: &str, compact: bool, dots: bool| {
        let between = if statuses.is_empty() { 0.0 } else { 8.0 };
        text_width(title) + between + statuses_width(compact, dots) <= rect.width()
    };
    let mut compact = false;
    let mut dots = true;
    if !fits(&count_title, compact, dots) {
        compact = true;
    }
    if !fits(&count_title, compact, dots) {
        count_title = if filtered {
            format!("{} of {total_count} tags", files.len())
        } else {
            format!("{} tags", files.len())
        };
    }
    if !fits(&count_title, compact, dots) {
        dots = false;
    }
    if !fits(&count_title, compact, dots) {
        count_title = if filtered {
            format!("{}/{total_count}", files.len())
        } else {
            files.len().to_string()
        };
    }
    let mut x = rect.right() - statuses_width(compact, dots);
    let title_budget = if statuses.is_empty() {
        rect.width()
    } else {
        (x - rect.left() - 8.0).max(0.0)
    };
    let suffix = format!(" - {count_title}");
    let prefix_budget = title_budget - text_width(&suffix);
    let title = if prefix_budget >= text_width("…") {
        let prefix = truncate_end_to_width(ui, revision_title, &font, text_dark(), prefix_budget);
        format!("{prefix}{suffix}")
    } else {
        count_title
    };
    let title_clip = if statuses.is_empty() {
        rect
    } else {
        egui::Rect::from_min_max(
            rect.left_top(),
            egui::pos2((x - 8.0).max(rect.left()), rect.bottom()),
        )
    };
    ui.painter().with_clip_rect(title_clip).text(
        egui::pos2(rect.left(), rect.center().y),
        Align2::LEFT_CENTER,
        &title,
        font.clone(),
        text_dark(),
    );
    let painter = ui.painter().with_clip_rect(rect);
    for (index, (icon, count, label)) in statuses.iter().enumerate() {
        if index > 0 {
            x += 8.0;
            if dots {
                painter.text(
                    egui::pos2(x, rect.center().y),
                    Align2::LEFT_CENTER,
                    "•",
                    font.clone(),
                    subtle_dark(),
                );
                x += text_width("•") + 8.0;
            }
        }
        let icon_rect = egui::Rect::from_center_size(
            egui::pos2(x + BUTTON_ICON_SIZE * 0.5, rect.center().y),
            Vec2::splat(BUTTON_ICON_SIZE),
        );
        if icon_rect.left() >= rect.left() && icon_rect.right() <= rect.right() {
            paint_button_icon_at(ui, *icon, icon_rect, text_dark());
        }
        x += BUTTON_ICON_SIZE + 4.0;
        let value = if compact {
            count.to_string()
        } else {
            format!("{count} {label}")
        };
        painter.text(
            egui::pos2(x, rect.center().y),
            Align2::LEFT_CENTER,
            &value,
            font.clone(),
            text_dark(),
        );
        x += text_width(&value);
    }
}

/// A pane's contents while Git reads them: a spinner in the middle of the
/// space they would fill, so nothing around it moves.
fn pane_spinner(ui: &mut Ui) {
    const SIZE: f32 = 24.0;
    let (rect, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
    ui.put(
        egui::Rect::from_center_size(rect.center(), Vec2::splat(SIZE)),
        egui::Spinner::new().size(SIZE).color(subtle_dark()),
    )
    .on_hover_text("Reading Git…");
}

fn list_header(ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
    Frame::NONE
        .inner_margin(egui::Margin {
            left: 10,
            right: 10,
            top: 8,
            bottom: 8,
        })
        .show(ui, content);
}

fn truncate_end_to_width(
    ui: &Ui,
    text: &str,
    font: &FontId,
    color: Color32,
    max_width: f32,
) -> String {
    crate::app::ui_kit::text_fit::truncate_end(text, max_width, |candidate| {
        text_width(ui, candidate, font, color)
    })
}

fn truncate_start_to_width(
    ui: &Ui,
    text: &str,
    font: &FontId,
    color: Color32,
    max_width: f32,
) -> String {
    crate::app::ui_kit::text_fit::truncate_start(text, max_width, |candidate| {
        text_width(ui, candidate, font, color)
    })
}

fn text_width(ui: &Ui, text: &str, font: &FontId, color: Color32) -> f32 {
    ui.painter()
        .layout_no_wrap(text.to_owned(), font.clone(), color)
        .size()
        .x
}

/// A list's search text, folded once a frame rather than once per row it
/// is tested against. An ASCII filter (nearly every one: paths, hashes,
/// names) is matched without lowercasing a copy of each row's text.
struct ListFilter {
    lower: String,
    ascii: bool,
}

impl ListFilter {
    fn new(text: &str) -> Self {
        let lower = text.trim().to_lowercase();
        let ascii = lower.is_ascii();
        Self { lower, ascii }
    }

    fn is_empty(&self) -> bool {
        self.lower.is_empty()
    }

    fn matches(&self, text: &str) -> bool {
        if self.lower.is_empty() {
            true
        } else if self.ascii {
            crate::app::browser::contains_ignore_ascii_case(text, &self.lower)
        } else {
            text.to_lowercase().contains(&self.lower)
        }
    }
}

fn commit_matches_filter(commit: &GitCommit, filter: &ListFilter) -> bool {
    filter.is_empty()
        || filter.matches(&commit.subject)
        || filter.matches(&commit.author)
        || filter.matches(&commit.hash)
        || filter.matches(&commit.short_hash)
}

/// The height of a commit row and of a changed-tag row: fixed, so only the
/// rows in view are drawn.
const COMMIT_ROW_HEIGHT: f32 = 52.0;
const TAG_CHANGE_ROW_HEIGHT: f32 = 28.0;

fn commit_row_tooltip(
    commit: &GitCommit,
    shown_subject: &str,
    metadata: &str,
    shown_metadata: &str,
) -> Option<String> {
    match (shown_subject != commit.subject, shown_metadata != metadata) {
        (true, true) => Some(format!("{}\n{metadata}", commit.subject)),
        (true, false) => Some(commit.subject.clone()),
        (false, true) => Some(metadata.to_owned()),
        (false, false) => None,
    }
}

fn commit_row(ui: &mut Ui, commit: &GitCommit, selected: bool) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), COMMIT_ROW_HEIGHT), Sense::click());
    let fill = if selected {
        ui.visuals().selection.bg_fill
    } else if response.hovered() {
        ui.visuals().widgets.hovered.weak_bg_fill
    } else {
        editor_bg()
    };
    ui.painter().rect_filled(rect, 0.0, fill);
    let border_y = rect.bottom() - 0.5;
    ui.painter().line_segment(
        [
            egui::pos2(rect.left(), border_y),
            egui::pos2(rect.right(), border_y),
        ],
        Stroke::new(1.0_f32, grid_line()),
    );
    let subject_color = if selected {
        Color32::WHITE
    } else {
        text_dark()
    };
    let text_rect = rect.shrink2(egui::vec2(8.0, 0.0));
    let subject_font = bold_font(12.0);
    let shown_subject = truncate_end_to_width(
        ui,
        &commit.subject,
        &subject_font,
        subject_color,
        text_rect.width(),
    );
    ui.painter().with_clip_rect(text_rect).text(
        egui::pos2(rect.left() + 8.0, rect.top() + 9.0),
        Align2::LEFT_TOP,
        shown_subject.clone(),
        subject_font,
        subject_color,
    );
    let metadata = [
        commit.short_hash.as_str(),
        commit.author.as_str(),
        commit.date.as_str(),
    ]
    .into_iter()
    .filter(|part| !part.is_empty())
    .collect::<Vec<_>>()
    .join("  ·  ");
    let metadata_font = FontId::proportional(11.0);
    let metadata_color = if selected {
        Color32::WHITE.gamma_multiply(0.78)
    } else {
        subtle_dark()
    };
    let shown_metadata = truncate_end_to_width(
        ui,
        &metadata,
        &metadata_font,
        metadata_color,
        text_rect.width(),
    );
    ui.painter().with_clip_rect(text_rect).text(
        egui::pos2(rect.left() + 8.0, rect.top() + 31.0),
        Align2::LEFT_TOP,
        shown_metadata.clone(),
        metadata_font,
        metadata_color,
    );
    if let Some(tooltip) = commit_row_tooltip(commit, &shown_subject, &metadata, &shown_metadata) {
        response.on_hover_text(tooltip)
    } else {
        response
    }
}

fn tag_change_row(
    ui: &mut Ui,
    file: &GitReviewFile,
    game: Option<GameId>,
    selected: bool,
) -> egui::Response {
    let display_path = native_git_display_path(&file.path);
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), TAG_CHANGE_ROW_HEIGHT), Sense::click());
    let fill = if selected {
        ui.visuals().selection.bg_fill
    } else if response.hovered() {
        ui.visuals().widgets.hovered.weak_bg_fill
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, 0.0, fill);
    let border_y = rect.bottom() - 0.5;
    ui.painter().line_segment(
        [
            egui::pos2(rect.left(), border_y),
            egui::pos2(rect.right(), border_y),
        ],
        Stroke::new(1.0_f32, grid_line()),
    );
    let icon_rect = egui::Rect::from_center_size(
        egui::pos2(rect.left() + 14.0, rect.center().y),
        Vec2::splat(BUTTON_ICON_SIZE),
    );
    paint_tag_icon_at(ui, Some(file.group_tag), game, icon_rect);
    let change_rect = egui::Rect::from_center_size(
        egui::pos2(rect.right() - 12.0, rect.center().y),
        Vec2::splat(BUTTON_ICON_SIZE),
    );
    let text_rect = egui::Rect::from_min_max(
        egui::pos2(rect.left() + 28.0, rect.top()),
        egui::pos2(change_rect.left() - 6.0, rect.bottom()),
    );
    let truncated = super::tag_compare::paint_path_label(ui, &display_path, text_rect);
    paint_button_icon_at(ui, change_icon(file.change_kind()), change_rect, text_dark());
    if truncated {
        response.on_hover_text(display_path)
    } else {
        response
    }
}

/// The Git Review pane of `kit`, drawn from its view's review state.
pub(in crate::app) fn draw_git_review(cx: &Ctx, ui: &mut Ui, kit: KitId, state: &mut GitReviewState) {
    let game = cx
        .model
        .kit_index(kit)
        .and_then(|index| cx.model.kits[index].source.as_ref())
        .and_then(|source| source.game);
    // Read for the draw, which writes only locals until the end: the commit
    // list, the change list and a diff of up to 5,000 rows used to be
    // copied out every frame.
    // The text, selection and error are borrowed for the same reason; the
    // two filters the draw edits are taken and put back at the end.
    let branch = &state.branch;
    let repo = &state.repo_root;
    // Looking for GitHub Desktop stats the disk (on macOS, every folder on
    // PATH), so it is asked once a second rather than every frame.
    let github_desktop =
        recheck_cached(ui.ctx(), "github_desktop_launcher", github_desktop_launcher);
    let commits = &state.commits;
    let files = &state.files;
    let selection = &state.selection;
    let revision_title = selected_revision_title(selection, commits);
    let selected_path = &state.selected_path;
    let results = &state.results;
    let error = &state.error;
    // A refresh Baboon started on its own replaces the page quietly.
    let loading = if state.loading && !state.background {
        state.loading_panes
    } else {
        GitReviewPanes::default()
    };
    let local_count = state.local_files.len();
    let mut commit_filter = std::mem::take(&mut state.commit_filter);
    let mut filter_text = std::mem::take(&mut state.filter);
    let mut view = std::mem::take(&mut state.view);
    // Another tag or commit starts closed; the same one, refreshed, keeps
    // its open entries.
    view.compare((selection, selected_path));
    let mut action = None;

    Frame::NONE
        .show(ui, |ui| {
            // Only the page-level stack is flush. The header and each pane
            // keep their own inner spacing, but no gap is inserted between
            // the full-width divider and the three-pane table.
            let inner_spacing_y = ui.spacing().item_spacing.y;
            ui.spacing_mut().item_spacing.y = 0.0;
            Frame::NONE
                .inner_margin(egui::Margin {
                    left: 10,
                    right: 10,
                    top: 8,
                    bottom: 0,
                })
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = inner_spacing_y;
                    ui.add_space(10.0);
                    let refresh_inline = ui.available_width()
                        >= if github_desktop.is_some() {
                            900.0
                        } else {
                            760.0
                        };
                    ui.horizontal(|ui| {
                        ui.add(super::git_review_icon(PANE_HEADER_ICON_SIZE));
                        ui.vertical(|ui| {
                            ui.heading(
                                RichText::new(GIT_REVIEW_TITLE).color(text_dark()).strong(),
                            );
                            let location = repo
                                .as_ref()
                                .map(|path| path.display().to_string())
                                .unwrap_or_else(|| "No Git repository found".to_owned());
                            ui.label(
                                RichText::new(if branch.is_empty() {
                                    location
                                } else {
                                    format!("{branch}  ·  {location}")
                                })
                                .small()
                                .color(subtle_dark()),
                            );
                        });
                        if refresh_inline {
                            git_review_header_actions(
                                ui,
                                repo.is_some(),
                                github_desktop.is_some(),
                                &mut action,
                            );
                        }
                    });
                    if !refresh_inline {
                        ui.add_space(8.0);
                        git_review_header_actions(
                            ui,
                            repo.is_some(),
                            github_desktop.is_some(),
                            &mut action,
                        );
                    }
                    ui.add_space(20.0);
                });
            let (divider, _) = ui.allocate_exact_size(
                Vec2::new(ui.available_width(), 1.0),
                Sense::hover(),
            );
            ui.painter().line_segment(
                [divider.left_top(), divider.right_top()],
                Stroke::new(1.0_f32, grid_line()),
            );

            if let Some(error) = error.as_ref() {
                Frame::NONE
                    .inner_margin(egui::Margin {
                        left: 10,
                        right: 10,
                        top: 0,
                        bottom: 8,
                    })
                    .show(ui, |ui| {
                        ui.colored_label(review_error_text(), error);
                    });
            }

            let width = ui.available_width();
            let height = ui.available_height().max(120.0);
            egui_extras::TableBuilder::new(ui)
                .id_salt(("git_review_columns", kit))
                .resizable(true)
                .vscroll(false)
                .column(egui_extras::Column::initial(width * 0.25).at_least(180.0))
                .column(egui_extras::Column::initial(width * 0.32).at_least(220.0))
                // Clipped, so the comparison follows the pane's width down as
                // well as up, rather than holding the widest it has drawn.
                .column(egui_extras::Column::remainder().at_least(280.0).clip(true))
                .body(|mut body| {
                    body.row(height, |mut row| {
                        row.col(|ui| {
                            Frame::NONE.fill(editor_bg()).show(ui, |ui| {
                                list_header(ui, |ui| {
                                        pane_title(ui, "Changes & Commit History");
                                        ui.add_space(4.0);
                                        browser_search_field(
                                            ui,
                                            ("git_review_commit_search", kit),
                                            &mut commit_filter,
                                            "search commits",
                                        );
                                });
                                ui.separator();
                                let filter = ListFilter::new(&commit_filter);
                                let shown_commits: Vec<&GitCommit> = commits
                                    .iter()
                                    .filter(|commit| commit_matches_filter(commit, &filter))
                                    .collect();
                                // Local Changes first, then the commits: only
                                // the rows in view are drawn.
                                crate::app::ScrollArea::vertical()
                                    .id_salt(("git_review_revisions", kit))
                                    .show_rows(ui, COMMIT_ROW_HEIGHT, shown_commits.len() + 1, |ui, rows| {
                                        for row in rows {
                                            let Some(&commit) =
                                                row.checked_sub(1).and_then(|at| shown_commits.get(at))
                                            else {
                                                let local = GitCommit {
                                                    hash: String::new(),
                                                    short_hash: format!("{local_count} changed tag(s)"),
                                                    author: String::new(),
                                                    date: String::new(),
                                                    subject: "Local Changes".to_owned(),
                                                };
                                                let local_selected = *selection == GitReviewSelection::Local;
                                                if commit_row(ui, &local, local_selected).clicked() {
                                                    action = Some(GitReviewAction::SelectRevision(
                                                        GitReviewSelection::Local,
                                                    ));
                                                }
                                                continue;
                                            };
                                            let selected = matches!(selection, GitReviewSelection::Commit(hash) if hash == &commit.hash);
                                            if commit_row(ui, commit, selected).clicked() {
                                                action = Some(GitReviewAction::SelectRevision(
                                                    GitReviewSelection::Commit(commit.hash.clone()),
                                                ));
                                            }
                                        }
                                    });
                            });
                        });
                        row.col(|ui| {
                            let mut visible_files = Vec::new();
                            list_header(ui, |ui| {
                                    let (header_rect, _) = ui.allocate_exact_size(
                                        Vec2::new(ui.available_width(), BUTTON_HEIGHT),
                                        Sense::hover(),
                                    );
                                    ui.add_space(4.0);
                                    browser_search_field(
                                        ui,
                                        ("git_review_tag_search", kit),
                                        &mut filter_text,
                                        "search tags",
                                    );
                                    let filter = ListFilter::new(&filter_text);
                                    visible_files = files
                                        .iter()
                                        .filter(|file| filter.matches(&file.path))
                                        .collect();
                                    change_list_header(
                                        ui,
                                        header_rect,
                                        &visible_files,
                                        files.len(),
                                        !filter.is_empty(),
                                        &revision_title,
                                    );
                            });
                            ui.separator();
                            if loading.changes {
                                pane_spinner(ui);
                                return;
                            }
                            if visible_files.is_empty() {
                                ui.add_space(10.0);
                                ui.label(
                                    RichText::new(if filter_text.trim().is_empty() {
                                        "No changed tags in this revision."
                                    } else {
                                        "No tags match this search."
                                    })
                                    .color(subtle_dark()),
                                );
                                return;
                            }
                            // A new kit can list thousands of untracked
                            // tags: only the rows in view are drawn.
                            crate::app::ScrollArea::vertical()
                                .id_salt(("git_review_files", kit))
                                .show_rows(ui, TAG_CHANGE_ROW_HEIGHT, visible_files.len(), |ui, rows| {
                                    for &file in &visible_files[rows] {
                                        let selected = selected_path.as_deref()
                                            == Some(file.path.as_str());
                                        let response = tag_change_row(ui, file, game, selected);
                                        if response.double_clicked() {
                                            action = Some(GitReviewAction::OpenFile(
                                                file.path.clone(),
                                            ));
                                        } else if response.clicked() {
                                            action = Some(GitReviewAction::SelectFile(
                                                file.path.clone(),
                                            ));
                                        }
                                    }
                                });
                        });
                        row.col(|ui| {
                            let (before, after) = match selection {
                                GitReviewSelection::Local => ("HEAD", "Working copy"),
                                GitReviewSelection::Commit(_) => ("Before", "After"),
                            };
                            let shown = results.as_ref().filter(|_| !loading.diff);
                            Frame::NONE
                                .inner_margin(egui::Margin {
                                    left: 10,
                                    right: 10,
                                    top: 8,
                                    bottom: 8,
                                })
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        let summary = shown.map(super::diff_summary);
                                        let reserved = shown.map_or(0.0, |_| {
                                            ICON_BUTTON_SIZE.x + ui.spacing().item_spacing.x
                                        }) + summary.as_ref().map_or(0.0, |summary| {
                                            text_width(ui, summary, &FontId::proportional(12.0), subtle_dark())
                                                + ui.spacing().item_spacing.x
                                        });
                                        compare_pane_title(
                                            ui,
                                            selected_path.as_deref(),
                                            (ui.available_width() - reserved).max(0.0),
                                        );
                                        if let (Some(results), Some(summary)) = (shown, summary) {
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    super::diff_menu(ui, results, &mut view, before, after);
                                                    ui.label(
                                                        RichText::new(summary)
                                                            .size(12.0)
                                                            .color(subtle_dark()),
                                                    );
                                                },
                                            );
                                        }
                                    });
                                });
                            ui.separator();
                            if loading.diff {
                                pane_spinner(ui);
                            } else if let Some(results) = results.as_ref() {
                                super::draw_diff(
                                    ui,
                                    results,
                                    &mut view,
                                    super::DiffLabels { before, after },
                                    game,
                                    ("git_review_tag_diff", kit),
                                    None,
                                );
                            } else {
                                ui.label(
                                    RichText::new(
                                        "Choose a tag to inspect its field changes.",
                                    )
                                    .color(subtle_dark()),
                                );
                            }
                        });
                    });
                });
        });

    state.commit_filter = commit_filter;
    state.filter = filter_text;
    state.view = view;
    if let Some(action) = action {
        cx.send(CompareCommand::GitReview { kit, action });
    }
}

impl Baboon {
    /// Carry out what the Git Review pane of `kit` asked for.
    pub(in crate::app) fn apply_git_review_action(&mut self, kit: KitId, action: GitReviewAction, ctx: &egui::Context) {
        let Some(kit_index) = self.model.kit_index(kit) else {
            return;
        };
        let repo = self.views[kit].git_review.repo_root.clone();
        match action {
            GitReviewAction::OpenRepositoryFolder => {
                if let Some(repo) = repo {
                    self.open_folder_in_explorer(&repo, "Repository");
                }
            }
            GitReviewAction::OpenGitHubDesktop => {
                let launcher = recheck_cached(ctx, "github_desktop_launcher", github_desktop_launcher);
                if let (Some(launcher), Some(repo)) = (launcher.as_ref(), repo.as_ref()) {
                    self.model.set_status(match launcher.open(repo) {
                        Ok(()) => Status::info(format!("Opening {} in GitHub Desktop", repo.display())),
                        Err(error) => Status::error(format!("Could not open GitHub Desktop: {error}")),
                    });
                }
            }
            GitReviewAction::Refresh => {
                self.run_git_review_job(kit_index, GitReviewJob::Refresh, ctx);
            }
            GitReviewAction::SelectRevision(selection) => {
                self.run_git_review_job(kit_index, GitReviewJob::SelectRevision(selection), ctx);
            }
            GitReviewAction::SelectFile(path) => {
                self.run_git_review_job(kit_index, GitReviewJob::SelectFile(path), ctx);
            }
            GitReviewAction::OpenFile(path) => {
                self.open_git_review_file(kit_index, &path, ctx);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commit() -> GitCommit {
        GitCommit {
            hash: "9d31cd291ebb8d3e".to_owned(),
            short_hash: "9d31cd2".to_owned(),
            author: "Paddy Tee".to_owned(),
            date: "2026-09-20".to_owned(),
            subject: "Add Git Review search".to_owned(),
        }
    }

    #[test]
    fn commit_filter_matches_title_author_and_hash_case_insensitively() {
        let commit = commit();
        assert!(commit_matches_filter(&commit, &ListFilter::new("git review")));
        assert!(commit_matches_filter(&commit, &ListFilter::new("PADDY")));
        assert!(commit_matches_filter(&commit, &ListFilter::new("9D31CD2")));
        assert!(!commit_matches_filter(&commit, &ListFilter::new("unrelated")));
    }

    #[test]
    fn empty_commit_filter_matches_every_commit() {
        assert!(commit_matches_filter(&commit(), &ListFilter::new("  ")));
    }

    /// The filter is folded once and matches rows either way: by ASCII case
    /// for an ASCII filter, by full lowercasing for any other.
    #[test]
    fn a_list_filter_matches_paths_and_names_in_any_case() {
        let filter = ListFilter::new("  Objects\\Elite ");
        assert!(filter.matches("OBJECTS\\ELITE\\elite.model"));
        assert!(!filter.matches("objects\\brute\\brute.model"));
        let filter = ListFilter::new("ÉMILE");
        assert!(filter.matches("commit by émile"));
        assert!(!filter.matches("commit by emile"));
    }

    #[test]
    fn commit_tooltip_only_shows_truncated_text_without_full_hash() {
        let commit = commit();
        let metadata = "9d31cd2  ·  Paddy Tee  ·  2026-09-20";
        assert_eq!(
            commit_row_tooltip(&commit, &commit.subject, metadata, metadata),
            None
        );
        assert_eq!(
            commit_row_tooltip(&commit, "Add Git…", metadata, metadata),
            Some(commit.subject.clone())
        );
        assert_eq!(
            commit_row_tooltip(&commit, &commit.subject, metadata, "9d31cd2…"),
            Some(metadata.to_owned())
        );
        assert_eq!(
            commit_row_tooltip(&commit, "Add Git…", metadata, "9d31cd2…"),
            Some(format!("{}\n{metadata}", commit.subject))
        );
        assert!(
            !commit_row_tooltip(&commit, "Add Git…", metadata, "9d31cd2…")
                .unwrap()
                .contains(&commit.hash)
        );
    }

    #[test]
    fn changed_tags_header_uses_selected_revision_title() {
        let commit = commit();
        assert_eq!(
            selected_revision_title(&GitReviewSelection::Local, std::slice::from_ref(&commit)),
            "Local Changes"
        );
        assert_eq!(
            selected_revision_title(&GitReviewSelection::Commit(commit.hash.clone()), &[commit],),
            "Add Git Review search"
        );
    }

    #[test]
    fn change_summary_groups_git_statuses() {
        let files = ['A', '?', 'M', 'R', 'D']
            .into_iter()
            .map(|status| GitReviewFile {
                status: status.to_string(),
                path: format!("{status}.tag"),
                group_tag: 0,
                from: None,
            })
            .collect::<Vec<_>>();
        let counts = change_counts(&files);
        assert_eq!(counts.added, 2);
        assert_eq!(counts.modified, 1);
        assert_eq!(counts.moved, 1, "a rename counts as a move, with its own icon");
        assert_eq!(counts.removed, 1);
        let renamed = GitReviewFile {
            status: "R100".to_owned(),
            path: "R100.tag".to_owned(),
            group_tag: 0,
            from: None,
        };
        assert!(matches!(change_icon(renamed.change_kind()), ButtonIcon::ChangeMoved));
    }
}
