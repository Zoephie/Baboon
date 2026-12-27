//! The rows and boxes the review windows share (Bulk Rename, Delete, Move
//! and Copy, Rename, Port Tags, the reference explorer): item and link rows,
//! the References to Fix and scripts boxes, the rename table and the folder
//! and tag bands.

use super::*;
use crate::core::script_paths::{ChangeKind, Outcome, ScriptImpact, ScriptReport};

const ROW_ICON_SIZE: f32 = 18.0;
const REFERENCE_ROW_HEIGHT: f32 = 28.0;
pub(in crate::app) const PREVIEW_ROW_HEIGHT: f32 = 32.0;
pub(in crate::app) const ITEM_ROW_HEIGHT: f32 = 32.0;

/// The corners of every Rename and Delete box, matching the tables'.
pub(in crate::app) const BOX_RADIUS: u8 = crate::app::editor::fields::FOUNDATION_CONTAINER_RADIUS as u8;

/// The note under References to Fix when renamed folders hold tags: their
/// paths change too. `within` names the folders, e.g. "renamed folders".
pub(in crate::app) fn folder_tags_note(tags: usize, within: &str) -> String {
    if tags == 1 {
        format!("Includes references to 1 tag within {within} that will now have a new path.")
    } else {
        format!("Includes references to {tags} tags within {within} that will now have new paths.")
    }
}

/// The height a references box needs to show `rows` rows without scrolling,
/// capped at `max`: its title, its notes, and the rows.
pub(in crate::app) fn references_box_height(rows: usize, notes: usize, max: f32) -> f32 {
    let title = 52.0 + notes as f32 * 40.0;
    (title + rows as f32 * REFERENCE_ROW_HEIGHT).min(max)
}

/// The Rename windows' references title: "N References to Fix".
pub(in crate::app) fn references_to_fix_title(count: usize) -> String {
    match count {
        0 => "No References to Fix".to_owned(),
        1 => "1 Reference to Fix".to_owned(),
        count => format!("{count} References to Fix"),
    }
}

/// The Delete windows' references title: the tags a delete leaves pointing
/// at something missing.
pub(in crate::app) fn missing_references_title(count: usize) -> String {
    match count {
        0 => "No Tags Will Have Missing References".to_owned(),
        1 => "1 Tag Will Have Missing References".to_owned(),
        count => format!("{count} Tags Will Have Missing References"),
    }
}

/// One item as a row: its icon, then its path with the folder muted.
pub(in crate::app) fn draw_item_row(
    ui: &mut Ui,
    icon: RowIcon,
    game: Option<GameId>,
    path: &str,
    height: f32,
) {
    let (row, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::hover());
    paint_item_row(ui, row, Some(response), icon, game, path);
}

/// [`draw_item_row`] as a button: it highlights under the pointer, and
/// `hint` follows the path in its tooltip. True when clicked.
pub(in crate::app) fn draw_link_row(
    ui: &mut Ui,
    icon: RowIcon,
    game: Option<GameId>,
    path: &str,
    hint: &str,
    height: f32,
) -> bool {
    let (row, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::click());
    if response.hovered() {
        ui.painter().rect_filled(
            row,
            ui.visuals().widgets.hovered.corner_radius,
            ui.visuals().widgets.hovered.weak_bg_fill,
        );
    }
    let clicked = response.clicked();
    // Built only while hovered, not for every visible row every frame.
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_ui(|ui| {
            ui.label(path);
            ui.label(hint);
        });
    paint_item_row(ui, row, None, icon, game, path);
    clicked
}

/// Paint a row's icon, path and divider. `response`, when given, gets the
/// whole path as its tooltip if the path had to be shortened.
fn paint_item_row(
    ui: &mut Ui,
    row: egui::Rect,
    response: Option<egui::Response>,
    icon: RowIcon,
    game: Option<GameId>,
    path: &str,
) {
    let icon_rect = egui::Rect::from_center_size(
        egui::pos2(row.left() + 18.0, row.center().y),
        Vec2::splat(ROW_ICON_SIZE),
    );
    match icon {
        RowIcon::Folder => {
            paint_button_icon_at(ui, ButtonIcon::FolderClosed, icon_rect, text_dark())
        }
        RowIcon::Tag(group) => paint_tag_icon_at(ui, group, game, icon_rect),
    }
    let text = egui::Rect::from_min_max(egui::pos2(icon_rect.right() + 10.0, row.top()), row.max);
    if crate::app::compare::tag_compare::paint_path_label(ui, path, text)
        && let Some(response) = response
    {
        response.on_hover_text(path);
    }
    ui.painter().hline(
        row.x_range(),
        row.bottom() - 0.5,
        Stroke::new(1.0, foundation_block_edge()),
    );
}

/// The boxed list of referring tags shared by the Rename and Delete windows:
/// `title`, any notes, then each referring tag with its icon and a muted
/// folder path, then each affected script, scrolling within `height`. `rows`
/// are display paths and tag groups. The title counts both; build it with
/// [`ScriptRows::total`].
pub(in crate::app) fn draw_references_box(
    ui: &mut Ui,
    title: &str,
    rows: &[(impl AsRef<str>, u32)],
    scripts: &ScriptRows,
    notes: &[String],
    game: Option<GameId>,
    height: f32,
) {
    // Borrowed, not collected: this draws every frame the dialog is open.
    boxed_rows(
        ui,
        BoxedList { id: "rename_references", title, height },
        notes.iter().chain(&scripts.notes),
        scripts.checking,
        rows.len() + scripts.rows.len(),
        |ui, row| match rows.get(row) {
            Some((path, group)) => draw_item_row(
                ui,
                RowIcon::Tag(Some(*group)),
                game,
                path.as_ref(),
                REFERENCE_ROW_HEIGHT,
            ),
            None => draw_script_row(ui, &scripts.rows[row - rows.len()], game),
        },
    );
}

/// The scripts a references box lists after its tags, and the notes about
/// them. Empty when no script is affected.
#[derive(Clone, Debug, Default, PartialEq)]
pub(in crate::app) struct ScriptRows {
    pub rows: Vec<ScriptRow>,
    pub notes: Vec<String>,
    /// The check is still running: the box shows a spinner, and the window
    /// holds its Rename or Delete button until it finishes.
    pub checking: bool,
}

/// One affected script.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct ScriptRow {
    /// `scenarios\solo\03a\scripts\03a_mission.hsc`, folder muted when drawn.
    pub path: String,
    /// "12 paths", at the right.
    pub count: String,
    /// "· 3 can't fix" after the count, in the error colour.
    pub problem: Option<String>,
    /// The affected lines, shown on hover.
    pub tooltip: String,
}

/// How many lines a script row's tooltip lists before "+N more".
const SCRIPT_TOOLTIP_LINES: usize = 20;

impl ScriptRows {
    /// The line beside the spinner while the script check runs.
    pub const CHECKING: &'static str = "Checking scripts…";
    /// The hint on a Rename or Delete button held for the check.
    pub const WAITING: &'static str = "Available once the script check finishes.";

    /// A box's row count: its tags plus these scripts.
    pub fn total(&self, tags: usize) -> usize {
        tags + self.rows.len()
    }

    /// How many lines these add under the box's title: the notes, and the
    /// spinner while checking.
    pub fn note_lines(&self) -> usize {
        self.notes.len() + usize::from(self.checking)
    }

    /// The rows for `report`, or (`None`) a spinner while scripts are still
    /// being checked. Games whose scripts Baboon does not check get the note
    /// saying so instead.
    pub fn new(game: Option<GameId>, kind: ChangeKind, report: Option<&ScriptReport>) -> Self {
        use crate::core::script_paths::{NOT_CHECKED_NOTE, ScriptSupport, script_support};
        match script_support(game) {
            None => return Self::default(),
            Some(ScriptSupport::NotChecked) => {
                return Self {
                    rows: Vec::new(),
                    notes: vec![NOT_CHECKED_NOTE.to_owned()],
                    checking: false,
                };
            }
            Some(ScriptSupport::Checked) => {}
        }
        let Some(report) = report else {
            return Self {
                rows: Vec::new(),
                notes: Vec::new(),
                checking: true,
            };
        };
        let rows: Vec<_> = report
            .scripts
            .iter()
            .map(|script| script_row(script, kind))
            .collect();
        let mut notes = if rows.is_empty() {
            Vec::new()
        } else if kind == ChangeKind::Delete {
            vec!["These scripts won't compile until the paths are fixed, so their missions load without scripts.".to_owned()]
        } else {
            vec!["Scripts are updated in their .hsc file in data\\ and in the copy saved in their scenario.".to_owned()]
        };
        if let Some(note) = unreadable_scripts_note(&report.unreadable) {
            notes.push(note);
        }
        Self {
            rows,
            notes,
            checking: false,
        }
    }
}

/// The note for script files and tags the check could not read, naming the
/// first: nothing in them was checked, so their paths may still break.
fn unreadable_scripts_note(unreadable: &[(std::path::PathBuf, String)]) -> Option<String> {
    let ((first, error), rest) = unreadable.split_first()?;
    let more = match rest.len() {
        0 => String::new(),
        1 => " and 1 more".to_owned(),
        count => format!(" and {count} more"),
    };
    Some(format!(
        "Not checked, could not be read: {}{more} ({error}). Their paths may still break.",
        first.display()
    ))
}

fn plural_paths(count: usize) -> String {
    if count == 1 {
        "1 path".to_owned()
    } else {
        format!("{count} paths")
    }
}

fn script_row(script: &ScriptImpact, kind: ChangeKind) -> ScriptRow {
    let (main, problem) = match kind {
        ChangeKind::Rename => (Outcome::Fixed, Outcome::CantFix),
        ChangeKind::Delete => (Outcome::Missing, Outcome::MayBreak),
    };
    let problems = script.count(problem);
    let problem = (problems > 0).then(|| match kind {
        ChangeKind::Rename => format!("· {problems} can't fix"),
        ChangeKind::Delete => format!("· {problems} may break"),
    });
    let mut tooltip = vec![script.path()];
    for hit in script.hits.iter().take(SCRIPT_TOOLTIP_LINES) {
        let what = match (hit.outcome, &hit.new) {
            (Outcome::Fixed, Some(new)) => format!("{} → {new}", hit.old),
            (Outcome::Fixed, None) => format!("{} (updated to the new path)", hit.old),
            (Outcome::CantFix, _) => {
                format!("{} — can't fix: it could mean more than one tag", hit.old)
            }
            (Outcome::Missing, _) => format!("{} — missing", hit.old),
            (Outcome::MayBreak, _) => format!(
                "{} — may be missing: it could mean more than one tag",
                hit.old
            ),
        };
        let expected = hit
            .expected
            .as_deref()
            .map(|expected| format!(" ({expected})"))
            .unwrap_or_default();
        tooltip.push(format!("Line {}: {what}{expected}", hit.line));
    }
    if script.hits.len() > SCRIPT_TOOLTIP_LINES {
        tooltip.push(format!(
            "+{} more",
            script.hits.len() - SCRIPT_TOOLTIP_LINES
        ));
    }
    ScriptRow {
        path: script.path(),
        count: plural_paths(script.count(main)),
        problem,
        tooltip: tooltip.join("\n"),
    }
}

/// The script source tag group, for the script rows' icon.
const SCRIPT_GROUP: u32 = u32::from_be_bytes(*b"hsc*");

/// A script as a row: the script icon, its path with the folder muted, and
/// how many of its paths change at the right. Hover lists the lines.
fn draw_script_row(ui: &mut Ui, script: &ScriptRow, game: Option<GameId>) {
    let (row, response) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), REFERENCE_ROW_HEIGHT),
        Sense::hover(),
    );
    let icon_rect = egui::Rect::from_center_size(
        egui::pos2(row.left() + 18.0, row.center().y),
        Vec2::splat(ROW_ICON_SIZE),
    );
    paint_tag_icon_at(ui, Some(SCRIPT_GROUP), game, icon_rect);
    let font = egui::TextStyle::Body.resolve(ui.style());
    let mut right = row.right() - 8.0;
    if let Some(problem) = &script.problem {
        let galley =
            ui.painter()
                .layout_no_wrap(problem.clone(), font.clone(), ui.visuals().error_fg_color);
        right -= galley.size().x;
        ui.painter().galley(
            egui::pos2(right, row.center().y - galley.size().y * 0.5),
            galley,
            ui.visuals().error_fg_color,
        );
        right -= 6.0;
    }
    let galley = ui
        .painter()
        .layout_no_wrap(script.count.clone(), font, subtle_dark());
    right -= galley.size().x;
    ui.painter().galley(
        egui::pos2(right, row.center().y - galley.size().y * 0.5),
        galley,
        subtle_dark(),
    );
    let text = egui::Rect::from_min_max(
        egui::pos2(icon_rect.right() + 10.0, row.top()),
        egui::pos2(right - 12.0, row.bottom()),
    );
    crate::app::compare::tag_compare::paint_path_label(ui, &script.path, text);
    response.on_hover_text(&script.tooltip);
    ui.painter().hline(
        row.x_range(),
        row.bottom() - 0.5,
        Stroke::new(1.0, foundation_block_edge()),
    );
}

/// The same box for a mix of folders and files, such as the items a bulk
/// delete removes. `id` keeps its scroll position apart from other boxes.
pub(in crate::app) fn draw_items_box(
    ui: &mut Ui,
    id: &str,
    title: &str,
    rows: &[(String, RowIcon)],
    notes: &[String],
    game: Option<GameId>,
    height: f32,
) {
    boxed_rows(
        ui,
        BoxedList { id, title, height },
        notes,
        false,
        rows.len(),
        |ui, row| {
            let (path, icon) = &rows[row];
            draw_item_row(ui, *icon, game, path, REFERENCE_ROW_HEIGHT);
        },
    );
}

/// What a boxed list is: the id that keeps its scroll position apart from
/// other boxes, its title, and the height it scrolls within.
#[derive(Clone, Copy)]
pub(in crate::app) struct BoxedList<'a> {
    pub(in crate::app) id: &'a str,
    pub(in crate::app) title: &'a str,
    pub(in crate::app) height: f32,
}

/// The same box with each tag as a [`draw_link_row`] button. The index of
/// the row clicked, if any.
pub(in crate::app) fn draw_links_box(
    ui: &mut Ui,
    list: BoxedList<'_>,
    notes: &[String],
    rows: &[(String, u32)],
    hint: &str,
    game: Option<GameId>,
) -> Option<usize> {
    let mut clicked = None;
    boxed_rows(
        ui,
        list,
        notes,
        false,
        rows.len(),
        |ui, row| {
            let (path, group) = &rows[row];
            if draw_link_row(
                ui,
                RowIcon::Tag(Some(*group)),
                game,
                path,
                hint,
                REFERENCE_ROW_HEIGHT,
            ) {
                clicked = Some(row);
            }
        },
    );
    clicked
}

fn boxed_rows<'n>(
    ui: &mut Ui,
    list: BoxedList<'_>,
    notes: impl IntoIterator<Item = &'n String>,
    checking: bool,
    rows: usize,
    mut draw: impl FnMut(&mut Ui, usize),
) {
    let BoxedList { id, title, height } = list;
    rename_box(ui, height, |ui| {
        ui.add_space(4.0);
        ui.label(RichText::new(title).strong());
        for note in notes {
            ui.label(RichText::new(note).italics().color(subtle_dark()));
        }
        if checking {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(12.0));
                ui.label(
                    RichText::new(ScriptRows::CHECKING)
                        .italics()
                        .color(subtle_dark()),
                );
            });
        }
        ui.add_space(4.0);
        if rows == 0 {
            return;
        }
        // `show_rows` sizes its content from the spacing in force here, so
        // zero it first or a list that fits still scrolls.
        ui.spacing_mut().item_spacing.y = 0.0;
        ScrollArea::vertical()
            .id_salt(id)
            .auto_shrink([false, false])
            .show_rows(ui, REFERENCE_ROW_HEIGHT, rows, |ui, visible| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for row in visible {
                    draw(ui, row);
                }
            });
    });
}

/// Rename and Delete windows inset their content this far from the window's
/// sides.
pub(in crate::app) const CONTENT_SIDE_PADDING: i8 = 20;

/// The body of a Rename or Delete window, between its header and its footer
/// buttons, inset [`CONTENT_SIDE_PADDING`] from the window's sides.
pub(in crate::app) fn padded_body<R>(ui: &mut Ui, contents: impl FnOnce(&mut Ui) -> R) -> R {
    let margin = ui.spacing().window_margin;
    let side = |window: i8| (CONTENT_SIDE_PADDING - window).max(0);
    egui::Frame::NONE
        .inner_margin(egui::Margin {
            left: side(margin.left),
            right: side(margin.right),
            top: 0,
            bottom: 0,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            contents(ui)
        })
        .inner
}

/// What a review row's icon shows: the browser's closed folder, or a tag
/// group's own icon.
#[derive(Clone, Copy)]
pub(in crate::app) enum RowIcon {
    Folder,
    Tag(Option<u32>),
}

/// The Original | Rename heading of a rename table `width` wide. Where the
/// Rename column starts, from the table's left edge.
pub(in crate::app) fn rename_table_header(ui: &mut Ui, width: f32) -> f32 {
    let column = (width / 2.0).floor();
    let (header, _) =
        ui.allocate_exact_size(Vec2::new(width, TABLE_HEADER_HEIGHT + 6.0), Sense::hover());
    for (offset, title) in [(0.0, "Original"), (column, "Rename")] {
        ui.painter().text(
            header.left_center() + Vec2::new(offset + 8.0, 0.0),
            egui::Align2::LEFT_CENTER,
            title,
            table_header_font(ui),
            subtle_dark(),
        );
    }
    ui.painter().vline(
        header.left() + column,
        header.y_range(),
        Stroke::new(1.0, foundation_block_edge()),
    );
    paint_table_header_rule(ui, header);
    column
}

/// The two names a rename table row shows: the original, with its hover
/// text, and the result in `color` (blue when it changes, red for a problem).
#[derive(Clone, Copy)]
pub(in crate::app) struct RenameCells<'a> {
    pub(in crate::app) original: &'a str,
    pub(in crate::app) original_hover: &'a str,
    pub(in crate::app) renamed: &'a str,
    pub(in crate::app) color: Color32,
}

/// One row of a rename table: the icon and original name, then the result.
pub(in crate::app) fn rename_table_row(
    ui: &mut Ui,
    width: f32,
    column: f32,
    icon: RowIcon,
    game: Option<GameId>,
    cells: RenameCells<'_>,
) {
    let RenameCells { original, original_hover, renamed, color } = cells;
    let (line, _) = ui.allocate_exact_size(Vec2::new(width, PREVIEW_ROW_HEIGHT), Sense::hover());
    let icon_rect = egui::Rect::from_center_size(
        egui::pos2(line.left() + 8.0 + ROW_ICON_SIZE * 0.5, line.center().y),
        Vec2::splat(ROW_ICON_SIZE),
    );
    match icon {
        RowIcon::Folder => {
            paint_button_icon_at(ui, ButtonIcon::FolderClosed, icon_rect, text_dark())
        }
        RowIcon::Tag(group) => paint_tag_icon_at(ui, group, game, icon_rect),
    }
    let cells = [
        (
            egui::Rect::from_min_max(
                egui::pos2(icon_rect.right() + 10.0, line.top()),
                egui::pos2(line.left() + column - 4.0, line.bottom()),
            ),
            original,
            text_dark(),
            original_hover,
        ),
        (
            egui::Rect::from_min_max(
                egui::pos2(line.left() + column + 8.0, line.top()),
                egui::pos2(line.right() - 4.0, line.bottom()),
            ),
            renamed,
            color,
            renamed,
        ),
    ];
    for (rect, text, color, hover) in cells {
        let mut cell = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rect)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        cell.add(egui::Label::new(RichText::new(text).color(color)).truncate())
            .on_hover_text(hover);
    }
    ui.painter().hline(
        line.x_range(),
        line.bottom() - 0.5,
        Stroke::new(1.0, foundation_block_edge()),
    );
}

/// Display paths with their tag groups, read from each path as `game` names
/// its tags.
///
/// The paths are borrowed: a window builds these rows every frame it draws,
/// and a widely referenced shader has hundreds of referrers.
pub(in crate::app) fn referrer_rows<'a>(
    paths: &'a [String],
    names: &crate::core::format::TagNameIndex,
    game: Option<GameId>,
) -> Vec<(&'a str, u32)> {
    let naming = crate::core::group_folders::TagNaming::of(game);
    paths
        .iter()
        .map(|path| {
            let group = naming.group_name(path).and_then(|name| names.group_tag_for(name)).unwrap_or(0);
            (path.as_str(), group)
        })
        .collect()
}

/// The outlined, rounded containers that hold the references and the preview.
pub(in crate::app) fn rename_box(ui: &mut Ui, height: f32, contents: impl FnOnce(&mut Ui)) {
    framed_box(ui, height, egui::CornerRadius::same(BOX_RADIUS), contents);
}

pub(in crate::app) fn framed_box(
    ui: &mut Ui,
    height: f32,
    radius: egui::CornerRadius,
    contents: impl FnOnce(&mut Ui),
) {
    egui::Frame::NONE
        .stroke(Stroke::new(1.0, foundation_block_edge()))
        .corner_radius(radius)
        .inner_margin(egui::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_height((height - 16.0).max(0.0));
            contents(ui);
        });
}

/// `folder` on a band running edge to edge under a window's header, as Bulk
/// Rename shows the folder it renames in and Move the folder it moves to.
pub(in crate::app) fn draw_folder_band(ui: &mut Ui, folder: &str) {
    draw_band(ui, folder, |ui, icon| {
        paint_button_icon_at(ui, ButtonIcon::FolderOpen, icon, text_dark())
    });
}

/// The same band for one tag, led by its group's icon, as the Content
/// Explorer shows the tag it is exploring.
pub(in crate::app) fn draw_tag_band(ui: &mut Ui, group: u32, game: Option<GameId>, path: &str) {
    draw_band(ui, path, |ui, icon| {
        paint_tag_icon_at(ui, Some(group), game, icon)
    });
}

fn draw_band(ui: &mut Ui, path: &str, paint_icon: impl FnOnce(&Ui, egui::Rect)) {
    let (band, response) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 36.0), Sense::hover());
    let margin = ui.spacing().window_margin;
    let fill = egui::Rect::from_min_max(
        egui::pos2(
            band.left() - f32::from(margin.left),
            band.top() - ui.spacing().item_spacing.y * 0.5,
        ),
        egui::pos2(band.right() + f32::from(margin.right), band.bottom()),
    );
    ui.painter().rect_filled(fill, 0.0, foundation_group_bg());
    let icon = egui::Rect::from_center_size(
        egui::pos2(band.left() + 2.0 + ROW_ICON_SIZE * 0.5, band.center().y),
        Vec2::splat(ROW_ICON_SIZE),
    );
    paint_icon(ui, icon);
    let text = egui::Rect::from_min_max(egui::pos2(icon.right() + 10.0, band.top()), band.max);
    // A path cut short to fit is read whole on hover.
    if crate::app::compare::tag_compare::paint_path_label(ui, path, text) {
        response.on_hover_text(path);
    }
}

/// `folder` as a display path under the tags root, or the root's own name.
pub(in crate::app) fn folder_display(folder: &Path, root: &Path) -> String {
    match crate::core::tag_key::rel_within(folder, root) {
        Some(relative) if !relative.is_empty() => relative,
        _ => root
            .file_name()
            .unwrap_or(root.as_os_str())
            .to_string_lossy()
            .into_owned(),
    }
}
