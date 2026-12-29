//! Saved layouts for the previews' panes (`pane_grid`): each kind of
//! preview (the level view, the Model Preview, the HUD Preview and a
//! bitmap's Sequences) keeps
//! its own named layouts and its own default, in the preferences. A layout
//! holds where every tab is, the sides' widths, the panes' heights, the tab
//! picked in each pane, which sides are folded and, for the level view, the
//! cards hidden.
//!
//! A preview tab shows its layout in a Layout menu ([`draw_layout_menu`]):
//! the built-in Standard first, then the saved ones. Picking one applies it;
//! rearranging after that marks it changed, and only Save writes it. A new
//! tab opens on its kind's default.
//!
//! What the user saved lives in egui's memory while the app runs
//! ([`load_once`], [`take_changed`]), and in the preferences between runs.

use eframe::egui;
use eframe::egui::Ui;
use serde_json::{Value, json};

use super::ButtonIcon;
use super::pane_grid::Side;
use super::button_icons::{
    button_icon_image, chevron_room, close_menu, fixed_width_icon_text_menu_button, icon_dropdown_button, icon_text_button, menu_config,
};
use super::style::{BUTTON_HEIGHT, BUTTON_ICON_SIZE, subtle_dark, text_dark};

/// The menu row along a preview page's top, over its panes, which opens
/// with the Layout menu.
pub(in crate::app) const MENU_STRIP_HEIGHT: f32 = 28.0;

/// `page`'s menu row, and what is left under it, a small gap below.
pub(in crate::app) fn split_menu_strip(page: egui::Rect) -> (egui::Rect, egui::Rect) {
    let bottom = (page.top() + MENU_STRIP_HEIGHT).min(page.bottom());
    let menus = egui::Rect::from_min_max(page.min, egui::pos2(page.right(), bottom));
    let below = egui::Rect::from_min_max(egui::pos2(page.left(), (bottom + 4.0).min(page.bottom())), page.max);
    (menus, below)
}

/// Draws the Layout menu first in the menu row `menus`.
pub(in crate::app) fn draw_in_menu_strip<R>(ui: &mut Ui, menus: egui::Rect, salt: &str, draw: impl FnOnce(&mut Ui) -> R) -> R {
    let mut child = ui.new_child(
        egui::UiBuilder::new().id_salt(salt).max_rect(menus).layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    child.spacing_mut().item_spacing.x = 2.0;
    draw(&mut child)
}

/// Which preview a layout is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::app) enum LayoutKind {
    Level,
    Model,
    Hud,
    Bitmap,
}

impl LayoutKind {
    /// Whether the page has a row along its bottom: the Model Preview's
    /// Animation Player.
    fn has_bottom_row(self) -> bool {
        self == Self::Model
    }

    /// Its sides as Standard has them, every tab at home, before Standard
    /// was ever laid out to read them from.
    fn standard_sides(self) -> [SideShape; 2] {
        let open = SideShape::Open { split: false };
        match self {
            Self::Level | Self::Hud => [open, open],
            Self::Model | Self::Bitmap => [SideShape::None, open],
        }
    }

    const ALL: [Self; 4] = [Self::Level, Self::Model, Self::Hud, Self::Bitmap];

    fn key(self) -> &'static str {
        match self {
            Self::Level => "level",
            Self::Model => "model",
            Self::Hud => "hud",
            Self::Bitmap => "bitmap",
        }
    }
}

/// One pane, as saved: its tabs by id.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct SavedPane {
    pub(in crate::app) tabs: Vec<String>,
    pub(in crate::app) current: Option<String>,
    pub(in crate::app) share: f32,
}

/// One side, as saved.
#[derive(Clone, Debug, PartialEq, Default)]
pub(in crate::app) struct SavedColumn {
    pub(in crate::app) width: f32,
    pub(in crate::app) folded: Option<bool>,
    pub(in crate::app) panes: Vec<SavedPane>,
}

/// A page's panes as saved, `[left, right]`.
#[derive(Clone, Debug, PartialEq, Default)]
pub(in crate::app) struct Arrangement {
    pub(in crate::app) columns: [SavedColumn; 2],
    /// Cards the page hides (the level view's), sorted.
    pub(in crate::app) hidden: Vec<String>,
}

/// One side of a layout as its icon draws it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::app) enum SideShape {
    /// No panes there.
    None,
    /// Open, `split` when it stacks more than one pane.
    Open { split: bool },
    /// Folded to its strips.
    Folded { split: bool },
}

impl SideShape {
    /// A side with `panes` panes that have tabs, folded or not.
    pub(in crate::app) fn of(panes: usize, folded: bool) -> Self {
        let split = panes > 1;
        match (panes, folded) {
            (0, _) => Self::None,
            (_, true) => Self::Folded { split },
            (_, false) => Self::Open { split },
        }
    }
}

/// A layout as the Layout menu's icon draws it: its sides, `[left, right]`,
/// and whether the page has a row along the bottom.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::app) struct LayoutShape {
    pub(in crate::app) sides: [SideShape; 2],
    pub(in crate::app) bottom: bool,
}

impl LayoutShape {
    /// The icon, in a 16 × 16 box, inked in `currentColor`: the picture's
    /// frame, a folded side as a line of its own a pixel outside it, an
    /// open side as a column inside it, a split side halved, and the
    /// bottom row under them. Lines sit on half pixels, so each is one
    /// pixel wide.
    pub(in crate::app) fn svg(self) -> String {
        let [left_side, right_side] = self.sides;
        let (top, bottom) = (2.0_f32, 14.0_f32);
        // The frame's edges, in from the folded strips.
        let mut left = 1.5_f32;
        let mut right = 14.5_f32;
        let mut path = String::new();
        use std::fmt::Write as _;
        let strip = |path: &mut String, x: f32, split: bool| {
            // Split, broken by a pixel's gap halfway down.
            if split {
                let _ = write!(path, "M{x} {top}V7M{x} 8V{bottom}");
            } else {
                let _ = write!(path, "M{x} {top}V{bottom}");
            }
        };
        if let SideShape::Folded { split } = left_side {
            strip(&mut path, left, split);
            left += 2.0;
        }
        if let SideShape::Folded { split } = right_side {
            strip(&mut path, right, split);
            right -= 2.0;
        }
        // The open sides' columns stop at the bottom row's line.
        let floor = if self.bottom { 10.0 } else { 13.0 };
        if self.bottom {
            let _ = write!(path, "M{} 10.5H{}", left + 0.5, right - 0.5);
        }
        // A split's line on the middle row of the column's inside.
        let rows = floor as i32 - 3;
        let middle = 3.0 + ((rows - 1) / 2) as f32 + 0.5;
        if let SideShape::Open { split } = left_side {
            let x = left + 3.0;
            let _ = write!(path, "M{x} 3V{floor}");
            if split {
                let _ = write!(path, "M{} {middle}H{x}", left + 0.5);
            }
        }
        if let SideShape::Open { split } = right_side {
            let x = right - 3.0;
            let _ = write!(path, "M{x} 3V{floor}");
            if split {
                let _ = write!(path, "M{x} {middle}H{}", right - 0.5);
            }
        }
        let width = right - left;
        let lines = if path.is_empty() { String::new() } else { format!("<path d=\"{path}\" stroke=\"currentColor\"/>") };
        format!(
            "<svg width=\"16\" height=\"16\" viewBox=\"0 0 16 16\" fill=\"none\" xmlns=\"http://www.w3.org/2000/svg\">\
             <rect x=\"{left}\" y=\"2.5\" width=\"{width}\" height=\"11\" rx=\"1.5\" stroke=\"currentColor\"/>{lines}</svg>"
        )
    }
}

impl Arrangement {
    /// Its sides, as its icon draws them.
    fn sides(&self) -> [SideShape; 2] {
        self.columns.each_ref().map(|column| {
            SideShape::of(column.panes.iter().filter(|pane| !pane.tabs.is_empty()).count(), column.folded == Some(true))
        })
    }
}

/// A layout the user saved.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct NamedLayout {
    pub(in crate::app) name: String,
    pub(in crate::app) arrangement: Arrangement,
}

/// One kind's layouts.
#[derive(Clone, Debug, PartialEq, Default)]
pub(in crate::app) struct KindLayouts {
    pub(in crate::app) layouts: Vec<NamedLayout>,
    /// The one a new tab opens on; `None` for Standard.
    pub(in crate::app) default: Option<String>,
}

impl KindLayouts {
    fn find(&self, name: &str) -> Option<&NamedLayout> {
        self.layouts.iter().find(|layout| layout.name == name)
    }

    fn save(&mut self, name: &str, arrangement: Arrangement) {
        match self.layouts.iter_mut().find(|layout| layout.name == name) {
            Some(layout) => layout.arrangement = arrangement,
            None => self.layouts.push(NamedLayout { name: name.to_owned(), arrangement }),
        }
    }

    fn delete(&mut self, name: &str) {
        self.layouts.retain(|layout| layout.name != name);
        if self.default.as_deref() == Some(name) {
            self.default = None;
        }
    }

    fn rename(&mut self, from: &str, to: &str) {
        if let Some(layout) = self.layouts.iter_mut().find(|layout| layout.name == from) {
            to.clone_into(&mut layout.name);
        }
        if self.default.as_deref() == Some(from) {
            self.default = Some(to.to_owned());
        }
    }
}

/// Every kind's layouts: what the preferences keep.
#[derive(Clone, Debug, PartialEq, Default)]
pub(in crate::app) struct PreviewLayouts {
    pub(in crate::app) kinds: [KindLayouts; 4],
}

impl PreviewLayouts {
    pub(in crate::app) fn of(&self, kind: LayoutKind) -> &KindLayouts {
        &self.kinds[kind as usize]
    }

    fn of_mut(&mut self, kind: LayoutKind) -> &mut KindLayouts {
        &mut self.kinds[kind as usize]
    }

    /// As the preferences write it.
    pub(in crate::app) fn to_json(&self) -> Value {
        let kinds = LayoutKind::ALL.iter().map(|kind| {
            let held = self.of(*kind);
            let layouts: Vec<Value> = held
                .layouts
                .iter()
                .map(|layout| {
                    let columns: Vec<Value> = layout.arrangement.columns.iter().map(column_json).collect();
                    json!({ "name": layout.name, "hidden": layout.arrangement.hidden, "columns": columns })
                })
                .collect();
            (kind.key().to_owned(), json!({ "default": held.default, "layouts": layouts }))
        });
        Value::Object(kinds.collect())
    }

    /// As the preferences read it: anything malformed is left out.
    pub(in crate::app) fn from_json(value: Option<&Value>) -> Self {
        let mut layouts = Self::default();
        let Some(value) = value else {
            return layouts;
        };
        for kind in LayoutKind::ALL {
            let Some(held) = value.get(kind.key()) else { continue };
            let into = layouts.of_mut(kind);
            for layout in held.get("layouts").and_then(Value::as_array).into_iter().flatten() {
                let Some(name) = layout.get("name").and_then(Value::as_str).filter(|name| !name.is_empty()) else { continue };
                let columns = layout.get("columns").and_then(Value::as_array);
                let column = |at: usize| columns.and_then(|columns| columns.get(at)).map(read_column).unwrap_or_default();
                let mut hidden: Vec<String> = strings(layout.get("hidden"));
                hidden.sort();
                into.save(name, Arrangement { columns: [column(0), column(1)], hidden });
            }
            into.default = held.get("default").and_then(Value::as_str).filter(|name| into.find(name).is_some()).map(str::to_owned);
        }
        layouts
    }
}

fn column_json(column: &SavedColumn) -> Value {
    let panes: Vec<Value> = column
        .panes
        .iter()
        .map(|pane| json!({ "tabs": pane.tabs, "current": pane.current, "share": pane.share }))
        .collect();
    json!({ "width": column.width, "folded": column.folded, "panes": panes })
}

fn read_column(value: &Value) -> SavedColumn {
    let number = |value: Option<&Value>| value.and_then(Value::as_f64).map(|number| number as f32).filter(|number| number.is_finite());
    let panes = value.get("panes").and_then(Value::as_array).into_iter().flatten().map(|pane| SavedPane {
        tabs: strings(pane.get("tabs")),
        current: pane.get("current").and_then(Value::as_str).map(str::to_owned),
        share: number(pane.get("share")).filter(|share| *share > 0.0).unwrap_or(1.0),
    });
    SavedColumn {
        width: number(value.get("width")).unwrap_or(0.0),
        folded: value.get("folded").and_then(Value::as_bool),
        panes: panes.filter(|pane| !pane.tabs.is_empty()).collect(),
    }
}

fn strings(value: Option<&Value>) -> Vec<String> {
    value.and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect()
}

/// The layouts in egui's memory, and whether they changed since the
/// preferences last took them.
#[derive(Clone, Default)]
struct Library {
    layouts: PreviewLayouts,
    loaded: bool,
    changed: bool,
    /// Each rename this session, `(kind, from, to)`, in order: a page that
    /// showed a layout under its old name follows it to the new one.
    renamed: Vec<(LayoutKind, String, String)>,
}

fn library_id() -> egui::Id {
    egui::Id::unique("pane_layouts_library")
}

fn with_library<R>(ctx: &egui::Context, f: impl FnOnce(&mut Library) -> R) -> R {
    ctx.data_mut(|data| f(data.get_temp_mut_or_default::<Library>(library_id())))
}

/// Takes the preferences' layouts, the first time only: from then on egui's
/// memory holds them, and [`take_changed`] hands back what changed.
pub(in crate::app) fn load_once(ctx: &egui::Context, saved: &PreviewLayouts) {
    with_library(ctx, |library| {
        if !library.loaded {
            library.layouts = saved.clone();
            library.loaded = true;
        }
    });
}

/// The layouts, once they changed, for the preferences to keep.
pub(in crate::app) fn take_changed(ctx: &egui::Context) -> Option<PreviewLayouts> {
    with_library(ctx, |library| std::mem::take(&mut library.changed).then(|| library.layouts.clone()))
}

/// Which layout a page shows, kept with the page.
#[derive(Clone, Debug, PartialEq, Default)]
pub(in crate::app) struct LayoutPick {
    /// The saved layout picked last; `None` for Standard.
    name: Option<String>,
    /// The page as it was laid out just after that pick: anything else is
    /// a change. Taken the pass after the pick, once the page laid it out.
    applied: Option<Arrangement>,
    /// [`Self::applied`] is to be taken this pass.
    capture: bool,
    /// The page has taken its kind's default.
    started: bool,
    /// How many of the library's renames the page has followed: each is
    /// followed once, so a name renamed away and later saved again is a
    /// layout of its own.
    renames_seen: usize,
}

impl LayoutPick {
    /// On Standard, `side`'s column as wide as `width` in what the page was
    /// laid out as: for a width every page of a kind shares, which another
    /// page's resizing changes without changing this page's layout.
    pub(in crate::app) fn follow_shared_width(&mut self, side: Side, width: f32) {
        if let Some(applied) = self.applied.as_mut().filter(|_| self.name.is_none()) {
            applied.columns[side as usize].width = width;
        }
    }

    /// Whether the page shows a saved layout (changed or not), rather than
    /// Standard.
    pub(in crate::app) fn is_saved(&self) -> bool {
        self.name.is_some()
    }
}

/// What the page is asked to do with its panes.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) enum LayoutChange {
    /// Every tab where it starts, nothing hidden.
    Standard,
    Apply(Arrangement),
}

impl LayoutPick {
    /// Standard picked: what Reset layout leaves, which the kind's default
    /// must not then replace.
    pub(in crate::app) fn standard() -> Self {
        Self { name: None, applied: None, capture: true, started: true, renames_seen: 0 }
    }

    /// The first pass of a page: its kind's default, if the user set one.
    pub(in crate::app) fn start(&mut self, ctx: &egui::Context, kind: LayoutKind) -> Option<LayoutChange> {
        if std::mem::replace(&mut self.started, true) {
            return None;
        }
        self.capture = true;
        let default = with_library(ctx, |library| {
            let held = library.layouts.of(kind);
            let renames = library.renamed.len();
            held.default.as_ref().and_then(|name| held.find(name)).map(|layout| (layout.name.clone(), layout.arrangement.clone(), renames))
        });
        let (name, arrangement, renames) = default?;
        self.name = Some(name);
        self.renames_seen = renames;
        Some(LayoutChange::Apply(arrangement))
    }

    /// Once the page has laid out what it was asked to: what it shows now
    /// is the layout as picked.
    pub(in crate::app) fn settle(&mut self, now: impl FnOnce() -> Arrangement) {
        if std::mem::take(&mut self.capture) {
            self.applied = Some(now());
        }
    }
}

/// The page's panes as the Layout menu reads them.
pub(in crate::app) struct LayoutPage<'a> {
    pub(in crate::app) kind: LayoutKind,
    /// Whether the panes are as `Arrangement` has them.
    pub(in crate::app) matches: &'a dyn Fn(&Arrangement) -> bool,
    /// The panes as they are, to save.
    pub(in crate::app) now: &'a dyn Fn() -> Arrangement,
    /// The sides as they are, for the menu's icon.
    pub(in crate::app) sides: [SideShape; 2],
}

/// Where a page's menu keeps the name being typed: the page's own, so
/// another page's menu, closed, never clears it.
fn naming_id(ui: &Ui, kind: LayoutKind) -> egui::Id {
    ui.scope_id().with(("pane_layouts_naming", kind))
}

/// A name being typed in the menu.
#[derive(Clone, Default)]
struct Naming {
    /// Renaming this layout; `None` saves a new one.
    renaming: Option<String>,
    text: String,
    open: bool,
    /// Just opened: its field takes the keyboard.
    focus: bool,
}

/// Where the "…" button of the layout called `name` was last drawn, for a
/// test to press it.
#[cfg(test)]
pub(in crate::app) fn more_button_id(name: &str) -> egui::Id {
    egui::Id::unique(("layout_more", name))
}

/// What a layout's "…" menu asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RowAction {
    SetDefault,
    Rename,
    Delete,
}

/// A layout's row in the Layout menu: its icon and name, the default's
/// marked at the right in hint text, and while hovered (or while it is
/// open) a "…" button there with Set as Default and, when `editable`,
/// Rename and Delete.
fn layout_row(ui: &mut Ui, icon: ButtonIcon, name: &str, picked: bool, default: bool, editable: bool) -> (egui::Response, Option<RowAction>) {
    // Room at the row's right for the "…" button, kept whether it shows or
    // not, so the default mark never moves.
    let more = BUTTON_HEIGHT;
    let image = button_icon_image(ui, icon, text_dark(), BUTTON_ICON_SIZE);
    let hint = egui::RichText::new(if default { "default" } else { "" }).color(subtle_dark());
    let button = egui::Button::image_and_text(image, name)
        .selected(picked)
        .frame_when_inactive(picked)
        .frame(true)
        .right_text((hint, chevron_room(more)))
        .wrap_mode(egui::TextWrapMode::Extend)
        .min_size(egui::vec2(0.0, BUTTON_HEIGHT));
    let response = ui.with_layout(egui::Layout::top_down_justified(egui::Align::Min), |ui| ui.add(button)).inner;
    let open_id = response.id.with("more open");
    let was_open = ui.ctx().data(|data| data.get_temp::<bool>(open_id)).unwrap_or(false);
    let mut action = None;
    let mut open = false;
    if was_open || ui.rect_contains_pointer(response.rect) {
        let rect = egui::Rect::from_min_size(egui::pos2(response.rect.right() - more, response.rect.top()), egui::Vec2::splat(BUTTON_HEIGHT));
        // An icon paints no text for a test to find it by.
        #[cfg(test)]
        ui.ctx().data_mut(|data| data.insert_temp(more_button_id(name), rect));
        let dots = egui::Button::image(button_icon_image(ui, ButtonIcon::Other, text_dark(), BUTTON_ICON_SIZE)).frame_when_inactive(false);
        open = ui
            .scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
                egui::containers::menu::SubMenuButton::from_button(dots).config(menu_config()).ui(ui, |ui| {
                    if icon_text_button(ui, ButtonIcon::Pin, "Set as Default", !default)
                        .on_hover_text("New tabs of this kind open on it.")
                        .clicked()
                    {
                        action = Some(RowAction::SetDefault);
                    }
                    if editable {
                        if icon_text_button(ui, ButtonIcon::Rename, "Rename\u{2026}", true).clicked() {
                            action = Some(RowAction::Rename);
                        }
                        if icon_text_button(ui, ButtonIcon::Garbage, "Delete", true).clicked() {
                            action = Some(RowAction::Delete);
                        }
                    }
                })
            })
            .inner
            .1
            .is_some();
    }
    ui.ctx().data_mut(|data| data.insert_temp(open_id, open));
    (response, action)
}

/// How wide the Layout menu's button is: room for a name of a few words
/// and its changed mark; longer ones are cut short.
const LAYOUT_BUTTON_WIDTH: f32 = 160.0;

/// The Layout menu: which layout shows (marked • once changed), the saved
/// ones to switch to, and Save, Save As, Set as Default, Rename and Delete.
/// What the page should do, when a layout was picked.
/// `compact` draws the icon alone.
pub(in crate::app) fn draw_layout_menu(ui: &mut Ui, page: &LayoutPage<'_>, pick: &mut LayoutPick, compact: bool) -> Option<LayoutChange> {
    let ctx = ui.ctx().clone();
    // A layout renamed since it was picked (in this page's menu or
    // another's) is followed to its new name; one deleted leaves the page
    // on Standard, changed.
    with_library(&ctx, |library| {
        let seen = std::mem::replace(&mut pick.renames_seen, library.renamed.len()).min(library.renamed.len());
        let Some(mut name) = pick.name.take() else { return };
        // Each rename once, in order, so a rename back and forth ends.
        for (kind, from, to) in &library.renamed[seen..] {
            if *kind == page.kind && *from == name {
                name.clone_from(to);
            }
        }
        pick.name = library.layouts.of(page.kind).find(&name).is_some().then_some(name);
        if pick.name.is_none() {
            pick.applied = None;
        }
    });
    // Not before the page has laid out its first pass.
    let changed = pick.started && !pick.capture && pick.applied.as_ref().is_none_or(|applied| !(page.matches)(applied));
    let shown = pick.name.as_deref().unwrap_or(STANDARD);
    let label = if changed { format!("{shown} \u{2022}") } else { shown.to_owned() };
    let naming_id = naming_id(ui, page.kind);
    let mut change = None;
    let mut edit: Option<LayoutEdit> = None;
    let mut renamed: Option<(String, String)> = None;
    let tip = format!("Layout: {shown}{}", if changed { " (changed)" } else { "" });
    // Each layout's icon draws its own arrangement.
    let icon = |sides| ButtonIcon::Layout(LayoutShape { sides, bottom: page.kind.has_bottom_row() });
    let standard = pick.name.is_none().then_some(pick.applied.as_ref()).flatten().map_or(page.kind.standard_sides(), Arrangement::sides);
    let menu = |ui: &mut Ui, add: &mut dyn FnMut(&mut Ui)| {
        if compact {
            icon_dropdown_button(ui, icon(page.sides), &tip, add)
        } else {
            // As wide whatever the layout's name, and whether it has
            // changed, so the buttons beside it never move.
            let response = fixed_width_icon_text_menu_button(ui, icon(page.sides), &label, LAYOUT_BUTTON_WIDTH, add);
            let hover = response.response.on_hover_text(&tip);
            egui::InnerResponse::new(response.inner, hover)
        }
    };
    let response = menu(ui, &mut |ui| {
        // As wide as the button; the icon alone, on a narrow page, has a
        // menu that wide too.
        if compact {
            ui.set_min_width(LAYOUT_BUTTON_WIDTH);
        }
        // Read while the menu is open only.
        let held = with_library(&ctx, |library| library.layouts.of(page.kind).clone());
        let mut naming = ctx.data(|data| data.get_temp::<Naming>(naming_id)).unwrap_or_default();
        let (row, action) = layout_row(ui, icon(standard), STANDARD, pick.name.is_none(), held.default.is_none(), false);
        if row.on_hover_text("Every tab where it starts.").clicked() {
            pick.name = None;
            pick.capture = true;
            change = Some(LayoutChange::Standard);
            close_menu(ui);
        }
        if action == Some(RowAction::SetDefault) {
            edit = Some(Box::new(|held| held.default = None));
        }
        for layout in &held.layouts {
            let name = layout.name.clone();
            let picked = pick.name.as_deref() == Some(name.as_str());
            let default = held.default.as_deref() == Some(name.as_str());
            let (row, action) = layout_row(ui, icon(layout.arrangement.sides()), &name, picked, default, true);
            if row.clicked() {
                pick.name = Some(name.clone());
                pick.capture = true;
                change = Some(LayoutChange::Apply(layout.arrangement.clone()));
                close_menu(ui);
            }
            match action {
                Some(RowAction::SetDefault) => edit = Some(Box::new(move |held| held.default = Some(name))),
                Some(RowAction::Rename) => naming = Naming { renaming: Some(name.clone()), text: name, open: true, focus: true },
                Some(RowAction::Delete) => {
                    if picked {
                        pick.name = None;
                        pick.applied = None;
                    }
                    edit = Some(Box::new(move |held| held.delete(&name)));
                    close_menu(ui);
                }
                None => {}
            }
        }
        // The layouts, then what to do with them.
        ui.separator();
        // Once rearranged: keep it in the layout shown, or as a new one.
        if changed {
            let current = pick.name.clone();
            if icon_text_button(ui, ButtonIcon::Save, "Save Current Layout", current.is_some())
                .on_hover_text("Keep the panes as they are now in the layout shown.")
                .on_disabled_hover_text("Standard stays as it is: save the panes as a new layout.")
                .clicked()
                && let Some(name) = current
            {
                let arrangement = (page.now)();
                pick.applied = Some(arrangement.clone());
                edit = Some(Box::new(move |held| held.save(&name, arrangement)));
                close_menu(ui);
            }
        }
        if icon_text_button(ui, ButtonIcon::Add, "Save as New Layout\u{2026}", true)
            .on_hover_text("Name the panes as they are now as a layout of their own.")
            .clicked()
        {
            naming = Naming { renaming: None, text: String::new(), open: true, focus: true };
        }
        if naming.open {
            ui.separator();
            ui.label(egui::RichText::new(if naming.renaming.is_some() { "New name" } else { "Name" }).color(subtle_dark()).small());
            let field = ui.add(egui::TextEdit::singleline(&mut naming.text).desired_width(ui.available_width()).hint_text("Layout name"));
            if naming.focus || (!field.has_focus() && naming.text.is_empty()) {
                field.request_focus();
                naming.focus = false;
            }
            let name = naming.text.trim().to_owned();
            let clash = held.find(&name).is_some() && naming.renaming.as_deref() != Some(name.as_str());
            let valid = !name.is_empty() && name != STANDARD && !clash;
            if clash {
                ui.label(egui::RichText::new("A layout has that name.").color(text_dark()).small());
            }
            let entered = field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
            ui.horizontal(|ui| {
                let confirm = ui.add_enabled(valid, egui::Button::new(if naming.renaming.is_some() { "Rename" } else { "Save" }));
                if valid && (confirm.clicked() || entered) {
                    match naming.renaming.take() {
                        Some(from) => {
                            // The page follows only a rename of its own layout.
                            if pick.name.as_deref() == Some(from.as_str()) {
                                pick.name = Some(name.clone());
                            }
                            renamed = Some((from.clone(), name.clone()));
                            edit = Some(Box::new(move |held: &mut KindLayouts| held.rename(&from, &name)));
                        }
                        None => {
                            let arrangement = (page.now)();
                            pick.applied = Some(arrangement.clone());
                            pick.name = Some(name.clone());
                            edit = Some(Box::new(move |held: &mut KindLayouts| held.save(&name, arrangement)));
                        }
                    }
                    naming = Naming::default();
                    close_menu(ui);
                }
                if ui.button("Cancel").clicked() {
                    naming = Naming::default();
                }
            });
        }
        ctx.data_mut(|data| data.insert_temp(naming_id, naming));
    });
    // Closed: a name half typed goes.
    if response.inner.is_none() {
        ctx.data_mut(|data| data.remove::<Naming>(naming_id));
    }
    if let Some(edit) = edit {
        with_library(&ctx, |library| {
            edit(library.layouts.of_mut(page.kind));
            library.changed = true;
            if let Some((from, to)) = renamed {
                library.renamed.push((page.kind, from, to));
            }
        });
    }
    change
}

/// A change to a kind's layouts, made once the menu has drawn.
type LayoutEdit = Box<dyn FnOnce(&mut KindLayouts)>;

/// The built-in layout's name.
const STANDARD: &str = "Standard";

#[cfg(test)]
mod tests {
    use super::*;

    fn arrangement(width: f32) -> Arrangement {
        let pane = SavedPane { tabs: vec!["a".into(), "b".into()], current: Some("b".into()), share: 2.0 };
        Arrangement {
            columns: [SavedColumn::default(), SavedColumn { width, folded: Some(true), panes: vec![pane] }],
            hidden: vec!["log".into()],
        }
    }

    /// Every layout's icon draws, each one different; with
    /// `BABOON_ICON_SHEET` naming a PNG, they are drawn there for a person
    /// to look at, a row per bottom row, eight times their size.
    #[test]
    fn every_layout_draws_an_icon_of_its_own() {
        let sides = [
            SideShape::None,
            SideShape::Open { split: false },
            SideShape::Open { split: true },
            SideShape::Folded { split: false },
            SideShape::Folded { split: true },
        ];
        let shapes: Vec<LayoutShape> = [false, true]
            .into_iter()
            .flat_map(|bottom| sides.into_iter().flat_map(move |left| sides.into_iter().map(move |right| LayoutShape { sides: [left, right], bottom })))
            .collect();
        let mut drawn = Vec::new();
        for shape in &shapes {
            let image = crate::app::ui_kit::icon_cache::rasterize(shape.svg().as_bytes(), [16, 16]).unwrap_or_else(|error| panic!("{shape:?}: {error}"));
            assert!(image.pixels().iter().any(|pixel| pixel.a() > 0), "{shape:?} draws");
            assert!(!drawn.iter().any(|other: &Vec<egui::Color32>| other.as_slice() == image.pixels()), "{shape:?} looks like another");
            drawn.push(image.pixels().to_vec());
        }
        let Some(path) = std::env::var_os("BABOON_ICON_SHEET") else { return };
        let (scale, cell) = (8_u32, 20_u32);
        let columns = (sides.len() * sides.len()) as u32;
        let mut sheet = image::RgbaImage::from_pixel(columns * cell * scale, 2 * cell * scale, image::Rgba([30, 30, 30, 255]));
        for (at, pixels) in drawn.iter().enumerate() {
            let (column, row) = (at as u32 % columns, at as u32 / columns);
            for (index, pixel) in pixels.iter().enumerate() {
                let (x, y) = (index as u32 % 16, index as u32 / 16);
                let a = u32::from(pixel.a());
                let value = (30 + (225 * a) / 255) as u8;
                for dy in 0..scale {
                    for dx in 0..scale {
                        let px = (column * cell + 2 + x) * scale + dx;
                        let py = (row * cell + 2 + y) * scale + dy;
                        sheet.put_pixel(px, py, image::Rgba([value, value, value, 255]));
                    }
                }
            }
        }
        sheet.save(path).expect("the sheet saves");
    }

    #[test]
    fn layouts_survive_the_preferences() {
        let mut layouts = PreviewLayouts::default();
        layouts.of_mut(LayoutKind::Model).save("Wide", arrangement(500.0));
        layouts.of_mut(LayoutKind::Model).default = Some("Wide".into());
        layouts.of_mut(LayoutKind::Hud).save("Values", arrangement(300.0));
        let back = PreviewLayouts::from_json(Some(&layouts.to_json()));
        assert_eq!(back, layouts);
        // A default naming no layout is dropped.
        let mut value = layouts.to_json();
        value["hud"]["default"] = json!("Gone");
        assert_eq!(PreviewLayouts::from_json(Some(&value)).of(LayoutKind::Hud).default, None);
        assert_eq!(PreviewLayouts::from_json(None), PreviewLayouts::default());
    }

    /// Draws each of `picks` as its own page's Layout menu, closed, for
    /// one frame; `before` runs in each page's scope first.
    fn draw_pages(ctx: &egui::Context, picks: &mut [LayoutPick], mut before: impl FnMut(usize, &Ui)) {
        let matches = |_: &Arrangement| true;
        let now = || arrangement(1.0);
        let page = LayoutPage { kind: LayoutKind::Model, matches: &matches, now: &now, sides: [SideShape::None; 2] };
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            for (at, pick) in picks.iter_mut().enumerate() {
                ui.push_id(at, |ui| {
                    before(at, ui);
                    draw_layout_menu(ui, &page, pick, false);
                });
            }
        });
        output.textures_delta.clear();
    }

    fn library(ctx: &egui::Context, names: &[&str]) {
        with_library(ctx, |library| {
            for name in names {
                library.layouts.of_mut(LayoutKind::Model).save(name, arrangement(1.0));
            }
            library.loaded = true;
        });
    }

    /// A page showing a layout renamed in another page's menu follows it
    /// to its new name, and a page showing another layout keeps its own;
    /// control: one deleted leaves its page on Standard.
    #[test]
    fn a_page_follows_its_layout_renamed_elsewhere() {
        let ctx = egui::Context::default();
        library(&ctx, &["A", "B"]);
        let picked = |name: &str| LayoutPick { name: Some(name.to_owned()), started: true, ..Default::default() };
        let mut picks = [picked("A"), picked("B")];
        with_library(&ctx, |library| {
            library.layouts.of_mut(LayoutKind::Model).rename("A", "C");
            library.renamed.push((LayoutKind::Model, "A".into(), "C".into()));
        });
        draw_pages(&ctx, &mut picks, |_, _| {});
        assert_eq!(picks[0].name.as_deref(), Some("C"), "followed the rename");
        assert_eq!(picks[1].name.as_deref(), Some("B"), "its own kept");
        // Renamed back: followed again, and the history ends.
        with_library(&ctx, |library| {
            library.layouts.of_mut(LayoutKind::Model).rename("C", "A");
            library.renamed.push((LayoutKind::Model, "C".into(), "A".into()));
        });
        draw_pages(&ctx, &mut picks, |_, _| {});
        assert_eq!(picks[0].name.as_deref(), Some("A"));
        with_library(&ctx, |library| library.layouts.of_mut(LayoutKind::Model).delete("B"));
        draw_pages(&ctx, &mut picks, |_, _| {});
        assert_eq!(picks[1].name, None, "deleted: Standard");
    }

    /// A name half typed in one page's menu stays while another page of the
    /// same kind draws its menu closed; control: the page's own menu,
    /// closed, lets it go.
    #[test]
    fn a_name_typed_in_one_page_survives_another_pages_menu() {
        let ctx = egui::Context::default();
        library(&ctx, &[]);
        let mut picks = [LayoutPick::default(), LayoutPick::default()];
        let mut ids = [egui::Id::NULL; 2];
        draw_pages(&ctx, &mut picks, |at, ui| ids[at] = naming_id(ui, LayoutKind::Model));
        assert_ne!(ids[0], ids[1], "each page its own");
        let typed = || Naming { renaming: None, text: "Half".into(), open: true, focus: false };
        ctx.data_mut(|data| data.insert_temp(ids[0], typed()));
        // Only the second page draws.
        let matches = |_: &Arrangement| true;
        let now = || arrangement(1.0);
        let page = LayoutPage { kind: LayoutKind::Model, matches: &matches, now: &now, sides: [SideShape::None; 2] };
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.push_id(1, |ui| draw_layout_menu(ui, &page, &mut picks[1], false));
        });
        output.textures_delta.clear();
        assert!(ctx.data(|data| data.get_temp::<Naming>(ids[0])).is_some_and(|naming| naming.text == "Half"), "kept");
        draw_pages(&ctx, &mut picks, |_, _| {});
        assert!(ctx.data(|data| data.get_temp::<Naming>(ids[0])).is_none(), "its own menu closed: gone");
    }

    /// A name renamed away and then saved again is a new layout: a page
    /// showing it stays on it, the old rename followed once only.
    #[test]
    fn a_name_saved_again_after_a_rename_is_its_own_layout() {
        let ctx = egui::Context::default();
        library(&ctx, &["A"]);
        let mut picks = [LayoutPick { name: Some("A".to_owned()), started: true, ..Default::default() }];
        with_library(&ctx, |library| {
            library.layouts.of_mut(LayoutKind::Model).rename("A", "B");
            library.renamed.push((LayoutKind::Model, "A".into(), "B".into()));
        });
        draw_pages(&ctx, &mut picks, |_, _| {});
        assert_eq!(picks[0].name.as_deref(), Some("B"), "followed the rename");
        library(&ctx, &["A"]);
        picks[0].name = Some("A".to_owned());
        draw_pages(&ctx, &mut picks, |_, _| {});
        draw_pages(&ctx, &mut picks, |_, _| {});
        assert_eq!(picks[0].name.as_deref(), Some("A"), "the new A, not B");
    }

    /// Reset layout's Standard stays Standard: the kind's default isn't
    /// taken again over it; control: a new page takes the default.
    #[test]
    fn standard_after_a_reset_keeps_the_default_away() {
        let ctx = egui::Context::default();
        library(&ctx, &["Mine"]);
        with_library(&ctx, |library| library.layouts.of_mut(LayoutKind::Model).default = Some("Mine".into()));
        assert!(LayoutPick::default().start(&ctx, LayoutKind::Model).is_some(), "a new page takes it");
        let mut reset = LayoutPick::standard();
        assert_eq!(reset.start(&ctx, LayoutKind::Model), None);
        assert!(!reset.is_saved());
    }

    #[test]
    fn a_renamed_or_deleted_default_follows() {
        let mut held = KindLayouts::default();
        held.save("A", arrangement(1.0));
        held.default = Some("A".into());
        held.rename("A", "B");
        assert_eq!(held.default.as_deref(), Some("B"));
        assert!(held.find("B").is_some() && held.find("A").is_none());
        held.delete("B");
        assert_eq!(held.default, None);
        assert!(held.layouts.is_empty());
    }
}
