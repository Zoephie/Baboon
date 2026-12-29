//! The HUD Preview tab of a `chud_definition` page, laid out as the bitmap
//! and model previews are: a card with the screen mode and View menu in
//! its header, the screen, and a footer; and a sidebar of cards for the
//! game values, the game state and the widgets.
//!
//! What it draws is made on a worker ([`BuildWork`]) and stays on show until
//! the next one lands. A change of a tag reaches the page as a `TagChange`
//! and is asked of the list of what the HUD was made from ([`MadeFrom`]).

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use eframe::egui::{self, Align2, FontId, Pos2, Rect, RichText, Sense, Stroke, Ui, Vec2};

use blam_tags::math::{RealPoint2d, RealVector2d};
use blam_tags::{ChangedParts, StoreId, TagChange, TagFile, TagLoadError, TagReadList};

use blam_render::interface::chud::chud_draw::{
    HiddenLayers, HudQuad, HudScene, HudSources, Look, SceneSettings, build_scene, point_taken_to,
};
use blam_render::interface::chud::chud_load::{HudArt, values_read};
use blam_render::main::load_pool::panic_detail;
use blam_render::main::preview_load::{LoadError, LoadProgress};
use blam_render::render::views::render_view_frame::ViewProblem;
use blam_shade::shader_library::{ShaderLibrary, ShaderLibraryConfig, ShaderSession};
use blam_sim::animations::clip_poses::ObjectClips;
use blam_sim::interface::chud::chud_definitions::{
    Base, FieldsAt, HudDefinition, Layer, Placement, PlacementWrite, ScreenMode,
};
use blam_sim::interface::chud::chud_globals_definitions::{GLOBALS_PATH, HudGlobals, HudSkin};
use blam_sim::interface::chud::chud_layout::{
    ELITE, GameStates, Motion, SHOW_EVERY_WIDGET, Values, anchor_point, boot_length, default_states, group_point, is_count,
    layer_states, missing, most_of, placement_for, safe_area, shows,
};
use blam_sim::interface::chud::chud_sources::{
    HudChoice, SKIN_NAMES, ce_grenade_hud, grenade_names, may_reference_huds, object_huds, resting_values,
    tag_path_key, weapon_hud,
};
#[cfg(test)]
use blam_sim::interface::chud::hud_interfaces_halo1::ce_child_huds;
use blam_sim::interface::chud::hud_interfaces_halo1::{GRHI, UNHI, WPHI, ce_hud_globals};
use blam_sim::interface::chud::new_hud_definitions_halo2::{NHDT, h2_hud_globals};
use blam_sim::objects::object_definitions::ObjectDefinition;
use blam_sim::render_methods::shader_files::TagShaderFiles;
use blam_sim::tag_files::{TagKit, Tags};
use blam_sim::units::units::{Equippable, UnitHolds, kit_equippables};

use super::drag::{AlignTarget, Drag, DragKind, Guide, Hang, SNAP_ANCHORS, pivot_of, snap_anchors};
use crate::app::editor::fields::{BoxPart, draw_foundation_card, draw_resettable_card};
use crate::app::model_preview::load::changes::{DueChanges, TagChanges};
use crate::app::model_preview::load::job::{JobCx, JobKind, LoadJob};
use crate::app::model_preview::next::host::clock::PreviewClock;
use crate::app::model_preview::next::host::present::{draw_failure, draw_loading_card, draw_reload_ring, problem_text};
use crate::app::model_preview::next::host::state::host;
use crate::app::model_preview::next::host::view::{PanePicture, ViewContent};
use crate::app::model_preview::panel::notes::{Note, NoteLevel, NoteSource, Notes, draw_note_line};
use crate::app::model_preview::panel::{CardRows, name_cell, name_column_width};
use crate::app::model_preview::state::{ModelPreviewBackground, ModelTagPanelTab, PreviewHelp, PreviewTab, backdrop};
use crate::app::model_preview::{
    ModelPreviewSectionPart, PreviewPage, SectionKind, draw_model_preview_section_with_header_wrap,
};
use crate::app::ui_kit::checkbox::CheckboxUi as _;
use crate::app::ui_kit::dock::{
    RailIcon, SidebarLimits, TAB_RAIL_WIDTH, in_rect,
};
use crate::app::ui_kit::pane_layouts::{LayoutChange, LayoutKind, LayoutPage, LayoutPick, draw_in_menu_strip, draw_layout_menu, split_menu_strip};
use crate::app::ui_kit::pane_grid::{ColumnSpec, GridSpec, GridState, GridTab, Side};
use crate::app::ui_kit::pace::{self, Pace};
use crate::app::ui_kit::picker::{PickerButton, PickerSearch, picker_searchable_when};
use crate::app::ui_kit::style::{grid_line, hud_area_guide, hud_title_safe_guide, subtle_dark};
use crate::app::ui_kit::{
    ButtonIcon, foundation_block_text, foundation_group_bg, foundation_group_edge, foundation_section_bar,
    plain_railed_slider, right_aligned_icon_text_dropdown_button, style_list_menu, text_dark,
};
use crate::core::game::GameId;
use crate::core::source::TagEntry;
use crate::core::tag_path;

const CHDT: u32 = u32::from_be_bytes(*b"chdt");
const WEAPON: u32 = u32::from_be_bytes(*b"weap");
const BIPED: u32 = u32::from_be_bytes(*b"bipd");

/// Whether a page of `group_tag` in `game` has a HUD Preview tab.
pub(in crate::app) fn has_hud_preview(group_tag: u32, game: Option<GameId>) -> bool {
    HudKind::of(game).is_some_and(|kind| kind.groups().contains(&group_tag))
}

/// Which game's HUD definitions a page's preview reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HudKind {
    /// Reach's, Halo 3's and ODST's `chud_definition`.
    Chud,
    /// Halo 2's `new_hud_definition`.
    H2,
    /// Halo CE's unit, weapon and grenade HUD interfaces.
    Ce,
}

impl HudKind {
    /// `None` for a game whose HUD is no tag of these.
    fn of(game: Option<GameId>) -> Option<Self> {
        match game? {
            GameId::HaloReach | GameId::Halo3 | GameId::Halo3Odst => Some(Self::Chud),
            GameId::Halo2 => Some(Self::H2),
            GameId::HaloCe => Some(Self::Ce),
            GameId::Halo2Amp | GameId::Halo4 | GameId::Halo5 | GameId::HaloCeSpeartest | GameId::CampaignEvolved => None,
        }
    }

    /// The groups a HUD of this kind can be, in the order a path is looked for
    /// under them.
    fn groups(self) -> &'static [u32] {
        match self {
            Self::Chud => &[CHDT],
            Self::H2 => &[NHDT],
            Self::Ce => &[UNHI, WPHI, GRHI],
        }
    }

    /// The group a weapon's HUD of this kind is.
    fn weapon_group(self) -> u32 {
        match self {
            Self::H2 => NHDT,
            Self::Ce => WPHI,
            Self::Chud => CHDT,
        }
    }

    /// The group the HUD at `path` is, the first of the kind's where there is
    /// none.
    fn group_of(self, tags: &Tags, path: &str) -> u32 {
        let groups = self.groups();
        groups.iter().copied().find(|group| groups.len() == 1 || tags.exists((*group, path))).unwrap_or(groups[0])
    }

    /// The HUD definition at `path`.
    fn load(self, tags: &Tags, path: &str, mode: ScreenMode) -> Result<Arc<HudDefinition>, TagLoadError> {
        tags.runtime((self.group_of(tags, path), path), &mode)
    }

    /// The screen mode standing for those a HUD reads the same in as
    /// `mode`: Halo 2's and CE's name other sprites in split screen, where
    /// the rest read one HUD and place it by mode.
    fn read_as(self, mode: ScreenMode) -> ScreenMode {
        match (self, mode) {
            (Self::Chud, _) | (_, ScreenMode::FullscreenStandard) => ScreenMode::FullscreenWide,
            (_, ScreenMode::QuarterscreenStandard) => ScreenMode::QuarterscreenWide,
            (_, mode) => mode,
        }
    }
}

impl HudPreviewState {
    /// Collects answers and notifications even while this page is hidden.
    /// The next drawing supplies the kit view for any further work.
    pub(in crate::app) fn poll(&mut self, changes: &mut TagChanges) {
        if self.build.is_none() && self.built.is_none() && self.failed.is_none() && self.huds.page.is_none() {
            return;
        }
        self.take_changes(changes);
        self.poll_build();
        self.poll_huds();
        self.poll_weapons();
    }

    /// The game states the screen is drawn in: those ticked, and with Show
    /// Every Widget on, the state that shows all of them.
    fn shown_states(&self) -> std::borrow::Cow<'_, GameStates> {
        if !self.show_every_widget {
            return std::borrow::Cow::Borrowed(&self.states);
        }
        let mut states = self.states.clone();
        states.insert(SHOW_EVERY_WIDGET.to_owned());
        std::borrow::Cow::Owned(states)
    }
}

const MODES: [(ScreenMode, &str); 5] = [
    (ScreenMode::FullscreenWide, "Fullscreen (16:9)"),
    (ScreenMode::FullscreenStandard, "Fullscreen (4:3)"),
    (ScreenMode::Halfscreen, "Split Screen, Half"),
    (ScreenMode::QuarterscreenWide, "Split Screen, Quarter (16:9)"),
    (ScreenMode::QuarterscreenStandard, "Split Screen, Quarter (4:3)"),
];

const BACKGROUNDS: [(ModelPreviewBackground, &str); 4] = [
    (ModelPreviewBackground::Black, "Black"),
    (ModelPreviewBackground::Theme, "Theme"),
    (ModelPreviewBackground::White, "White"),
    (ModelPreviewBackground::GreenScreen, "Green Screen"),
];

const LOOKS: [(Look, &str, &str); 2] = [
    (Look::Game, "Game Shaders", "Each widget through the kit's own HUD shader, coloured and bent as in game."),
    (Look::Bitmaps, "Bitmaps Only", "Each widget's bitmap as it is, as Foundation shows them."),
];

/// The left column, which holds Widgets at first, as layers sit beside a
/// canvas: its strip included.
const WIDGETS_LIMITS: SidebarLimits = SidebarLimits {
    min: 180.0 + TAB_RAIL_WIDTH,
    max: 420.0 + TAB_RAIL_WIDTH,
    min_main: 560.0,
    gap: 8.0,
};

const SIDEBAR_LIMITS: SidebarLimits = SidebarLimits {
    min: 220.0 + TAB_RAIL_WIDTH,
    max: 480.0 + TAB_RAIL_WIDTH,
    min_main: 320.0,
    gap: 8.0,
};

/// The page's two columns, neither folding by the page's width.
const GRID: GridSpec = [
    ColumnSpec { limits: WIDGETS_LIMITS, fold_below: 0.0 },
    ColumnSpec { limits: SIDEBAR_LIMITS, fold_below: 0.0 },
];

/// The panes' tabs where they start: Widgets left of the screen, the rest
/// right of it.
fn new_grid() -> GridState {
    GridState::new([260.0 + TAB_RAIL_WIDTH, 280.0 + TAB_RAIL_WIDTH])
}

/// The room between the sidebar's border and its cards.
const SIDEBAR_PADDING: f32 = 8.0;

/// The page's tabs, in the panes of the shared grid (`ui_kit::pane_grid`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SidebarTab {
    Widgets,
    Details,
    Weapons,
    Values,
    GameState,
}

impl SidebarTab {
    const ALL: [Self; 5] = [Self::Widgets, Self::Details, Self::Weapons, Self::Values, Self::GameState];

    fn id(self) -> &'static str {
        match self {
            Self::Widgets => "widgets",
            Self::Details => "details",
            Self::Weapons => "weapons",
            Self::Values => "values",
            Self::GameState => "states",
        }
    }

    fn icon(self) -> RailIcon {
        match self {
            Self::Widgets => RailIcon::Button(ButtonIcon::Group),
            Self::Details => RailIcon::Tag(*b"chdt"),
            Self::Weapons => RailIcon::Tag(*b"weap"),
            Self::Values => RailIcon::Button(ButtonIcon::Function),
            Self::GameState => RailIcon::Button(ButtonIcon::Filter),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Widgets => "Widgets",
            Self::Details => "Details",
            Self::Weapons => "Weapons",
            Self::Values => "Values",
            Self::GameState => "Game State",
        }
    }
}

const FOOTER_HEIGHT: f32 = 32.0;

/// The line of notes above the footer, while there are any.
const NOTE_HEIGHT: f32 = 20.0;

fn mode_label(mode: ScreenMode) -> &'static str {
    MODES.iter().find(|(known, _)| *known == mode).map_or("", |(_, label)| label)
}

/// The tag of a page, spelled as its entry spells it: some disks tell letter
/// case apart.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PageTag {
    /// The kit it is read from.
    store: StoreId,
    group: u32,
    path: String,
}

impl PageTag {
    fn of(kit: &TagKit, entry: &TagEntry) -> Self {
        Self { store: kit.store().id(), group: entry.group_tag, path: entry.display_path.clone() }
    }

    fn address(&self) -> (u32, &str) {
        (self.group, &self.path)
    }
}

/// All that says which HUD is made: the same request twice gives the same HUD,
/// unless a tag has changed ([`MadeFrom`]).
#[derive(Debug, Clone, PartialEq, Eq)]
struct BuildRequest {
    page: PageTag,
    /// The HUD an object page names; `None` on a HUD's own page.
    hud: Option<String>,
    skin: usize,
    /// The screen mode it is read for ([`HudKind::read_as`]).
    mode: ScreenMode,
    /// The weapons a biped's HUD shows it holding, in hand and on its back.
    weapons: Weapons,
}

/// What was read from the kit for one [`BuildRequest`].
struct Built {
    request: BuildRequest,
    /// The game's HUD definitions read: Halo 2's and CE's placements the
    /// Details card and Edit mode can't write yet.
    kind: HudKind,
    /// The game's units dual wield: the Weapons card offers a Secondary.
    dual_wield: bool,
    /// The kit's game: which anchors a drag can join.
    game: Option<GameId>,
    /// The group of the HUD the page shows (a CE unit's, weapon's or
    /// grenades' interface), for its Open button.
    main_group: u32,
    /// For tests: a CE weapon HUD's children and a CE unit's grenade HUD.
    #[cfg(test)]
    other_huds: Vec<String>,
    /// Every game state its widgets name, in order.
    conditions: Vec<String>,
    /// The requested weapons' own HUDs, which the Widgets card opens.
    weapon_huds: Weapons,
    /// How long the HUD takes to boot up, in milliseconds.
    boot_length: f32,
    /// The grenades its grenade collections were drawn for, by name.
    grenades: Arc<[String]>,
    hud: HudDefinition,
    globals: Arc<HudGlobals>,
    /// Its widgets' bitmaps, shaders and texts, which the next build of the
    /// same HUD takes over: an edit reads again only what it changed.
    art: Arc<HudArt>,
    timed_shader: bool,
    /// Every game value a widget reads, in order.
    inputs: Vec<String>,
    /// The game values its weapon rests at: its bloom.
    resting: std::collections::BTreeMap<String, f32>,
}

/// The tags one part of the page was made from, and whether it has to be made
/// again.
#[derive(Default)]
struct MadeFrom {
    reads: TagReadList,
    due: bool,
    /// While it is being made: the last change of each tag since. The list
    /// that comes back says which of them it has seen.
    meanwhile: Option<Vec<TagChange>>,
}

impl MadeFrom {
    fn begins(&mut self) {
        self.due = false;
        self.meanwhile = Some(Vec::new());
    }

    /// The work ended; `None`: without a list, so what is on show is still
    /// made from the last one.
    fn landed(&mut self, reads: Option<TagReadList>) {
        if let Some(reads) = reads {
            self.reads = reads;
        }
        for change in self.meanwhile.take().into_iter().flatten() {
            self.note(&change);
        }
    }

    fn note(&mut self, change: &TagChange) {
        if let Some(meanwhile) = &mut self.meanwhile {
            meanwhile.retain(|earlier| earlier.tag != change.tag);
            meanwhile.push(change.clone());
            return;
        }
        let Some(read) = self.reads.get(&change.tag) else {
            return;
        };
        if read.same(&change.to) {
            return;
        }
        if change.parts == ChangedParts::Nothing && read.same(&change.from) {
            // A save: the same content under another version.
            self.reads.set(&change.tag, change.to.clone());
        } else {
            self.due = true;
        }
    }
}

/// A build on its way.
struct Build {
    request: BuildRequest,
    /// The app frame it began in: it has seen what was written before.
    began: u64,
    job: LoadJob<Finished>,
}

/// What a build came back with.
struct Finished {
    /// The HUD, or why there is none.
    built: Result<Built, String>,
    /// What it read, a HUD that could not be made too: a change there is the
    /// reason to try again.
    reads: TagReadList,
    /// What was left out of it, and why.
    notes: Vec<Arc<str>>,
    /// The weapon it found for a HUD's own page, by the page's path.
    page_weapon: Option<(String, Option<String>)>,
}

/// A request no HUD could be made for: tried again when a tag it read has
/// changed, or by the Retry button.
struct Failed {
    request: BuildRequest,
    why: String,
}

/// An object page's HUDs.
#[derive(Default)]
struct HudList {
    /// The page they are listed for.
    page: Option<PageTag>,
    /// `None` until the first list is in.
    choices: Option<Vec<HudChoice>>,
    from: MadeFrom,
    job: Option<LoadJob<(Vec<HudChoice>, TagReadList)>>,
}

/// The weapons with a HUD a biped can hold: listed on a worker the first time
/// their picker opens, as listing reads every weapon in the kit, and again
/// while it is open once one of those tags has changed.
#[derive(Default)]
struct WeaponList {
    listed: Option<Vec<Equippable>>,
    from: MadeFrom,
    /// The picker is open: it shows the weapons as they are now.
    wanted: bool,
    job: Option<LoadJob<(Vec<Equippable>, TagReadList)>>,
}

/// A placement moved in the preview, which shows it ahead of the HUD
/// definition it is written into: a build that began before may still land.
struct Move {
    /// Of its [`HudPlacementEdit`].
    serial: u64,
    target: HudDetailsTarget,
    placed: Placement,
    /// The app frame its edit was handed over in, to be written at that
    /// frame's end; `None` while it waits.
    written: Option<u64>,
}

/// One page's HUD Preview: the tab, its choices and what it read.
pub(in crate::app) struct HudPreviewState {
    /// The HUD Preview tab is the one showing, not Tag Fields.
    pub(in crate::app) open: bool,
    /// On a HUD's own page: the page's path, and the weapon whose HUD it
    /// is, once looked up (`None` inside: no weapon names it). Found once a
    /// page, as its resting bloom comes from that weapon.
    page_weapon: Option<(String, Option<String>)>,
    /// The weapons the kit's reference index says reference the page's
    /// HUD, by page path; `None` inside when the index isn't built yet.
    page_weapon_candidates: Option<(String, Option<Vec<String>>)>,
    mode: ScreenMode,
    states: GameStates,
    /// Draw every widget whatever the game state.
    show_every_widget: bool,
    values: Values,
    background: ModelPreviewBackground,
    look: Look,
    /// Bend the HUD through the curvature, as the game does, or lay it
    /// out flat.
    curved: bool,
    /// Draw the crosshair lowered, as the games shipped, not centred.
    lowered_crosshair: bool,
    /// Pose widgets by their active animations.
    animate: bool,
    /// Play the boot-up next frame: when the preview opens, another HUD is
    /// picked, or Replay Boot-Up is clicked.
    boot_wanted: bool,
    /// When the boot-up playing started, by the tab's clock.
    boot_from: Option<f64>,
    /// The game used when the HUD first took the tab clock.
    clock_game: Option<GameId>,
    /// Widget groups and widgets switched off in the Widgets card.
    hidden: HiddenLayers,
    /// Widget groups opened out in the Widgets card, by collection.
    expanded: std::collections::HashSet<usize>,
    /// The HUD and weapons `hidden` and `expanded` were set for: another
    /// HUD starts with every layer shown and every group closed.
    layers_of: Option<(Option<String>, Weapons)>,
    /// The HUD whose row's Open button was pressed in the Widgets card, by
    /// path and group, for the page to open in a tab of its own.
    open_request: Option<(String, u32)>,
    /// When `time` animations started playing, by the tab's clock: at the
    /// boot-up or the last change of game states. `None` once settled.
    clock_from: Option<f64>,
    /// Restart `clock_from` next frame: the game states changed.
    clock_wanted: bool,
    /// For screenshots: a moment of the boot-up to hold, in milliseconds.
    #[cfg(test)]
    boot_held: Option<f32>,
    /// Draw the title-safe guide, 10% in from the screen's edges.
    title_safe: bool,
    /// Zoomed in, a bitmap's pixels show as crisp squares.
    crisp_pixels: bool,
    /// Draw the outline of where the game stretches the HUD.
    hud_area: bool,
    /// A grid in the HUD's virtual pixels, bent as the widgets are.
    grid: HudGrid,
    /// The widget picked, by collection and widget.
    selected: Option<(usize, usize)>,
    /// The widget group picked in the Widgets pane, when no widget is.
    group_picked: Option<usize>,
    /// The HUD picked by its row in the Widgets pane, on a page that shows
    /// several, when no group or widget is.
    hud_picked: Option<Layer>,
    /// The widget was picked on the screen: the Widgets pane opens its HUD
    /// and group and scrolls its row into view.
    reveal: bool,
    /// Edit mode: dragging a widget, group or origin moves it in its HUD
    /// definition.
    editing: bool,
    /// The drag under way in Edit mode.
    drag: Option<Drag>,
    /// The last scene drawn, which a drag's first press is measured on.
    last_scene: Option<Arc<HudScene>>,
    /// What the last scene was built for.
    scene_for: Option<SceneFor>,
    /// The widget and shader times of the last scene.
    scene_motion: Option<(Motion, Option<f64>)>,
    /// Placements Edit mode moved, for the Details card's side to write.
    edits: Vec<HudPlacementEdit>,
    /// The last move of each placement, until a build has seen it written.
    moves: Vec<Move>,
    /// How many placements were moved, which numbers them.
    moved: u64,
    /// The app frame the page was drawn in last.
    app_frame: u64,
    /// Why the last drag in Edit mode moved nothing.
    notice: Option<String>,
    /// What the drag under way has lined up with, for its guides.
    guides: Vec<Guide>,
    /// Where the screen was drawn last pass: the part of the preview it
    /// shows in, which zooming in leaves it larger than.
    screen_rect: Option<Rect>,
    /// How far in the screen is zoomed: 1 fits it to the preview.
    zoom: f32,
    /// How far the zoomed screen's middle is moved from the fitted one's.
    pan: Vec2,
    /// Where the screen fits unzoomed, last pass.
    last_fit: Option<Rect>,
    /// The display's pixels to a point, last pass.
    pixels_per_point: f32,
    /// The last press was on the screen, so the arrow keys nudge what is
    /// picked there.
    screen_focus: bool,
    /// The Details card's room in the sidebar, which the tag pane fills
    /// once its own drawing is done, as the Model Preview's Materials card.
    pub(in crate::app) details_slot: Option<crate::app::editor::CardSlot>,
    /// How tall the Details card drew last pass.
    pub(in crate::app) details_height: Option<f32>,
    /// The HUD definitions Details opened for this page, by path: the key
    /// of each document, or why it would not open.
    pub(in crate::app) details_documents: HashMap<String, Result<String, String>>,
    /// Those documents' own definitions, for their fields' help.
    pub(in crate::app) details_docs: HashMap<String, Arc<crate::app::help::DefDocs>>,
    /// Where the page's tabs are, which of them show, and the panes' sizes.
    panes: GridState,
    /// The saved layout the panes show (`ui_kit::pane_layouts`), and one
    /// picked, laid out once the panes next draw.
    layout_pick: LayoutPick,
    pending_layout: Option<LayoutChange>,
    /// The HUDs folded shut in the Widgets pane, on a page that shows
    /// several.
    folded_huds: std::collections::HashSet<Layer>,
    /// The HUD on show, until the next one lands.
    built: Option<Built>,
    made: MadeFrom,
    build: Option<Build>,
    failed: Option<Failed>,
    /// What was left out of the picture, and why.
    notes: Notes,
    huds: HudList,
    /// The HUD picked among them.
    choice: usize,
    /// The skin picked; `None` follows the HUD's own.
    skin: Option<usize>,
    /// The page is a biped's: its HUD shows the weapons it holds.
    holds_weapons: bool,
    weapon_list: WeaponList,
    /// The weapons picked, in hand and on its back, by tag path.
    weapons: Weapons,
    /// The grenade picked as selected, by its index in the globals: the
    /// others show as carried. `None` selects none.
    grenade: Option<usize>,
}

/// The Weapons card's rows: the weapon in hand, the one dual wielded in
/// the left (Halo 2's and Halo 3's), and the one on the back.
const WEAPON_SLOTS: [(&str, Layer); 3] =
    [("Primary", Layer::Held), ("Secondary", Layer::Secondary), ("Backpack", Layer::Backpacked)];

/// A biped's weapons, one per [`WEAPON_SLOTS`] row, by tag path.
type Weapons = [Option<String>; 3];

/// Whether `game`'s units dual wield: Halo 2's, Halo 3's and ODST's.
fn dual_wields(game: Option<GameId>) -> bool {
    match game {
        Some(GameId::Halo2 | GameId::Halo3 | GameId::Halo3Odst) => true,
        Some(
            GameId::HaloCe
            | GameId::Halo2Amp
            | GameId::HaloReach
            | GameId::Halo4
            | GameId::Halo5 | GameId::HaloCeSpeartest
            | GameId::CampaignEvolved,
        )
        | None => false,
    }
}

impl HudPreviewState {
    /// Whether the weapon of the HUD page at `page` is still to be found.
    pub(in crate::app) fn wants_page_weapon(&self, page: &str) -> bool {
        self.page_weapon.as_ref().is_none_or(|(known, _)| known != page)
            && self.page_weapon_candidates.as_ref().is_none_or(|(known, _)| known != page)
    }

    /// The weapons that reference the HUD page at `page`, from the kit's
    /// reference index (`None`: no index yet, so the kit is searched).
    pub(in crate::app) fn offer_page_weapons(&mut self, page: &str, weapons: Option<Vec<String>>) {
        self.page_weapon_candidates = Some((page.to_owned(), weapons));
    }
}

impl Default for HudPreviewState {
    fn default() -> Self {
        Self {
            open: false,
            page_weapon: None,
            page_weapon_candidates: None,
            mode: ScreenMode::FullscreenWide,
            states: default_states(),
            show_every_widget: false,
            values: Values::default(),
            background: ModelPreviewBackground::Black,
            look: Look::Game,
            curved: true,
            lowered_crosshair: false,
            animate: true,
            boot_wanted: true,
            boot_from: None,
            clock_game: None,
            clock_from: None,
            clock_wanted: false,
            hidden: HiddenLayers::default(),
            expanded: std::collections::HashSet::new(),
            layers_of: None,
            open_request: None,
            #[cfg(test)]
            boot_held: None,
            title_safe: false,
            crisp_pixels: false,
            hud_area: false,
            grid: HudGrid::Off,
            selected: None,
            group_picked: None,
            hud_picked: None,
            reveal: false,
            editing: false,
            drag: None,
            last_scene: None,
            scene_for: None,
            scene_motion: None,
            edits: Vec::new(),
            moves: Vec::new(),
            moved: 0,
            app_frame: 0,
            notice: None,
            guides: Vec::new(),
            screen_rect: None,
            zoom: 1.0,
            pan: Vec2::ZERO,
            last_fit: None,
            pixels_per_point: 1.0,
            screen_focus: false,
            details_slot: None,
            details_height: None,
            details_documents: HashMap::new(),
            details_docs: HashMap::new(),
            panes: new_grid(),
            layout_pick: LayoutPick::default(),
            pending_layout: None,
            folded_huds: std::collections::HashSet::new(),
            built: None,
            made: MadeFrom::default(),
            build: None,
            failed: None,
            notes: Notes::default(),
            huds: HudList::default(),
            choice: 0,
            skin: None,
            holds_weapons: false,
            weapon_list: WeaponList::default(),
            weapons: [None, None, None],
            grenade: Some(0),
        }
    }
}

impl HudPreviewState {
    /// The HUD definition the Widgets card asked to open, if any: taken,
    /// so it opens once.
    pub(in crate::app) fn take_open_request(&mut self) -> Option<(String, u32)> {
        self.open_request.take()
    }
}

/// What the Details card edits: a widget, or a widget group, of one HUD
/// definition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::app) struct HudDetailsTarget {
    /// The HUD definition's path, or `None` for the page's own tag.
    pub(in crate::app) hud: Option<String>,
    /// Its element of `widget collections`.
    pub(in crate::app) collection: usize,
    /// The widget's block and element in that collection; `None` for the
    /// group itself.
    pub(in crate::app) widget: Option<(&'static str, usize)>,
    /// Halo 2's and CE's: where the widget's own fields are, in place of
    /// `collection` and `widget`.
    pub(in crate::app) at: Option<Arc<FieldsAt>>,
}

/// A placement Edit mode moved, for the Details card's side to write into
/// the HUD definition it comes from.
#[derive(Debug, Clone)]
pub(in crate::app) struct HudPlacementEdit {
    pub(in crate::app) target: HudDetailsTarget,
    /// Its element of the `placement data` block.
    pub(in crate::app) index: usize,
    /// Its new anchor, when it was dropped on another.
    pub(in crate::app) anchor: Option<String>,
    pub(in crate::app) offset: RealVector2d,
    /// Its new origin, when its origin was moved.
    pub(in crate::app) origin: Option<RealVector2d>,
    /// The widget's or group's name, to say what moved.
    pub(in crate::app) name: String,
    /// Halo 2's and CE's: how the move is written into its fields.
    pub(in crate::app) write: Option<Arc<PlacementWrite>>,
    /// Which [`Move`] of the preview it is.
    serial: u64,
}

/// Where widget `widget` of collection `collection` (or the group itself)
/// comes from: its HUD definition and its elements there.
fn target_of(built: &Built, collection: usize, widget: Option<usize>) -> Option<HudDetailsTarget> {
    let group = built.hud.collections.get(collection)?;
    let hud = match WEAPON_SLOTS.iter().position(|(_, of)| *of == group.layer) {
        Some(slot) => Some(built.weapon_huds[slot].clone()?),
        None => built.request.hud.clone(),
    };
    let Some(widget) = widget else {
        // Halo 2's and CE's groups are the preview's own, by anchor.
        return (built.kind == HudKind::Chud).then_some(HudDetailsTarget { hud, collection: group.source, widget: None, at: None });
    };
    let widget = group.widgets.get(widget)?;
    let at = widget.base.fields_at.clone();
    // A CE weapon HUD's child's widgets are that tag's.
    let hud = at.as_ref().and_then(|at| at.hud.clone()).or(hud);
    Some(HudDetailsTarget { hud, collection: group.source, widget: Some(widget.source), at })
}

impl HudPreviewState {
    /// What the Details card shows: the widget picked, or the group, in the
    /// HUD definition it comes from.
    pub(in crate::app) fn details_target(&self) -> Option<HudDetailsTarget> {
        let built = self.built.as_ref()?;
        match (self.selected, self.group_picked) {
            (Some((collection, widget)), _) => target_of(built, collection, Some(widget)),
            (None, Some(collection)) => target_of(built, collection, None),
            (None, None) => None,
        }
    }

    /// The screen, while Edit mode is on: a press there makes the picked
    /// widget's HUD definition the one Undo steps, as a press in Details
    /// does.
    pub(in crate::app) fn edit_screen(&self) -> Option<Rect> {
        self.screen_rect.filter(|_| self.editing)
    }

    /// The placements Edit mode moved since last asked, to write.
    pub(in crate::app) fn take_placement_edits(&mut self) -> Vec<HudPlacementEdit> {
        for moved in &mut self.moves {
            moved.written.get_or_insert(self.app_frame);
        }
        std::mem::take(&mut self.edits)
    }

    /// Edits that could not be written yet (their HUD definition is still
    /// opening), to try again next frame.
    pub(in crate::app) fn keep_placement_edits(&mut self, edits: Vec<HudPlacementEdit>) {
        for moved in self.moves.iter_mut().filter(|moved| edits.iter().any(|edit| edit.serial == moved.serial)) {
            moved.written = None;
        }
        self.edits.extend(edits);
    }

    /// What each part of the HUD page was made from, for the folder watch.
    pub(in crate::app) fn read_lists(&self) -> impl Iterator<Item = &TagReadList> {
        [&self.made.reads, &self.huds.from.reads, &self.weapon_list.from.reads]
            .into_iter().filter(|reads| !reads.is_empty())
    }
}

#[cfg(test)]
impl HudPreviewState {
    /// Every HUD definition the preview shows, by path, but the page's own.
    pub(in crate::app) fn shown_huds(&self) -> Vec<String> {
        let Some(built) = &self.built else {
            return Vec::new();
        };
        built.request.hud.iter().chain(built.weapon_huds.iter().flatten()).chain(&built.other_huds).cloned().collect()
    }

    /// For tests: the HUD is read, with no newer reading under way or due.
    pub(in crate::app) fn is_read_for_shot(&self) -> bool {
        // A HUD's own page has no list.
        let listed = self.huds.page.is_none() || (self.huds.job.is_none() && !self.huds.from.due);
        self.built.is_some() && self.build.is_none() && !self.made.due && self.moves.is_empty() && listed
    }

    pub(in crate::app) fn reading_for_test(&self) -> bool {
        self.build.is_some()
    }

    /// For tests: picks the first widget named `name`, or with
    /// `group:` before it, the first group.
    pub(in crate::app) fn select_for_shot(&mut self, name: &str) {
        let Some(built) = &self.built else {
            return;
        };
        if let Some(group) = name.strip_prefix("group:") {
            self.group_picked = built.hud.collections.iter().position(|collection| collection.base.name == group);
            return;
        }
        let (group, name) = name.split_once('/').map_or((None, name), |(group, widget)| (Some(group), widget));
        self.selected = built.hud.collections.iter().enumerate().find_map(|(index, collection)| {
            if group.is_some_and(|group| group != collection.base.name) {
                return None;
            }
            collection.widgets.iter().position(|widget| widget.base.name == name).map(|widget| (index, widget))
        });
    }

    /// For tests: nudges what is picked, as the arrow keys do in Edit mode.
    pub(in crate::app) fn nudge_for_test(&mut self, by: [f32; 2]) {
        nudge_picked(self, by.into());
    }

    /// For tests: the scene last drawn.
    #[cfg(any(target_os = "macos", windows))]
    pub(in crate::app) fn scene_for_test(&self) -> Option<Arc<HudScene>> {
        self.last_scene.clone()
    }

    /// For tests: the picked widget's offset, as the preview draws it.
    pub(in crate::app) fn picked_offset_for_test(&self) -> Option<[f32; 2]> {
        let (collection, widget) = self.selected?;
        let widget = self.built.as_ref()?.hud.collections.get(collection)?.widgets.get(widget)?;
        Some(widget.base.placements.first()?.offset.to_array())
    }
}

#[cfg(test)]
impl HudPreviewState {
    /// For screenshots: the sidebar's `tab` (details, weapons, values or
    /// states) shown, or with `folded`, the sidebar folded.
    pub(in crate::app) fn sidebar_for_shot(&mut self, tab: &str) {
        if tab == "folded" {
            self.panes.set_folded(Side::Right, true);
            return;
        }
        let tab = SidebarTab::ALL.into_iter().find(|known| known.id() == tab).unwrap_or(SidebarTab::Details);
        self.panes.show(&every_tab(), tab.id(), &GRID, f32::INFINITY);
    }
}

#[cfg(all(test, any(target_os = "macos", windows)))]
impl HudPreviewState {
    /// Sets a game value and the look, for the app shots.
    pub(in crate::app) fn set_for_shot(&mut self, value: Option<(&str, f32)>, bitmaps: bool, flat: bool) {
        if let Some((name, value)) = value {
            self.values.0.insert(name.to_owned(), value);
        }
        self.look = if bitmaps { Look::Bitmaps } else { Look::Game };
        self.curved = !flat;
        // Shot booted, unless `hold_boot_for_shot` holds a moment of it.
        self.boot_wanted = false;
    }

    /// For screenshots: widget groups opened out (`open`) and switched off
    /// (`hide`) in the Widgets card, by name.
    pub(in crate::app) fn layers_for_shot(&mut self, open: &[String], hide: &[String]) {
        let Some(built) = &self.built else {
            return;
        };
        for (index, collection) in built.hud.collections.iter().enumerate() {
            if open.contains(&collection.base.name) {
                self.expanded.insert(index);
            }
            if hide.contains(&collection.base.name) {
                self.hidden.collections.insert(index);
            }
        }
    }

    /// For screenshots: the Green Screen background, to show dark widgets.
    pub(in crate::app) fn green_screen_for_shot(&mut self) {
        self.background = ModelPreviewBackground::GreenScreen;
    }

    /// For screenshots: every `time` animation played out, as long after
    /// the last change of state (the test clock barely moves).
    pub(in crate::app) fn settle_clock_for_shot(&mut self) {
        self.clock_from = None;
        self.clock_wanted = false;
        self.boot_from = None;
        self.boot_wanted = false;
    }

    /// For screenshots: the crosshair lowered.
    pub(in crate::app) fn lower_crosshair_for_shot(&mut self) {
        self.lowered_crosshair = true;
    }

    /// For screenshots: every widget shown whatever the game state.
    pub(in crate::app) fn show_every_widget_for_shot(&mut self) {
        self.show_every_widget = true;
    }

    /// For screenshots: game states turned on (`zoom lvl 1`, say).
    pub(in crate::app) fn turn_on_for_shot<'a>(&mut self, states: impl IntoIterator<Item = &'a str>) {
        self.states.extend(states.into_iter().map(str::to_owned));
    }

    /// For screenshots: the boot-up held `at` milliseconds in.
    pub(in crate::app) fn hold_boot_for_shot(&mut self, at: f32) {
        self.boot_held = Some(at);
    }

    /// For screenshots: a biped's weapons, in hand and on its back.
    pub(in crate::app) fn hold_for_shot(&mut self, weapons: Weapons) {
        self.weapons = weapons;
        wield(self);
    }

    /// For screenshots: an object page's `index`th HUD.
    pub(in crate::app) fn pick_hud_for_shot(&mut self, index: usize) {
        self.choice = index;
    }

    /// For screenshots: the grid, a line every `spacing` virtual pixels.
    pub(in crate::app) fn edit_for_shot(&mut self) {
        self.editing = true;
    }

    pub(in crate::app) fn mode_for_shot(&mut self, index: usize) {
        self.mode = MODES[index.min(MODES.len() - 1)].0;
    }

    pub(in crate::app) fn grid_for_shot(&mut self, spacing: f32) {
        self.grid = if spacing >= 20.0 { HudGrid::Twenty } else { HudGrid::Ten };
    }

    /// For screenshots: the theme's background.
    #[cfg(test)]
    pub(in crate::app) fn theme_background_for_shot(&mut self) {
        self.background = ModelPreviewBackground::Theme;
    }

    /// For screenshots: both guides on, over the theme's background.
    #[cfg(test)]
    pub(in crate::app) fn show_guides_for_shot(&mut self) {
        (self.title_safe, self.hud_area) = (true, true);
        self.background = ModelPreviewBackground::Theme;
    }
}

/// Sets the values the built HUD's weapon rests at.
fn rest_values(state: &mut HudPreviewState) {
    state.values.1 = state.built.as_ref().map(|built| built.resting.clone()).unwrap_or_default();
}

/// Reads the HUD `request` asks for: the one of its page, or the one the page
/// names, with its weapons' HUDs over it, the globals, and what all their
/// widgets draw with. `page_weapon`: the weapon whose HUD a HUD's own page is.
/// `last`: what the same HUD drew with before its tags changed.
///
/// An error is one of the HUD itself. What else would not load is left out,
/// with a note in the report of `tags`.
fn build(
    request: BuildRequest,
    page_weapon: Option<&str>,
    kind: HudKind,
    tags: &Tags,
    shaders: &ShaderSession,
    last: Option<&HudArt>,
) -> Result<Built, TagLoadError> {
    let game = tags.game();
    let mode = request.mode;
    let hud_path = request.hud.as_deref();
    let main_group = hud_path.map_or(request.page.group, |path| kind.group_of(tags, path));
    let main = match hud_path {
        None => tags.runtime::<HudDefinition>(request.page.address(), &mode)?,
        Some(path) => tags.runtime::<HudDefinition>((main_group, path), &mode)?,
    };
    let mut hud = HudDefinition::clone(&main);
    #[cfg(test)]
    let mut other_huds = Vec::new();
    // The weapon the HUD is for rests at its least bloom: the page's own
    // weapon, the one a biped holds, or the one naming a HUD's own page.
    let at_rest = |weapon: &TagFile| game.map(|game| resting_values(weapon, game)).unwrap_or_default();
    let weapon_at_rest = match hud_path {
        None => page_weapon.and_then(|path| tags.tag((WEAPON, path)).ok()),
        Some(_) => tags.tag(request.page.address()).ok(),
    };
    let mut resting = weapon_at_rest.map(|weapon| at_rest(&weapon)).unwrap_or_default();
    // An Elite's HUD (the Dervish's, multiplayer Elites') starts in its
    // Elite colours and plates. The game sets `hud_elite` from the player's
    // character; the preview has only the HUD's name to go by.
    let elite_hud = kind == HudKind::H2 && {
        let name = tag_path_key(hud_path.unwrap_or(&request.page.path));
        let name = name.rsplit('\\').next().unwrap_or_default();
        name.contains("dervish") || name.contains("elite")
    };
    // A biped's weapons add their own HUDs over its own.
    let mut weapon_huds: Weapons = [None, None, None];
    for ((weapon, (_, layer)), shown_hud) in request.weapons.iter().zip(WEAPON_SLOTS).zip(&mut weapon_huds) {
        let Some(weapon) = weapon.as_deref().and_then(|path| tags.noted(tags.tag((WEAPON, path)))) else {
            continue;
        };
        if layer == Layer::Held {
            resting = at_rest(&weapon);
        }
        let Some(path) = game.and_then(|game| weapon_hud(&weapon, game)) else {
            continue;
        };
        let Some(read) = tags.noted(kind.load(tags, &path, mode)) else {
            continue;
        };
        hud.collections.extend(read.collections.iter().cloned().map(|mut collection| {
            collection.layer = layer;
            collection
        }));
        *shown_hud = Some(path);
    }
    // Grenade collections, once per grenade.
    let grenades = if hud.collections.iter().any(|collection| collection.datasource.as_deref() == Some("grenades")) {
        grenade_names(tags)
    } else {
        Vec::new()
    };
    hud.repeat_grenades(&grenades);
    if kind == HudKind::Ce {
        // A unit's grenades show from the globals' first grenade's HUD.
        if hud_path.is_some()
            && let Some(path) = ce_grenade_hud(tags)
            && let Some(read) = tags.noted(kind.load(tags, &path, mode))
        {
            hud.collections.extend(read.collections.iter().cloned());
            #[cfg(test)]
            other_huds.push(path);
        }
        // The HUD definition already loads its children. Record their paths for tests.
        #[cfg(test)]
        {
            let own = match hud_path {
                None => tags.tag(request.page.address()).ok(),
                Some(path) => tags.tag((WPHI, path)).ok(),
            };
            let shown = weapon_huds.iter().flatten().filter_map(|path| tags.tag((WPHI, path.as_str())).ok());
            for interface in own.into_iter().chain(shown) {
                for path in ce_child_huds(tags, &interface) {
                    if !other_huds.contains(&path) {
                        other_huds.push(path);
                    }
                }
            }
        }
    }
    let globals = match kind {
        HudKind::H2 => Arc::new(h2_hud_globals()),
        HudKind::Ce => Arc::new(ce_hud_globals()),
        HudKind::Chud => {
            tags.noted(tags.runtime::<HudGlobals>((b"chgd", GLOBALS_PATH), &HudSkin(request.skin))).unwrap_or_default()
        }
    };
    let art = match last {
        Some(last) => {
            let mut art = HudArt::clone(last);
            art.refresh(tags, shaders, &hud, &globals, mode);
            art
        }
        None => HudArt::load(tags, shaders, &hud, &globals, mode),
    };
    let mut inputs = values_read(&hud);
    inputs.extend(art.shader_inputs().map(str::to_owned));
    inputs.sort_unstable();
    inputs.dedup();
    Ok(Built {
        kind,
        dual_wield: dual_wields(game),
        game,
        main_group,
        #[cfg(test)]
        other_huds,
        weapon_huds,
        boot_length: boot_length(&hud),
        conditions: hud.conditions(),
        grenades: grenades.into(),
        globals,
        timed_shader: art.is_animated(),
        art: Arc::new(art),
        inputs,
        resting: resting.into_iter().chain(elite_hud.then(|| (ELITE.to_owned(), 1.0))).collect(),
        hud,
        request,
    })
}

/// What a worker needs for a build.
struct BuildWork {
    request: BuildRequest,
    kind: HudKind,
    kit: TagKit,
    shaders: Option<ShaderLibrary>,
    last: Option<Arc<HudArt>>,
    /// On a HUD's own page: the weapon whose HUD it is, if that was found
    /// already (`None`: still to look for, `Some(None)`: none names it).
    page_weapon: Option<Option<String>>,
    /// The weapons the kit's reference index names for it.
    candidates: Option<Vec<String>>,
}

impl BuildWork {
    fn run(self, job: &JobCx) -> Result<Finished, LoadError> {
        let Self { request, kind, kit, shaders, last, page_weapon, candidates } = self;
        let page_weapon = request.hud.is_none().then(|| {
            // Found once a page. Apart from the build's own reading: the HUD
            // is not made from all the weapons the search looks through.
            let weapon = page_weapon.unwrap_or_else(|| weapon_of_hud(&kit.tags(), &request.page.path, candidates.as_deref()));
            (request.page.path.clone(), weapon)
        });
        if job.cancel.is_set() {
            return Err(LoadError::Cancelled);
        }
        let tags = kit.tags();
        // Without a renderer the HUD can still be inspected and edited.
        let shaders = shaders.unwrap_or_else(|| ShaderLibrary::new(ShaderLibraryConfig::default()));
        let session = shaders.session(TagShaderFiles::new(&tags));
        let weapon = page_weapon.as_ref().and_then(|(_, weapon)| weapon.as_deref());
        // Keep what a failed build already read so a change to one of its
        // inputs can retry it, even when this was the first build.
        let built = match catch_unwind(AssertUnwindSafe(|| build(request, weapon, kind, &tags, &session, last.as_deref()))) {
            Ok(result) => result.map_err(|error| error.to_string()),
            Err(panic) => {
                let why = format!("The HUD build stopped: {}", panic_detail(panic.as_ref()));
                eprintln!("{why}");
                Err(why)
            }
        };
        let mut notes = tags.report().notes();
        if let Ok(built) = &built {
            notes.extend(built.art.problems().map(Arc::<str>::from));
        }
        Ok(Finished { built, reads: tags.finish(), notes, page_weapon })
    }
}

/// The weapon whose own HUD is the one at `hud`: among those the kit's
/// reference index names, or before there is an index, among all the kit's.
fn weapon_of_hud(tags: &Tags, hud: &str, candidates: Option<&[String]>) -> Option<String> {
    let game = tags.game()?;
    let key = tag_path_key(hud);
    let names_it = |weapon: &str| {
        let weapon = tags.tag((WEAPON, weapon)).ok();
        weapon.and_then(|weapon| weapon_hud(&weapon, game)).is_some_and(|hud| tag_path_key(&hud) == key)
    };
    match candidates {
        Some(weapons) => weapons.iter().map(|weapon| tag_path_key(weapon)).find(|weapon| names_it(weapon)),
        None => {
            let known = kit_equippables(tags);
            known.iter().filter(|held| is_weapon(held)).find(|held| names_it(&held.option.path)).map(|held| held.option.path.clone())
        }
    }
}

/// Not a piece of equipment, which units hold too.
fn is_weapon(held: &Equippable) -> bool {
    held.option.group == Some(WEAPON)
}

/// The HUDs the object `page` references: a player biped's from the game
/// globals first, then those its own fields name.
fn object_page_huds(tags: &Tags, page: &PageTag) -> Vec<HudChoice> {
    if HudKind::of(tags.game()).is_none() {
        return Vec::new();
    }
    let Some(tag) = tags.noted(tags.tag(page.address())) else {
        return Vec::new();
    };
    object_huds(tags, &tag, &page.path)
}

/// The weapons the biped `page` can hold in either hand whose HUD is there
/// (some of ODST's name one that is not in the kit), by class, then name.
fn list_hud_weapons(tags: &Tags, page: &PageTag) -> Vec<Equippable> {
    let Some(game) = tags.game() else { return Vec::new() };
    let Some(kind) = HudKind::of(Some(game)) else { return Vec::new() };
    let Some(biped) = tags.noted(tags.runtime::<ObjectDefinition>(page.address(), &())) else { return Vec::new() };
    let Some(chain) = ObjectClips::new(tags).chain(&biped) else { return Vec::new() };
    let holds = UnitHolds::read(&biped, &chain, &kit_equippables(tags));
    let primaries = holds.primaries();
    let mut listed: Vec<Equippable> = Vec::new();
    let secondaries = primaries.iter().flat_map(|primary| holds.secondaries(primary));
    for held in primaries.iter().copied().chain(secondaries).filter(|held| is_weapon(held)) {
        if !listed.iter().any(|known| known.option == held.option) {
            listed.push(held.clone());
        }
    }
    listed.retain(|held| {
        let weapon = tags.tag(&held.option).ok();
        let hud = weapon.and_then(|weapon| weapon_hud(&weapon, game));
        hud.is_some_and(|hud| tags.exists((kind.weapon_group(), hud.as_str())))
    });
    let place = |held: &Equippable| {
        (held.class.clone(), tag_path::name(&held.option.path).to_owned(), held.option.path.clone())
    };
    listed.sort_by_cached_key(place);
    listed
}

/// Those of `listed` a row offers: only one that can be dual wielded goes in
/// the left hand.
fn offered_weapons(listed: &[Equippable], layer: Layer) -> Vec<&Equippable> {
    listed.iter().filter(|held| layer != Layer::Secondary || held.dual || held.only_dual).collect()
}

/// The app frame being drawn: the host's count, or without a renderer egui's.
fn app_frame(ctx: &egui::Context) -> u64 {
    host(ctx).map_or_else(|| ctx.cumulative_frame_nr(), |host| host.app_frame())
}

/// The tab's page: the screen's card on the left, the sidebar on the
/// right.
pub(in crate::app) fn draw_hud_preview(ui: &mut Ui, page: &mut PreviewPage<'_, '_>) {
    let Some(kit) = page.tags else {
        ui.label("The HUD Preview needs the tag's kit.");
        return;
    };
    let Some(kind) = HudKind::of(kit.game()) else {
        return;
    };
    let PreviewTab { hud, changes, .. } = &mut *page.tab;
    hud.take_changes(changes);
    let request = BuildRequest {
        page: PageTag::of(kit, page.entry),
        hud: None,
        skin: hud.skin.unwrap_or(0),
        mode: kind.read_as(hud.mode),
        weapons: [None, None, None],
    };
    hud.keep_built(ui.ctx(), kit, kind, request);
    draw_built_page(ui, page.tab);
}

/// Whether an object page references any HUD. A worker lists them, and again
/// when a tag they were found in changes; until its first list is in, a page
/// that shows its HUD Preview goes on doing so.
pub(in crate::app) fn has_object_huds(ctx: &egui::Context, page: &mut PreviewPage<'_, '_>) -> bool {
    let Some(kit) = page.tags.filter(|kit| HudKind::of(kit.game()).is_some() && may_reference_huds(page.entry.group_tag)) else {
        return false;
    };
    let PreviewTab { hud, changes, active_tab, .. } = &mut *page.tab;
    hud.take_changes(changes);
    hud.list_huds(ctx, kit, PageTag::of(kit, page.entry));
    match &hud.huds.choices {
        Some(choices) => !choices.is_empty(),
        None => *active_tab == ModelTagPanelTab::HudPreview,
    }
}

/// An object page's HUD Preview tab: the HUD picked among those it
/// references ([`has_object_huds`] lists them), in its skin.
pub(in crate::app) fn draw_object_hud_preview(ui: &mut Ui, page: &mut PreviewPage<'_, '_>) {
    let Some(kit) = page.tags else {
        ui.label("The HUD Preview needs the tag's kit.");
        return;
    };
    let hud = &mut page.tab.hud;
    if let (None, Some(job)) = (&hud.huds.choices, &hud.huds.job) {
        draw_reading(ui, job.progress(), job.since());
        return;
    }
    let choice = hud.huds.choices.as_ref().and_then(|choices| choices.get(hud.choice));
    let (Some(kind), Some(choice)) = (HudKind::of(kit.game()), choice) else {
        ui.label("This tag names no HUD.");
        return;
    };
    let request = BuildRequest {
        page: PageTag::of(kit, page.entry),
        hud: Some(choice.path.clone()),
        skin: hud.skin.unwrap_or(choice.skin),
        mode: kind.read_as(hud.mode),
        weapons: hud.weapons.clone(),
    };
    hud.list_weapons(ui.ctx(), kit, &request.page);
    hud.keep_built(ui.ctx(), kit, kind, request);
    draw_built_page(ui, page.tab);
}

impl HudPreviewState {
    /// Asks what changed in the kit of each part's own list.
    fn take_changes(&mut self, changes: &mut TagChanges) {
        let parts = [&mut self.made, &mut self.huds.from, &mut self.weapon_list.from];
        match changes.take_for_hud() {
            Some(DueChanges::Everything) => {
                (self.build, self.huds.job, self.weapon_list.job) = (None, None, None);
                for part in parts {
                    part.due = true;
                    part.meanwhile = None;
                }
                (self.page_weapon, self.page_weapon_candidates) = (None, None);
            }
            Some(DueChanges::Tags(changes)) => {
                for part in parts {
                    for change in &changes {
                        part.note(change);
                    }
                }
            }
            None => {}
        }
    }

    /// Has the HUDs of the object `page` listed, and takes the list when it is
    /// in. The last list stays until then.
    fn list_huds(&mut self, ctx: &egui::Context, kit: &TagKit, page: PageTag) {
        if self.huds.page.as_ref() != Some(&page) {
            // Its tag was renamed, or its kit is another one.
            self.holds_weapons = page.group == BIPED;
            self.weapon_list = WeaponList::default();
            self.huds = HudList {
                page: Some(page.clone()),
                from: MadeFrom { due: true, ..MadeFrom::default() },
                ..HudList::default()
            };
        }
        self.poll_huds();
        let list = &mut self.huds;
        if list.job.is_none() && list.from.due {
            list.from.begins();
            let kit = kit.clone();
            list.job = Some(LoadJob::start(ctx, JobKind::Small, true, move |_| {
                let tags = kit.tags();
                let choices = object_page_huds(&tags, &page);
                Ok((choices, tags.finish()))
            }));
        }
    }

    fn poll_huds(&mut self) {
        let list = &mut self.huds;
        if let Some(answer) = list.job.as_mut().and_then(LoadJob::poll) {
            list.job = None;
            match answer {
                Ok((choices, reads)) => {
                    list.from.landed(Some(reads));
                    let chosen = list.choices.as_ref().and_then(|old| old.get(self.choice));
                    self.choice = chosen
                        .and_then(|chosen| choices.iter().position(|choice| choice.path == chosen.path))
                        .unwrap_or_else(|| self.choice.min(choices.len().saturating_sub(1)));
                    list.choices = Some(choices);
                }
                // It stopped, which is in the log: listed again once one of
                // its tags changes.
                Err(_) => {
                    list.from.landed(None);
                    list.choices.get_or_insert_default();
                }
            }
        }
    }

    /// Has a biped's weapons listed once their picker asked, and takes the
    /// list when it is in.
    fn list_weapons(&mut self, ctx: &egui::Context, kit: &TagKit, page: &PageTag) {
        self.poll_weapons();
        let list = &mut self.weapon_list;
        if std::mem::take(&mut list.wanted) && list.job.is_none() && (list.listed.is_none() || list.from.due) {
            list.from.begins();
            let (kit, page) = (kit.clone(), page.clone());
            list.job = Some(LoadJob::start(ctx, JobKind::Small, true, move |_| {
                let tags = kit.tags();
                let weapons = list_hud_weapons(&tags, &page);
                Ok((weapons, tags.finish()))
            }));
        }
    }

    fn poll_weapons(&mut self) {
        let list = &mut self.weapon_list;
        if let Some(answer) = list.job.as_mut().and_then(LoadJob::poll) {
            list.job = None;
            match answer {
                Ok((weapons, reads)) => {
                    list.from.landed(Some(reads));
                    list.listed = Some(weapons);
                }
                // It stopped, which is in the log: the card lists nothing.
                Err(_) => {
                    list.from.landed(None);
                    list.listed.get_or_insert_default();
                }
            }
        }
    }

    /// Has the HUD `request` asks for built when it is another one than on
    /// show, or one of its tags has changed. One build at a time: what changes
    /// meanwhile makes the next one, from the tags as they are then.
    fn keep_built(&mut self, ctx: &egui::Context, kit: &TagKit, kind: HudKind, request: BuildRequest) {
        self.app_frame = app_frame(ctx);
        // Nobody waits for another HUD's any more.
        if self.build.take_if(|build| build.request != request).is_some() {
            self.made.landed(None);
        }
        self.poll_build();
        if self.build.is_some() {
            return;
        }
        // A HUD definition that was to take a move has done so by now, or has
        // refused it: either way the next build shows what it holds.
        self.made.due |= self.moves.iter().any(|moved| moved.written.is_some_and(|written| written < self.app_frame));
        let shown = self.built.as_ref().is_some_and(|built| built.request == request);
        let failed = self.failed.as_ref().is_some_and(|failed| failed.request == request);
        if (shown || failed) && !self.made.due {
            return;
        }
        let path = &request.page.path;
        let work = BuildWork {
            kind,
            kit: kit.clone(),
            shaders: host(ctx).map(|host| host.shaders().clone()),
            last: self.built.as_ref().filter(|built| built.request.page == request.page).map(|built| Arc::clone(&built.art)),
            page_weapon: self.page_weapon.as_ref().filter(|(page, _)| page == path).map(|(_, weapon)| weapon.clone()),
            candidates: match &self.page_weapon_candidates {
                Some((page, weapons)) if page == path => weapons.clone(),
                Some(_) | None => None,
            },
            request: request.clone(),
        };
        self.made.begins();
        let job = LoadJob::start(ctx, JobKind::Small, true, move |job| work.run(job));
        self.build = Some(Build { request, began: self.app_frame, job });
    }

    fn poll_build(&mut self) {
        if let Some(answer) = self.build.as_mut().and_then(|build| build.job.poll())
            && let Some(build) = self.build.take()
        {
            self.land(build.request, build.began, answer);
        }
    }

    /// Takes what the build of `request` came back with. The HUD on show
    /// stays where the same one could not be read again.
    fn land(&mut self, request: BuildRequest, began: u64, answer: Result<Finished, LoadError>) {
        // Whatever came of it, it has seen the moves written before it began.
        self.moves.retain(|moved| moved.written.is_none_or(|written| written >= began));
        let (built, notes) = match answer {
            Ok(Finished { built, reads, notes, page_weapon }) => {
                self.made.landed(Some(reads));
                if page_weapon.is_some() {
                    self.page_weapon = page_weapon;
                }
                (built, notes)
            }
            Err(error) => {
                self.made.landed(None);
                (Err(error.to_string()), Vec::new())
            }
        };
        let note = |level: NoteLevel, text: Arc<str>| Note { level, text };
        match built {
            Ok(built) => {
                self.failed = None;
                self.notes.set(NoteSource::Load, notes.into_iter().map(|text| note(NoteLevel::Partial, text)));
                self.notes.set(NoteSource::Change, []);
                self.show(built);
            }
            Err(why) => {
                if self.built.as_ref().is_some_and(|built| built.request == request) {
                    let text = format!("This shows the HUD as it was last read: {why}");
                    self.notes.set(NoteSource::Change, [note(NoteLevel::NotDrawn, text.into())]);
                } else {
                    cancel_drag(self);
                    self.built = None;
                    self.last_scene = None;
                    self.notes = Notes::default();
                }
                self.failed = Some(Failed { request, why });
            }
        }
    }

    /// Puts `built` on show, with the placements moved since it was read.
    fn show(&mut self, mut built: Built) {
        if self.built.as_ref().is_some_and(|last| {
            last.request.page != built.request.page || last.request.hud != built.request.hud
        }) {
            (self.selected, self.group_picked, self.hud_picked) = (None, None, None);
            self.drag = None;
        }
        // CE's split screen has other elements, so what was picked or
        // hidden by its place is another's now.
        if built.kind == HudKind::Ce && self.built.as_ref().is_some_and(|last| last.request.mode != built.request.mode) {
            (self.selected, self.group_picked) = (None, None);
            self.hidden = HiddenLayers::default();
        }
        // A widget taken out of the HUD (or a HUD that no longer reads)
        // can't stay picked, or be dragged.
        let widgets = |collection: usize| built.hud.collections.get(collection).map(|group| group.widgets.len());
        self.selected = self.selected.filter(|&(group, widget)| widgets(group).is_some_and(|count| widget < count));
        self.group_picked = self.group_picked.filter(|&group| widgets(group).is_some());
        self.drag = self.drag.take().filter(|drag| {
            widgets(drag.collection).is_some_and(|count| drag.widget.is_none_or(|widget| widget < count))
        });
        for moved in &self.moves {
            if let Some((collection, widget)) = place_of(&built, &moved.target)
                && let Some(placement) = placement_mut(&mut built, collection, widget, moved.placed.index)
            {
                put(placement, &moved.placed);
            }
        }
        // The drag under way holds its placement where the pointer has it.
        if let Some(drag) = &self.drag
            && let Some(last) = self.built.as_mut()
            && let Some(held) = placement_mut(last, drag.collection, drag.widget, drag.start.index)
            && let Some(placement) = placement_mut(&mut built, drag.collection, drag.widget, drag.start.index)
        {
            put(placement, held);
        }
        self.built = Some(built);
        self.scene_for = None;
        rest_values(self);
        select_grenade(self);
    }

    /// Tries a HUD again that could not be made.
    fn retry(&mut self) {
        self.failed = None;
        self.made.due = true;
    }
}

/// Where `target` is among what is shown: the group, and the widget in it.
fn place_of(built: &Built, target: &HudDetailsTarget) -> Option<(usize, Option<usize>)> {
    built.hud.collections.iter().enumerate().find_map(|(index, collection)| {
        let widgets = (0..collection.widgets.len()).map(Some);
        let mut places = std::iter::once(None).chain(widgets);
        places.find(|widget| target_of(built, index, *widget).as_ref() == Some(target)).map(|widget| (index, widget))
    })
}

/// Moves `placement` where `moved` is.
fn put(placement: &mut Placement, moved: &Placement) {
    placement.anchor.clone_from(&moved.anchor);
    (placement.origin, placement.offset) = (moved.origin, moved.offset);
}

const READING: &str = "Reading the HUD…";

/// The page while there is nothing to show yet.
fn draw_reading(ui: &mut Ui, progress: &LoadProgress, since: f64) {
    let size = ui.available_size().max(Vec2::splat(1.0));
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    draw_loading_card(ui, rect, READING, progress, since);
}

/// The page, or while its first build reads, a card saying so.
fn draw_built_page(ui: &mut Ui, tab: &mut PreviewTab) {
    let hud = &tab.hud;
    if let (None, None, Some(build)) = (&hud.built, &hud.failed, &hud.build) {
        draw_reading(ui, build.job.progress(), build.job.since());
        return;
    }
    draw_page(ui, tab);
}

#[cfg(test)]
mod weapon_tests;

/// Sets the game states of the grenade picked as selected, and of the
/// others as carried.
fn select_grenade(state: &mut HudPreviewState) {
    let Some(built) = &state.built else {
        return;
    };
    for (index, grenade) in built.grenades.iter().enumerate() {
        let selected = state.grenade == Some(index);
        for (suffix, holds) in [("selected", selected), ("unselected", !selected)] {
            let name = format!("{grenade} {suffix}");
            // Only a change restarts the clock: an edit that reads the HUD
            // again leaves its animations where they are.
            let changed = if holds { state.states.insert(name) } else { state.states.remove(&name) };
            state.clock_wanted |= changed;
        }
    }
}

/// The Weapons card: on a biped's page, what it holds in hand and on its
/// back, whose HUDs show over its own; on any HUD with grenades, which one
/// is selected.
fn draw_weapons_card(ui: &mut Ui, state: &mut HudPreviewState) {
    let grenades = state.built.as_ref().map_or_else(Default::default, |built| Arc::clone(&built.grenades));
    if !state.holds_weapons && grenades.is_empty() {
        return;
    }
    let changed = state.weapons.iter().any(Option::is_some) || state.grenade != Some(0);
    let mut grenade_picked = false;
    let reset = draw_resettable_card(ui, "Weapons", "hud_preview_weapons", changed, |ui, part| {
        if part != BoxPart::Body {
            return;
        }
        let mut rows = CardRows::default();
        let labels = WEAPON_SLOTS.map(|(label, _)| label).into_iter().chain(["Grenade"]);
        let label_width = name_column_width(ui, labels, ui.available_width());
        if state.holds_weapons {
            draw_weapon_rows(ui, &mut rows, label_width, state);
        }
        if !grenades.is_empty() {
            rows.row(ui, |ui| {
                name_cell(ui, "Grenade", label_width);
                let shown = state.grenade.and_then(|index| grenades.get(index)).map_or("None", String::as_str);
                egui::ComboBox::from_id_salt("hud_preview_grenade")
                    .selected_text(title_case(shown))
                    .width(ui.available_width().max(60.0))
                    .show_ui(ui, |ui| {
                        for (index, grenade) in grenades.iter().enumerate() {
                            grenade_picked |= ui.selectable_value(&mut state.grenade, Some(index), title_case(grenade)).changed();
                        }
                        grenade_picked |= ui.selectable_value(&mut state.grenade, None, "None").changed();
                    })
                    .response
                    .on_hover_text("The grenade the HUD shows as selected; the others show as carried.");
            });
        }
    });
    if reset {
        state.weapons = [None, None, None];
        wield(state);
        state.grenade = Some(0);
        grenade_picked = true;
    }
    if grenade_picked {
        select_grenade(state);
    }
}

/// Dual wielding with a Secondary weapon picked, single wielding without:
/// the game states that say so, by Halo 3's and Halo 2's names.
fn wield(state: &mut HudPreviewState) {
    let dual = state.weapons[1].is_some();
    for (single, both) in [("single wielding", "dual wielding"), ("unit is single wielding", "unit is dual wielding")] {
        let (on, off) = if dual { (both, single) } else { (single, both) };
        state.states.remove(off);
        state.states.insert(on.to_owned());
    }
    state.clock_wanted = true;
}

/// "frag grenade" as a menu shows it: "Frag Grenade".
fn title_case(name: &str) -> String {
    name.split(' ')
        .map(|word| {
            let mut letters = word.chars();
            letters.next().map_or_else(String::new, |first| first.to_uppercase().chain(letters).collect())
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The Weapons card's rows, one for each place a biped has for a weapon.
fn draw_weapon_rows(ui: &mut Ui, rows: &mut CardRows, label_width: f32, state: &mut HudPreviewState) {
    let listed = state.weapon_list.listed.as_deref();
    let mut wanted = false;
    let mut picked = false;
    let dual_wield = state.built.as_ref().is_some_and(|built| built.dual_wield);
    for (slot, (label, layer)) in WEAPON_SLOTS.into_iter().enumerate() {
        if layer == Layer::Secondary && !dual_wield {
            continue;
        }
        let offered = listed.map(|weapons| offered_weapons(weapons, layer));
        let held = state.weapons[slot].as_deref();
        let picker = rows.row(ui, |ui| {
            name_cell(ui, label, label_width);
            let button = PickerButton {
                popup_id: ui.make_persistent_id(("hud_preview_weapon", label)),
                label: held.map_or("None", tag_path::name),
                count: offered.as_ref().map(Vec::len),
                width: ui.available_width().max(60.0),
                foreground: text_dark(),
                enabled: true,
            };
            let reading = offered.is_none();
            let list = offered.as_deref().unwrap_or_default();
            let search = PickerSearch {
                salt: "entry_search",
                hint: "search weapons…",
                max_height: 300.0,
                empty: if reading { "Reading weapons…" } else { "No weapons match." },
                clear_on_open: false,
            };
            let classes = list.chunk_by(|one, other| one.class == other.class)
                .filter(|group| !group[0].class.is_empty()).count();
            let row_height = ui.spacing().interact_size.y + ui.spacing().item_spacing.y;
            let scrolls = (1 + classes + list.len()) as f32 * row_height > search.max_height;
            picker_searchable_when(ui, button, search, scrolls, |ui, search| {
                if reading {
                    return (None, 0);
                }
                let mut choice = None;
                let mut shown = 0;
                if search.matches_lower("none") {
                    shown += 1;
                    let row = ui.selectable_label(held.is_none(), "None");
                    if search.pick(ui, &row, held.is_none()) {
                        choice = Some(None);
                    }
                }
                let mut class = "";
                for weapon in list {
                    let name = tag_path::name(&weapon.option.path);
                    if !search.matches(name) && !search.matches(&weapon.class) {
                        continue;
                    }
                    shown += 1;
                    if weapon.class != class {
                        class = &weapon.class;
                        ui.label(RichText::new(class).color(subtle_dark()));
                    }
                    let selected = held.is_some_and(|held| tag_path_key(held) == tag_path_key(&weapon.option.path));
                    let row = ui.selectable_label(selected, name);
                    if search.pick(ui, &row, selected) {
                        choice = Some(Some(weapon.option.path.clone()));
                    }
                }
                (choice, shown)
            })
        });
        wanted |= picker.popup_open;
        if let Some(choice) = picker.choice {
            state.weapons[slot] = choice;
            picked = true;
        }
    }
    if picked {
        wield(state);
    }
    state.weapon_list.wanted |= wanted;
    if wanted && state.weapon_list.job.is_none() && (state.weapon_list.listed.is_none() || state.weapon_list.from.due) {
        ui.ctx().request_repaint();
    }
}

/// The screen's card and the sidebar, for what the tab's HUD Preview has
/// built.
fn draw_page(ui: &mut Ui, tab: &mut PreviewTab) {
    let state = &mut tab.hud;
    let size = Vec2::new(ui.available_width().max(1.0), ui.available_height().max(240.0));
    let (whole, _) = ui.allocate_exact_size(size, Sense::hover());
    // A pixel short of the page's bottom, so the cards' bottom borders,
    // drawn on their edges, aren't cut in half there: level with the
    // panes', drawn inside their own.
    let whole = Rect::from_min_max(whole.min, whole.max - Vec2::new(0.0, 1.0));
    let (menus, whole) = split_menu_strip(whole);
    // A new tab opens on the kind's default layout; one laid out last pass
    // is the layout as picked.
    if let Some(change) = state.layout_pick.start(ui.ctx(), LayoutKind::Hud) {
        state.pending_layout = Some(change);
    }
    match state.pending_layout.take() {
        Some(LayoutChange::Standard) => state.panes = new_grid(),
        Some(LayoutChange::Apply(saved)) => state.panes = GridState::restore(&saved, &every_tab()),
        None => {}
    }
    let tabs = page_tabs(state);
    let layout = state.panes.layout(&GRID, whole, &tabs);
    let panes = &state.panes;
    state.layout_pick.settle(|| panes.save(Vec::new()));
    // The menu row: for now the Layout menu alone.
    draw_in_menu_strip(ui, menus, "hud_preview_menus", |ui| {
        let panes = &state.panes;
        let page = LayoutPage { kind: LayoutKind::Hud, matches: &|saved| panes.matches(saved), now: &|| panes.save(Vec::new()), sides: panes.side_shapes() };
        if let Some(change) = draw_layout_menu(ui, &page, &mut state.layout_pick, false) {
            state.pending_layout = Some(change);
            ui.ctx().request_repaint();
        }
    });
    in_rect(ui, layout.main, "hud_preview_screen_card", |ui| {
        draw_model_preview_section_with_header_wrap(ui, SectionKind::Bitmap, "HUD Preview", None, None, |ui, part| {
            match part {
                ModelPreviewSectionPart::Header => draw_header(ui, &mut tab.hud),
                ModelPreviewSectionPart::Body => draw_body(ui, tab),
            }
        });
    });
    let state = &mut tab.hud;
    // Out of the state while the tabs, which take all of it, draw.
    let mut grid = std::mem::replace(&mut state.panes, new_grid());
    let mut details_shown = false;
    let mut reset = false;
    grid.draw(
        ui,
        "hud_preview",
        &GRID,
        &layout,
        &tabs,
        &mut |ui, tab| {
            let Some(tab) = SidebarTab::ALL.into_iter().find(|known| known.id() == tab.id) else { return };
            details_shown |= tab == SidebarTab::Details;
            draw_tab(ui, state, tab);
        },
        &mut |ui, _| {
            if ui.button("Reset layout").on_hover_text("Widgets back on the left, and every other tab on the right.").clicked() {
                reset = true;
                crate::app::ui_kit::button_icons::close_menu(ui);
            }
        },
    );
    if !details_shown {
        state.details_slot = None;
    }
    state.panes = if reset { new_grid() } else { grid };
    if reset {
        state.layout_pick = LayoutPick::standard();
    }
}

/// Every tab a page can have, shown.
fn every_tab() -> [GridTab; 5] {
    SidebarTab::ALL.map(|tab| GridTab {
        id: tab.id(),
        title: tab.name(),
        icon: tab.icon(),
        home: if tab == SidebarTab::Widgets { Side::Left } else { Side::Right },
        shown: true,
        least_width: 0.0,
    })
}

/// The page's tabs: Weapons shown only where it has some.
fn page_tabs(state: &HudPreviewState) -> [GridTab; 5] {
    let mut tabs = every_tab();
    let weapons = has_weapons(state);
    for tab in &mut tabs {
        tab.shown = tab.id != SidebarTab::Weapons.id() || weapons;
    }
    tabs
}

/// `tab` filling its pane. Widgets scrolls its own rows; the other tabs'
/// cards scroll together, clear of the scroll bar that floats over the
/// pane's right edge.
fn draw_tab(ui: &mut Ui, state: &mut HudPreviewState, tab: SidebarTab) {
    if tab == SidebarTab::Widgets {
        draw_widgets_pane(ui, state);
        return;
    }
    // The scroll area reaches the pane's border at the right, its floating
    // bar riding in the padding.
    let mut rect = ui.max_rect();
    rect.max.x += SIDEBAR_PADDING;
    in_rect(ui, rect, "hud_preview_tab", |ui| {
        crate::app::ScrollArea::vertical()
            .id_salt(("hud_preview_sidebar_body", tab.id()))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                egui::Frame::NONE
                    .inner_margin(egui::Margin { right: SIDEBAR_PADDING as i8, ..Default::default() })
                    .show(ui, |ui| {
                        ui.add_space(-(8.0 - ui.spacing().item_spacing.y).max(0.0));
                        match tab {
                            SidebarTab::Widgets | SidebarTab::Details => draw_details_card(ui, state),
                            SidebarTab::Weapons => draw_weapons_card(ui, state),
                            SidebarTab::Values => draw_values_card(ui, state),
                            SidebarTab::GameState => draw_game_state_card(ui, state),
                        }
                    });
            });
    });
}

fn draw_header(ui: &mut Ui, state: &mut HudPreviewState) {
    const VIEW: (ButtonIcon, &str, &str) = (ButtonIcon::ToolInspect, "Inspect", "Look at the HUD: a click picks a widget to see its details.");
    const EDIT: (ButtonIcon, &str, &str) =
        (ButtonIcon::ToolSelect, "Edit", "Pick and drag widgets, widget groups and origins to move them in their HUD definitions.");
    let mut editing = state.editing;
    let (icon, label, _) = if editing { EDIT } else { VIEW };
    crate::app::ui_kit::button_icons::fixed_width_icon_text_menu_button(ui, icon, label, 84.0, |ui| {
        ui.set_width(200.0);
        for (on, (icon, label, tip)) in [(false, VIEW), (true, EDIT)] {
            let picked = ui
                .with_layout(egui::Layout::top_down_justified(egui::Align::Min), |ui| {
                    crate::app::ui_kit::button_icons::selectable_icon_text_button(ui, icon, label, editing == on)
                })
                .inner
                .on_hover_text(tip);
            if picked.clicked() {
                editing = on;
                ui.close();
            }
        }
    })
    .response
    .on_hover_text(format!("Mode: {label}"));
    if editing != state.editing {
        cancel_drag(state);
        state.editing = editing;
        state.notice = None;
    }
    // An object page with more than one HUD (a vehicle's seats, a weapon's
    // alt state) picks one; a new pick follows its own skin.
    if let Some(choices) = &state.huds.choices
        && choices.len() > 1
    {
        let mut picked = state.choice;
        egui::ComboBox::from_id_salt("hud_preview_hud")
            .selected_text(choices.get(picked).map_or("", |choice| choice.label.as_str()))
            .show_ui(ui, |ui| {
                for (index, choice) in choices.iter().enumerate() {
                    ui.selectable_value(&mut picked, index, &choice.label).on_hover_text(&choice.path);
                }
            });
        if picked != state.choice {
            (state.choice, state.skin, state.selected, state.group_picked, state.hud_picked) = (picked, None, None, None, None);
            state.boot_wanted = true;
        }
    }
    if state.built.is_some() && state.failed.is_some() && ui.button("Retry HUD").clicked() {
        state.retry();
    }
    egui::ComboBox::from_id_salt("hud_preview_mode")
        .selected_text(mode_label(state.mode))
        .show_ui(ui, |ui| {
            for (mode, label) in MODES {
                ui.selectable_value(&mut state.mode, mode, label);
            }
        });
    let skins = state.built.as_ref().map_or(0, |built| built.globals.skins).min(SKIN_NAMES.len());
    if skins > 1 {
        let shown = state.built.as_ref().map_or(0, |built| built.request.skin);
        let mut picked = shown;
        egui::ComboBox::from_id_salt("hud_preview_skin")
            .selected_text(format!("{} Skin", SKIN_NAMES[shown.min(skins - 1)]))
            .show_ui(ui, |ui| {
                for (index, name) in SKIN_NAMES[..skins].iter().enumerate() {
                    ui.selectable_value(&mut picked, index, *name);
                }
            })
            .response
            .on_hover_text("The HUD globals' skin the HUD is coloured and bent by. A player biped's HUD opens in its own.");
        if picked != shown {
            state.skin = Some(picked);
        }
    }
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| draw_view_menu(ui, state));
}

fn draw_view_menu(ui: &mut Ui, state: &mut HudPreviewState) {
    const WIDTH: f32 = 240.0;
    right_aligned_icon_text_dropdown_button(ui, ButtonIcon::View, "View", WIDTH, |ui| {
        ui.set_width(WIDTH);
        ui.scope(|ui| {
            // As the bitmap preview's: the list treatment stays local, or
            // its clear fill would erase the checkbox below.
            style_list_menu(ui);
            ui.label(RichText::new("Shading").strong().color(text_dark()));
            for (look, label, hint) in LOOKS {
                ui.selectable_value(&mut state.look, look, label).on_hover_text(hint);
            }
            // Halo 2's and CE's HUDs are always flat: no Shape to pick.
            if state.built.as_ref().is_none_or(|built| built.kind == HudKind::Chud) {
                crate::app::browser::context_menu_separator(ui);
                ui.label(RichText::new("Shape").strong().color(text_dark()));
                ui.selectable_value(&mut state.curved, true, "Curved")
                    .on_hover_text("Bent through the HUD globals' curvature, as the game draws it.");
                ui.selectable_value(&mut state.curved, false, "Flat")
                    .on_hover_text("Laid out on the virtual screen as authored, unbent, as Foundation shows it.");
            }
            crate::app::browser::context_menu_separator(ui);
            ui.label(RichText::new("Crosshair").strong().color(text_dark()));
            ui.selectable_value(&mut state.lowered_crosshair, false, "Centered")
                .on_hover_text("At the middle of the screen, as MCC's Centered Crosshair setting draws it.");
            ui.selectable_value(&mut state.lowered_crosshair, true, "Lowered")
                .on_hover_text("Lowered to the globals' crosshair location, as the game originally shipped.");
            crate::app::browser::context_menu_separator(ui);
            ui.label(RichText::new("Background Color").strong().color(text_dark()));
            for (background, label) in BACKGROUNDS {
                ui.selectable_value(&mut state.background, background, label);
            }
        });
        crate::app::browser::context_menu_separator(ui);
        ui.label(RichText::new("Options").strong().color(text_dark()));
        ui.baboon_checkbox(&mut state.animate, "Play Animations").on_hover_text(
            "Pose widgets by their animations at the game values set in Values, such as a crosshair's bloom. \
             Foundation shows them unanimated.",
        );
        ui.baboon_checkbox(&mut state.crisp_pixels, "Crisp Pixels When Zoomed").on_hover_text(
            "Zoomed in, show each bitmap pixel as a sharp square to inspect the art. The game smooths between them.",
        );
        let replay = ui
            .add_enabled(state.animate, egui::Button::new("Replay Boot-Up"))
            .on_hover_text("Play the HUD's boot-up animations again, as when the preview opened.");
        if replay.clicked() {
            state.boot_wanted = true;
            ui.close();
        }
        crate::app::browser::context_menu_separator(ui);
        ui.label(RichText::new("Guides").strong().color(text_dark()));
        ui.baboon_checkbox(&mut state.title_safe, "Title Safe").on_hover_text(
            "The screen 10% in from its edges: on a TV that crops its picture, anything outside it may be cut off.",
        );
        ui.baboon_checkbox(&mut state.hud_area, "HUD Area").on_hover_text(
            "Where the game stretches the HUD's virtual screen, as the HUD globals' safe frame and curvature set it. \
             Anchors such as top right sit on its edges.",
        );
        crate::app::browser::context_menu_separator(ui);
        ui.label(RichText::new("Grid").strong().color(text_dark()));
        ui.horizontal(|ui| {
            for (grid, label, hover) in [
                (HudGrid::Off, "Off", "No grid."),
                (HudGrid::Ten, "10×10", "A line every 10 virtual pixels, the units placement offsets count in."),
                (HudGrid::Twenty, "20×20", "A line every 20 virtual pixels, the units placement offsets count in."),
            ] {
                ui.selectable_value(&mut state.grid, grid, label).on_hover_text(hover);
            }
        });
    });
}

/// The preview's grid: a line every so many of the HUD's virtual pixels,
/// out from the middle of the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HudGrid {
    Off,
    Ten,
    Twenty,
}

impl HudGrid {
    fn spacing(self) -> Option<f32> {
        match self {
            Self::Off => None,
            Self::Ten => Some(10.0),
            Self::Twenty => Some(20.0),
        }
    }
}

/// The largest rect of the screen's shape that fits in `area`, centred.
fn fitted(area: Rect, aspect: f32) -> Rect {
    let width = area.width().min(area.height() * aspect);
    Rect::from_center_size(area.center(), Vec2::new(width, width / aspect))
}

/// The zoom's range: from fitting the preview to four times that.
const ZOOM_RANGE: (f32, f32) = (1.0, 4.0);
/// The zooms the footer's slider marks, and catches near.
const ZOOM_MARKS: [f32; 4] = [1.0, 2.0, 3.0, 4.0];
/// How thick the scroll bars are, once zoomed in.
const SCROLL_BAR: f32 = 10.0;

/// The screen, a line for what is left out of it, and the footer.
fn draw_body(ui: &mut Ui, tab: &mut PreviewTab) {
    let state = &mut tab.hud;
    let available = ui.available_size();
    let below = FOOTER_HEIGHT + if state.notes.is_empty() { 0.0 } else { NOTE_HEIGHT };
    let (canvas, _) = ui.allocate_exact_size(
        Vec2::new(available.x.max(1.0), (available.y - below).max(1.0)),
        Sense::hover(),
    );
    let fit = fitted(canvas.shrink(8.0), state.mode.aspect());
    state.last_fit = Some(fit);
    state.pixels_per_point = ui.ctx().pixels_per_point();
    // Zoomed in, scroll bars take the right and bottom edges.
    let view = if state.zoom > 1.0 { Rect::from_min_max(canvas.min, canvas.max - Vec2::splat(SCROLL_BAR)) } else { canvas };
    // As the canvas was laid out: what the screen has to say of itself has
    // its room at the next frame.
    let noted = (!state.notes.is_empty()).then(|| state.notes.clone());
    let hovered = draw_screen(ui, view, fit, tab);
    if tab.hud.zoom > 1.0 {
        draw_scroll_bars(ui, canvas, view, fit, &mut tab.hud);
    }
    if let Some(notes) = noted {
        let (line, _) = ui.allocate_exact_size(Vec2::new(available.x.max(1.0), NOTE_HEIGHT), Sense::hover());
        ui.painter().rect_filled(line, 0.0, foundation_section_bar());
        draw_note_line(ui, line.shrink2(Vec2::new(8.0, 2.0)), &notes);
    }
    draw_footer(ui, tab, hovered);
}

/// Where the screen draws, fitted to `fit` and zoomed and moved as
/// `state` has it.
fn zoomed(fit: Rect, state: &HudPreviewState) -> Rect {
    Rect::from_center_size(fit.center() + state.pan, fit.size() * state.zoom)
}

/// Keeps the zoomed screen over `view`: centred on an axis it fits
/// across, otherwise with no gap at either edge.
fn clamp_pan(view: Rect, fit: Rect, state: &mut HudPreviewState) {
    let size = fit.size() * state.zoom;
    for axis in 0..2 {
        let (low, high, middle) = (view.min[axis], view.max[axis], fit.center()[axis]);
        state.pan[axis] = if size[axis] <= high - low {
            0.0
        } else {
            // The screen's lower edge stays at or above `low`, its upper at
            // or below `high`.
            let lowest = high - size[axis] * 0.5 - middle;
            let highest = low + size[axis] * 0.5 - middle;
            state.pan[axis].clamp(lowest, highest)
        };
    }
}

/// The most a graphics card draws across, in pixels, that every one
/// takes.
const MOST_PIXELS: f32 = 16384.0;

/// Sets the zoom, keeping the point at `about` where it is. It goes no
/// further than the graphics card can draw the whole screen at.
fn zoom_to(state: &mut HudPreviewState, fit: Rect, zoom: f32, about: Pos2) {
    let most = (MOST_PIXELS / (fit.width().max(fit.height()) * state.pixels_per_point.max(1.0))).min(ZOOM_RANGE.1);
    let zoom = zoom.clamp(ZOOM_RANGE.0, most.max(ZOOM_RANGE.0));
    let before = zoomed(fit, state);
    let share = (about - before.min) / before.size();
    let size = fit.size() * zoom;
    let min = about - share * size;
    state.zoom = zoom;
    state.pan = min + size * 0.5 - fit.center();
}

/// The scroll bars along the bottom and right of a zoomed screen, each
/// dragged to move it.
fn draw_scroll_bars(ui: &mut Ui, canvas: Rect, view: Rect, fit: Rect, state: &mut HudPreviewState) {
    let screen = zoomed(fit, state);
    let visuals = ui.visuals().clone();
    for axis in 0..2 {
        if screen.size()[axis] <= view.size()[axis] + 0.5 {
            continue;
        }
        let track = if axis == 0 {
            Rect::from_min_max(Pos2::new(view.min.x, view.max.y), Pos2::new(view.max.x, canvas.max.y))
        } else {
            Rect::from_min_max(Pos2::new(view.max.x, view.min.y), Pos2::new(canvas.max.x, view.max.y))
        }
        .shrink(2.0);
        let length = track.size()[axis];
        let along = (view.min[axis] - screen.min[axis]) / screen.size()[axis] * length;
        let size = (view.size()[axis] / screen.size()[axis] * length).max(16.0);
        let thumb = if axis == 0 {
            Rect::from_min_size(Pos2::new(track.min.x + along, track.min.y), Vec2::new(size, track.height()))
        } else {
            Rect::from_min_size(Pos2::new(track.min.x, track.min.y + along), Vec2::new(track.width(), size))
        };
        let response = ui.interact(thumb, ui.scope_id().with(("hud_preview_scroll", axis)), Sense::drag());
        if response.dragged() {
            // The screen moves the other way, as far as the thumb's track
            // stands for.
            state.pan[axis] -= response.drag_delta()[axis] * screen.size()[axis] / length;
            ui.ctx().request_repaint();
        }
        let fill = if response.dragged() || response.hovered() { visuals.widgets.hovered.bg_fill } else { visuals.widgets.inactive.bg_fill };
        ui.painter().rect_filled(thumb, track.size()[1 - axis] * 0.5, fill);
    }
}

/// What a scene at rest was built for. A new reading of the HUD, or a move
/// the preview makes to it, forgets it.
struct SceneFor {
    mode: ScreenMode,
    hidden: HiddenLayers,
    states: GameStates,
    show_every_widget: bool,
    values: Values,
    animate: bool,
    look: Look,
    curved: bool,
    lowered_crosshair: bool,
    background: [f32; 3],
    crisp_pixels: bool,
}

impl SceneFor {
    fn of(state: &HudPreviewState, background: [f32; 3]) -> Self {
        Self {
            mode: state.mode,
            hidden: state.hidden.clone(),
            states: state.states.clone(),
            show_every_widget: state.show_every_widget,
            values: state.values.clone(),
            animate: state.animate,
            look: state.look,
            curved: state.curved,
            lowered_crosshair: state.lowered_crosshair,
            background,
            crisp_pixels: state.crisp_pixels,
        }
    }

    /// Whether the page is as it was then.
    fn is(&self, state: &HudPreviewState, background: [f32; 3]) -> bool {
        self.mode == state.mode
            && self.hidden == state.hidden
            && self.states == state.states
            && self.show_every_widget == state.show_every_widget
            && self.values == state.values
            && self.animate == state.animate
            && self.look == state.look
            && self.curved == state.curved
            && self.lowered_crosshair == state.lowered_crosshair
            && self.background == background
            && self.crisp_pixels == state.crisp_pixels
    }
}

/// Draws the screen in `view`, fitted to `fit` and zoomed as the tab's HUD
/// Preview has it; returns the widget under the pointer.
fn draw_screen(ui: &mut Ui, view: Rect, fit: Rect, tab: &mut PreviewTab) -> Option<(usize, usize)> {
    let PreviewTab { views, clock, object, level, hud: state, .. } = tab;
    if state.built.is_none() {
        if let Some(build) = &state.build {
            draw_loading_card(ui, view, READING, build.job.progress(), build.job.since());
        } else if let Some(failed) = &state.failed
            && draw_failure(ui, view, &failed.why)
        {
            state.retry();
        }
        return None;
    }
    state.screen_rect = Some(view);
    // Zoomed in, a drag in View mode moves the screen; in Edit mode the
    // middle button does.
    let sense = if state.editing || state.zoom > 1.0 { Sense::click_and_drag() } else { Sense::click() };
    let response = ui.interact(view, ui.scope_id().with("hud_preview_screen"), sense);
    if ui.input(|input| input.pointer.any_pressed()) {
        state.screen_focus = response.hovered();
    }
    // The wheel zooms about the pointer, a sideways scroll moves across.
    if let Some(pointer) = response.hover_pos() {
        let (scroll, pinch) = ui.input(|input| (input.smooth_scroll_delta, input.zoom_delta()));
        let factor = pinch * (scroll.y * 0.002).exp();
        if factor != 1.0 {
            zoom_to(state, fit, state.zoom * factor, pointer);
        }
        state.pan.x += scroll.x;
        if scroll != Vec2::ZERO {
            ui.input_mut(|input| input.smooth_scroll_delta = Vec2::ZERO);
        }
    }
    let panning = response.dragged_by(egui::PointerButton::Middle)
        || (!state.editing && state.zoom > 1.0 && response.dragged_by(egui::PointerButton::Primary));
    if panning {
        state.pan += response.drag_delta();
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    } else if !state.editing && state.zoom > 1.0 && response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
    }
    clamp_pan(view, fit, state);
    let rect = zoomed(fit, state);
    if state.editing {
        edit_step(ui, &response, rect, state);
    }
    let pane = views.pane(ui, view, "hud");
    let backdrop = backdrop(state.background, ui.visuals());
    let background = [backdrop.r(), backdrop.g(), backdrop.b()].map(|channel| f32::from(channel) / 255.0);
    let same_inputs = state.scene_for.as_ref().is_some_and(|of| of.is(state, background));
    let broken = same_inputs && views.report(pane.id, |report| matches!(report.problem,
        Some(ViewProblem::Fatal(_) | ViewProblem::OutOfMemory(_)))).unwrap_or(false);

    let built = state.built.as_ref()?;
    let boot_length = built.boot_length;
    if state.clock_game != built.game {
        state.clock_game = built.game;
        if object.shown().is_none() && level.is_none() {
            let paused = clock.is_paused();
            *clock = PreviewClock::for_game(built.game);
            clock.set_paused(paused);
        }
    }
    // The boot-up plays once, then the HUD stands booted.
    if ui.is_rect_visible(pane.rect) && !pace::window_hidden(ui.ctx()) {
        clock.tick(ui.input(|input| input.time), app_frame(ui.ctx()), pace::interval(ui.ctx(), Pace::Moving));
    }
    let now = clock.time();
    if std::mem::take(&mut state.boot_wanted) && state.animate {
        state.boot_from = Some(now);
        state.clock_wanted = true;
    }
    if std::mem::take(&mut state.clock_wanted) && state.animate {
        state.clock_from = Some(now);
    }
    let motion_time = state.clock_from.map_or(f32::INFINITY, |from| ((now - from) * 1000.0) as f32);
    let running_boot = state.boot_from.map(|from| ((now - from) * 1000.0) as f32).filter(|at| *at < boot_length);
    if running_boot.is_none() {
        state.boot_from = None;
    }
    let boot = running_boot;
    #[cfg(test)]
    let boot = state.boot_held.or(boot);
    let timed_shader = state.look == Look::Game && built.timed_shader;
    let shader_at = timed_shader.then_some(now);
    let motion = Motion { animate: state.animate, boot, clock: motion_time };
    // Nothing has moved if the inputs and both sample times are the same.
    let kept = state.last_scene.clone().filter(|_| same_inputs && (broken || state.scene_motion == Some((motion, shader_at))));
    let scene = if let Some(scene) = kept {
        scene
    } else {
        let built = state.built.as_ref()?;
        let sources = HudSources { hud: &built.hud, globals: &built.globals, art: &built.art };
        let states = state.shown_states();
        let settings = SceneSettings {
            mode: state.mode,
            hidden: &state.hidden,
            states: &states,
            values: &state.values,
            motion,
            shader_seconds: now,
            look: state.look,
            curved: state.curved,
            lowered_crosshair: state.lowered_crosshair,
            background,
            crisp_pixels: state.crisp_pixels,
        };
        let scene = Arc::new(build_scene(&sources, &settings));
        state.last_scene = Some(Arc::clone(&scene));
        if !same_inputs {
            state.scene_for = Some(SceneFor::of(state, background));
        }
        let clock = if scene.moving { motion.clock } else { f32::INFINITY };
        state.scene_motion = Some((Motion { clock, ..motion }, shader_at));
        scene
    };
    // Once every `time` animation on screen has finished, the clock settles.
    if !scene.moving {
        state.clock_from = None;
    }
    // Loops keep drawing, and a shader that reads the time.
    if !broken && !clock.is_paused() && (running_boot.is_some() || scene.moving || timed_shader) {
        pace::pace(ui.ctx(), Pace::Moving);
    }
    // The HUD itself fills only the screen; the marks over it reach the
    // preview's edges.
    let painter = ui.painter_at(pane.rect);
    let scale = pane.pixels_per_point;
    let round = |at: Pos2| Pos2::new((at.x * scale).round() / scale, (at.y * scale).round() / scale);
    let rect = Rect::from_min_max(round(rect.min), round(rect.max));
    let clip = pane.rect.intersect(rect);
    painter.rect_filled(clip, 0.0, backdrop);
    let mut screen = ui.new_child(egui::UiBuilder::new().id_salt("hud_preview_picture").max_rect(view));
    screen.set_clip_rect(painter.clip_rect().intersect(rect));
    let content = ViewContent::Hud { scene: Arc::clone(&scene), whole: rect, clip: clip.intersect(painter.clip_rect()) };
    let picture = views.show(&mut screen, &pane, content);
    let problem = views.report(pane.id, |report| report.problem.clone()).flatten();
    if picture == PanePicture::None
        && let Some(problem) = &problem
    {
        if draw_failure(ui, view, &problem_text(problem)) {
            // Another scene, as the renderer keeps off the one that failed.
            state.scene_for = None;
        }
        return None;
    }
    let level = |problem: &ViewProblem| match problem {
        ViewProblem::Partial(_) => NoteLevel::Partial,
        ViewProblem::Fatal(_) | ViewProblem::OutOfMemory(_) => NoteLevel::NotDrawn,
    };
    let said = problem.map(|problem| Note { level: level(&problem), text: problem_text(&problem).into() });
    state.notes.set(NoteSource::Frame, said);
    if picture == PanePicture::None && host(ui.ctx()).is_some() {
        let since = ui.input(|input| input.time);
        draw_loading_card(ui, pane.rect, "Drawing the HUD…", &LoadProgress::default(), since);
        return None;
    }
    if picture == PanePicture::Held || state.build.is_some() {
        draw_reload_ring(ui, pane.rect);
    }
    let built = state.built.as_ref()?;

    let widget_of = |index: usize| (scene.quads[index].collection, scene.quads[index].widget);
    let hovered = response.hover_pos().and_then(|pointer| {
        (0..scene.quads.len()).rev().find(|index| under(&scene, rect, *index, pointer))
    });
    if response.clicked() {
        state.selected = hovered.map(widget_of);
        state.group_picked = None;
        state.hud_picked = None;
        state.reveal = state.selected.is_some();
    }
    // The screen's edge, as the bitmap preview's, so it shows on any
    // background.
    painter.rect_stroke(rect, 0.0, Stroke::new(1.0, grid_line()), egui::StrokeKind::Inside);
    if let Some(spacing) = state.grid.spacing() {
        draw_grid(&painter, &scene, rect, spacing, state.curved);
    }
    if state.title_safe {
        let safe = Rect::from_center_size(rect.center(), rect.size() * 0.9);
        draw_guide(&painter, &scene, rect, safe, state.curved, hud_title_safe_guide());
    }
    if state.hud_area {
        draw_guide(&painter, &scene, rect, hud_area(&scene, rect), state.curved, hud_area_guide());
    }
    // The preview's own marks are white with a hard black shadow below and
    // to the right, so they stand apart from the HUD's blues whatever lies
    // under them.
    let (mark_color, shadow_color) = (egui::Color32::WHITE, egui::Color32::BLACK); // fixed: marks over the game's own colours, not the theme's
    // Every mark is a fine line a whole number of screen pixels wide: one
    // on a display at its own size, two on a 4K one scaled up twice (the
    // point rounded to pixels), set on the pixel grid so it stays sharp.
    // Its shadow is as far down and right as it is wide.
    let pixels_per_point = ui.ctx().pixels_per_point();
    let pixels = pixels_per_point.round().max(1.0);
    let width = pixels / pixels_per_point;
    // An odd width sits on a pixel's middle, an even one on its edge.
    let centre = if pixels % 2.0 == 1.0 { 0.5 } else { 0.0 };
    let snap = |point: Pos2| {
        let to_grid = |at: f32| ((at * pixels_per_point).floor() + centre) / pixels_per_point;
        Pos2::new(to_grid(point.x), to_grid(point.y))
    };
    let hairline = Stroke::new(width, mark_color);
    let shadow = Vec2::splat(width);
    // Draws `shapes` twice: in shadow, nudged, then in white on top.
    let shadowed = |shapes: &dyn Fn(Vec2, egui::Color32) -> Vec<egui::Shape>| {
        painter.extend(shapes(shadow, shadow_color));
        painter.extend(shapes(Vec2::ZERO, mark_color));
    };
    // Outlines each quad `of` picks (each copy of a mirrored widget, or
    // every widget of a group), dimmed for a hover, and names them once,
    // above them all; a group's whole extent is boxed too.
    let mark = |of: &dyn Fn(usize) -> bool, name: &str, dim: bool, boxed: bool| {
        let outlines: Vec<[Pos2; 4]> =
            (0..scene.quads.len()).filter(|index| of(*index)).map(|index| outline(&scene, rect, index)).collect();
        let Some(bounds) = outlines.iter().map(|corners| Rect::from_points(corners)).reduce(|all, one| all.union(one)) else {
            return;
        };
        let font = FontId::proportional(11.0);
        shadowed(&|nudge, color| {
            let mut shapes: Vec<egui::Shape> = outlines
                .iter()
                .map(|corners| {
                    let mut closed: Vec<Pos2> = corners.iter().map(|corner| snap(*corner) + nudge).collect();
                    closed.push(closed[0]);
                    let color = if dim { color.gamma_multiply(0.6) } else { color };
                    egui::Shape::line(closed, Stroke { color, ..hairline })
                })
                .collect();
            // A group is only the box round its widgets, so its box is
            // dashed, unlike a widget's own outline.
            if boxed {
                let bounds = bounds.expand(3.0);
                let (min, max) = (snap(bounds.min) + nudge, snap(bounds.max) + nudge);
                let corners = [min, Pos2::new(max.x, min.y), max, Pos2::new(min.x, max.y), min];
                shapes.extend(egui::Shape::dashed_line(&corners, Stroke { color, ..hairline }, 4.0, 3.0));
            }
            let galley = painter.layout_no_wrap(name.to_owned(), font.clone(), color);
            let lift = if boxed { 6.0 } else { 3.0 };
            let at = bounds.left_top() + nudge - Vec2::new(0.0, lift + galley.size().y);
            shapes.push(egui::Shape::galley(at, galley, color));
            shapes
        });
    };
    let mark_widget = |widget: (usize, usize), dim: bool| {
        let name = &built.hud.collections[widget.0].widgets[widget.1].base.name;
        mark(&|index| widget_of(index) == widget, name, dim, false);
    };
    // An origin, the point a widget or group hangs (and a widget turns)
    // by: a ring with a cross.
    let origin_mark = |at: Pos2| {
        shadowed(&|nudge, color| {
            let (at, stroke) = (snap(at) + nudge, Stroke { color, ..hairline });
            vec![
                egui::Shape::circle_stroke(at, 5.0, stroke),
                egui::Shape::line_segment([at - Vec2::new(9.0, 0.0), at + Vec2::new(9.0, 0.0)], stroke),
                egui::Shape::line_segment([at - Vec2::new(0.0, 9.0), at + Vec2::new(0.0, 9.0)], stroke),
            ]
        });
    };
    if let Some(selected) = state.selected {
        mark_widget(selected, false);
        // Once however many mirrored copies share it.
        let mut drawn: Vec<Pos2> = Vec::new();
        for quad in scene.quads.iter().filter(|quad| (quad.collection, quad.widget) == selected) {
            let at = on_page(&scene, rect, quad.origin, quad.flat);
            if drawn.iter().any(|done| done.distance(at) < 1.0) {
                continue;
            }
            drawn.push(at);
            origin_mark(at);
        }
    } else if let Some(group) = state.group_picked
        && let Some(collection) = built.hud.collections.get(group)
    {
        mark(&|index| scene.quads[index].collection == group, &collection.base.name, true, true);
        if let Some(point) = group_point(collection, state.mode, &scene.curvature) {
            let flat = collection.base.flat || !state.curved;
            origin_mark(on_page(&scene, rect, point, flat));
        }
    }
    if let Some(index) = hovered
        && Some(widget_of(index)) != state.selected
        && state.drag.is_none()
    {
        mark_widget(widget_of(index), true);
    }
    // A drag shows where it could be dropped: a dot on each anchor, and a
    // box, named, round the one it would join.
    if let Some(drag) = &state.drag {
        let page = |point: RealPoint2d| on_page(&scene, rect, point, drag.flat);
        let mut anchors: Vec<(&str, Pos2)> = Vec::new();
        if drag.kind != DragKind::Origin {
            let snaps = state.built.as_ref().map_or(&SNAP_ANCHORS[..0], |built| snap_anchors(built.game));
            anchors.extend(snaps.iter().map(|name| (*name, page(anchor_point(name, &scene.curvature)))));
            if let Some(group) = drag.group {
                anchors.push(("parent", page(group.place(RealVector2d::ZERO))));
            }
        }
        shadowed(&|nudge, color| {
            let mut shapes = Vec::new();
            for (name, at) in &anchors {
                let at = *at + nudge;
                if drag.snap == Some(*name) {
                    let corner = Vec2::splat(SNAP_DISTANCE);
                    shapes.push(egui::Shape::rect_stroke(
                        Rect::from_min_max(snap(at - corner), snap(at + corner)),
                        0.0,
                        Stroke { color, ..hairline },
                        egui::StrokeKind::Middle,
                    ));
                    let label = if *name == "parent" { "its group" } else { name };
                    let galley = painter.layout_no_wrap(label.to_owned(), FontId::proportional(11.0), color);
                    let corner = at + Vec2::new(-SNAP_DISTANCE, -SNAP_DISTANCE - 3.0 - galley.size().y);
                    shapes.push(egui::Shape::galley(corner, galley, color));
                } else {
                    shapes.push(egui::Shape::circle_filled(at, 2.5, color));
                }
            }
            shapes
        });
    }
    // In Edit mode, a dim dotted line from what is picked (or dragged)
    // back to the point its offset is measured from, ringed: its anchor,
    // its group's point, or the anchor a drag would join.
    if state.editing
        && let Some((from, to, flat)) = offset_line(state, built, &scene)
    {
        let page = |point: RealPoint2d| on_page(&scene, rect, point, flat);
        let length = page(from).distance(page(to));
        // Dashes of about 4 points, 4 apart, each bent as the screen is.
        let steps = ((length / 4.0).ceil() as usize).max(1);
        let along = |step: usize| {
            let share = step as f32 / steps as f32;
            page(from + (to - from) * share)
        };
        let anchor = page(from);
        shadowed(&|nudge, color| {
            let stroke = Stroke { color: color.gamma_multiply(0.55), ..hairline };
            let mut shapes: Vec<egui::Shape> = (0..steps)
                .step_by(2)
                .map(|step| egui::Shape::line_segment([along(step) + nudge, along(step + 1) + nudge], stroke))
                .collect();
            shapes.push(egui::Shape::circle_stroke(anchor + nudge, 3.5, stroke));
            shapes
        });
    }
    // What the drag has lined up with what: a line through both, past
    // their ends, bent as the screen is, named at its far end.
    if let Some(drag) = &state.drag {
        // fixed: the guide's colour over the game's own, as Figma's guides
        let guide_color = egui::Color32::from_rgb(255, 64, 160);
        let page = |point: RealPoint2d| on_page(&scene, rect, point, drag.flat);
        // The widgets lined up with, outlined in the guides' colour, half
        // as strong, each once.
        let mut outlined: Vec<(usize, usize)> = Vec::new();
        for widget in state.guides.iter().filter_map(|guide| guide.widget) {
            if outlined.contains(&widget) {
                continue;
            }
            outlined.push(widget);
            let stroke = Stroke { color: guide_color.gamma_multiply(0.5), ..hairline };
            for index in (0..scene.quads.len()).filter(|index| widget_of(*index) == widget) {
                let mut closed: Vec<Pos2> = outline(&scene, rect, index).iter().map(|corner| snap(*corner)).collect();
                closed.push(closed[0]);
                painter.add(egui::Shape::line(closed, stroke));
            }
        }
        for guide in &state.guides {
            let reach = 8.0 * scene.curvature.virtual_size.i / rect.width().max(1.0);
            let (from, to) = (guide.span[0] - reach, guide.span[1] + reach);
            let point = |along: f32| RealPoint2d::from(if guide.axis == 0 { [guide.at, along] } else { [along, guide.at] });
            let steps = 24;
            let line: Vec<Pos2> = (0..=steps).map(|step| snap(page(point(from + (to - from) * step as f32 / steps as f32)))).collect();
            painter.add(egui::Shape::line(line, Stroke { color: guide_color, ..hairline }));
        }
    }
    // What the drag sets, by the pointer: the offset (and the anchor it
    // would join), or the origin.
    if let Some(drag) = &state.drag
        && let Some(pointer) = response.interact_pointer_pos()
    {
        let group = &built.hud.collections[drag.collection];
        let base = match drag.widget {
            Some(widget) => &group.widgets[widget].base,
            None => &group.base,
        };
        if let Some(placement) = base.placements.iter().find(|placement| placement.index == drag.start.index && !placement.templated) {
            let RealVector2d { i: x, j: y } = placement.offset;
            let mut text = match drag.kind {
                DragKind::Origin => {
                    let RealVector2d { i: u, j: v } = placement.origin;
                    format!("origin {u}, {v}\noffset {x}, {y}")
                }
                _ => format!("offset {x}, {y}"),
            };
            if let Some(anchor) = drag.snap {
                text.push_str(if anchor == "parent" { "\non its group" } else { "\non " });
                if anchor != "parent" {
                    text.push_str(anchor);
                }
            }
            shadowed(&|nudge, color| {
                let galley = painter.layout_no_wrap(text.clone(), FontId::proportional(11.0), color);
                vec![egui::Shape::galley(pointer + Vec2::new(16.0, 14.0) + nudge, galley, color)]
            });
        }
    }
    if state.editing {
        let near_origin = response.hover_pos().is_some_and(|pointer| origin_under(state, &scene, rect, pointer));
        let cursor = if state.drag.is_some() {
            egui::CursorIcon::Grabbing
        } else if near_origin {
            egui::CursorIcon::Move
        } else if hovered.is_some() {
            egui::CursorIcon::Grab
        } else {
            egui::CursorIcon::Default
        };
        if cursor != egui::CursorIcon::Default {
            ui.ctx().set_cursor_icon(cursor);
        }
    }
    hovered.map(widget_of)
}

/// The offset Edit mode shows for what is dragged, else picked: from the
/// point it is measured from to where the widget's (or group's) origin
/// is now, on the virtual screen, and whether it draws flat.
fn offset_line(state: &HudPreviewState, built: &Built, scene: &HudScene) -> Option<(RealPoint2d, RealPoint2d, bool)> {
    let curvature = &scene.curvature;
    let origin_of = |collection: usize, widget: usize| {
        scene.quads.iter().find(|quad| (quad.collection, quad.widget) == (collection, widget)).map(|quad| (quad.origin, quad.flat))
    };
    let group_at = |collection: usize| {
        let group = built.hud.collections.get(collection)?;
        Some((group_point(group, state.mode, curvature)?, group.base.flat || !state.curved))
    };
    if let Some(drag) = &state.drag {
        let from = match drag.snap {
            Some("parent") => drag.group?.place(RealVector2d::ZERO),
            Some(name) => Hang::anchor(name, curvature).place(RealVector2d::ZERO),
            None => drag.hang.place(RealVector2d::ZERO),
        };
        let (to, flat) = match drag.widget {
            Some(widget) => origin_of(drag.collection, widget)?,
            None => group_at(drag.collection)?,
        };
        return Some((from, to, flat));
    }
    match (state.selected, state.group_picked) {
        (Some((collection, widget)), _) => {
            let group = built.hud.collections.get(collection)?;
            let placement = placement_for(&group.widgets.get(widget)?.base.placements, state.mode)?;
            let hang = if placement.anchor == "parent" {
                Hang::group(placement_for(&group.base.placements, state.mode), curvature)
            } else {
                Hang::anchor(&placement.anchor, curvature)
            };
            let (to, flat) = origin_of(collection, widget)?;
            Some((hang.place(RealVector2d::ZERO), to, flat))
        }
        (None, Some(collection)) => {
            let group = built.hud.collections.get(collection)?;
            let placement = placement_for(&group.base.placements, state.mode)?;
            let (to, flat) = group_at(collection)?;
            Some((Hang::anchor(&placement.anchor, curvature).place(RealVector2d::ZERO), to, flat))
        }
        (None, None) => None,
    }
}

/// How near, in points, a dragged widget or group's edge, centre or origin
/// has to come to something it lines up with.
const ALIGN_CATCH: f32 = 6.0;

/// What `drag` lines up by and with: its own box where it begins (every
/// sprite of the widget or group, mirrored copies too), and the screen's
/// centre, the HUD area's edges and every other widget showing: their
/// edges, centres and origins.
fn prepare_alignment(drag: &mut Drag, scene: &HudScene) {
    let mine = |quad: &HudQuad| quad.collection == drag.collection && drag.widget.is_none_or(|widget| quad.widget == widget);
    let showing = |quad: &&HudQuad| quad.alpha > 0.01;
    let bounds = |quads: &mut dyn Iterator<Item = &HudQuad>| {
        quads.flat_map(|quad| quad.transform.corners()).fold(None, |all: Option<[RealPoint2d; 2]>, corner| {
            let [least, most] = all.unwrap_or([corner; 2]);
            Some([
                RealPoint2d { x: least.x.min(corner.x), y: least.y.min(corner.y) },
                RealPoint2d { x: most.x.max(corner.x), y: most.y.max(corner.y) },
            ])
        })
    };
    drag.bounds = bounds(&mut scene.quads.iter().filter(showing).filter(|quad| mine(quad)));
    let size = scene.curvature.virtual_size;
    let mut targets = Vec::new();
    for axis in 0..2 {
        let whole = [0.0, size[1 - axis]];
        for at in [size[axis] * 0.5, 0.0, size[axis]] {
            targets.push(AlignTarget { axis, at, span: whole, widget: None });
        }
    }
    // Each other widget, once for all its copies.
    let mut seen: Vec<(usize, usize)> = Vec::new();
    for quad in scene.quads.iter().filter(showing).filter(|quad| !mine(quad)) {
        let key = (quad.collection, quad.widget);
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        let Some(box_) = bounds(&mut scene.quads.iter().filter(showing).filter(|other| (other.collection, other.widget) == key)) else {
            continue;
        };
        for axis in 0..2 {
            let span = [box_[0][1 - axis], box_[1][1 - axis]];
            let middle = (box_[0][axis] + box_[1][axis]) * 0.5;
            for at in [box_[0][axis], middle, box_[1][axis], quad.origin[axis]] {
                targets.push(AlignTarget { axis, at, span, widget: Some(key) });
            }
        }
    }
    drag.targets = targets;
}

/// How near, in points, a dragged widget or group has to come to an anchor
/// to join it, and to its origin mark to grab its origin.
const SNAP_DISTANCE: f32 = 18.0;
const ORIGIN_GRAB: f32 = 9.0;

/// Quad `index` is under `pointer` and shows: one faded out (the boot-up's
/// grid once it has played) can't be hovered or grabbed.
fn under(scene: &HudScene, rect: Rect, index: usize, pointer: Pos2) -> bool {
    scene.quads[index].alpha > 0.01 && Rect::from_points(&outline(scene, rect, index)).contains(pointer)
}

/// The picked widget's origin mark is under `pointer`.
fn origin_under(state: &HudPreviewState, scene: &HudScene, rect: Rect, pointer: Pos2) -> bool {
    let Some(selected) = state.selected else {
        return false;
    };
    let mut copies = scene.quads.iter().filter(|quad| (quad.collection, quad.widget) == selected);
    copies.any(|quad| on_page(scene, rect, quad.origin, quad.flat).distance(pointer) < ORIGIN_GRAB)
}

/// The placement a drag moves, as the preview holds it.
fn placement_mut(built: &mut Built, collection: usize, widget: Option<usize>, index: usize) -> Option<&mut Placement> {
    let group = built.hud.collections.get_mut(collection)?;
    let base = match widget {
        Some(widget) => &mut group.widgets.get_mut(widget)?.base,
        None => &mut group.base,
    };
    base.placements.iter_mut().find(|placement| placement.index == index && !placement.templated)
}

/// Puts a drag's placement back as it found it, and ends it.
fn cancel_drag(state: &mut HudPreviewState) {
    if let Some(drag) = state.drag.take()
        && let Some(built) = state.built.as_mut()
        && let Some(placement) = placement_mut(built, drag.collection, drag.widget, drag.start.index)
    {
        *placement = drag.start;
        state.scene_for = None;
    }
}

/// What pressing at `pointer` in Edit mode grabs: the picked widget's
/// origin mark, the picked group (by any of its widgets, or its mark), or
/// the widget under it, which it picks.
fn start_drag(state: &mut HudPreviewState, scene: &HudScene, rect: Rect, pointer: Pos2) -> Option<Drag> {
    let (screen, local) = (screen_size(rect), on_screen(rect, pointer));
    let curvature = &scene.curvature;
    let mode = state.mode;
    let hovered = (0..scene.quads.len()).rev().find(|index| under(scene, rect, *index, pointer));
    let origin = origin_under(state, scene, rect, pointer);
    let built = state.built.as_ref()?;
    let on_group_mark = state.group_picked.is_some_and(|group| {
        built.hud.collections.get(group).and_then(|collection| group_point(collection, mode, curvature)).is_some_and(|point| {
            let flat = built.hud.collections[group].base.flat || !state.curved;
            on_page(scene, rect, point, flat).distance(pointer) < ORIGIN_GRAB
        })
    });
    let (kind, collection, widget) = if origin {
        let (collection, widget) = state.selected?;
        (DragKind::Origin, collection, Some(widget))
    } else if let Some(group) = state.group_picked
        && (on_group_mark || hovered.is_some_and(|index| scene.quads[index].collection == group))
    {
        (DragKind::Group, group, None)
    } else {
        let quad = &scene.quads[hovered?];
        (DragKind::Widget, quad.collection, Some(quad.widget))
    };
    let group = built.hud.collections.get(collection)?;
    let group_placement = placement_for(&group.base.placements, mode);
    let notice = |text: &str| Some(text.to_owned());
    let drag = match widget {
        Some(widget) => {
            let quad = scene.quads.iter().find(|quad| (quad.collection, quad.widget) == (collection, widget))?;
            let placement = placement_for(&group.widgets.get(widget)?.base.placements, mode);
            match placement {
                None => Err(notice("This widget has no placement to move.")),
                Some(placement) if placement.templated => {
                    Err(notice("This widget is placed by its placement template, which other widgets may share: edit that, or clear its template in Details."))
                }
                // Halo 2's text and CE's elements keep no origin in their tag.
                Some(placement)
                    if kind == DragKind::Origin && placement.write.as_ref().is_some_and(|write| write.origin.is_none()) =>
                {
                    Err(notice("This widget has no origin of its own to move: drag the widget instead."))
                }
                Some(placement) => {
                    let group_hang = Hang::group(group_placement, curvature);
                    let hang =
                        if placement.anchor == "parent" { group_hang } else { Hang::anchor(&placement.anchor, curvature) };
                    Ok(Drag {
                        kind,
                        collection,
                        widget: Some(widget),
                        start: placement.clone(),
                        from: scene.unproject(local, screen, quad.flat),
                        point: quad.origin,
                        hang,
                        group: group_placement.map(|_| group_hang),
                        sprite: (kind == DragKind::Origin).then_some((quad.transform, quad.share)),
                        flat: quad.flat,
                        snap: None,
                        free: false,
                        lock: false,
                        grid: None,
                        bounds: None,
                        targets: Vec::new(),
                        aligned: [false, false],
                    })
                }
            }
        }
        None => match group_placement {
            None => Err(notice("This group has no placement of its own: move its widgets one at a time.")),
            Some(placement) if placement.templated => {
                Err(notice("This group is placed by its placement template, which other groups may share: edit that, or clear its template in Details."))
            }
            Some(placement) => {
                let flat = group.base.flat || !state.curved;
                let hang = Hang::anchor(&placement.anchor, curvature);
                Ok(Drag {
                    kind,
                    collection,
                    widget: None,
                    start: placement.clone(),
                    from: scene.unproject(local, screen, flat),
                    point: hang.place(placement.offset),
                    hang,
                    group: None,
                    sprite: None,
                    flat,
                    snap: None,
                    free: false,
                    lock: false,
                    grid: None,
                    bounds: None,
                    targets: Vec::new(),
                    aligned: [false, false],
                })
            }
        },
    };
    if kind == DragKind::Widget {
        state.selected = Some((collection, widget?));
        state.group_picked = None;
        state.hud_picked = None;
        state.reveal = true;
    }
    match drag {
        Ok(drag) => {
            state.notice = None;
            Some(drag)
        }
        Err(text) => {
            state.notice = text;
            None
        }
    }
}

/// The arrow keys, after a press on the screen, move the picked widget (or
/// group) a unit of its offset each, or ten with Shift, each press a step
/// of its HUD definition's undo.
fn nudge(ui: &Ui, state: &mut HudPreviewState) {
    if !state.screen_focus || ui.ctx().egui_wants_keyboard_input() {
        return;
    }
    const KEYS: [(egui::Key, RealVector2d); 4] = [
        (egui::Key::ArrowLeft, RealVector2d { i: -1.0, j: 0.0 }),
        (egui::Key::ArrowRight, RealVector2d { i: 1.0, j: 0.0 }),
        (egui::Key::ArrowUp, RealVector2d { i: 0.0, j: -1.0 }),
        (egui::Key::ArrowDown, RealVector2d { i: 0.0, j: 1.0 }),
    ];
    let mut by = RealVector2d::ZERO;
    ui.input_mut(|input| {
        for (key, step) in KEYS {
            // Shift first: a plain arrow matches a shifted one too.
            for shift in [true, false] {
                let modifiers = if shift { egui::Modifiers::SHIFT } else { egui::Modifiers::NONE };
                while input.consume_key(modifiers, key) {
                    let size = if shift { 10.0 } else { 1.0 };
                    by += step * size;
                }
            }
        }
    });
    if by != RealVector2d::ZERO {
        nudge_picked(state, by);
    }
}

/// Moves the picked widget, or group, by `by` virtual pixels, and has the
/// move written.
fn nudge_picked(state: &mut HudPreviewState, by: RealVector2d) {
    let (collection, widget) = match (state.selected, state.group_picked) {
        (Some((collection, widget)), _) => (collection, Some(widget)),
        (None, Some(collection)) => (collection, None),
        (None, None) => return,
    };
    let mode = state.mode;
    let Some(built) = state.built.as_mut() else {
        return;
    };
    let Some(group) = built.hud.collections.get(collection) else {
        return;
    };
    let base = match widget {
        Some(widget) => match group.widgets.get(widget) {
            Some(widget) => &widget.base,
            None => return,
        },
        None => &group.base,
    };
    let name = base.name.clone();
    let Some(index) = placement_for(&base.placements, mode).map(|placement| (placement.index, placement.templated)) else {
        state.notice = Some("This has no placement to move.".to_owned());
        return;
    };
    if index.1 {
        state.notice = Some("This is placed by its placement template, which others may share: edit that, or clear its template in Details.".to_owned());
        return;
    }
    let Some(placement) = placement_mut(built, collection, widget, index.0) else {
        return;
    };
    placement.offset += by;
    let placed = placement.clone();
    state.scene_for = None;
    if let Some(target) = target_of(built, collection, widget) {
        state.notice = None;
        write_move(state, target, placed, name, [false, false]);
    }
}

/// Has a placement of `target` written as it is `placed` now: its offset, and
/// as `with` says its anchor and its origin. The preview keeps showing it there
/// until a build has seen what the HUD definition made of it.
fn write_move(state: &mut HudPreviewState, target: HudDetailsTarget, placed: Placement, name: String, with: [bool; 2]) {
    let [anchor, origin] = with;
    state.moved += 1;
    state.edits.push(HudPlacementEdit {
        target: target.clone(),
        index: placed.index,
        anchor: anchor.then(|| placed.anchor.clone()),
        offset: placed.offset,
        origin: origin.then_some(placed.origin),
        name,
        write: placed.write.clone(),
        serial: state.moved,
    });
    state.moves.retain(|earlier| earlier.target != target || earlier.placed.index != placed.index);
    state.moves.push(Move { serial: state.moved, target, placed, written: None });
}

/// Edit mode's drags, against the last scene drawn: a press grabs, moving
/// moves the placement the preview holds (and finds an anchor it could
/// join), and letting go writes it. Escape puts it back.
fn edit_step(ui: &Ui, response: &egui::Response, rect: Rect, state: &mut HudPreviewState) {
    let Some(scene) = state.last_scene.clone() else {
        return;
    };
    // Grabbed where it was pressed, not where the drag was first seen.
    if response.drag_started()
        && let Some(pointer) = ui.input(|input| input.pointer.press_origin()).or(response.interact_pointer_pos())
    {
        cancel_drag(state);
        state.drag = start_drag(state, &scene, rect, pointer);
        if let Some(drag) = state.drag.as_mut() {
            prepare_alignment(drag, &scene);
        }
    }
    state.guides.clear();
    let escape = ui.input(|input| input.key_pressed(egui::Key::Escape));
    if state.drag.is_some() && escape {
        cancel_drag(state);
        return;
    }
    // Escape with nothing dragged lets go of what is picked.
    if escape && state.drag.is_none() && state.screen_focus && !ui.ctx().egui_wants_keyboard_input() {
        state.selected = None;
        state.group_picked = None;
    }
    if state.drag.is_none() {
        nudge(ui, state);
    }
    let grid = state.grid.spacing();
    let (Some(drag), Some(built)) = (state.drag.as_mut(), state.built.as_mut()) else {
        return;
    };
    if response.dragged()
        && let Some(pointer) = response.interact_pointer_pos()
    {
        // Shift keeps to the axis it has moved along most, joining no
        // anchor; Ctrl joins no anchor and catches no origin.
        let (shift, ctrl) = ui.input(|input| (input.modifiers.shift, input.modifiers.command));
        (drag.free, drag.lock) = (ctrl, shift);
        // The grid catches it while it shows; Ctrl places it freely.
        drag.grid = grid.filter(|_| !ctrl);
        let press = ui.input(|input| input.pointer.press_origin()).unwrap_or(pointer);
        let at = scene.unproject(on_screen(rect, pointer), screen_size(rect), drag.flat);
        // Lined up with the screen's centre, the HUD area's edges or another
        // widget, within a few points at any zoom; Shift lines up only
        // along the axis it moves on.
        let catch = ALIGN_CATCH * scene.curvature.virtual_size.i / hud_area(&scene, rect).width().max(1.0);
        let keep = drag.lock.then(|| {
            let travel = pointer - press;
            usize::from(travel.x.abs() >= travel.y.abs())
        });
        let (at, guides) = drag.align(at, catch, keep);
        state.guides = guides;
        drag.snap = None;
        // Halo 2's and CE's anchors are fields of their own, left as they are.
        if drag.kind != DragKind::Origin && !drag.free && !drag.lock && drag.start.write.is_none() {
            let page = |point: RealPoint2d| on_page(&scene, rect, point, drag.flat);
            let here = page(drag.point + (at - drag.from));
            let current = drag.start.anchor.as_str();
            let mut nearest: Option<(&'static str, f32)> = None;
            let mut consider = |name: &'static str, point: RealPoint2d| {
                let distance = page(point).distance(here);
                if distance < SNAP_DISTANCE && nearest.is_none_or(|(_, best)| distance < best) {
                    nearest = Some((name, distance));
                }
            };
            for &name in snap_anchors(built.game) {
                if name != current {
                    consider(name, anchor_point(name, &scene.curvature));
                }
            }
            if let Some(group) = drag.group
                && current != "parent"
            {
                consider("parent", group.place(RealVector2d::ZERO));
            }
            drag.snap = nearest.map(|(name, _)| name);
        }
        // An origin drag follows the sprite as drawn: the point of it under
        // where the pointer has taken the mark.
        let on_sprite = drag.sprite.filter(|_| drag.kind == DragKind::Origin).map(|(sprite, share)| {
            let page = |point: RealPoint2d| on_screen(rect, on_page(&scene, rect, sprite.apply(point), drag.flat));
            let pivot = pivot_of(drag.start.origin, share);
            let travel = pointer - press;
            let target = page(pivot) + RealVector2d { i: travel.x, j: travel.y };
            point_taken_to(page, target, pivot, 0.01).0
        });
        let placement = drag.placement(at, on_sprite, &scene.curvature);
        if let Some(held) = placement_mut(built, drag.collection, drag.widget, drag.start.index)
            && (held.offset != placement.offset || held.origin != placement.origin || held.anchor != placement.anchor)
        {
            *held = placement;
            state.scene_for = None;
        }
    }
    if response.drag_stopped()
        && let Some(drag) = state.drag.take()
        && let Some(built) = state.built.as_mut()
        && let Some(now) = placement_mut(built, drag.collection, drag.widget, drag.start.index).cloned()
        && (now.offset != drag.start.offset || now.origin != drag.start.origin || now.anchor != drag.start.anchor)
        && let Some(target) = target_of(built, drag.collection, drag.widget)
    {
        let group = &built.hud.collections[drag.collection];
        let name = drag.widget.and_then(|widget| group.widgets.get(widget)).map_or(&group.base.name, |widget| &widget.base.name);
        let name = name.clone();
        let with = [now.anchor != drag.start.anchor, drag.kind == DragKind::Origin];
        write_move(state, target, now, name, with);
    }
}

/// A guide around `bounds`, a rectangle of the screen `rect`. Curved, it is
/// that rectangle, as the bent HUD meets it. Flat, it is where its edges
/// fall on the unbent layout (the curvature undone, so they bow out past a
/// gently bent HUD): what a flat widget must keep inside to stay inside
/// them once bent.
fn draw_guide(painter: &egui::Painter, scene: &HudScene, rect: Rect, bounds: Rect, curved: bool, color: egui::Color32) {
    const STEPS: usize = 32;
    let stroke = Stroke::new(1.0, color);
    if curved {
        painter.rect_stroke(bounds, 0.0, stroke, egui::StrokeKind::Middle);
        return;
    }
    let area = hud_area(scene, rect);
    let (middle, half) = (area.center(), area.size() * 0.5);
    let corners = [bounds.left_top(), bounds.right_top(), bounds.right_bottom(), bounds.left_bottom()];
    let mut points = Vec::with_capacity(4 * STEPS + 1);
    for side in 0..4 {
        let (from, to) = (corners[side], corners[(side + 1) % 4]);
        for step in 0..STEPS {
            let at = (from.lerp(to, step as f32 / STEPS as f32) - middle) / half;
            // The screen point as a share of the safe area, -1 to 1, back
            // to where the unbent layout puts it.
            let RealPoint2d { x, y } = scene.unbend(RealPoint2d { x: at.x, y: at.y });
            points.push(middle + half * Vec2::new(x, y));
        }
    }
    points.push(points[0]);
    painter.add(egui::Shape::line(points, stroke));
}

/// A line every `spacing` virtual pixels, out from the middle of the
/// screen, each taken through the curvature as a widget there would be
/// (unless `curved` is off): the middle lines stronger, the virtual
/// screen's edge outlined, and the lines carried on fainter past it to the
/// edge of the picture.
fn draw_grid(painter: &egui::Painter, scene: &HudScene, rect: Rect, spacing: f32, curved: bool) {
    // Each step of a line is this many virtual pixels, at most.
    const STEP: f32 = 8.0;
    let painter = painter.with_clip_rect(rect);
    let virtual_size = scene.curvature.virtual_size;
    let middle = virtual_size * 0.5;
    // How far past its edges the virtual screen reaches the picture's: the
    // margin round the safe area, in virtual pixels, with room for the
    // bend.
    let area = hud_area(scene, rect);
    let inset = (area.min - rect.min) / area.size();
    let margin = [inset.x * virtual_size.i, inset.y * virtual_size.j].map(|side| side * 1.25 + spacing);
    let inside_stroke = Stroke::new(1.0, grid_line().gamma_multiply(0.3));
    let outside_stroke = Stroke::new(1.0, grid_line().gamma_multiply(0.14));
    let middle_stroke = Stroke::new(1.0, grid_line());
    // Draws the line at `at` across `axis`, from `from` to `to` along it.
    let line = |axis: usize, at: f32, from: f32, to: f32, stroke: Stroke| {
        if to <= from {
            return;
        }
        let steps = ((to - from) / STEP).ceil().max(1.0) as usize;
        let points = (0..=steps)
            .map(|index| {
                let run = from + (to - from) * index as f32 / steps as f32;
                on_page(scene, rect, if axis == 0 { [at, run] } else { [run, at] }.into(), !curved)
            })
            .collect();
        painter.add(egui::Shape::line(points, stroke));
    };
    for axis in 0..2 {
        let (extent, along) = (virtual_size[axis], virtual_size[1 - axis]);
        let reach = middle[axis] + margin[axis];
        let steps = (reach / spacing).floor() as i32;
        for step in -steps..=steps {
            let at = middle[axis] + step as f32 * spacing;
            let (start, end) = (-margin[1 - axis], along + margin[1 - axis]);
            if !(0.0..=extent).contains(&at) {
                line(axis, at, start, end, outside_stroke);
                continue;
            }
            line(axis, at, start, 0.0, outside_stroke);
            line(axis, at, along, end, outside_stroke);
            line(axis, at, 0.0, along, if step == 0 { middle_stroke } else { inside_stroke });
        }
    }
    // The virtual screen's edge.
    for (axis, at) in [(0, 0.0), (0, virtual_size.i), (1, 0.0), (1, virtual_size.j)] {
        line(axis, at, 0.0, virtual_size[1 - axis], middle_stroke);
    }
}

/// Quad `index`'s corners on the page.
fn outline(scene: &HudScene, rect: Rect, index: usize) -> [Pos2; 4] {
    let quad = &scene.quads[index];
    quad.transform.corners().map(|corner| on_page(scene, rect, corner, quad.flat))
}

/// The size of the screen drawn over `rect`, in points.
fn screen_size(rect: Rect) -> RealVector2d {
    RealVector2d { i: rect.width(), j: rect.height() }
}

/// The page's point `at` on the screen drawn over `rect`.
fn on_screen(rect: Rect, at: Pos2) -> RealPoint2d {
    RealPoint2d { x: at.x - rect.min.x, y: at.y - rect.min.y }
}

/// Where a point of the virtual screen lies on the page.
fn on_page(scene: &HudScene, rect: Rect, point: RealPoint2d, flat: bool) -> Pos2 {
    let RealPoint2d { x, y } = scene.project(point, screen_size(rect), flat);
    rect.min + Vec2::new(x, y)
}

/// The part of the screen over `rect` the HUD fills.
fn hud_area(scene: &HudScene, rect: Rect) -> Rect {
    let area = safe_area(screen_size(rect), &scene.curvature);
    Rect::from_min_max(rect.min + Vec2::new(area.x0, area.y0), rect.min + Vec2::new(area.x1, area.y1))
}

/// The screen mode and its virtual screen, and the widget hovered or
/// picked; the zoom at the right.
fn draw_footer(ui: &mut Ui, tab: &mut PreviewTab, hovered: Option<(usize, usize)>) {
    let state = &mut tab.hud;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width().max(1.0), FOOTER_HEIGHT), Sense::hover());
    // Rounded at the bottom, as the card it closes is.
    let corners = egui::CornerRadius { sw: 5, se: 5, ..Default::default() };
    ui.painter().rect_filled(rect, corners, foundation_section_bar());
    ui.painter().hline(rect.x_range(), rect.top(), Stroke::new(1.0_f32, foundation_group_edge()));
    let text_right = draw_zoom_control(ui, rect, state);
    // About, at the left, as the Model Preview's footer has it.
    let mut about = ui.new_child(
        egui::UiBuilder::new().max_rect(rect.shrink(6.0)).layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    let about = crate::app::ui_kit::button_icons::icon_button(
        &mut about,
        crate::app::ui_kit::button_icons::ButtonIcon::About,
        "About the HUD Preview",
        true,
        crate::app::ui_kit::text_dark(),
    );
    if about.clicked() {
        tab.asks.help = Some(PreviewHelp::HudPreview);
    }
    let text_left = about.rect.right() + 8.0;
    let Some(built) = &state.built else {
        return;
    };
    let RealVector2d { i: width, j: height } = built.globals.curvature(state.mode).virtual_size;
    let mut text = format!("{}  ·  {width} × {height} virtual", mode_label(state.mode));
    // A widget picked on another HUD may not be on this one.
    if let Some((collection, widget)) = hovered.or(state.selected)
        && let Some(collection) = built.hud.collections.get(collection)
        && let Some(widget) = collection.widgets.get(widget)
    {
        text.push_str("    ");
        text.push_str(&collection.base.name);
        text.push_str(" › ");
        text.push_str(&widget.base.name);
    }
    if state.editing {
        text.push_str("    ");
        text.push_str(state.notice.as_deref().unwrap_or(
            "Drag a widget, or a group picked in Widgets, to move it; drag a picked widget's origin mark to move its origin. Esc puts a drag back.",
        ));
    }
    let text_area = Rect::from_min_max(Pos2::new(text_left, rect.min.y), Pos2::new(text_right - 8.0, rect.max.y));
    ui.painter().with_clip_rect(text_area).text(
        Pos2::new(text_left, rect.center().y),
        Align2::LEFT_CENTER,
        text,
        FontId::proportional(10.0),
        foundation_block_text(),
    );
}

/// The footer's zoom, at its right: the app's railed slider from fitted to
/// eight times that, ticked (and caught) at each doubling, and its
/// percentage in a box to drag or type in, as Settings' sliders have.
/// Returns where it starts, which the footer's text stops short of.
fn draw_zoom_control(ui: &mut Ui, footer: Rect, state: &mut HudPreviewState) -> f32 {
    const SLIDER_WIDTH: f32 = 110.0;
    const BOX_WIDTH: f32 = 52.0;
    // How near a mark, as a share of the slider's travel, it catches.
    const CATCH: f32 = 0.05;
    let Some(view) = state.screen_rect else {
        return footer.right();
    };
    let most = state.last_fit.map_or(ZOOM_RANGE.1, |fit| {
        (MOST_PIXELS / (fit.width().max(fit.height()) * state.pixels_per_point.max(1.0))).clamp(ZOOM_RANGE.0, ZOOM_RANGE.1)
    });
    let area = Rect::from_min_max(
        Pos2::new(footer.right() - SLIDER_WIDTH - BOX_WIDTH - 24.0, footer.top()),
        Pos2::new(footer.right() - 8.0, footer.bottom()),
    );
    let mut percent = state.zoom * 100.0;
    let mut slid = None;
    ui.scope_builder(
        egui::UiBuilder::new().max_rect(area).layout(egui::Layout::right_to_left(egui::Align::Center)),
        |ui| {
            ui.spacing_mut().slider_width = SLIDER_WIDTH;
            ui.spacing_mut().interact_size.x = BOX_WIDTH;
            let typed = ui
                .add(
                    egui::DragValue::new(&mut percent)
                        .range(ZOOM_RANGE.0 * 100.0..=most * 100.0)
                        .speed(1.0)
                        .max_decimals(0)
                        .suffix("%"),
                )
                .on_hover_text("Drag, or click to type a zoom. The wheel zooms where the pointer is.");
            if typed.changed() {
                slid = Some(percent / 100.0);
            }
            let span = (ZOOM_RANGE.1 / ZOOM_RANGE.0).ln();
            let handle_shape = ui.style().visuals.handle_shape;
            let mut on_slider = percent;
            let response = crate::app::ui_kit::railed_slider(
                ui,
                egui::Slider::new(&mut on_slider, ZOOM_RANGE.0 * 100.0..=ZOOM_RANGE.1 * 100.0)
                    .logarithmic(true)
                    .show_value(false)
                    .clamping(egui::SliderClamping::Always),
                true,
                |rect| {
                    // Each mark where the handle's middle stands at it.
                    let radius = rect.height() / 2.5;
                    let radius = match handle_shape {
                        egui::style::HandleShape::Circle => radius,
                        egui::style::HandleShape::Rect { aspect_ratio } => radius * aspect_ratio,
                    };
                    let travel = rect.x_range().shrink(radius);
                    let rail = rect.center().y;
                    let stroke = Stroke::new(1.0, crate::app::ui_kit::style::subtle_dark());
                    ZOOM_MARKS
                        .iter()
                        .map(|mark| {
                            let x = travel.min + (mark / ZOOM_RANGE.0).ln() / span * travel.span();
                            egui::Shape::line_segment([Pos2::new(x, rail - 5.0), Pos2::new(x, rail + 5.0)], stroke)
                        })
                        .collect()
                },
            );
            if response.changed() {
                let zoom = on_slider / 100.0;
                // Near a mark, it catches there.
                let caught =
                    ZOOM_MARKS.iter().copied().find(|mark| ((zoom / mark).ln() / span).abs() <= CATCH);
                slid = Some(caught.unwrap_or(zoom));
            }
        },
    );
    if let Some(zoom) = slid {
        set_zoom(state, view, zoom);
    }
    area.left()
}

/// Zooms to `zoom` about the middle of `view`.
fn set_zoom(state: &mut HudPreviewState, view: Rect, zoom: f32) {
    let Some(fit) = state.last_fit else {
        return;
    };
    zoom_to(state, fit, zoom, view.center());
}

/// Why `base` is not drawn in `states`, or `None` when it is.
fn why_hidden(base: &Base, states: &GameStates) -> Option<String> {
    if shows(base, states) {
        return None;
    }
    let needs = missing(&base.states.active, states);
    if needs.is_empty() {
        Some("Hidden in this game state.".to_owned())
    } else {
        Some(format!("Needs: {}", needs.join(", ")))
    }
}

/// What a game value is called in Values.
fn value_label(input: &str) -> &str {
    match input {
        "weapon barrel error scale" => "Bloom",
        "hud_elite" => "Elite (Dervish colours)",
        "hud_unit_shield" => "Shield (shader)",
        "unit integrated light" => "Flashlight",
        _ => input,
    }
}

/// Whether the page has a Weapons section: an object's, or a HUD with
/// grenades to pick.
fn has_weapons(state: &HudPreviewState) -> bool {
    state.holds_weapons || state.built.as_ref().is_some_and(|built| !built.grenades.is_empty())
}

/// The Values card: the game values the picked widget, group or HUD reads.
fn draw_values_card(ui: &mut Ui, state: &mut HudPreviewState) {
    let Some(built) = &state.built else {
        return;
    };
    let (selected, group_picked, hud_picked) = (state.selected, state.group_picked, state.hud_picked);
    let values = &mut state.values;
    let values_changed = !values.0.is_empty();
    let reset_values = draw_resettable_card(ui, "Values", "hud_preview_values", values_changed, |ui, part| {
        if part != BoxPart::Body {
            return;
        }
        // Only the values the picked widget, group or HUD reads: a whole
        // page's are too many to find one in.
        let collections = &built.hud.collections;
        let (bases, name): (Vec<&Base>, String) = if let Some((collection, widget)) = selected {
            let Some(widget) = collections.get(collection).and_then(|group| group.widgets.get(widget)) else {
                return;
            };
            (vec![&widget.base], widget.base.name.clone())
        } else if let Some(group) = group_picked.and_then(|group| collections.get(group)) {
            let widgets = group.widgets.iter().map(|widget| &widget.base);
            (std::iter::once(&group.base).chain(widgets).collect(), group.base.name.clone())
        } else if let Some(layer) = hud_picked {
            let groups = collections.iter().filter(|group| group.layer == layer);
            let bases = groups.flat_map(|group| std::iter::once(&group.base).chain(group.widgets.iter().map(|widget| &widget.base)));
            (bases.collect(), "This HUD".to_owned())
        } else {
            ui.weak("Pick a widget, group or HUD to set the game values it reads.");
            return;
        };
        let reads: Vec<&String> = built
            .inputs
            .iter()
            .filter(|input| bases.iter().any(|base| base.reads().any(|read| read == *input)))
            .collect();
        if reads.is_empty() {
            ui.weak(format!("{name} reads no game values."));
        }
        for input in reads {
            let mut value = values.get(input);
            let label = value_label(input);
            let shown = ui.label(label);
            if label != input {
                shown.on_hover_text(input.as_str());
            }
            ui.spacing_mut().slider_width = (ui.available_width() - 56.0).max(60.0);
            let slider = if is_count(input) {
                egui::Slider::new(&mut value, 0.0..=most_of(input)).step_by(1.0).fixed_decimals(0)
            } else {
                egui::Slider::new(&mut value, 0.0..=1.0).fixed_decimals(2)
            };
            if plain_railed_slider(ui, slider, true, foundation_group_bg()).changed() {
                values.0.insert(input.clone(), value);
            }
        }
    });
    if reset_values {
        values.0.clear();
    }
}

/// The Game State card: the states the picked widget, group or HUD names.
fn draw_game_state_card(ui: &mut Ui, state: &mut HudPreviewState) {
    let Some(built) = &state.built else {
        return;
    };
    let (selected, group_picked, hud_picked) = (state.selected, state.group_picked, state.hud_picked);
    let mode_conditions: Vec<&str> = MODES.iter().flat_map(|(mode, _)| mode.conditions().iter().copied()).collect();
    // Only the states the picked widget, group or HUD names, or with
    // nothing picked, every state a widget names.
    let collections = &built.hud.collections;
    let picked: Option<Vec<&Base>> = if let Some((collection, widget)) = selected {
        let group = collections.get(collection);
        let widget = group.and_then(|group| group.widgets.get(widget));
        Some(group.map(|group| &group.base).into_iter().chain(widget.map(|widget| &widget.base)).collect())
    } else if let Some(group) = group_picked.and_then(|group| collections.get(group)) {
        Some(std::iter::once(&group.base).chain(group.widgets.iter().map(|widget| &widget.base)).collect())
    } else {
        hud_picked.map(|layer| {
            let groups = collections.iter().filter(|group| group.layer == layer);
            groups.flat_map(|group| std::iter::once(&group.base).chain(group.widgets.iter().map(|widget| &widget.base))).collect()
        })
    };
    let mut conditions: Vec<&str> = match &picked {
        None => built.conditions.iter().map(String::as_str).collect(),
        Some(bases) => {
            let named = bases.iter().flat_map(|base| base.states.conditions()).map(|condition| condition.name.as_str());
            let mut named: Vec<&str> = named.collect();
            named.sort_unstable();
            named.dedup();
            named
        }
    };
    conditions.retain(|condition| !mode_conditions.contains(condition));
    let game_states = &mut state.states;
    let show_every_widget = &mut state.show_every_widget;
    let states_changed = *game_states != default_states() || *show_every_widget;
    let reset_states = draw_resettable_card(ui, "Game State", "hud_preview_states", states_changed, |ui, part| {
        if part != BoxPart::Body {
            return;
        }
        ui.baboon_checkbox(show_every_widget, "Show Every Widget").on_hover_text(
            "Draw every widget whatever the game states below, as if each were in the state it shows in.",
        );
        crate::app::browser::context_menu_separator(ui);
        if conditions.is_empty() {
            ui.weak(if picked.is_some() { "Shows in every game state." } else { "No widget depends on the game state." });
        }
        for &condition in &conditions {
            let mut on = game_states.contains(condition);
            let shown = ui.add_enabled_ui(!*show_every_widget, |ui| ui.baboon_checkbox(&mut on, condition)).inner;
            if shown.changed() {
                if on {
                    game_states.insert(condition.to_owned());
                    state.clock_wanted = true;
                } else {
                    game_states.remove(condition);
                    state.clock_wanted = true;
                }
            }
        }
    });
    if reset_states {
        *game_states = default_states();
        *show_every_widget = false;
        state.clock_wanted = true;
    }
}

/// The Details card: room for the picked widget's (or group's) fields,
/// which the tag pane draws there once its own drawing is done, from the
/// HUD definition the widget comes from.
fn draw_details_card(ui: &mut Ui, state: &mut HudPreviewState) {
    let mut slot = None;
    let picked = state.selected.is_some() || state.group_picked.is_some();
    // As tall as the fields drew last pass.
    let height = state.details_height.unwrap_or(DETAILS_FIRST_HEIGHT);
    draw_foundation_card(ui, "Details", "hud_preview_details", |ui, part| {
        if part != BoxPart::Body {
            return;
        }
        if !picked {
            ui.weak("Pick a widget or widget group to see and edit its fields.");
            return;
        }
        slot = Some(crate::app::editor::CardSlot::reserve(ui, height));
    });
    state.details_slot = slot;
}

/// The Details card's height before its fields have drawn: its header row.
const DETAILS_FIRST_HEIGHT: f32 = 32.0;

/// The Widgets tab: every HUD shown, its widget
/// groups (collections) and their widgets, like layers in an image
/// editor. Each HUD, group and widget folds and shows or hides; a widget
/// picked here is picked in the preview.
fn draw_widgets_pane(ui: &mut Ui, state: &mut HudPreviewState) {
    let Some(built) = &state.built else {
        return;
    };
    let mut states = state.shown_states().into_owned();
    states.extend(state.mode.conditions().iter().map(|name| (*name).to_owned()));
    // Another HUD, or other weapons, start with every layer shown and
    // none picked.
    let layers_of = (built.request.hud.clone(), built.request.weapons.clone());
    if state.layers_of.as_ref() != Some(&layers_of) {
        state.hidden = HiddenLayers::default();
        state.expanded.clear();
        state.folded_huds.clear();
        state.selected = None;
        state.group_picked = None;
        state.hud_picked = None;
        state.layers_of = Some(layers_of);
    }
    let HudPreviewState { selected, group_picked, hud_picked, reveal, hidden, expanded, folded_huds, open_request, .. } = state;
    // A widget picked on the screen opens its HUD and group here.
    if *reveal
        && let Some((collection, _)) = *selected
        && let Some(of) = built.hud.collections.get(collection)
    {
        folded_huds.remove(&of.layer);
        expanded.insert(collection);
    }
    // The same card as the sidebar's, its body filling the pane and
    // scrolling the rows.
    let bottom = ui.max_rect().bottom();
    // Flush with the preview's top, as the sidebar's first card is: the box
    // leaves a gap above itself for the card before it.
    ui.add_space(-(8.0 - ui.spacing().item_spacing.y).max(0.0));
    draw_foundation_card(ui, "Widgets", "hud_preview_widgets", |ui, part| {
        if part != BoxPart::Body {
            return;
        }
        let height = (bottom - ui.cursor().top() - 8.0).max(ROW_HEIGHT);
        crate::app::ScrollArea::vertical()
            .id_salt("hud_preview_widgets_body")
            .auto_shrink([false, false])
            .max_height(height)
            .min_scrolled_height(height)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let mut picks = Picks { widget: selected, group: group_picked, hud: hud_picked, reveal };
                draw_widget_rows(ui, built, &states, &mut picks, hidden, expanded, folded_huds, open_request);
                *picks.reveal = false;
            });
    });
}

/// One row of the Widgets pane, `indent` steps in: a chevron that folds it
/// (when it has children), a checkbox that shows or hides it, an optional
/// HUD icon, its name and, for a HUD, a button that opens it. Returns
/// whether the chevron or name toggled, whether the checkbox changed, and
/// the name's response.
struct RowLook<'a> {
    indent: usize,
    open: Option<bool>,
    /// A whole HUD's row: the tag's group and game, for its icon.
    hud: Option<(u32, Option<GameId>)>,
    name: &'a str,
    weak: bool,
    strong: bool,
    picked: bool,
}

struct RowAction {
    toggled: bool,
    checked: bool,
    clicked: bool,
    opened: bool,
    response: egui::Response,
}

const ROW_HEIGHT: f32 = 24.0;
/// Around a HUD row's Open button: above, below and to its right.
const HUD_BUTTON_INSET: f32 = 4.0;
/// A HUD's row: its Open button with that inset above and below.
const HUD_ROW_HEIGHT: f32 = crate::app::ui_kit::style::ICON_BUTTON_SIZE.y + 2.0 * HUD_BUTTON_INSET;

fn draw_widget_row(ui: &mut Ui, look: &RowLook<'_>, shown: &mut bool) -> RowAction {
    let height = if look.hud.is_some() { HUD_ROW_HEIGHT } else { ROW_HEIGHT };
    let (row, response) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::click());
    let painter = ui.painter().clone();
    if look.picked {
        painter.rect_filled(row, 0.0, ui.visuals().selection.bg_fill);
    } else if look.hud.is_some() {
        painter.rect_filled(row, 0.0, foundation_section_bar());
    } else if response.hovered() {
        painter.rect_filled(row, 0.0, ui.visuals().widgets.hovered.weak_bg_fill);
    }
    painter.hline(row.x_range(), row.bottom(), Stroke::new(1.0, foundation_group_edge().gamma_multiply(0.5)));
    let mut x = row.left() + 8.0 + look.indent as f32 * 14.0;
    let mut toggled = false;
    if let Some(open) = look.open {
        let chevron = Rect::from_center_size(egui::pos2(x + 7.0, row.center().y), Vec2::splat(16.0));
        let fold = ui.interact(chevron, response.id.with("fold"), Sense::click());
        crate::app::ui_kit::paint_disclosure_chevron(ui, chevron.center(), if open { 1.0 } else { 0.0 });
        toggled = fold.clicked();
    }
    x += 18.0;
    let check_rect = Rect::from_min_size(egui::pos2(x, row.top()), Vec2::new(22.0, height));
    // Children of their own, not scopes: a scope moves the list's next row
    // up to its own bottom, overlapping a taller row's next one.
    let check = ui
        .new_child(egui::UiBuilder::new().max_rect(check_rect).layout(egui::Layout::left_to_right(egui::Align::Center)))
        .baboon_checkbox(shown, "");
    x += 24.0;
    if let Some((group, game)) = look.hud {
        let icon = Rect::from_center_size(egui::pos2(x + 8.0, row.center().y), Vec2::splat(16.0));
        crate::app::ui_kit::tag_icons::paint_tag_icon_at(ui, Some(group), game, icon);
        x += 22.0;
    }
    let mut opened = false;
    let mut right = row.right() - 6.0;
    if look.hud.is_some() {
        let size = crate::app::ui_kit::style::ICON_BUTTON_SIZE;
        let button = Rect::from_min_size(egui::pos2(row.right() - HUD_BUTTON_INSET - size.x, row.top() + HUD_BUTTON_INSET), size);
        let open = crate::app::ui_kit::button_icons::icon_button(
            &mut ui.new_child(egui::UiBuilder::new().max_rect(button)),
            ButtonIcon::Open,
            "Open this HUD definition",
            true,
            text_dark(),
        );
        opened = open.clicked();
        right = button.left() - 4.0;
    }
    let color = if look.weak || !*shown { text_dark().gamma_multiply(0.45) } else { text_dark() };
    let font = if look.strong { FontId::new(13.0, egui::FontFamily::Name("bold".into())) } else { FontId::proportional(13.0) };
    let font = if ui.fonts(|fonts| fonts.families().contains(&font.family)) { font } else { FontId::proportional(13.0) };
    // One line, clipped at the row's end: a long name runs under the edge.
    let galley = painter.layout_no_wrap(look.name.to_owned(), font, color);
    painter.with_clip_rect(Rect::from_x_y_ranges(x..=right, row.y_range())).galley(
        egui::pos2(x, row.center().y - galley.size().y * 0.5),
        galley,
        color,
    );
    let clicked = response.clicked() && !toggled && !check.changed() && !opened;
    RowAction { toggled, checked: check.changed(), clicked, opened, response }
}

/// What is picked in the Widgets pane: a widget, or a whole group.
struct Picks<'a> {
    widget: &'a mut Option<(usize, usize)>,
    group: &'a mut Option<usize>,
    hud: &'a mut Option<Layer>,
    /// Scroll the picked widget's row into view.
    reveal: &'a mut bool,
}

/// The Widgets pane's rows: on an object page each HUD (the object's own,
/// then each weapon's) heads its groups; a single HUD's groups stand alone.
#[allow(clippy::too_many_arguments)]
fn draw_widget_rows(
    ui: &mut Ui,
    built: &Built,
    states: &std::collections::HashSet<String>,
    picks: &mut Picks<'_>,
    hidden: &mut HiddenLayers,
    expanded: &mut std::collections::HashSet<usize>,
    folded_huds: &mut std::collections::HashSet<Layer>,
    open_request: &mut Option<(String, u32)>,
) {
    let mut layer = None;
    // Whether the HUD the rows are under is folded (its groups skipped) and
    // whether it has a row of its own (its groups indented under it).
    let (mut hud_folded, mut hud_off, mut indent) = (false, false, 0);
    for (collection_index, collection) in built.hud.collections.iter().enumerate() {
        if layer != Some(collection.layer) {
            layer = Some(collection.layer);
            let heading = match WEAPON_SLOTS.iter().position(|(_, of)| *of == collection.layer) {
                Some(slot) => built.weapon_huds[slot].as_deref(),
                None => built.request.hud.as_deref(),
            };
            (hud_folded, hud_off, indent) = (false, false, 0);
            if let Some(path) = heading {
                let folded = folded_huds.contains(&collection.layer);
                let mut shown = !hidden.huds.contains(&collection.layer);
                // The icon says it is a HUD definition.
                let name = crate::core::tag_path::name(path);
                let picked = *picks.hud == Some(collection.layer);
                // A weapon's HUD, or the page's own (a CE unit's is a unit
                // HUD).
                let group = if collection.layer == Layer::Own { built.main_group } else { built.kind.weapon_group() };
                let action = draw_widget_row(
                    ui,
                    &RowLook { indent: 0, open: Some(!folded), hud: Some((group, built.game)), name, weak: false, strong: true, picked },
                    &mut shown,
                );
                action.response.on_hover_text(path);
                // Its chevron folds it; its name picks the whole HUD.
                if action.clicked {
                    *picks.hud = (!picked).then_some(collection.layer);
                    *picks.group = None;
                    *picks.widget = None;
                }
                if action.toggled {
                    if folded {
                        folded_huds.remove(&collection.layer);
                    } else {
                        folded_huds.insert(collection.layer);
                    }
                }
                if action.checked {
                    if shown {
                        hidden.huds.remove(&collection.layer);
                    } else {
                        hidden.huds.insert(collection.layer);
                    }
                }
                if action.opened {
                    *open_request = Some((path.to_owned(), group));
                }
                (hud_folded, hud_off, indent) = (folded, !shown, 1);
            }
        }
        if hud_folded {
            continue;
        }
        let states = layer_states(collection.layer, states);
        let states = &*states;
        let collection_hidden = why_hidden(&collection.base, states);
        let is_open = expanded.contains(&collection_index);
        let mut shown = !hidden.collections.contains(&collection_index);
        let has_widgets = !collection.widgets.is_empty();
        let action = draw_widget_row(
            ui,
            &RowLook {
                indent,
                open: has_widgets.then_some(is_open),
                hud: None,
                name: &collection.base.name,
                weak: collection_hidden.is_some() || hud_off,
                strong: false,
                picked: *picks.group == Some(collection_index),
            },
            &mut shown,
        );
        if let Some(reason) = &collection_hidden {
            action.response.on_hover_text(reason);
        }
        // Its chevron folds it; its name picks the whole group.
        if action.toggled && !expanded.remove(&collection_index) {
            expanded.insert(collection_index);
        }
        if action.clicked {
            let picked = *picks.group == Some(collection_index);
            *picks.group = (!picked).then_some(collection_index);
            *picks.widget = None;
            *picks.hud = None;
        }
        if action.checked {
            if shown {
                hidden.collections.remove(&collection_index);
            } else {
                hidden.collections.insert(collection_index);
            }
        }
        if !is_open {
            continue;
        }
        for (widget_index, widget) in collection.widgets.iter().enumerate() {
            let key = (collection_index, widget_index);
            let state_hidden = collection_hidden.clone().or_else(|| why_hidden(&widget.base, states));
            let mut widget_shown = !hidden.widgets.contains(&key);
            let picked = *picks.widget == Some(key);
            let action = draw_widget_row(
                ui,
                &RowLook {
                    indent: indent + 1,
                    open: None,
                    hud: None,
                    name: &widget.base.name,
                    weak: state_hidden.is_some() || !shown || hud_off,
                    strong: false,
                    picked,
                },
                &mut widget_shown,
            );
            if picked && *picks.reveal {
                action.response.scroll_to_me(Some(egui::Align::Center));
            }
            if let Some(reason) = &state_hidden {
                action.response.clone().on_hover_text(reason);
            }
            if action.checked {
                if widget_shown {
                    hidden.widgets.remove(&key);
                } else {
                    hidden.widgets.insert(key);
                }
            }
            if action.clicked {
                *picks.widget = (!picked).then_some(key);
                *picks.group = None;
                *picks.hud = None;
            }
        }
    }
}
