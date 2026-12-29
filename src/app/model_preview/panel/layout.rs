//! The page the preview tab fills, laid out as Blender lays out its editors.
//! The Layout menu runs along the top and the Animation Player is docked
//! along the bottom at a fixed height; between them the viewport takes every
//! point the setup's panes leave (`ui_kit::pane_grid`, the level's sidebar
//! drawn with the object's cards), the right column as wide as its edge was
//! last dragged. A scenario has a page of
//! its own (`next::host::panel`), which this one is the way in to.

use std::sync::Arc;

use blam_sim::models::models::LoadedObject;
use blam_sim::tag_files::TagKit;
use blam_tags::TagFile;
use eframe::egui;
use eframe::egui::{Rect, Sense, Ui, Vec2};

use super::animation::{animation_card_height, draw_animation_card};
use super::cards::{NOTES, OBJECT_REGISTRY, ObjectCardCheck, ObjectCardCx, ObjectCardFn, ObjectCardMenuFn, owns_sound};
use super::decorators::{
    DISTANCE as DECORATOR_DISTANCE, LAYOUT as DECORATOR_LAYOUT, LIGHTING as DECORATOR_LIGHTING, TYPES as DECORATOR_TYPES, WIND as DECORATOR_WIND,
};
use super::functions::MATERIALS;
use super::section::{
    MODEL_PREVIEW_SECTION_GAP, MODEL_PREVIEW_STATS_FOOTER_HEIGHT, MODEL_PREVIEW_TITLE, ModelPreviewSectionPart,
    draw_model_preview_loading_shells, draw_model_preview_section, section_title,
};
use super::snapshot::draw_snapshot_controls;
use super::view_menu::{
    HeaderParts, draw_mode_menu, draw_model_layer_toggles, draw_model_other_menu, draw_model_view_settings_menu, has_nodes,
    object_bounding_sphere, waits_for_helpers,
};
use super::viewport_size::{FooterClick, ObjectView, SoundOwner, counts_of, draw_footer, draw_pose_strip, draw_view_state};
use crate::app::audio::scene::PlaybackKey;
use crate::app::editor::objectives::ObjectivesViewState;
use crate::app::editor::{FieldEditContext, is_previewable_geometry_group_for_game};
use crate::app::kits::kit::KitId;
use crate::app::model_preview::frame::object_feed::note_mesh;
use crate::app::model_preview::next::host::panel::{draw_panel, is_scenario};
use crate::app::ui_kit::dock::RailIcon;
use crate::app::model_preview::next::host::present::draw_failure;
use crate::app::model_preview::next::host::sidebar::{self, Cards, GridLayout, Side, SidebarSpec, SidebarState, TabGroup, draw_sidebar};
use crate::app::model_preview::prefs::ViewportPrefs;
use crate::app::model_preview::state::{
    MAX_MODEL_SETUP_WIDTH, MIN_MODEL_SETUP_WIDTH, ModelPreviewState, PreviewHelp, PreviewTab,
};
use crate::app::ui_kit::button_icons::{ButtonIcon, icon_button, icon_text_button, text_dropdown_button};
use crate::app::ui_kit::dock::{SidebarLimits, TAB_RAIL_WIDTH, in_rect};
use crate::app::ui_kit::pane_grid::{ColumnSpec, GridSpec};
use crate::app::ui_kit::pane_layouts::{LayoutKind, draw_in_menu_strip, split_menu_strip};
use crate::app::ui_kit::style::text_dark;
use crate::app::{GameId, TagEntry, TagNameIndex};
use crate::core::document::ContentStamp;

/// The narrowest the viewport is squeezed to by wide panes.
pub(in crate::app::model_preview) const MIN_MODEL_VIEWPORT_WIDTH: f32 = 320.0;

/// What a preview's page draws from: the open tag, and its tab.
pub(in crate::app) struct PreviewPage<'a, 'e> {
    pub(in crate::app) kit: KitId,
    pub(in crate::app) key: &'a str,
    pub(in crate::app) entry: &'a TagEntry,
    pub(in crate::app) names: &'a TagNameIndex,
    /// The open document, shared, never copied.
    pub(in crate::app) tag: &'a Arc<TagFile>,
    pub(in crate::app) stamp: ContentStamp,
    /// The kit as this page sees it, for this one drawing: a job clones it,
    /// nobody keeps it. `None` for a single file without a kit: geometry in
    /// the tag itself is all that shows.
    pub(in crate::app) tags: Option<&'a TagKit>,
    pub(in crate::app) tab: &'a mut PreviewTab,
    pub(in crate::app) prefs: &'a mut ViewportPrefs,
    pub(in crate::app) edit: &'a mut FieldEditContext<'e>,
    pub(in crate::app) objectives: Option<&'a mut ObjectivesViewState>,
}

/// The preview of an open tag: a scenario's level page, or the page of an
/// object, a model or a structure that is opened alone. Nothing for a tag
/// without geometry.
pub(in crate::app) fn draw_model_preview_panel(ui: &mut Ui, page: PreviewPage<'_, '_>) {
    let game = page.edit.game;
    let group = page.entry.group_tag;
    if is_scenario(group, page.entry.group_name.as_deref().or_else(|| page.names.name_for(group))) {
        return draw_panel(ui, page);
    }
    if !is_previewable_geometry_group_for_game(group, page.names, game) {
        return;
    }
    let PreviewPage { kit, key, entry, tag, stamp, tags, tab, prefs, edit, .. } = page;
    let mut cx = ObjectCardCx { ctx: ui.ctx().clone(), kit, key, entry, tag, stamp, tags, game, tab, prefs, edit };
    // The rest of the page, so the tab never scrolls: the same height the
    // Tag Fields tab's own scroll area fills.
    let size = Vec2::new(ui.available_width().max(1.0), ui.available_height().max(1.0));
    let (area, _) = ui.allocate_exact_size(size, Sense::hover());
    // The page draws in a child that cannot grow the tag page past it, and
    // what scroll it leaves is kept from the tag page's scroll area, which
    // on a trackpad rubber-bands even when nothing overflows (as the level's
    // page does).
    let mut page_ui = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("model_preview_page")
            .max_rect(area)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    draw_object_page(&mut page_ui, area, &mut cx);
    if ui.rect_contains_pointer(ui.clip_rect()) {
        ui.input_mut(|input| input.smooth_scroll_delta = Vec2::ZERO);
    }
}

fn draw_object_page(ui: &mut Ui, page: Rect, cx: &mut ObjectCardCx<'_, '_>) {
    cx.tab.object.open_with_shading(cx.prefs.shading);
    if cx.tab.object.page.bounds_from != Some((cx.stamp, cx.game)) {
        cx.tab.object.bounding_sphere = object_bounding_sphere(cx.tag, cx.game);
        cx.tab.object.page.bounds_from = Some((cx.stamp, cx.game));
    }
    // Nothing of the object could be loaded, and nothing is trying to.
    if let Some(Err(why)) = &cx.tab.object.data
        && cx.tab.object.job.is_none()
    {
        if draw_failure(ui, page, why) {
            cx.tab.source_changed();
        }
        return;
    }
    let loading = cx.tab.object.shown().is_none();
    // Until the object is read, no card can tell whether it has anything to
    // show: hold the room for every one, so the sidebar doesn't jump in.
    let absent = if loading { Vec::new() } else { sidebar::absent_cards(OBJECT_REGISTRY, cx) };
    // Wide enough for a shader's grid while the Materials card shows one.
    let editing = cx.tab.object.material_editor.as_ref().is_some_and(|editor| editor.selected.is_some());
    let least_widths = if editing { &[(MATERIALS.id, MATERIALS_SETUP_WIDTH)][..] } else { &[] };
    let cards = Cards { registry: OBJECT_REGISTRY, spec: &OBJECT_SIDEBAR, game: cx.game, absent: &absent, least_widths };
    sidebar::start_layout(&mut cx.tab.object.sidebar, ui.ctx(), cards);
    let rects = panel_rects(&mut cx.tab.object.sidebar, page, cx.prefs.setup_width, cards);
    draw_in_menu_strip(ui, rects.menus, "model_preview_menus", |ui| {
        if !loading {
            sidebar::draw_layout_picker(ui, &mut cx.tab.object.sidebar, LayoutKind::Model, false);
            // The cards this object has, to show or hide (a card's Hide
            // card points here).
            text_dropdown_button(ui, "Windows", None, |ui| sidebar::windows_menu_rows(ui, &mut cx.tab.object.sidebar, cards));
        }
    });
    in_rect(ui, rects.setup.main, "model_preview_viewport_card", |ui| {
        draw_preview_card(ui, cx, rects.setup.main.height());
    });
    if loading {
        draw_model_preview_loading_shells(ui, &rects);
        return;
    }
    // What the sidebar was laid out as, to tell the user's resizing from a
    // layout applied (picked, or the page's first) as it draws.
    let (laid, pick) = (cx.tab.object.sidebar.grid.width(Side::Right), cx.tab.object.sidebar.layout_pick.clone());
    let applying = cx.tab.object.sidebar.pending_layout.is_some();
    let drawn = draw_sidebar(ui, &rects.setup, cards, cx);
    let materials = drawn.cards.iter().any(|(card, _)| *card == MATERIALS.id) && !cx.tab.object.sidebar.collapsed.contains(&MATERIALS.id);
    super::functions::follow_card(ui, cx, materials);
    // Every object on Standard shares the right column's width, which
    // follows the user's resizing; a saved layout keeps its own.
    let state = &cx.tab.object.sidebar;
    let resized = state.grid.width(Side::Right) != laid && !applying && state.layout_pick == pick;
    if resized && !state.layout_pick.is_saved() && state.pending_layout.is_none() {
        cx.prefs.setup_width = (state.grid.width(Side::Right) - TAB_RAIL_WIDTH).clamp(MIN_MODEL_SETUP_WIDTH, MAX_MODEL_SETUP_WIDTH);
    }
    in_rect(ui, rects.animation, "model_preview_animation_card", |ui| draw_animation_card(ui, cx));
}

/// The object's sidebar: related cards share a tab (Object, Behavior and the
/// decorator set's), all in the column right of the view to start.
pub(in crate::app::model_preview) const OBJECT_SIDEBAR: SidebarSpec = SidebarSpec { groups: OBJECT_GROUPS, grid: SETUP_GRID, kind: LayoutKind::Model };

/// The object's tabs of several cards: what it is made of and holds
/// (Object), how it moves, sounds and plays (Behavior), and the decorator
/// set's. Notes keeps a tab of its own.
///
/// Materials is a tab of one card for its icon: the shader tag's, as the
/// tab had before cards named only button icons.
const OBJECT_GROUPS: &[TabGroup] = &[
    TabGroup {
        id: "object",
        title: "Object",
        icon: RailIcon::Button(ButtonIcon::Model),
        cards: &[super::variants::PERMUTATIONS.id, super::weapons::WEAPONS.id],
    },
    TabGroup {
        id: "behavior",
        title: "Behavior",
        icon: RailIcon::Button(ButtonIcon::Function),
        cards: &[super::functions::OBJECT_FUNCTIONS.id, super::functions::EFFECTS.id, super::vehicle::SIMULATION.id, super::cards::SCENE_SOUND.id],
    },
    TabGroup {
        id: "decorators",
        title: "Decorators",
        icon: RailIcon::Button(ButtonIcon::Model),
        cards: &[DECORATOR_TYPES.id, DECORATOR_LAYOUT.id, DECORATOR_DISTANCE.id, DECORATOR_LIGHTING.id, DECORATOR_WIND.id],
    },
    TabGroup { id: "materials", title: "Materials", icon: RailIcon::Tag(*b"rmsh"), cards: &[MATERIALS.id] },
];

/// Where each card of the panel goes in `page`.
#[derive(Clone, Debug)]
pub(in crate::app::model_preview) struct PanelRects {
    /// The viewport's card in the middle, and the setup's panes beside it.
    pub(in crate::app::model_preview) setup: GridLayout,
    /// The Animation Player, along the bottom.
    pub(in crate::app::model_preview) animation: Rect,
    /// The menu row along the top, over the rest.
    pub(in crate::app::model_preview) menus: Rect,
}

/// A column of the setup's panes, with its tab strip: the width the
/// preferences keep is its cards' alone, as before the strip, so a saved
/// width shows the cards as wide as it did.
const SETUP_LIMITS: SidebarLimits = SidebarLimits {
    min: MIN_MODEL_SETUP_WIDTH + TAB_RAIL_WIDTH,
    max: MAX_MODEL_SETUP_WIDTH + TAB_RAIL_WIDTH,
    min_main: MIN_MODEL_VIEWPORT_WIDTH,
    gap: MODEL_PREVIEW_SECTION_GAP,
};

/// The setup's two columns, either side of the viewport: the left leaves
/// the right one its least width too. Neither folds by the page's width.
const SETUP_GRID: GridSpec = [
    ColumnSpec {
        limits: SidebarLimits { min_main: SETUP_LIMITS.min_main + SETUP_LIMITS.gap + SETUP_LIMITS.min, ..SETUP_LIMITS },
        fold_below: 0.0,
    },
    ColumnSpec { limits: SETUP_LIMITS, fold_below: 0.0 },
];

/// Splits `page` into the panel's cards: the setup's tabs where the user
/// left them, the right column's cards `setup_width` wide on Standard.
pub(in crate::app::model_preview) fn panel_rects(
    state: &mut SidebarState,
    page: Rect,
    setup_width: f32,
    cards: Cards<'_, ObjectCardFn, ObjectCardMenuFn, ObjectCardCheck>,
) -> PanelRects {
    let (menus, page) = split_menu_strip(page);
    let gap = MODEL_PREVIEW_SECTION_GAP;
    let animation_height = animation_card_height(page.width()).min((page.height() - gap).max(0.0));
    let animation = Rect::from_min_max(egui::pos2(page.left(), page.bottom() - animation_height), page.max);
    let bottom = (animation.top() - gap).max(page.top());
    let above = Rect::from_min_max(page.min, egui::pos2(page.right(), bottom));
    if !state.layout_pick.is_saved() {
        state.grid.set_width(Side::Right, setup_width + TAB_RAIL_WIDTH);
        // Standard's width is the one every object page shares, so another
        // page's resizing changes nothing here.
        state.layout_pick.follow_shared_width(Side::Right, setup_width + TAB_RAIL_WIDTH);
    }
    PanelRects { setup: sidebar::layout(state, above, cards), animation, menus }
}

/// Picks the setup's tab `tab` (a card's id, or a group's) on a page of
/// `game`'s, as its tab strip does.
#[cfg(test)]
pub(in crate::app) fn show_setup_tab(state: &mut ModelPreviewState, game: Option<GameId>, tab: &'static str) {
    let cards = Cards { registry: OBJECT_REGISTRY, spec: &OBJECT_SIDEBAR, game, absent: &[], least_widths: &[] };
    state.sidebar.show_tab(cards, tab, f32::INFINITY);
}

/// [`panel_rects`] of a fresh Halo 3 object page, its right column's cards
/// `setup_width` wide.
#[cfg(test)]
pub(in crate::app::model_preview) fn test_panel_rects(page: Rect, setup_width: f32) -> PanelRects {
    let game = Some(blam_tags::game::GameId::Halo3);
    let cards = Cards { registry: OBJECT_REGISTRY, spec: &OBJECT_SIDEBAR, game, absent: &[], least_widths: &[] };
    panel_rects(&mut SidebarState::default(), page, setup_width, cards)
}

/// Whether the setup's `side` is folded to its tab strips.
#[cfg(test)]
pub(in crate::app) fn setup_folded(state: &ModelPreviewState, side: Side) -> bool {
    state.sidebar.grid.folded(&SETUP_GRID, side, f32::INFINITY)
}

/// The least width of a column showing a shader's grid: the grid's own,
/// with the pane's and the card's padding and the tab strip.
const MATERIALS_SETUP_WIDTH: f32 =
    crate::app::editor::SHADER_GRID_MIN_WIDTH + 4.0 * SETUP_PANEL_PADDING + 24.0 + TAB_RAIL_WIDTH;

/// The room between the setup panel's border and its cards.
pub(in crate::app) const SETUP_PANEL_PADDING: f32 = 8.0;

/// The Model Preview card, `height` tall: the view of the object over its
/// stats footer.
fn draw_preview_card(ui: &mut Ui, cx: &mut ObjectCardCx<'_, '_>, height: f32) {
    let body_height = (height - PREVIEW_HEADER_HEIGHT).max(1.0);
    draw_model_preview_section(ui, MODEL_PREVIEW_TITLE, Some(body_height), |ui, part| match part {
        ModelPreviewSectionPart::Header if cx.tab.object.shown().is_some() => draw_preview_header(ui, cx),
        // Until the object is there, nobody knows which controls it has.
        ModelPreviewSectionPart::Header => {
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| section_title(ui, MODEL_PREVIEW_TITLE));
        }
        ModelPreviewSectionPart::Body => draw_card_body(ui, cx, body_height),
    });
}

/// The Model Preview card's header height: one row.
pub(in crate::app::model_preview) const PREVIEW_HEADER_HEIGHT: f32 = 40.0;

fn draw_card_body(ui: &mut Ui, cx: &mut ObjectCardCx<'_, '_>, height: f32) {
    let (body, _) = ui.allocate_exact_size(Vec2::new(ui.available_width().max(1.0), height), Sense::hover());
    let edge = (body.bottom() - MODEL_PREVIEW_STATS_FOOTER_HEIGHT).max(body.top() + 1.0);
    let view = Rect::from_min_max(body.min, egui::pos2(body.right(), edge));
    let footer = Rect::from_min_max(egui::pos2(body.left(), edge), body.max);

    let adopting = cx.tab.object.adoption.is_some();
    let sound = cx.tags.filter(|_| !adopting && owns_sound(cx.game, cx.entry.group_tag)).map(|kit| SoundOwner {
        kit,
        key: PlaybackKey { kit: cx.kit, key: cx.key.to_owned() },
        title: &cx.entry.display_path,
        focused: cx.edit.sound.has_focus,
    });
    if !adopting {
        note_mesh(&mut cx.tab.object);
    }
    let rows_ready = cx.tab.rows_ready();
    // Out of the state while the view moves it on and draws it: that takes
    // the choices whole.
    let mut trial = cx.tab.object.adoption.take();
    let mut data = if adopting { None } else { cx.tab.object.data.take() };
    let shown = match &mut trial {
        Some(trial) => Some(&mut trial.loaded),
        None => data.as_mut().and_then(|data| data.as_mut().ok()),
    };
    let PreviewTab { views, clock, notes, snapshot, object: state, .. } = &mut *cx.tab;
    let drawn = ObjectView { views, clock, notes, snapshot, state, prefs: &mut *cx.prefs, game: cx.game, rows_ready, adopting, sound }
        .draw(ui, view, shown);
    if adopting {
        cx.tab.object.adoption = trial;
    } else {
        cx.tab.object.data = data;
    }

    if draw_view_state(ui, &mut cx.tab.object, &drawn) {
        cx.tab.source_changed();
    }
    if cx.tab.object.pose.on
        && let Some(loaded) = cx.loaded().cloned()
        && has_nodes(&loaded)
    {
        draw_pose_strip(ui, &mut cx.tab.object, &loaded, drawn.rect);
    }
    match draw_footer(ui, footer, counts_of(&cx.tab.object), &cx.tab.notes) {
        Some(FooterClick::About) => cx.tab.asks.help = Some(PreviewHelp::ModelPreview),
        Some(FooterClick::Notes) => cx.tab.object.sidebar.reveal = Some(NOTES.id),
        None => {}
    }
}

/// How much of the Model Preview card's header a narrow card keeps, widest
/// first: each step gives up more to fit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HeaderFit {
    /// Every control with its label.
    Full,
    /// The right group's View, Shading and Refresh Model as icons.
    Compact,
    /// As Compact, with the Mode menu as an icon and the model toggles folded
    /// into the Other menu.
    Folded,
}

/// What the header has a control for, on this pass.
struct Header {
    game: Option<GameId>,
    parts: HeaderParts,
    loaded: Option<Arc<LoadedObject>>,
}

/// The Model Preview card's header. Right to left: the snapshot, View and
/// Shading menus, then Refresh Model. At the left, the Mode menu, the model
/// and armature toggles, or the card's title for a tag with none, then the
/// Other menu. The two groups are measured first, and a card too narrow for
/// both gives up labels, then the toggles ([`HeaderFit`]), rather than
/// overlap them.
fn draw_preview_header(ui: &mut Ui, cx: &mut ObjectCardCx<'_, '_>) {
    let loaded = cx.loaded().cloned();
    let header = Header { game: cx.game, parts: HeaderParts::of(cx.tag, cx.game, loaded.as_deref()), loaded };
    let (tab, prefs) = (&mut *cx.tab, &mut *cx.prefs);
    let fit = header_fit(ui, &header, tab, prefs);
    draw_right_group(ui, &header, tab, prefs, fit != HeaderFit::Full);
    // What the menus leave, from the header's left edge. Even narrower than
    // the folded header fits, what doesn't fit is cut off, not drawn over
    // the menus.
    let left = ui.available_rect_before_wrap();
    ui.scope_builder(
        egui::UiBuilder::new().max_rect(left).layout(egui::Layout::left_to_right(egui::Align::Center)),
        |ui| {
            // Cut at the sides only: a hovered button's outline stands out
            // past the row's top and bottom.
            let clip = ui.clip_rect();
            ui.set_clip_rect(Rect::from_x_y_ranges(left.x_range(), clip.y_range()).intersect(clip));
            draw_left_group(ui, &header, &mut tab.object, fit == HeaderFit::Folded);
        },
    );
}

/// The header's menus, from its right edge.
fn draw_right_group(ui: &mut Ui, header: &Header, tab: &mut PreviewTab, prefs: &mut ViewportPrefs, compact: bool) {
    draw_snapshot_controls(ui, tab, prefs);
    draw_model_view_settings_menu(ui, &mut tab.object, prefs, header.game, header.parts.unreal, compact);
    draw_refresh_button(ui, tab, compact);
}

/// What acts on the model itself, from the header's left edge.
fn draw_left_group(ui: &mut Ui, header: &Header, state: &mut ModelPreviewState, folded: bool) {
    let Header { game, parts, loaded } = header;
    draw_mode_menu(ui, state, parts.armature, folded);
    let mut toggles = |ui: &mut Ui, state: &mut ModelPreviewState| draw_model_layer_toggles(ui, state, *game, *parts);
    if folded {
        draw_model_other_menu(ui, state, *game, *parts, loaded.as_deref(), Some(&mut toggles));
        return;
    }
    if !toggles(ui, state) {
        section_title(ui, MODEL_PREVIEW_TITLE);
    }
    draw_model_other_menu(ui, state, *game, *parts, loaded.as_deref(), None);
}

fn draw_refresh_button(ui: &mut Ui, tab: &mut PreviewTab, compact: bool) {
    const TIP: &str = "Load the model again from its tags.";
    let response = if compact {
        icon_button(ui, ButtonIcon::Refresh, "Refresh Model", true, text_dark()).on_hover_text(format!("Refresh Model\n{TIP}"))
    } else {
        icon_text_button(ui, ButtonIcon::Refresh, "Refresh Model", true).on_hover_text(TIP)
    };
    if response.clicked() {
        tab.source_changed();
    }
}

/// The widths of the header's groups, kept until something in them changes.
#[derive(Default)]
pub(super) struct HeaderWidths {
    of: Option<HeaderLook>,
    right: f32,
    right_compact: f32,
    left: f32,
}

/// All that the width of a group follows from.
#[derive(Clone, Debug, PartialEq)]
struct HeaderLook {
    parts: HeaderParts,
    game: Option<GameId>,
    /// The layer toggles have a spinner beside them.
    waits: bool,
    /// The snapshot button's label.
    snapshot_scale: f32,
    font: egui::FontId,
    spacing: [Vec2; 3],
    pixels_per_point: f32,
}

/// The widest [`HeaderFit`] whose two groups fit the header side by side.
/// Each group is drawn first where nothing shows and nothing can be clicked,
/// to measure it.
fn header_fit(ui: &mut Ui, header: &Header, tab: &mut PreviewTab, prefs: &mut ViewportPrefs) -> HeaderFit {
    let spacing = ui.spacing();
    let look = HeaderLook {
        parts: header.parts,
        game: header.game,
        waits: waits_for_helpers(&tab.object),
        snapshot_scale: prefs.snapshot_scale,
        font: egui::TextStyle::Button.resolve(ui.style()),
        spacing: [spacing.item_spacing, spacing.button_padding, spacing.interact_size],
        pixels_per_point: ui.ctx().pixels_per_point(),
    };
    if tab.object.page.header.of.as_ref() != Some(&look) {
        let mut measure = |salt: &str, draw: &mut dyn FnMut(&mut Ui, &mut PreviewTab, &mut ViewportPrefs)| {
            // Far off the page, so its widgets lie under nothing real.
            let far = Rect::from_min_size(egui::pos2(-100_000.0, -100_000.0), egui::vec2(10_000.0, 100.0));
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt(salt)
                    .max_rect(far)
                    .layout(egui::Layout::left_to_right(egui::Align::Center))
                    .invisible()
                    .sizing_pass(),
            );
            draw(&mut child, tab, prefs);
            child.min_rect().width()
        };
        let right = measure("header_measure_right_full", &mut |ui, tab, prefs| draw_right_group(ui, header, tab, prefs, false));
        let right_compact = measure("header_measure_right_compact", &mut |ui, tab, prefs| draw_right_group(ui, header, tab, prefs, true));
        let left = measure("header_measure_left", &mut |ui, tab, _| draw_left_group(ui, header, &mut tab.object, false));
        tab.object.page.header = HeaderWidths { of: Some(look), right, right_compact, left };
    }
    tab.object.page.header.fit(ui.available_width(), ui.spacing().item_spacing.x)
}

impl HeaderWidths {
    fn fit(&self, available: f32, gap: f32) -> HeaderFit {
        if self.right + gap + self.left <= available {
            HeaderFit::Full
        } else if self.right_compact + gap + self.left <= available {
            HeaderFit::Compact
        } else {
            HeaderFit::Folded
        }
    }
}

/// What the preview panel and its tab call themselves, by tag group. Only
/// `.model`-family tags actually show a *render model*; the derived previews
/// name what they draw.
pub(in crate::app) fn preview_panel_title(group_tag: u32) -> &'static str {
    match &group_tag.to_be_bytes() {
        b"coll" => "Collision Model",
        b"phmo" => "Physics Model",
        b"sbsp" => "Structure BSP",
        b"scnr" => "Scenario Geometry",
        _ => "Model Preview",
    }
}

#[cfg(test)]
mod tests {
    use blam_sim::models::render_model_markers::RenderModelPreviewNode;
    use blam_tags::{StoreId, TagFileName, TagKey};

    use super::*;
    use crate::app::editor::EditSinks;
    use crate::app::model_preview::state::ModelShading;
    use crate::app::tests::fixture::{GAME, new_tag_for};
    use crate::app::ui_kit::style::{foundation_fonts, foundation_style};
    use crate::app::{TagEntryLocation, painted_texts, run_ui_test};

    /// Labels go first, then the model toggles: nothing overlaps.
    #[test]
    fn a_narrow_header_gives_up_its_labels_before_its_toggles() {
        let widths = HeaderWidths { of: None, right: 300.0, right_compact: 120.0, left: 250.0 };
        assert_eq!(widths.fit(558.0, 8.0), HeaderFit::Full);
        assert_eq!(widths.fit(557.0, 8.0), HeaderFit::Compact);
        assert_eq!(widths.fit(378.0, 8.0), HeaderFit::Compact);
        assert_eq!(widths.fit(377.0, 8.0), HeaderFit::Folded);
    }

    /// The tab of an opened biped with one joint, and nothing to draw of it.
    fn tab_with_a_joint() -> PreviewTab {
        let mut tab = PreviewTab::default();
        tab.object = ModelPreviewState::loaded_empty_for_test("fixture.biped");
        let store = StoreId::of(std::path::Path::new("no kit"), None, None);
        let key = TagKey::of(store, &TagFileName::new(u32::from_be_bytes(*b"bipd"), "biped", "fixture"));
        let joint = RenderModelPreviewNode { name: "pelvis".into(), parent: -1, bind_rotation: [0.0, 0.0, 0.0, 1.0], ..Default::default() };
        let model = blam_sim::models::models::LoadedRenderModel { nodes: vec![joint], ..Default::default() };
        let shown = tab.object.shown_mut().expect("a loaded preview");
        shown.object = Some(Arc::new(LoadedObject::of_mesh(&key, model)));
        tab
    }

    /// What `draw` paints in a page of `size` for `tab`, once its menus and
    /// texts have their final sizes. No renderer is installed.
    fn painted(tab: &mut PreviewTab, size: Vec2, mut draw: impl FnMut(&mut Ui, Rect, &mut ObjectCardCx<'_, '_>)) -> egui::FullOutput {
        let tag = Arc::new(new_tag_for(GAME, "biped"));
        let entry = TagEntry {
            key: "fixture.biped".to_owned(),
            display_path: "fixture.biped".to_owned(),
            group_tag: u32::from_be_bytes(*b"bipd"),
            group_name: Some("biped".into()),
            location: TagEntryLocation::LooseFile("fixture.biped".into()),
        };
        let context = egui::Context::default();
        context.set_fonts(foundation_fonts());
        context.set_global_style(foundation_style());
        let page = Rect::from_min_size(egui::Pos2::ZERO, size);
        let mut prefs = ViewportPrefs::default();
        let mut output = egui::FullOutput::default();
        for time in 0..3 {
            let input = egui::RawInput { screen_rect: Some(page), time: Some(f64::from(time) * 0.1), ..Default::default() };
            output = run_ui_test(&context, input, |ui| {
                egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| {
                    let mut sinks = EditSinks::default();
                    let mut edit = FieldEditContext::read_only(&mut sinks, "test", &entry.key);
                    edit.game = Some(GameId::Halo3);
                    let mut cx = ObjectCardCx {
                        ctx: ui.ctx().clone(),
                        kit: KitId(1),
                        key: &entry.key,
                        entry: &entry,
                        tag: &tag,
                        stamp: ContentStamp { document: 1, revision: 0 },
                        tags: None,
                        game: Some(GameId::Halo3),
                        tab: &mut *tab,
                        prefs: &mut prefs,
                        edit: &mut edit,
                    };
                    draw(ui, page, &mut cx);
                });
            });
        }
        output
    }

    /// Each card drawn into its rect fills it exactly, at the animation
    /// header's breakpoints and the sidebar's widths, so nothing pushes the
    /// page into scrolling.
    #[test]
    fn cards_fill_their_rects_at_the_header_breakpoints() {
        for (page_width, setup_width) in [(1_600.0, 360.0), (1_600.0, 800.0), (700.0, 300.0)] {
            let mut drawn = [Rect::NOTHING; 2];
            let mut asked = [Rect::NOTHING; 2];
            painted(&mut tab_with_a_joint(), Vec2::new(page_width, 800.0), |ui, page, cx| {
                let rects = test_panel_rects(page, setup_width);
                asked = [rects.setup.main, rects.animation];
                drawn[0] = in_rect(ui, rects.setup.main, "preview", |ui| {
                    ui.scope(|ui| draw_preview_card(ui, cx, rects.setup.main.height())).response.rect
                });
                drawn[1] = in_rect(ui, rects.animation, "animation", |ui| ui.scope(|ui| draw_animation_card(ui, cx)).response.rect);
            });
            for (card, rect) in drawn.iter().zip(asked) {
                assert!(
                    (card.height() - rect.height()).abs() < 1.0 && (card.top() - rect.top()).abs() < 1.0,
                    "page {page_width}, setup {setup_width}: card {card:?} in {rect:?}"
                );
            }
        }
    }

    /// Whatever the card's width, the header's controls lie side by side
    /// within it, uncut, and Pose's tools ride in the view under it.
    #[test]
    fn the_preview_header_never_overlaps_itself() {
        for width in [1_400.0_f32, 1_000.0, 800.0, 640.0, 520.0, 440.0, 380.0, 340.0] {
            let mut tab = tab_with_a_joint();
            tab.object.pose.on = true;
            // Its label is the shortest: the icons beside it stand closest.
            tab.object.set_shading(ModelShading::Solid);
            let card = Rect::from_min_size(egui::pos2(20.0, 20.0), Vec2::new(width, 460.0));
            let output = painted(&mut tab, Vec2::new(width + 40.0, 500.0), |ui, _, cx| {
                in_rect(ui, card, "card", |ui| draw_preview_card(ui, cx, card.height()));
            });
            let header = Rect::from_min_size(card.min, Vec2::new(card.width(), PREVIEW_HEADER_HEIGHT));
            // What the header paints: each label's and each icon's bounds.
            let mut pieces: Vec<Rect> = Vec::new();
            for clipped in &output.shapes {
                let rect = clipped.shape.visual_bounding_rect();
                if rect.is_positive() && header.contains(rect.center()) {
                    // A hovered button's outline stands a point past its frame.
                    let clip = clipped.clip_rect;
                    assert!(clip.top() <= rect.top() - 1.0 && clip.bottom() >= rect.bottom() + 1.0, "{width}: {rect:?} is cut by {clip:?}");
                }
                let rect = match &clipped.shape {
                    egui::Shape::Text(text) => text.visual_bounding_rect(),
                    egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() => mesh.calc_bounds(),
                    _ => continue,
                };
                // A hair's overlap at an edge is anti-aliasing, not a clash.
                let rect = rect.shrink(1.0);
                if rect.is_positive() && header.contains(rect.center()) {
                    pieces.push(rect);
                }
            }
            assert!(pieces.len() > 3, "{width}: the header drew its controls");
            for (index, a) in pieces.iter().enumerate() {
                assert!(a.min.x >= card.min.x - 1.0 && a.max.x <= card.max.x + 1.0, "{width}: {a:?} leaves the card {card:?}");
                for b in &pieces[index + 1..] {
                    assert!(!a.intersects(*b), "{width}: {a:?} overlaps {b:?}");
                }
            }

            let texts = painted_texts(&output);
            let in_header = |text: &str| texts.iter().any(|(painted, rect)| painted.contains(text) && header.contains(rect.center()));
            if width >= 1_000.0 {
                assert!(in_header("Refresh Model") && in_header("Pose"), "{width}: {texts:?}");
            }
            assert!(!in_header("Rotate"), "{width}: {texts:?}");
            let tools = texts.iter().find(|(text, _)| text.contains("Rotate"));
            let (_, tools) = tools.unwrap_or_else(|| panic!("{width}: no Rotate in the view"));
            assert!(tools.top() > header.bottom() && tools.left() < card.left() + 200.0, "{width}: {tools:?}");
        }
    }
}
