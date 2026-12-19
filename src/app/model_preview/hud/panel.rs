//! The HUD Preview tab of a `chud_definition` page, laid out as the bitmap
//! and model previews are: a card with the screen mode and View menu in
//! its header, the screen, and a footer; and a sidebar of cards for the
//! game values, the game state and the widgets.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, mpsc};

use eframe::egui::{self, Align2, FontId, Pos2, Rect, RichText, Sense, Stroke, Ui, Vec2};

use blam_tags::TagFile;

use crate::core::document::ContentStamp;

use super::drag::{AlignTarget, Drag, DragKind, Guide, Hang};
use super::layout::{
    GameStates, Motion, SNAP_ANCHORS, Values, snap_anchors, anchor_point, default_states, group_point, is_count, layer_states,
    missing, placement_for, safe_area, shows,
};
use super::sources::weapon_of_hud;
use blam_sim::interface::chud::chud_bitmaps::{WidgetImage, meter_rounds, widget_frame, widget_image};
use blam_sim::interface::chud::chud_definitions::{
    Base, FieldsAt, HudDefinition, Layer, Placement, PlacementWrite, Render, ScreenMode, WidgetKind, read_hud_definition,
};
use blam_sim::interface::chud::chud_globals_definitions::{HudGlobals, read_hud_globals};
use blam_sim::interface::chud::chud_sources::{
    HudChoice, SKIN_NAMES, ce_grenade_hud, grenade_names, own_huds, player_huds, resting_values, tag_path_key, weapon_hud,
};
use blam_sim::interface::chud::chud_text::HudText;
use blam_sim::interface::chud::hud_interfaces_halo1 as read_ce;
use blam_sim::interface::chud::new_hud_definitions_halo2 as read_h2;
use blam_render::interface::chud::chud_draw::{HiddenLayers, HudQuad, HudScene, HudSources, Look, SceneSettings, build_scene, scalars};
use blam_render::interface::chud::chud_load::HudArt;
use blam_render::interface::chud::chud_shader_definitions::{HudPass, chud_pass};
use blam_render::interface::chud::chud_shaders_halo2::{H2Shading, h2_shader_reads_scene, h2_shading as read_h2_shading};
use blam_render::render::views::render_view::ViewportResources;
use blam_render::interface::chud::chud_rasterizer::HudFrame;
use blam_tags::math::{RealPoint2d, RealVector2d};
use eframe::egui_wgpu::{self, CallbackResources, CallbackTrait, ScreenDescriptor};
use eframe::epaint::PaintCallbackInfo;
use crate::app::editor::DrawRevision;
use crate::app::editor::fields::{BoxPart, draw_foundation_card, draw_resettable_card};
use blam_render::rasterizer::rasterizer_shader_definitions_gen3::Gen3Sources;
use crate::app::model_preview::load::TagReader;
use crate::app::model_preview::panel::{CardRows, name_cell, name_column_width, weapon_dropdown};
use blam_sim::units::units::WeaponOption;
use crate::app::model_preview::state::ModelPreviewBackground;
use crate::app::model_preview::{ModelPreviewSectionPart, SectionKind, draw_model_preview_section_with_header_wrap};
use crate::app::TagSource;
use crate::app::ui_kit::checkbox::CheckboxUi as _;
use crate::app::ui_kit::dock::{
    RailIcon, RailTab, SidebarLimits, TAB_RAIL_WIDTH, draw_sidebar_resize_handle, draw_tab_rail, in_rect,
    split_left_sidebar, split_tabbed_sidebar,
};
use crate::app::ui_kit::style::{grid_line, hud_area_guide, hud_title_safe_guide};
use crate::app::ui_kit::{
    ButtonIcon, foundation_block_text, foundation_group_bg, foundation_group_edge, foundation_section_bar,
    plain_railed_slider, right_aligned_icon_text_dropdown_button, style_list_menu, text_dark,
};
use crate::core::game::GameId;

/// Whether a page of `group_tag` in `game` has a HUD Preview tab.
pub(in crate::app) fn has_hud_preview(group_tag: u32, game: Option<GameId>) -> bool {
    (group_tag == u32::from_be_bytes(*b"chdt") && matches!(game, Some(GameId::HaloReach | GameId::Halo3 | GameId::Halo3Odst)))
        || (group_tag == read_h2::NHDT && game == Some(GameId::Halo2))
        || (read_ce::is_ce_hud(group_tag) && game == Some(GameId::HaloCe))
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
    /// The group a weapon's HUD of this kind is.
    fn weapon_group(self) -> u32 {
        match self {
            Self::H2 => read_h2::NHDT,
            Self::Ce => read_ce::WPHI,
            Self::Chud => u32::from_be_bytes(*b"chdt"),
        }
    }

    fn of(game: Option<GameId>) -> Self {
        match game {
            Some(GameId::Halo2) => HudKind::H2,
            Some(GameId::HaloCe) => HudKind::Ce,
            _ => HudKind::Chud,
        }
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
    /// The game states the screen is drawn in: those ticked, and with Show
    /// Every Widget on, the state that shows all of them.
    fn shown_states(&self) -> std::borrow::Cow<'_, GameStates> {
        if !self.show_every_widget {
            return std::borrow::Cow::Borrowed(&self.states);
        }
        let mut states = self.states.clone();
        states.insert(super::layout::SHOW_EVERY_WIDGET.to_owned());
        std::borrow::Cow::Owned(states)
    }

}

/// A HUD definition group's name, for reading a tag of it.
fn hud_group_name(group: u32) -> Option<&'static str> {
    Some(match &group.to_be_bytes() {
        b"chdt" => "chud_definition",
        b"nhdt" => "new_hud_definition",
        b"unhi" => "unit_hud_interface",
        b"wphi" => "weapon_hud_interface",
        b"grhi" => "grenade_hud_interface",
        _ => return None,
    })
}

/// The HUD definition at `path`, a `chud_definition` or in Halo 2 a
/// `new_hud_definition`, read.
fn load_hud(reader: &TagReader, path: &str, kind: HudKind, mode: ScreenMode) -> Option<HudDefinition> {
    match kind {
        HudKind::H2 => {
            let tag = reader.load(path, "new_hud_definition", *b"nhdt").ok()?;
            Some(read_h2::read_h2_hud_definition(&tag, mode))
        }
        HudKind::Ce => read_ce::load_ce_hud(reader, path, mode),
        HudKind::Chud => {
            let tag = reader.load(path, "chud_definition", *b"chdt").ok()?;
            Some(read_hud_definition(reader, &tag))
        }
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

/// The Widgets pane, left of the preview.
const WIDGETS_LIMITS: SidebarLimits = SidebarLimits {
    min: 180.0,
    max: 420.0,
    min_main: 560.0,
    gap: 8.0,
};

const SIDEBAR_LIMITS: SidebarLimits = SidebarLimits {
    min: 220.0 + TAB_RAIL_WIDTH,
    max: 480.0 + TAB_RAIL_WIDTH,
    min_main: 320.0,
    gap: 8.0,
};

/// The room between the sidebar's border and its cards.
const SIDEBAR_PADDING: f32 = 8.0;

/// The sidebar's sections, one shown at a time from its tab strip.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum SidebarTab {
    #[default]
    Details,
    Weapons,
    Values,
    GameState,
}

impl SidebarTab {
    fn rail(self) -> RailTab<Self> {
        RailTab { tab: self, icon: self.icon(), name: self.name() }
    }

    fn icon(self) -> RailIcon {
        match self {
            Self::Details => RailIcon::Tag(*b"chdt"),
            Self::Weapons => RailIcon::Tag(*b"weap"),
            Self::Values => RailIcon::Button(ButtonIcon::Function),
            Self::GameState => RailIcon::Button(ButtonIcon::Filter),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Details => "Details",
            Self::Weapons => "Weapons",
            Self::Values => "Values",
            Self::GameState => "Game State",
        }
    }
}

const FOOTER_HEIGHT: f32 = 32.0;

fn mode_label(mode: ScreenMode) -> &'static str {
    MODES.iter().find(|(known, _)| *known == mode).map_or("", |(_, label)| label)
}

/// What the tab read from the kit for one revision of the tag.
struct Built {
    revision: DrawRevision,
    /// The game's HUD definitions read: Halo 2's and CE's placements the
    /// Details card and Edit mode can't write yet.
    kind: HudKind,
    /// The game's units dual wield: the Weapons card offers a Secondary.
    dual_wield: bool,
    /// The HUD an object page names, `None` on a HUD's own page.
    hud_path: Option<String>,
    /// The kit's game: which anchors a drag can join.
    game: Option<GameId>,
    /// The group of the HUD the page shows (a CE unit's, weapon's or
    /// grenades' interface), for its Open button.
    main_group: u32,
    /// Other HUD definitions it read: a CE weapon HUD's children and a CE
    /// unit's grenade HUD, which the Details card and Edit mode edit too.
    other_huds: Vec<String>,
    /// The skin read.
    skin: usize,
    /// Every game state its widgets name, in order.
    conditions: Vec<String>,
    /// The screen mode it was read for ([`HudKind::read_as`]).
    read_as: ScreenMode,
    /// The unsaved HUD definitions it read in place of their files.
    live: Vec<(String, ContentStamp)>,
    /// The weapons a biped's HUD shows it holding, in hand and on its back.
    weapons: Weapons,
    /// Those weapons' own HUDs, which the Widgets card opens.
    weapon_huds: Weapons,
    /// How long the HUD takes to boot up, in milliseconds.
    boot_length: f32,
    /// The grenades its grenade collections were drawn for, by name.
    grenades: Arc<[String]>,
    hud: HudDefinition,
    globals: HudGlobals,
    /// Its widgets' bitmaps and shaders, as the engine's scene builder reads
    /// them (its images, Elite images, shader passes and Halo 2 shading).
    art: HudArt,
    /// The text widgets' fonts and messages.
    text: HudText,
    /// Text written out so far, by font and string: a number changes as
    /// its value does, and each string is composed once.
    written: HashMap<(usize, String), Option<WidgetImage>>,
    /// Every game value a widget reads, in order.
    inputs: Vec<String>,
    /// The game values its weapon rests at: its bloom.
    resting: std::collections::BTreeMap<String, f32>,
}

/// One page's HUD Preview: the tab, its choices and what it read.
pub(in crate::app) struct HudPreviewState {
    /// The HUD Preview tab is the one showing, not Tag Fields.
    pub(in crate::app) open: bool,
    /// On a HUD's own page: the page's path, and the weapon whose HUD it
    /// is, once looked up (`None` inside: no weapon names it). Found once a
    /// page, as its resting bloom comes from that weapon.
    page_weapon: Option<(String, Option<String>)>,
    /// On an object page: its path, and the HUDs the game globals give it
    /// (a player biped's), read once a page.
    player_huds: Option<(String, Vec<HudChoice>)>,
    /// The weapons the kit's reference index says reference the page's
    /// HUD, by page path; `None` inside when the index isn't built yet.
    page_weapon_candidates: Option<(String, Option<Vec<String>>)>,
    /// The footer's About button was pressed: open Help on the HUD Preview.
    pub(in crate::app) help_requested: bool,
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
    /// When the boot-up playing started, in the UI's seconds.
    boot_from: Option<f64>,
    /// Widget groups and widgets switched off in the Widgets card.
    hidden: HiddenLayers,
    /// Widget groups opened out in the Widgets card, by collection.
    expanded: std::collections::HashSet<usize>,
    /// The HUD and weapons `hidden` and `expanded` were set for: another
    /// HUD starts with every layer shown and every group closed.
    layers_of: Option<(Option<String>, Weapons)>,
    /// A HUD definition the Widgets card asked to open, for the page to
    /// open in a tab of its own.
    /// A HUD row's Open button was pressed: the HUD's path and group.
    open_request: Option<(String, u32)>,
    /// When `time` animations started playing, in the UI's seconds: at the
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
    /// What that was built for, while nothing in it moves.
    scene_for: Option<SceneFor>,
    /// Placements Edit mode moved, for the Details card's side to write.
    edits: Vec<HudPlacementEdit>,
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
    /// The held HUD definitions with unsaved edits, by path: drawn in place
    /// of their files.
    live: Vec<(String, ContentStamp, Arc<TagFile>)>,
    sidebar_width: f32,
    /// The sidebar's section shown, and whether it is folded to its tabs.
    sidebar_tab: SidebarTab,
    sidebar_folded: bool,
    /// The Widgets pane's width, left of the preview.
    widgets_width: f32,
    /// The HUDs folded shut in the Widgets pane, on a page that shows
    /// several.
    folded_huds: std::collections::HashSet<Layer>,
    built: Option<Built>,
    /// A build running on a worker thread: the revision it reads, and
    /// where it reports.
    pending: Option<(DrawRevision, std::sync::mpsc::Receiver<Finished>)>,
    /// The revision whose build failed (a panic in it): not tried again
    /// until the page changes.
    failed: Option<DrawRevision>,
    /// An object page's HUDs, for one revision of the page.
    choices: Option<(DrawRevision, Vec<HudChoice>)>,
    /// The HUD picked among them.
    choice: usize,
    /// The skin picked; `None` follows the HUD's own.
    skin: Option<usize>,
    /// A biped page's own tag path: its HUD shows the weapons it holds.
    unit: Option<String>,
    /// The kit's weapons the biped can hold.
    weapon_list: WeaponList,
    /// The weapons picked, in hand and on its back, by tag path.
    weapons: Weapons,
    /// The grenade picked as selected, by its index in the globals: the
    /// others show as carried. `None` selects none.
    grenade: Option<usize>,
}

/// The weapons a biped can hold: listed on a worker the first time their
/// picker opens, as listing reads every weapon in the kit.
#[derive(Default)]
enum WeaponList {
    #[default]
    Unlisted,
    /// Asked for; the Weapons card starts the listing next frame.
    Wanted,
    Listing(mpsc::Receiver<Vec<ListedWeapon>>),
    Listed(Vec<ListedWeapon>),
}

/// A weapon the biped can hold, and whether it can be dual wielded (its
/// `can be dual wielded` or `can only be dual wielded` flag): only those
/// are offered as a Secondary.
struct ListedWeapon {
    option: WeaponOption,
    dual: bool,
}

/// The Weapons card's rows: the weapon in hand, the one dual wielded in
/// the left (Halo 2's and Halo 3's), and the one on the back.
const WEAPON_SLOTS: [(&str, Layer); 3] =
    [("Primary", Layer::Held), ("Secondary", Layer::Secondary), ("Backpack", Layer::Backpacked)];

/// A biped's weapons, one per [`WEAPON_SLOTS`] row, by tag path.
type Weapons = [Option<String>; 3];

/// Whether `game`'s units dual wield: Halo 2's, Halo 3's and ODST's.
fn dual_wields(game: Option<GameId>) -> bool {
    matches!(game, Some(GameId::Halo2 | GameId::Halo3 | GameId::Halo3Odst))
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
            player_huds: None,
            page_weapon_candidates: None,
            help_requested: false,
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
            edits: Vec::new(),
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
            live: Vec::new(),
            sidebar_width: 280.0 + TAB_RAIL_WIDTH,
            sidebar_tab: SidebarTab::Details,
            sidebar_folded: false,
            widgets_width: 260.0,
            folded_huds: std::collections::HashSet::new(),
            built: None,
            pending: None,
            failed: None,
            choices: None,
            choice: 0,
            skin: None,
            unit: None,
            weapon_list: WeaponList::Unlisted,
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
    pub(in crate::app) offset: [f32; 2],
    /// Its new origin, when its origin was moved.
    pub(in crate::app) origin: Option<[f32; 2]>,
    /// The widget's or group's name, to say what moved.
    pub(in crate::app) name: String,
    /// Halo 2's and CE's: how the move is written into its fields.
    pub(in crate::app) write: Option<Arc<PlacementWrite>>,
}

/// Where widget `widget` of collection `collection` (or the group itself)
/// comes from: its HUD definition and its elements there.
fn target_of(built: &Built, collection: usize, widget: Option<usize>) -> Option<HudDetailsTarget> {
    let group = built.hud.collections.get(collection)?;
    let hud = match WEAPON_SLOTS.iter().position(|(_, of)| *of == group.layer) {
        Some(slot) => Some(built.weapon_huds[slot].clone()?),
        None => built.hud_path.clone(),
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
        std::mem::take(&mut self.edits)
    }

    /// Edits that could not be written yet (their HUD definition is still
    /// opening), to try again next frame.
    pub(in crate::app) fn keep_placement_edits(&mut self, edits: Vec<HudPlacementEdit>) {
        self.edits.extend(edits);
    }

    /// Every HUD definition the preview shows, by path, but the page's own.
    pub(in crate::app) fn shown_huds(&self) -> Vec<String> {
        let Some(built) = &self.built else {
            return Vec::new();
        };
        built.hud_path.iter().chain(built.weapon_huds.iter().flatten()).chain(&built.other_huds).cloned().collect()
    }

    /// The held HUD definitions with unsaved edits, to draw in place of
    /// their files: the preview reads them again when they change.
    pub(in crate::app) fn set_live(&mut self, live: Vec<(String, ContentStamp, Arc<TagFile>)>) {
        let same = live.len() == self.live.len()
            && live.iter().zip(&self.live).all(|(new, old)| new.0 == old.0 && new.1 == old.1);
        if !same {
            self.live = live;
        }
    }
}

#[cfg(test)]
impl HudPreviewState {
    /// For tests: the HUD is read, with no newer reading under way.
    pub(in crate::app) fn is_read_for_shot(&self) -> bool {
        self.built.is_some() && self.pending.is_none()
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
        nudge_picked(self, by);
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
    }

    /// For screenshots: the crosshair lowered.
    pub(in crate::app) fn lower_crosshair_for_shot(&mut self) {
        self.lowered_crosshair = true;
    }

    /// For screenshots: the sidebar's `tab` (details, weapons, values or
    /// states) shown, or with `folded`, the sidebar folded.
    pub(in crate::app) fn sidebar_for_shot(&mut self, tab: &str) {
        match tab {
            "folded" => self.sidebar_folded = true,
            "weapons" => self.sidebar_tab = SidebarTab::Weapons,
            "values" => self.sidebar_tab = SidebarTab::Values,
            "states" => self.sidebar_tab = SidebarTab::GameState,
            _ => self.sidebar_tab = SidebarTab::Details,
        }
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

/// Reads the HUD (`tag`, or the one at `hud_path` an object page names),
/// the globals in `skin`, every bitmap widget's image and every shader
/// file the HUD uses, through `source`.
/// Sets the values the built HUD's weapon rests at.
fn rest_values(state: &mut HudPreviewState) {
    state.values.1 = state.built.as_ref().map(|built| built.resting.clone()).unwrap_or_default();
}

/// `tag` is a HUD's own page at `page_path`, or names the HUD at
/// `hud_path`.
/// Each kit's HUD shader passes, by kit folder, game and shader file:
/// translated once a session rather than on every rebuild, as a HUD's
/// edits never change them.
type KitPasses = HashMap<(Option<std::path::PathBuf>, Option<crate::core::game::GameId>, String), Result<Arc<HudPass>, String>>;
static KIT_PASSES: std::sync::LazyLock<std::sync::Mutex<KitPasses>> = std::sync::LazyLock::new(Default::default);

/// The pass for the shader `file` of `source`'s kit, made by `make` the
/// first time it's asked for.
fn kit_pass(
    source: &TagSource,
    file: &str,
    make: impl FnOnce() -> Result<Arc<HudPass>, String>,
) -> Result<Arc<HudPass>, String> {
    let key = (source.loose_root().map(std::path::Path::to_path_buf), source.game(), file.to_owned());
    if let Some(known) = KIT_PASSES.lock().ok().and_then(|passes| passes.get(&key).cloned()) {
        return known;
    }
    let made = make();
    if let Ok(mut passes) = KIT_PASSES.lock() {
        passes.insert(key, made.clone());
    }
    made
}

/// A HUD's own page: its path, and the weapon whose HUD it is.
#[derive(Clone, Copy)]
struct HudPage<'a> {
    path: &'a str,
    weapon: Option<&'a str>,
}

/// The state of the page a build is for.
#[derive(Clone, Copy)]
struct Shown {
    revision: DrawRevision,
    skin: usize,
    /// As [`HudKind::read_as`] gives it.
    mode: ScreenMode,
}

fn build(
    tag: &TagFile,
    page: Option<HudPage<'_>>,
    hud_path: Option<&str>,
    weapons: &Weapons,
    reads: Reads<'_>,
    shown: Shown,
) -> Built {
    let Shown { revision, skin, mode } = shown;
    let Reads { source, live } = reads;
    let reader = TagReader::new(source);
    let kind = HudKind::of(source.game());
    // The kit's game (the preview is only shown for a known one) and its
    // loose `tags` folder, which the engine reads fonts and Halo 2 shader
    // sources from.
    let game = source.game().unwrap_or(GameId::Halo3);
    let kit = reader.kit_root();
    // Held HUD definitions with unsaved edits, read in place of their
    // files, each under its own group (a CE HUD is one of three).
    for (path, _, tag) in live {
        let group = tag.group().tag;
        if let Some(name) = hud_group_name(group) {
            reader.seed(path, name, group.to_be_bytes(), tag.clone());
        }
    }
    let mut other_huds = Vec::new();
    let mut hud = match hud_path {
        None => match kind {
            HudKind::H2 => read_h2::read_h2_hud_definition(tag, mode),
            HudKind::Ce => read_ce::read_ce_hud_definition(&reader, tag, mode),
            HudKind::Chud => read_hud_definition(&reader, tag),
        },
        Some(path) => load_hud(&reader, path, kind, mode).unwrap_or_default(),
    };
    // The weapon the HUD is for rests at its least bloom: the page's own
    // weapon, the one a biped holds, or the one naming a HUD's own page.
    let page_path = page.map(|page| page.path);
    let mut resting = match page {
        Some(page) => page
            .weapon
            .and_then(|path| reader.load(path, "weapon", *b"weap").ok())
            .map(|weapon| resting_values(&weapon, game)),
        None => Some(resting_values(tag, game)),
    }
    .unwrap_or_default();
    // An Elite's HUD (the Dervish's, multiplayer Elites') starts in its
    // Elite colours and plates. The game sets `hud_elite` from the player's
    // character; the preview has only the HUD's name to go by.
    let elite_hud = kind == HudKind::H2
        && hud_path.or(page_path).is_some_and(|path| {
            let name = path.rsplit(['\\', '/']).next().unwrap_or(path).to_ascii_lowercase();
            name.contains("dervish") || name.contains("elite")
        });
    // A biped's weapons add their own HUDs over its own.
    let mut weapon_huds = [None, None, None];
    for ((weapon, (_, layer)), slot) in weapons.iter().zip(WEAPON_SLOTS).zip(&mut weapon_huds) {
        let Some(weapon) = weapon.as_deref().and_then(|path| reader.load(path, "weapon", *b"weap").ok()) else {
            continue;
        };
        if layer == Layer::Held {
            resting = resting_values(&weapon, game);
        }
        let Some(chud) = weapon_hud(&weapon, game) else {
            continue;
        };
        let Some(mut read) = load_hud(&reader, &chud, kind, mode) else {
            continue;
        };
        *slot = Some(chud);
        {
            let weapon_hud = &mut read;
            for collection in &mut weapon_hud.collections {
                collection.layer = layer;
            }
            hud.collections.append(&mut weapon_hud.collections);
        }
    }
    // Grenade collections, once per grenade.
    let grenades = if hud.collections.iter().any(|collection| collection.datasource.as_deref() == Some("grenades")) {
        grenade_names(&reader)
    } else {
        Vec::new()
    };
    hud.repeat_grenades(&grenades);
    // A CE unit's grenades show from the globals' first grenade's HUD.
    if kind == HudKind::Ce
        && hud_path.is_some()
        && let Some(path) = ce_grenade_hud(&reader)
        && let Some(mut read) = load_hud(&reader, &path, kind, mode)
    {
        hud.collections.append(&mut read.collections);
        other_huds.push(path);
    }
    // A CE weapon HUD's children, the page's own's and each shown one's.
    if kind == HudKind::Ce {
        let page = hud_path.is_none().then(|| read_ce::ce_child_huds(&reader, tag));
        let shown = hud_path.into_iter().chain(weapon_huds.iter().flatten().map(String::as_str)).filter_map(|path| {
            reader.load(path, "weapon_hud_interface", *b"wphi").ok().map(|tag| read_ce::ce_child_huds(&reader, &tag))
        });
        for path in page.into_iter().chain(shown).flatten() {
            if !other_huds.contains(&path) {
                other_huds.push(path);
            }
        }
    }
    let globals = match kind {
        HudKind::H2 => read_h2::h2_hud_globals(),
        HudKind::Ce => read_ce::ce_hud_globals(),
        HudKind::Chud => read_hud_globals(&reader, skin),
    };
    let mut images = HashMap::new();
    let mut elite_images = HashMap::new();
    let mut passes = HashMap::new();
    let mut h2_shading = HashMap::new();
    let mut h2_screen_readers = HashSet::new();
    // Halo 2's shaders, read once each, for their widgets to share.
    let mut shaders: HashMap<String, Option<Arc<H2Shading>>> = HashMap::new();
    let mut inputs = BTreeSet::new();
    let mut shader_reads_of = Vec::new();
    let mut sources = None;
    let no_render = Render::default();
    for (collection_index, collection) in hud.collections.iter().enumerate() {
        for (widget_index, widget) in collection.widgets.iter().enumerate() {
            let shader_file = globals.shader_file(widget.base.render.as_ref().unwrap_or(&no_render));
            if let WidgetKind::Bitmap { bitmap: Some(path), sequence, manual, .. } = &widget.kind
                && let Some(image) = widget_image(&reader, path, *sequence, *manual)
            {
                let prepare = |mut image: WidgetImage| {
                    if matches!(shader_file, Some("chud_meter" | "chud_meter_shield")) {
                        image.meter_rounds = meter_rounds(&image);
                    }
                    // Halo 2's and CE's HUD shaders work on the texels as they
                    // are stored, with no sRGB curve: read through one, the
                    // last bullet of an empty meter (blue 4 of 255) fell under
                    // the shader's cut and lit.
                    if kind != HudKind::Chud {
                        image.bitmap.1 = blam_sim::bitmaps::bitmap_images::ImageTexels::Linear;
                    }
                    // CE places a sprite by its whole rectangle, the sheet's
                    // padding included, as it does a bitmap by its whole
                    // (power-of-two) size: that is how a meter lands inside
                    // its outline.
                    if widget.base.ce.is_some() {
                        image.reach = image.size;
                    }
                    if kind == HudKind::H2 && mode.is_split() {
                        image.size = image.size * read_h2::SPLIT_ART;
                        image.reach = image.reach * read_h2::SPLIT_ART;
                    }
                    image
                };
                let key = (collection_index, widget_index);
                images.insert(key, prepare(image));
                if kind == HudKind::H2
                    && let Some(elite) = widget_frame(&reader, path, *sequence, 1, *manual)
                {
                    elite_images.insert(key, prepare(elite));
                    shader_reads_of.push((key, vec![super::layout::ELITE.to_owned()]));
                    inputs.insert(super::layout::ELITE.to_owned());
                }
            }
            if let Some(file) = globals.shader_file(widget.base.render.as_ref().unwrap_or(&no_render))
                && !passes.contains_key(file)
            {
                let pass = kit_pass(source, file, || {
                    let sources = sources.get_or_insert_with(|| Gen3Sources::new(&crate::app::model_preview::load::render_host::render_host(), source));
                    chud_pass(sources, file).and_then(HudPass::of_linked).map(Arc::new)
                });
                passes.insert(file.to_owned(), pass);
            }
            if let Some(path) = &widget.base.h2_shader {
                let shading = shaders
                    .entry(path.clone())
                    .or_insert_with(|| match read_h2_shading(&reader, kit.as_deref(), path) {
                        Ok(shading) => Some(Arc::new(shading)),
                        Err(error) => {
                            eprintln!("hud preview: {error}");
                            None
                        }
                    });
                if let Some(shading) = shading {
                    h2_shading.insert((collection_index, widget_index), shading.clone());
                } else if h2_shader_reads_scene(&reader, path) {
                    h2_screen_readers.insert((collection_index, widget_index));
                }
            }
            let shader_reads = h2_shading.get(&(collection_index, widget_index)).map(|shading| shading.reads.clone());
            if let Some(reads) = shader_reads {
                shader_reads_of.push(((collection_index, widget_index), reads));
            }
            for input in widget.base.reads().chain(h2_shading.get(&(collection_index, widget_index)).into_iter().flat_map(|shading| shading.reads.iter())) {
                // The datasource index is each grenade copy's own, fixed.
                if !matches!(input.as_str(), "zero" | "datasource data index") && !inputs.contains(input) {
                    inputs.insert(input.clone());
                }
            }
        }
    }
    // The values each widget's shader reads join its own, for the Values
    // card to list.
    for ((collection, widget), reads) in shader_reads_of {
        let base = &mut hud.collections[collection].widgets[widget].base;
        for read in reads {
            if !base.shader_reads.contains(&read) {
                base.shader_reads.push(read);
            }
        }
    }
    let mut text = HudText::read(&reader, kit.as_deref(), &hud, &globals);
    if kind == HudKind::H2 && mode.is_split() {
        text.scale(read_h2::SPLIT_ART);
    }
    Built {
        revision,
        kind,
        dual_wield: dual_wields(source.game()),
        hud_path: hud_path.map(str::to_owned),
        game: source.game(),
        main_group: match kind {
            HudKind::Ce => hud_path
                .and_then(|path| read_ce::load_ce_hud_tag(&reader, path))
                .map_or(tag.group().tag, |hud| hud.group().tag),
            _ => kind.weapon_group(),
        },
        other_huds,
        skin,
        read_as: mode,
        live: live.iter().map(|(path, stamp, _)| (path.clone(), *stamp)).collect(),
        weapons: weapons.clone(),
        weapon_huds,
        boot_length: super::layout::boot_length(&hud),
        conditions: hud.conditions(),
        grenades: grenades.into(),
        hud,
        globals,
        art: HudArt { images, elite_images, passes, h2_shading, h2_screen_readers, errors: Vec::new() },
        text,
        written: HashMap::new(),
        inputs: inputs.into_iter().collect(),
        resting: resting.into_iter().chain(elite_hud.then(|| (super::layout::ELITE.to_owned(), 1.0))).collect(),
    }
}

/// The tab's page: the screen's card on the left, the sidebar on the
/// right.
pub(in crate::app) fn draw_hud_preview(
    ui: &mut Ui,
    tag: &TagFile,
    tag_path: &str,
    source: Option<&TagSource>,
    revision: DrawRevision,
    state: &mut HudPreviewState,
) {
    let Some(source) = source else {
        ui.label("The HUD Preview needs the tag's kit.");
        return;
    };
    let skin = state.skin.unwrap_or(0);
    let mode = HudKind::of(source.game()).read_as(state.mode);
    take_finished(ui.ctx(), state);
    if state.pending.is_none()
        && state.failed != Some(revision)
        && state.built.as_ref().is_none_or(|built| {
            built.revision != revision
                || built.hud_path.is_some()
                || built.skin != skin
                || built.read_as != mode
                || !same_live(&built.live, &state.live)
        })
    {
        let job = BuildJob {
            tag: tag.clone(),
            page: Some((tag_path.to_owned(), state.known_page_weapon(tag_path))),
            hud_path: None,
            weapons: [None, None, None],
            source: source.clone(),
            // A CE weapon HUD's held children draw their unsaved edits.
            live: state.live.clone(),
            shown: Shown { revision, skin, mode },
        };
        start_build(ui.ctx(), state, job);
    }
    draw_built_page(ui, state);
}

/// What a worker needs to build a HUD Preview: owned, as the page may
/// change while it reads.
struct BuildJob {
    tag: TagFile,
    /// A HUD's own page: its path, and the weapon whose HUD it is if that
    /// was found already (`None`: still to look for, `Some(None)`: none).
    page: Option<(String, Option<Option<String>>)>,
    hud_path: Option<String>,
    weapons: Weapons,
    source: TagSource,
    live: Vec<(String, ContentStamp, Arc<TagFile>)>,
    shown: Shown,
}

/// A finished build, and the weapon it found for a HUD's own page.
struct Finished {
    built: Built,
    page_weapon: Option<(String, Option<String>)>,
}

impl HudPreviewState {
    /// The weapon of the HUD page at `page` if it was looked up already,
    /// or the candidates the reference index offered, checked off the UI
    /// thread.
    fn known_page_weapon(&mut self, page: &str) -> Option<Option<String>> {
        if let Some((known, weapon)) = &self.page_weapon
            && known == page
        {
            return Some(weapon.clone());
        }
        None
    }
}

/// Starts building the preview `job` describes on a worker thread: a
/// HUD's shaders, bitmaps and fonts take long enough to stall the page,
/// and every edit to the HUD reads them again. The last build stays on
/// show until it's done.
fn start_build(ctx: &egui::Context, state: &mut HudPreviewState, job: BuildJob) {
    let candidates = match (&job.page, state.page_weapon_candidates.take()) {
        (Some((page, None)), Some((offered, weapons))) if *page == offered => weapons,
        _ => None,
    };
    let (send, receive) = std::sync::mpsc::channel();
    let ctx = ctx.clone();
    let revision = job.shown.revision;
    crate::app::shell::worker::spawn_background("Building the HUD Preview", move || {
        let BuildJob { tag, page, hud_path, weapons, source, live, shown } = job;
        // The weapon whose HUD a HUD page is, found once a page: among the
        // weapons the kit's reference index names, or by searching the
        // kit before the index is built.
        let page_weapon = page.as_ref().map(|(path, known)| {
            let weapon = known.clone().unwrap_or_else(|| {
                let reader = TagReader::new(&source);
                let game = reader.game().unwrap_or(GameId::Halo3);
                let key = tag_path_key(path);
                let names_it = |weapon: &String| {
                    reader
                        .load(weapon, "weapon", *b"weap")
                        .ok()
                        .and_then(|weapon| weapon_hud(&weapon, game))
                        .is_some_and(|hud| tag_path_key(&hud) == key)
                };
                match candidates {
                    Some(weapons) => weapons.iter().map(|weapon| tag_path_key(weapon)).find(names_it),
                    None => weapon_of_hud(&reader, path),
                }
            });
            (path.clone(), weapon)
        });
        let page = page_weapon.as_ref().map(|(path, weapon)| HudPage { path, weapon: weapon.as_deref() });
        let built = build(&tag, page, hud_path.as_deref(), &weapons, Reads { source: &source, live: &live }, shown);
        if send.send(Finished { built, page_weapon }).is_ok() {
            ctx.request_repaint();
        }
    });
    state.pending = Some((revision, receive));
}

/// Shows the build that finished, if one has: the last one stays on show
/// until then.
fn take_finished(ctx: &egui::Context, state: &mut HudPreviewState) {
    let Some((revision, pending)) = &state.pending else { return };
    let revision = *revision;
    match pending.try_recv() {
        Ok(Finished { built, page_weapon }) => {
            state.pending = None;
            if page_weapon.is_some() {
                state.page_weapon = page_weapon;
            }
            // CE's split screen has other elements, so what was picked or
            // hidden by its place is another's now.
            if built.kind == HudKind::Ce && state.built.as_ref().is_some_and(|last| last.read_as != built.read_as) {
                (state.selected, state.group_picked) = (None, None);
                state.hidden = Default::default();
            }
            // A widget taken out of the HUD (or a HUD that no longer reads)
            // can't stay picked, or be dragged.
            let widgets = |collection: usize| built.hud.collections.get(collection).map(|group| group.widgets.len());
            state.selected = state.selected.filter(|&(group, widget)| widgets(group).is_some_and(|count| widget < count));
            state.group_picked = state.group_picked.filter(|&group| widgets(group).is_some());
            state.drag = state.drag.take().filter(|drag| {
                widgets(drag.collection).is_some_and(|count| drag.widget.is_none_or(|widget| widget < count))
            });
            state.built = Some(built);
            state.scene_for = None;
            rest_values(state);
            select_grenade(state);
        }
        Err(std::sync::mpsc::TryRecvError::Empty) => ctx.request_repaint_after(std::time::Duration::from_millis(50)),
        // The build failed (a panic in it, reported where it happened):
        // tried again once the page changes.
        Err(std::sync::mpsc::TryRecvError::Disconnected) => {
            state.pending = None;
            state.failed = Some(revision);
        }
    }
}

/// The page, or while its first build reads, a note saying so.
fn draw_built_page(ui: &mut Ui, state: &mut HudPreviewState) {
    if state.built.is_none() && state.pending.is_none() {
        ui.label(RichText::new("The HUD Preview couldn't read this HUD.").color(crate::app::ui_kit::panel_error_text()));
        return;
    }
    if state.built.is_none() {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label("Reading the HUD…");
        });
        return;
    }
    draw_page(ui, state);
}

/// Whether an object page (`tag`, at `tag_path`) references any HUD:
/// read once for each revision of the page. A biped's (`holds_weapons`)
/// shows the weapons it holds too.
pub(in crate::app) fn has_object_huds(
    state: &mut HudPreviewState,
    tag: &TagFile,
    tag_path: &str,
    holds_weapons: bool,
    source: &TagSource,
    revision: DrawRevision,
) -> bool {
    // Again when the page's tag is renamed.
    if holds_weapons && state.unit.as_deref() != Some(tag_path) {
        state.unit = Some(tag_path.to_owned());
    }
    if state.choices.as_ref().is_none_or(|(read, _)| *read != revision) {
        // The globals' player HUDs once a page; the page's own each edit.
        if state.player_huds.as_ref().is_none_or(|(page, _)| page != tag_path) {
            state.player_huds = Some((tag_path.to_owned(), player_huds(&TagReader::new(source), tag_path)));
        }
        let mut choices = state.player_huds.as_ref().map(|(_, huds)| huds.clone()).unwrap_or_default();
        let game = source.game().unwrap_or(GameId::Halo3);
        for own in own_huds(tag, game) {
            if !choices.iter().any(|choice| choice.path == own.path) {
                choices.push(own);
            }
        }
        state.choice = state.choice.min(choices.len().saturating_sub(1));
        state.choices = Some((revision, choices));
    }
    state.choices.as_ref().is_some_and(|(_, choices)| !choices.is_empty())
}

/// An object page's HUD Preview tab: the HUD picked among those it
/// references (`has_object_huds` read them), in its skin.
pub(in crate::app) fn draw_object_hud_preview(
    ui: &mut Ui,
    tag: &TagFile,
    source: Option<&TagSource>,
    revision: DrawRevision,
    state: &mut HudPreviewState,
) {
    let Some(source) = source else {
        ui.label("The HUD Preview needs the tag's kit.");
        return;
    };
    let Some(choice) = state.choices.as_ref().and_then(|(_, choices)| choices.get(state.choice)) else {
        ui.label("This tag names no HUD.");
        return;
    };
    let skin = state.skin.unwrap_or(choice.skin);
    let mode = HudKind::of(source.game()).read_as(state.mode);
    let path = choice.path.clone();
    take_finished(ui.ctx(), state);
    if state.pending.is_none()
        && state.failed != Some(revision)
        && state.built.as_ref().is_none_or(|built| {
            built.revision != revision
                || built.hud_path.as_deref() != Some(path.as_str())
                || built.skin != skin
                || built.read_as != mode
                || built.weapons != state.weapons
                || !same_live(&built.live, &state.live)
        })
    {
        let job = BuildJob {
            tag: tag.clone(),
            page: None,
            hud_path: Some(path),
            weapons: state.weapons.clone(),
            source: source.clone(),
            live: state.live.clone(),
            shown: Shown { revision, skin, mode },
        };
        start_build(ui.ctx(), state, job);
    }
    list_weapons(ui.ctx(), state, source);
    draw_built_page(ui, state);
}

/// Where a build reads its tags: the kit, and the held HUD definitions
/// with unsaved edits, in place of their files.
#[derive(Clone, Copy)]
struct Reads<'a> {
    source: &'a TagSource,
    live: &'a [(String, ContentStamp, Arc<TagFile>)],
}

/// Whether the preview read the live HUD definitions there are now.
fn same_live(read: &[(String, ContentStamp)], live: &[(String, ContentStamp, Arc<TagFile>)]) -> bool {
    read.len() == live.len() && read.iter().zip(live).all(|(read, live)| read.0 == live.0 && read.1 == live.1)
}

/// Starts listing a biped's weapons once their picker asked, and takes the
/// list when the worker sends it.
fn list_weapons(ctx: &egui::Context, state: &mut HudPreviewState, source: &TagSource) {
    match &state.weapon_list {
        WeaponList::Wanted => {
            let Some(unit) = state.unit.clone() else {
                return;
            };
            let (sender, receiver) = mpsc::channel();
            let (source, ctx) = (source.clone(), ctx.clone());
            // A panic drops the sender, and the card lists nothing.
            crate::app::shell::worker::spawn_background("listing a biped's weapons", move || {
                let reader = TagReader::new(&source);
                let (path, extension) = unit.rsplit_once('.').unwrap_or((unit.as_str(), "biped"));
                let listed = reader
                    .load(path, extension, *b"bipd")
                    .map(|biped| crate::app::model_preview::weapons::list_unit_weapons(&reader, &biped))
                    .unwrap_or_default();
                let _ = sender.send(
                    listed
                        .into_iter()
                        .map(|weapon| {
                            let dual = weapon.dual || weapon.only_dual;
                            ListedWeapon { option: weapon.option, dual }
                        })
                        .collect(),
                );
                ctx.request_repaint();
            });
            state.weapon_list = WeaponList::Listing(receiver);
        }
        WeaponList::Listing(receiver) => match receiver.try_recv() {
            Ok(listed) => state.weapon_list = WeaponList::Listed(listed),
            Err(mpsc::TryRecvError::Disconnected) => state.weapon_list = WeaponList::Listed(Vec::new()),
            Err(mpsc::TryRecvError::Empty) => {}
        },
        WeaponList::Unlisted | WeaponList::Listed(_) => {}
    }
}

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
    if state.unit.is_none() && grenades.is_empty() {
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
        if state.unit.is_some() {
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

/// The Weapons card's Primary and Backpack rows.
fn draw_weapon_rows(ui: &mut Ui, rows: &mut CardRows, label_width: f32, state: &mut HudPreviewState) {
    let listed: Option<&[ListedWeapon]> = match &state.weapon_list {
        WeaponList::Listed(weapons) => Some(weapons),
        _ => None,
    };
    let mut wanted = false;
    let mut picked = false;
    let dual_wield = state.built.as_ref().is_some_and(|built| built.dual_wield);
    for (slot, (label, layer)) in WEAPON_SLOTS.into_iter().enumerate() {
        if layer == Layer::Secondary && !dual_wield {
            continue;
        }
        // Only a weapon that can be dual wielded goes in the left hand.
        let offered: Option<Vec<&WeaponOption>> = listed.map(|weapons| {
            weapons
                .iter()
                .filter(|weapon| layer != Layer::Secondary || weapon.dual)
                .map(|weapon| &weapon.option)
                .collect()
        });
        let pick = weapon_dropdown(
            ui,
            rows,
            label,
            label_width,
            ("hud_preview_weapon", label),
            offered.as_deref(),
            state.weapons[slot].as_deref(),
        );
        wanted |= pick.opened;
        if let Some(choice) = pick.chosen {
            state.weapons[slot] = choice.into_path();
            picked = true;
        }
    }
    if picked {
        wield(state);
    }
    if wanted && matches!(state.weapon_list, WeaponList::Unlisted) {
        state.weapon_list = WeaponList::Wanted;
    }
}

/// The screen's card and the sidebar, for what `state` has built.
fn draw_page(ui: &mut Ui, state: &mut HudPreviewState) {
    let size = Vec2::new(ui.available_width().max(1.0), ui.available_height().max(240.0));
    let (whole, _) = ui.allocate_exact_size(size, Sense::hover());
    // A pixel short of the page's bottom, so the cards' bottom borders,
    // drawn on their edges, aren't cut in half there: level with the
    // sidebar's, drawn inside its own.
    let whole = Rect::from_min_max(whole.min, whole.max - Vec2::new(0.0, 1.0));
    // The Widgets pane left of the preview, as layers sit beside a canvas.
    let left = split_left_sidebar(whole, state.widgets_width, WIDGETS_LIMITS);
    draw_sidebar_resize_handle(ui, &left, whole.width(), &mut state.widgets_width, WIDGETS_LIMITS, "hud_preview_widgets_resize");
    in_rect(ui, left.sidebar, "hud_preview_widgets_pane", |ui| draw_widgets_pane(ui, state));
    let page = left.main;
    let split = split_tabbed_sidebar(page, state.sidebar_width, SIDEBAR_LIMITS, state.sidebar_folded);
    if !state.sidebar_folded {
        draw_sidebar_resize_handle(ui, &split, page.width(), &mut state.sidebar_width, SIDEBAR_LIMITS, "hud_preview_resize");
    }
    let tabs: Vec<RailTab<SidebarTab>> = sidebar_tabs(state).map(SidebarTab::rail).collect();
    // Its border is drawn inside its frame: down to the page's bottom, level
    // with the cards' borders drawn on their edges.
    let sidebar = Rect::from_min_max(split.sidebar.min, split.sidebar.max + Vec2::new(0.0, 1.0));
    let content = draw_tab_rail(ui, sidebar, "hud_preview_rail", &tabs, &mut state.sidebar_tab, &mut state.sidebar_folded);
    in_rect(ui, split.main, "hud_preview_screen_card", |ui| {
        draw_model_preview_section_with_header_wrap(ui, SectionKind::Bitmap, "HUD Preview", None, None, |ui, part| {
            match part {
                ModelPreviewSectionPart::Header => draw_header(ui, state),
                ModelPreviewSectionPart::Body => draw_body(ui, state),
            }
        });
    });
    let Some(content) = content else {
        state.details_slot = None;
        return;
    };
    // Padded inside the sidebar's border, as the Model Preview's is; the
    // scroll area reaches the border at the right, its floating bar riding
    // in that padding.
    let content = Rect::from_min_max(content.min + Vec2::splat(SIDEBAR_PADDING), content.max - Vec2::new(0.0, SIDEBAR_PADDING));
    in_rect(ui, content, "hud_preview_sidebar", |ui| {
        let gutter = SIDEBAR_PADDING;
        crate::app::ScrollArea::vertical()
            .id_salt("hud_preview_sidebar_body")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                egui::Frame::NONE
                    .inner_margin(egui::Margin { right: gutter as i8, ..Default::default() })
                    .show(ui, |ui| {
                        ui.add_space(-(8.0 - ui.spacing().item_spacing.y).max(0.0));
                        draw_sidebar(ui, state);
                    });
            });
    });
}

fn draw_header(ui: &mut Ui, state: &mut HudPreviewState) {
    let mut editing = state.editing;
    egui::ComboBox::from_id_salt("hud_preview_edit")
        .selected_text(if editing { "Edit" } else { "View" })
        .width(64.0)
        .show_ui(ui, |ui| {
            ui.selectable_value(&mut editing, false, "View");
            ui.selectable_value(&mut editing, true, "Edit");
        })
        .response
        .on_hover_text("View looks at the HUD. Edit drags widgets, widget groups and origins to move them in their HUD definitions.");
    if editing != state.editing {
        cancel_drag(state);
        state.editing = editing;
        state.notice = None;
    }
    // An object page with more than one HUD (a vehicle's seats, a weapon's
    // alt state) picks one; a new pick follows its own skin.
    if let Some((_, choices)) = &state.choices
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
    egui::ComboBox::from_id_salt("hud_preview_mode")
        .selected_text(mode_label(state.mode))
        .show_ui(ui, |ui| {
            for (mode, label) in MODES {
                ui.selectable_value(&mut state.mode, mode, label);
            }
        });
    let skins = state.built.as_ref().map_or(0, |built| built.globals.skins).min(SKIN_NAMES.len());
    if skins > 1 {
        let shown = state.built.as_ref().map_or(0, |built| built.skin);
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

/// The screen above the footer.
fn draw_body(ui: &mut Ui, state: &mut HudPreviewState) {
    let available = ui.available_size();
    let (canvas, _) = ui.allocate_exact_size(
        Vec2::new(available.x.max(1.0), (available.y - FOOTER_HEIGHT).max(1.0)),
        Sense::hover(),
    );
    let fit = fitted(canvas.shrink(8.0), state.mode.aspect());
    state.last_fit = Some(fit);
    state.pixels_per_point = ui.ctx().pixels_per_point();
    // Zoomed in, scroll bars take the right and bottom edges.
    let view = if state.zoom > 1.0 { Rect::from_min_max(canvas.min, canvas.max - Vec2::splat(SCROLL_BAR)) } else { canvas };
    let hovered = draw_screen(ui, view, fit, state);
    if state.zoom > 1.0 {
        draw_scroll_bars(ui, canvas, view, fit, state);
    }
    draw_footer(ui, state, hovered);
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

/// Each text widget's string for `values`, written in its font: composed
/// the first time a string shows, then kept.
fn write_texts(built: &mut Built, values: &Values) -> HashMap<(usize, usize), WidgetImage> {
    let no_render = Render::default();
    let mut texts = HashMap::new();
    for (collection_index, collection) in built.hud.collections.iter().enumerate() {
        for (widget_index, widget) in collection.widgets.iter().enumerate() {
            let WidgetKind::Text { font, input, format } = &widget.kind else {
                continue;
            };
            // Halo 2's: `hud_input1` or `2`, its input's game value.
            if let Some(slot) = input.strip_prefix("hud_input").and_then(|slot| slot.parse::<usize>().ok()) {
                let value = values.of(&widget.base).get(slot.wrapping_sub(1)).copied().unwrap_or(0.0);
                let string = if format.number { format!("{}", value.round() as i64) } else { String::new() };
                let text = &built.text;
                if let Some(image) = built.written.entry((*font, string)).or_insert_with_key(|(font, string)| text.image(*font, string)) {
                    texts.insert((collection_index, widget_index), image.clone());
                }
                continue;
            }
            // Halo CE's: the game value it names, a count of rounds or
            // grenades, padded to its digits where it shows leading zeros.
            if widget.base.ce.is_some() {
                let value = values.get(input);
                let string = if is_count(input) {
                    format!("{:0width$}", value.max(0.0).round() as i64, width = format.digits)
                } else {
                    built.text.string(input, *format, value)
                };
                let text = &built.text;
                if let Some(image) = built.written.entry((*font, string)).or_insert_with_key(|(font, string)| text.image(*font, string)) {
                    texts.insert((collection_index, widget_index), image.clone());
                }
                continue;
            }
            let render = widget.base.render.as_ref().unwrap_or(&no_render);
            // `chud_out_a` to `_f`: which scalar output a number shows.
            let output = input.strip_prefix("chud_out_").and_then(|letter| letter.bytes().next()).map_or(0, |letter| {
                usize::from(letter.to_ascii_lowercase().saturating_sub(b'a')).min(5)
            });
            let value = scalars(render, values.of(&widget.base))[output];
            // A count is written as the number it is, not as a share.
            let counted = render.scalar_outputs[output]
                .strip_prefix("external input ")
                .and_then(|letter| widget.base.external_inputs.get(usize::from(letter.bytes().next()? == b'B')))
                .is_some_and(|name| is_count(name));
            let string = if counted && format.number {
                format!("{}", value.round() as i64)
            } else {
                built.text.string(input, *format, value)
            };
            let text = &built.text;
            let image = built
                .written
                .entry((*font, string))
                .or_insert_with_key(|(font, string)| text.image(*font, string));
            if let Some(image) = image {
                texts.insert((collection_index, widget_index), image.clone());
            }
        }
    }
    texts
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

/// Where a point of the virtual screen lands in the `screen` (width, height)
/// picture, as the engine's scene projects it: through the host's array API.
fn page_project(scene: &HudScene, point: impl Into<RealPoint2d>, screen: [f32; 2], flat: bool) -> [f32; 2] {
    scene.project(point.into(), RealVector2d::from(screen), flat).to_array()
}

/// The point of the virtual screen that lands at `point` of the picture.
fn page_unproject(scene: &HudScene, point: impl Into<RealPoint2d>, screen: [f32; 2], flat: bool) -> [f32; 2] {
    scene.unproject(point.into(), RealVector2d::from(screen), flat).to_array()
}

/// The point the curvature takes to `target` of the safe area.
fn page_unbend(scene: &HudScene, target: [f32; 2]) -> [f32; 2] {
    scene.unbend(target.into()).to_array()
}

/// `rect` in pixels, rounded as egui rounds its viewports.
fn pixels(rect: egui::Rect, per_point: f32) -> [f32; 4] {
    let left = (rect.min.x * per_point).round();
    let top = (rect.min.y * per_point).round();
    let right = (rect.max.x * per_point).round();
    let bottom = (rect.max.y * per_point).round();
    [left, top, right - left, bottom - top]
}

/// One HUD view's paint, drawn by the host's shared [`ViewportResources`]
/// into egui's own render pass (as the 3D object view's callback does for its
/// targets): `prepare` writes the frame, `paint` replays it.
struct HudCallback {
    /// The view, so its buffers are its own.
    view: u64,
    scene: Arc<HudScene>,
    /// The window's surface format, for the HUD's pipelines.
    format: wgpu::TextureFormat,
    /// The whole screen, in points: past the window's edges when zoomed in.
    whole: egui::Rect,
    /// The part of it in view, in points.
    clip: egui::Rect,
    /// egui's frame, for letting go of views no longer drawn.
    frame: u64,
}

impl CallbackTrait for HudCallback {
    fn prepare(
        &self,
        _device: &wgpu::Device,
        _queue: &wgpu::Queue,
        screen: &ScreenDescriptor,
        _encoder: &mut wgpu::CommandEncoder,
        resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        if let Some(resources) = resources.get_mut::<ViewportResources>() {
            let per_point = screen.pixels_per_point;
            let scene: &HudScene = &self.scene;
            let frame = HudFrame {
                view: self.view,
                scene,
                whole: pixels(self.whole, per_point),
                clip: pixels(self.clip.intersect(self.whole), per_point),
                target: screen.size_in_pixels,
                format: self.format,
                frame: self.frame,
                owner: None,
            };
            let _ = resources.prepare_hud(&frame);
        }
        Vec::new()
    }

    fn paint(&self, _info: PaintCallbackInfo, render_pass: &mut wgpu::RenderPass<'static>, resources: &CallbackResources) {
        if let Some(resources) = resources.get::<ViewportResources>() {
            resources.paint_hud(self.view, render_pass);
        }
    }
}

/// The paint callback for `scene` over `whole`, drawn where `clip` shows,
/// through the host's shared viewport resources.
fn hud_paint_callback(ctx: &egui::Context, view: egui::Id, scene: Arc<HudScene>, whole: egui::Rect, clip: egui::Rect) -> Option<egui::PaintCallback> {
    let host = crate::app::model_preview::next::host::state::host(ctx)?;
    let callback = HudCallback { view: view.value(), scene, format: host.target_format, whole, clip, frame: ctx.cumulative_frame_nr() };
    Some(egui_wgpu::Callback::new_paint_callback(whole, callback))
}

/// Draws the screen in `view`, fitted to `fit` and zoomed as `state` has
/// it; returns the widget under the pointer.
fn draw_screen(ui: &mut Ui, view: Rect, fit: Rect, state: &mut HudPreviewState) -> Option<(usize, usize)> {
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
    let boot_length = state.built.as_ref()?.boot_length;
    let theme = crate::app::model_preview::common::grid::preview_background(ui.visuals());
    // The boot-up plays once, then the HUD stands booted.
    let now = ui.input(|input| input.time);
    if std::mem::take(&mut state.boot_wanted) && state.animate {
        state.boot_from = Some(now);
        state.clock_wanted = true;
    }
    if std::mem::take(&mut state.clock_wanted) && state.animate {
        state.clock_from = Some(now);
    }
    let clock = state.clock_from.map_or(f32::INFINITY, |from| ((now - from) * 1000.0) as f32);
    let boot = state.boot_from.map(|from| ((now - from) * 1000.0) as f32).filter(|at| *at < boot_length);
    #[cfg(test)]
    let boot = state.boot_held.or(boot);
    if boot.is_some() {
        ui.ctx().request_repaint();
    } else {
        state.boot_from = None;
    }
    let background = state.background.color(theme);
    // At rest with nothing changed, the last scene is this one.
    let still = boot.is_none() && clock.is_infinite() && state.drag.is_none();
    let kept = state.last_scene.clone().filter(|_| still && state.scene_for.as_ref().is_some_and(|of| of.is(state, background)));
    let scene = if let Some(scene) = kept {
        scene
    } else {
        let texts = write_texts(state.built.as_mut()?, &state.values);
        let built = state.built.as_ref()?;
        let sources = HudSources {
            hud: &built.hud,
            globals: &built.globals,
            art: &built.art,
            texts: &texts,
        };
        let states = state.shown_states();
        let settings = SceneSettings {
            mode: state.mode,
            hidden: &state.hidden,
            states: &states,
            values: &state.values,
            motion: Motion { animate: state.animate, boot, clock },
            look: state.look,
            curved: state.curved,
            lowered_crosshair: state.lowered_crosshair,
            background,
            crisp_pixels: state.crisp_pixels,
        };
        let scene = Arc::new(build_scene(&sources, &settings));
        state.last_scene = Some(Arc::clone(&scene));
        state.scene_for = (still && !scene.moving).then(|| SceneFor::of(state, background));
        scene
    };
    let built = state.built.as_ref()?;
    // Loops keep drawing; once every `time` animation on screen has
    // finished, the clock settles.
    if scene.moving {
        ui.ctx().request_repaint();
    } else {
        state.clock_from = None;
    }
    // The HUD itself fills only the screen; the marks over it reach the
    // preview's edges.
    let painter = ui.painter_at(view);
    let clip = view.intersect(rect);
    let [red, green, blue] = scene.background;
    let channel = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    // fixed: the scene's own background, chosen in the View menu
    painter.rect_filled(clip, 0.0, egui::Color32::from_rgb(channel(red), channel(green), channel(blue)));
    if let Some(callback) = hud_paint_callback(ui.ctx(), ui.scope_id(), Arc::clone(&scene), rect, clip) {
        painter.with_clip_rect(rect).add(callback);
    }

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
        let [left, top, width, height] = safe_area([rect.width(), rect.height()], &scene.curvature);
        let area = Rect::from_min_size(rect.min + Vec2::new(left, top), Vec2::new(width, height));
        draw_guide(&painter, &scene, rect, area, state.curved, hud_area_guide());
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
            let [x, y] = page_project(&scene, quad.origin, [rect.width(), rect.height()], quad.flat);
            let at = rect.min + Vec2::new(x, y);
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
            let [x, y] = page_project(&scene, point, [rect.width(), rect.height()], flat);
            origin_mark(rect.min + Vec2::new(x, y));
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
        let screen = [rect.width(), rect.height()];
        let page = |point: [f32; 2]| {
            let [x, y] = page_project(&scene, point, screen, drag.flat);
            rect.min + Vec2::new(x, y)
        };
        let mut anchors: Vec<(&str, Pos2)> = Vec::new();
        if drag.kind != DragKind::Origin {
            let snaps = state.built.as_ref().map_or(&SNAP_ANCHORS[..0], |built| snap_anchors(built.game));
            anchors.extend(snaps.iter().map(|name| (*name, page(anchor_point(name, &scene.curvature)))));
            if let Some(group) = drag.group {
                anchors.push(("parent", page(group.place([0.0, 0.0]))));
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
        let screen = [rect.width(), rect.height()];
        let page = |point: [f32; 2]| {
            let [x, y] = page_project(&scene, point, screen, flat);
            rect.min + Vec2::new(x, y)
        };
        let length = page(from).distance(page(to));
        // Dashes of about 4 points, 4 apart, each bent as the screen is.
        let steps = ((length / 4.0).ceil() as usize).max(1);
        let along = |step: usize| {
            let share = step as f32 / steps as f32;
            page([from[0] + (to[0] - from[0]) * share, from[1] + (to[1] - from[1]) * share])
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
        let screen = [rect.width(), rect.height()];
        let page = |point: [f32; 2]| {
            let [x, y] = page_project(&scene, point, screen, drag.flat);
            rect.min + Vec2::new(x, y)
        };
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
            let reach = 8.0 * scene.curvature.virtual_size[0] / rect.width().max(1.0);
            let (from, to) = (guide.span[0] - reach, guide.span[1] + reach);
            let point = |along: f32| if guide.axis == 0 { [guide.at, along] } else { [along, guide.at] };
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
            let [x, y] = placement.offset.to_array();
            let mut text = match drag.kind {
                DragKind::Origin => {
                    let [u, v] = placement.origin.to_array();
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
fn offset_line(state: &HudPreviewState, built: &Built, scene: &HudScene) -> Option<([f32; 2], [f32; 2], bool)> {
    let curvature = &scene.curvature;
    let origin_of = |collection: usize, widget: usize| {
        scene.quads.iter().find(|quad| (quad.collection, quad.widget) == (collection, widget)).map(|quad| (quad.origin.to_array(), quad.flat))
    };
    let group_at = |collection: usize| {
        let group = built.hud.collections.get(collection)?;
        Some((group_point(group, state.mode, curvature)?, group.base.flat || !state.curved))
    };
    if let Some(drag) = &state.drag {
        let from = match drag.snap {
            Some("parent") => drag.group?.place([0.0, 0.0]),
            Some(name) => Hang::anchor(name, curvature).place([0.0, 0.0]),
            None => drag.hang.place([0.0, 0.0]),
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
            Some((hang.place([0.0, 0.0]), to, flat))
        }
        (None, Some(collection)) => {
            let group = built.hud.collections.get(collection)?;
            let placement = placement_for(&group.base.placements, state.mode)?;
            let (to, flat) = group_at(collection)?;
            Some((Hang::anchor(&placement.anchor, curvature).place([0.0, 0.0]), to, flat))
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
        quads.flat_map(|quad| quad.transform.corners().map(RealPoint2d::to_array)).fold(None, |all: Option<[[f32; 2]; 2]>, [x, y]| {
            Some(match all {
                Some([[left, top], [right, bottom]]) => [[left.min(x), top.min(y)], [right.max(x), bottom.max(y)]],
                None => [[x, y], [x, y]],
            })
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
    let screen = [rect.width(), rect.height()];
    scene.quads.iter().filter(|quad| (quad.collection, quad.widget) == selected).any(|quad| {
        let [x, y] = page_project(scene, quad.origin, screen, quad.flat);
        (rect.min + Vec2::new(x, y)).distance(pointer) < ORIGIN_GRAB
    })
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

/// The point of a sprite (0 to 1 across) that `page` takes to `target`,
/// found by Newton's method from `from`.
fn sprite_point_at(page: &dyn Fn([f32; 2]) -> [f32; 2], target: [f32; 2], from: [f32; 2]) -> [f32; 2] {
    const STEP: f32 = 1e-3;
    let mut point = from;
    for _ in 0..8 {
        let at = page(point);
        let miss = [at[0] - target[0], at[1] - target[1]];
        if miss[0].abs().max(miss[1].abs()) < 0.01 {
            break;
        }
        let along_u = page([point[0] + STEP, point[1]]);
        let along_v = page([point[0], point[1] + STEP]);
        let [a, c] = [(along_u[0] - at[0]) / STEP, (along_u[1] - at[1]) / STEP];
        let [b, d] = [(along_v[0] - at[0]) / STEP, (along_v[1] - at[1]) / STEP];
        let determinant = a * d - b * c;
        if determinant.abs() < 1e-9 {
            break;
        }
        point[0] -= (d * miss[0] - b * miss[1]) / determinant;
        point[1] -= (a * miss[1] - c * miss[0]) / determinant;
    }
    point
}

/// Puts a drag's placement back as it found it, and ends it.
fn cancel_drag(state: &mut HudPreviewState) {
    if let Some(drag) = state.drag.take()
        && let Some(built) = state.built.as_mut()
        && let Some(placement) = placement_mut(built, drag.collection, drag.widget, drag.start.index)
    {
        *placement = drag.start;
    }
}

/// What pressing at `pointer` in Edit mode grabs: the picked widget's
/// origin mark, the picked group (by any of its widgets, or its mark), or
/// the widget under it, which it picks.
fn start_drag(state: &mut HudPreviewState, scene: &HudScene, rect: Rect, pointer: Pos2) -> Option<Drag> {
    let screen = [rect.width(), rect.height()];
    let local = [pointer.x - rect.min.x, pointer.y - rect.min.y];
    let curvature = &scene.curvature;
    let mode = state.mode;
    let hovered = (0..scene.quads.len()).rev().find(|index| under(scene, rect, *index, pointer));
    let origin = origin_under(state, scene, rect, pointer);
    let built = state.built.as_ref()?;
    let on_group_mark = state.group_picked.is_some_and(|group| {
        built.hud.collections.get(group).and_then(|collection| group_point(collection, mode, curvature)).is_some_and(|point| {
            let flat = built.hud.collections[group].base.flat || !state.curved;
            let [x, y] = page_project(scene, point, screen, flat);
            (rect.min + Vec2::new(x, y)).distance(pointer) < ORIGIN_GRAB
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
                        from: page_unproject(scene, local, screen, quad.flat),
                        point: quad.origin.to_array(),
                        hang,
                        group: group_placement.map(|_| group_hang),
                        sprite: (kind == DragKind::Origin).then_some((quad.transform, quad.share.to_array())),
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
                    from: page_unproject(scene, local, screen, flat),
                    point: hang.place(placement.offset.to_array()),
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
    const KEYS: [(egui::Key, [f32; 2]); 4] = [
        (egui::Key::ArrowLeft, [-1.0, 0.0]),
        (egui::Key::ArrowRight, [1.0, 0.0]),
        (egui::Key::ArrowUp, [0.0, -1.0]),
        (egui::Key::ArrowDown, [0.0, 1.0]),
    ];
    let mut by = [0.0, 0.0];
    ui.input_mut(|input| {
        for (key, step) in KEYS {
            // Shift first: a plain arrow matches a shifted one too.
            for shift in [true, false] {
                let modifiers = if shift { egui::Modifiers::SHIFT } else { egui::Modifiers::NONE };
                while input.consume_key(modifiers, key) {
                    let size = if shift { 10.0 } else { 1.0 };
                    by = [by[0] + step[0] * size, by[1] + step[1] * size];
                }
            }
        }
    });
    if by != [0.0, 0.0] {
        nudge_picked(state, by);
    }
}

/// Moves the picked widget, or group, by `by` virtual pixels, and has the
/// move written.
fn nudge_picked(state: &mut HudPreviewState, by: [f32; 2]) {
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
    placement.offset = [placement.offset[0] + by[0], placement.offset[1] + by[1]].into();
    state.scene_for = None;
    let offset = placement.offset.to_array();
    let write = placement.write.clone();
    if let Some(target) = target_of(built, collection, widget) {
        state.notice = None;
        state.edits.push(HudPlacementEdit { target, index: index.0, anchor: None, offset, origin: None, name, write });
    }
}

/// Edit mode's drags, against the last scene drawn: a press grabs, moving
/// moves the placement the preview holds (and finds an anchor it could
/// join), and letting go writes it. Escape puts it back.
fn edit_step(ui: &Ui, response: &egui::Response, rect: Rect, state: &mut HudPreviewState) {
    let Some(scene) = state.last_scene.clone() else {
        return;
    };
    let screen = [rect.width(), rect.height()];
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
        let at = page_unproject(&scene, [pointer.x - rect.min.x, pointer.y - rect.min.y], screen, drag.flat);
        // Lined up with the screen's centre, the HUD area's edges or another
        // widget, within a few points at any zoom; Shift lines up only
        // along the axis it moves on.
        let catch = {
            let [_, _, area_width, _] = safe_area(screen, &scene.curvature);
            ALIGN_CATCH * scene.curvature.virtual_size[0] / area_width.max(1.0)
        };
        let keep = drag.lock.then(|| {
            let travel = pointer - press;
            usize::from(travel.x.abs() >= travel.y.abs())
        });
        let (at, guides) = drag.align(at, catch, keep);
        state.guides = guides;
        drag.snap = None;
        // Halo 2's and CE's anchors are fields of their own, left as they are.
        if drag.kind != DragKind::Origin && !drag.free && !drag.lock && drag.start.write.is_none() {
            let page = |point: [f32; 2]| {
                let [x, y] = page_project(&scene, point, screen, drag.flat);
                Pos2::new(x, y)
            };
            let here = page([drag.point[0] + at[0] - drag.from[0], drag.point[1] + at[1] - drag.from[1]]);
            let current = drag.start.anchor.as_str();
            let mut nearest: Option<(&'static str, f32)> = None;
            let mut consider = |name: &'static str, point: [f32; 2]| {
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
                consider("parent", group.place([0.0, 0.0]));
            }
            drag.snap = nearest.map(|(name, _)| name);
        }
        // An origin drag follows the sprite as drawn: the point of it under
        // where the pointer has taken the mark.
        let on_sprite = drag.sprite.filter(|_| drag.kind == DragKind::Origin).map(|(sprite, share)| {
            let page = |[u, v]: [f32; 2]| {
                let [x, y] = page_project(&scene, sprite.apply([u, v].into()), screen, drag.flat);
                [x, y]
            };
            let pivot = std::array::from_fn(|axis| 0.5 + drag.start.origin[axis] * 0.5 * share[axis]);
            let mark = page(pivot);
            let mark_at = |axis: usize| mark[axis] + if axis == 0 { pointer.x - press.x } else { pointer.y - press.y };
            let target = [mark_at(0), mark_at(1)];
            sprite_point_at(&page, target, pivot)
        });
        let placement = drag.placement(at, on_sprite, &scene.curvature);
        if let Some(held) = placement_mut(built, drag.collection, drag.widget, drag.start.index) {
            *held = placement;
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
        state.edits.push(HudPlacementEdit {
            name: name.clone(),
            target,
            index: now.index,
            anchor: (now.anchor != drag.start.anchor).then(|| now.anchor.clone()),
            offset: now.offset.to_array(),
            origin: (drag.kind == DragKind::Origin).then_some(now.origin.to_array()),
            write: now.write,
        });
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
    let [left, top, width, height] = safe_area([rect.width(), rect.height()], &scene.curvature);
    let (half_width, half_height) = (width * 0.5, height * 0.5);
    let corners = [bounds.left_top(), bounds.right_top(), bounds.right_bottom(), bounds.left_bottom()];
    let mut points = Vec::with_capacity(4 * STEPS + 1);
    for side in 0..4 {
        let (from, to) = (corners[side], corners[(side + 1) % 4]);
        for step in 0..STEPS {
            let at = from.lerp(to, step as f32 / STEPS as f32) - rect.min;
            // The screen point as a share of the safe area, -1 to 1, back
            // to where the unbent layout puts it.
            let [x, y] = page_unbend(scene, [(at.x - left) / half_width - 1.0, (at.y - top) / half_height - 1.0]);
            points.push(rect.min + Vec2::new(left + half_width * (1.0 + x), top + half_height * (1.0 + y)));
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
    let screen = [rect.width(), rect.height()];
    let virtual_size = scene.curvature.virtual_size;
    let middle = virtual_size.to_array().map(|side| side * 0.5);
    // How far past its edges the virtual screen reaches the picture's: the
    // margin round the safe area, in virtual pixels, with room for the
    // bend.
    let [left, top, area_width, area_height] = safe_area(screen, &scene.curvature);
    let margin = [left / area_width * virtual_size[0], top / area_height * virtual_size[1]].map(|side| side * 1.25 + spacing);
    let inside_stroke = Stroke::new(1.0, grid_line().gamma_multiply(0.3));
    let outside_stroke = Stroke::new(1.0, grid_line().gamma_multiply(0.14));
    let middle_stroke = Stroke::new(1.0, grid_line());
    let on_page = |point: [f32; 2]| {
        let [x, y] = page_project(scene, point, screen, !curved);
        rect.min + Vec2::new(x, y)
    };
    // Draws the line at `at` across `axis`, from `from` to `to` along it.
    let line = |axis: usize, at: f32, from: f32, to: f32, stroke: Stroke| {
        if to <= from {
            return;
        }
        let steps = ((to - from) / STEP).ceil().max(1.0) as usize;
        let points = (0..=steps)
            .map(|index| {
                let run = from + (to - from) * index as f32 / steps as f32;
                on_page(if axis == 0 { [at, run] } else { [run, at] })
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
    for (axis, at) in [(0, 0.0), (0, virtual_size[0]), (1, 0.0), (1, virtual_size[1])] {
        line(axis, at, 0.0, virtual_size[1 - axis], middle_stroke);
    }
}

/// Quad `index`'s corners on the page.
fn outline(scene: &HudScene, rect: Rect, index: usize) -> [Pos2; 4] {
    let quad = &scene.quads[index];
    let screen = [rect.width(), rect.height()];
    quad.transform.corners().map(|corner| {
        let [x, y] = page_project(scene, corner, screen, quad.flat);
        rect.min + Vec2::new(x, y)
    })
}

/// The screen mode and its virtual screen, and the widget hovered or
/// picked; the zoom at the right.
fn draw_footer(ui: &mut Ui, state: &mut HudPreviewState, hovered: Option<(usize, usize)>) {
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
        state.help_requested = true;
    }
    let text_left = about.rect.right() + 8.0;
    let Some(built) = &state.built else {
        return;
    };
    let [width, height] = built.globals.curvature(state.mode).virtual_size.to_array();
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
        _ => input,
    }
}

/// Whether the page has a Weapons section: an object's, or a HUD with
/// grenades to pick.
fn has_weapons(state: &HudPreviewState) -> bool {
    state.unit.is_some() || state.built.as_ref().is_some_and(|built| !built.grenades.is_empty())
}

/// The sidebar's tabs: those this page has.
fn sidebar_tabs(state: &HudPreviewState) -> impl Iterator<Item = SidebarTab> {
    let weapons = has_weapons(state);
    [SidebarTab::Details, SidebarTab::Weapons, SidebarTab::Values, SidebarTab::GameState]
        .into_iter()
        .filter(move |tab| *tab != SidebarTab::Weapons || weapons)
}

fn draw_sidebar(ui: &mut Ui, state: &mut HudPreviewState) {
    // A tab this page lacks (Weapons on a bare HUD) shows Details.
    if !sidebar_tabs(state).any(|tab| tab == state.sidebar_tab) {
        state.sidebar_tab = SidebarTab::Details;
    }
    let tab = state.sidebar_tab;
    if tab != SidebarTab::Details {
        state.details_slot = None;
    }
    match tab {
        SidebarTab::Details => draw_details_card(ui, state),
        SidebarTab::Weapons => draw_weapons_card(ui, state),
        SidebarTab::Values => draw_values_card(ui, state),
        SidebarTab::GameState => draw_game_state_card(ui, state),
    }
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
                egui::Slider::new(&mut value, 0.0..=super::layout::most_of(input)).step_by(1.0).fixed_decimals(0)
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

/// The Widgets pane, left of the preview: every HUD shown, its widget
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
    let layers_of = (built.hud_path.clone(), built.weapons.clone());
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
                None => built.hud_path.as_deref(),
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
