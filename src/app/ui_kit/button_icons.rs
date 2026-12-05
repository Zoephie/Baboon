//! Button icons and the buttons, menus and dropdown triggers drawn with
//! them: each icon recoloured for the theme and rasterised for the display.

use super::*;

/// Paint the shared browser/picker disclosure chevron.
pub(in crate::app) fn paint_disclosure_chevron(
    ui: &Ui,
    center: egui::Pos2,
    openness: f32,
) {
    let half = 3.5;
    let stroke = Stroke::new(1.5_f32, ui.visuals().text_color());
    let points = if openness > 0.5 {
        [
            egui::pos2(center.x - half, center.y - half * 0.5),
            egui::pos2(center.x, center.y + half * 0.5),
            egui::pos2(center.x + half, center.y - half * 0.5),
        ]
    } else {
        [
            egui::pos2(center.x - half * 0.5, center.y - half),
            egui::pos2(center.x + half * 0.5, center.y),
            egui::pos2(center.x - half * 0.5, center.y + half),
        ]
    };
    ui.painter().add(egui::Shape::line(points.to_vec(), stroke));
}


#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(in crate::app) enum ButtonIcon {
    Add,
    AddWorkspace,
    About,
    AssetBrowser,
    Browse,
    Cache,
    /// The Model Preview's snapshot: the frame to the clipboard.
    Camera,
    ChangeAdded,
    ChangeModified,
    /// A tag Git saw move (a rename).
    ChangeMoved,
    ChangeRemoved,
    ChangeSame,
    ChannelAlpha,
    ChannelBlue,
    ChannelGreen,
    ChannelRed,
    ColorPicker,
    Confirm,
    Open,
    Edit,
    Import,
    Export,
    Clear,
    CloseTab,
    Closed,
    CopyPath,
    Copy,
    Cut,
    Paste,
    SelectAll,
    Undo,
    Redo,
    Reset,
    /// Reset, stacked: every one of a list put back (the Materials card's
    /// Reset All).
    ResetAll,
    Compare,
    Swap,
    Container,
    DefaultTag,
    Doc,
    UnicodeStringList,
    Localization,
    Down,
    Duplicate,
    Errors,
    Warning,
    Favourite,
    FavouriteFilled,
    FileExplorer,
    Filter,
    Find,
    Replace,
    Search,
    SearchBar,
    Function,
    Garbage,
    /// Drawn only by the browser's tests, which build a sidebar list button
    /// with it.
    #[cfg_attr(not(test), expect(dead_code, reason = "only the browser's tests draw it"))]
    Git,
    GitHub,
    Group,
    HaloMods,
    InsertRow,
    InsertRowBelow,
    Json,
    Loop,
    /// Sound off: the Volume button while muted.
    Mute,
    Shuffle,
    SkipBack,
    SkipForward,
    Volume,
    Markers,
    MarkersLookup,
    MaterialsLookup,
    Model,
    JumpTo,
    /// Jump To, pointing left: going back.
    JumpBack,
    JumpUp,
    JumpDown,
    Left,
    ListDropdownLeft,
    ListDropdownRight,
    Move,
    /// Port Tags: Move's box with a yellow arrow.
    Port,
    /// Poke Current Tag: writing a tag into the running game.
    Poke,
    /// Fix Tag Dependencies: a red bar slotted back between two others.
    FixDependencies,
    /// A tick in a green box: nothing to worry about.
    AllGood,
    Opened,
    Other,
    Pause,
    Pin,
    Play,
    Remove,
    Refresh,
    Recent,
    Home,
    RenderModel,
    Rename,
    Right,
    Save,
    /// Save, stacked: every one of a list saved (the Materials card's Save
    /// All).
    SaveAll,
    Settings,
    Sort,
    Stop,
    Tag,
    /// A shader template's mark beside a value it supplies or locks.
    Template,
    /// The model preview's modes.
    ToolInspect,
    ToolPose,
    /// Pose mode's gizmo tools.
    ToolMove,
    ToolRotate,
    ToolScale,
    NewTag,
    TableView,
    Bitmap,
    View,
    Shading,
    NavigationPane,
    FolderClosed,
    FolderOpen,
}

pub(in crate::app) fn button_icon_svg(icon: ButtonIcon) -> &'static str {
    match icon {
        ButtonIcon::Add | ButtonIcon::AddWorkspace => include_root_str!("assets/Button Icons/Add.svg"),
        ButtonIcon::About => include_root_str!("assets/Button Icons/About.svg"),
        ButtonIcon::AssetBrowser => include_root_str!("assets/Button Icons/Asset Browser.svg"),
        ButtonIcon::Browse => include_root_str!("assets/Button Icons/Browse.svg"),
        ButtonIcon::Cache => include_root_str!("assets/Button Icons/Cache.svg"),
        ButtonIcon::ChangeAdded => include_root_str!("assets/Button Icons/change-added.svg"),
        ButtonIcon::ChangeModified => {
            include_root_str!("assets/Button Icons/change-modified.svg")
        }
        ButtonIcon::ChangeMoved => include_root_str!("assets/Button Icons/change-move.svg"),
        ButtonIcon::ChangeRemoved => include_root_str!("assets/Button Icons/change-removed.svg"),
        ButtonIcon::ChangeSame => include_root_str!("assets/Button Icons/change-same.svg"),
        ButtonIcon::ChannelAlpha => include_root_str!("assets/Button Icons/channel-alpha.svg"),
        ButtonIcon::ChannelBlue => include_root_str!("assets/Button Icons/channel-blue.svg"),
        ButtonIcon::ChannelGreen => include_root_str!("assets/Button Icons/channel-green.svg"),
        ButtonIcon::ChannelRed => include_root_str!("assets/Button Icons/channel-red.svg"),
        ButtonIcon::ColorPicker => include_root_str!("assets/Button Icons/Color Picker.svg"),
        ButtonIcon::Confirm => include_root_str!("assets/Button Icons/Confirm.svg"),
        ButtonIcon::Open => include_root_str!("assets/Button Icons/Open.svg"),
        ButtonIcon::Edit => include_root_str!("assets/Button Icons/Edit.svg"),
        ButtonIcon::Import => include_root_str!("assets/Button Icons/Import.svg"),
        ButtonIcon::Export => include_root_str!("assets/Button Icons/Export.svg"),
        ButtonIcon::Clear | ButtonIcon::CloseTab => include_root_str!("assets/Button Icons/Clear.svg"),
        ButtonIcon::Closed => include_root_str!("assets/Button Icons/Closed.svg"),
        ButtonIcon::CopyPath => include_root_str!("assets/Button Icons/Copy Path.svg"),
        ButtonIcon::Copy => include_root_str!("assets/Button Icons/Copy.svg"),
        ButtonIcon::Cut => include_root_str!("assets/Button Icons/Cut.svg"),
        ButtonIcon::Paste => include_root_str!("assets/Button Icons/Paste.svg"),
        ButtonIcon::SelectAll => include_root_str!("assets/Button Icons/Select All.svg"),
        ButtonIcon::Undo => include_root_str!("assets/Button Icons/Undo.svg"),
        ButtonIcon::Reset => include_root_str!("assets/Button Icons/Reset.svg"),
        ButtonIcon::Camera => include_root_str!("assets/Button Icons/Camera.svg"),
        ButtonIcon::ResetAll => include_root_str!("assets/Button Icons/Reset All.svg"),
        ButtonIcon::Recent => include_root_str!("assets/Button Icons/Recent.svg"),
        ButtonIcon::Home => include_root_str!("assets/Button Icons/Home.svg"),
        ButtonIcon::Redo => include_root_str!("assets/Button Icons/Redo.svg"),
        ButtonIcon::Compare => include_root_str!("assets/Button Icons/Compare.svg"),
        ButtonIcon::Swap => include_root_str!("assets/Button Icons/Swap.svg"),
        ButtonIcon::Container => include_root_str!("assets/Button Icons/Container.svg"),
        ButtonIcon::DefaultTag => include_root_str!("assets/tag icons/default_tag.svg"),
        ButtonIcon::Doc => include_root_str!("assets/Button Icons/Doc.svg"),
        ButtonIcon::UnicodeStringList => include_root_str!("assets/tag icons/unicode_string_list.svg"),
        ButtonIcon::Localization => include_root_str!("assets/Button Icons/localization.svg"),
        ButtonIcon::Down => include_root_str!("assets/Button Icons/Down.svg"),
        ButtonIcon::Duplicate => include_root_str!("assets/Button Icons/Duplicate.svg"),
        ButtonIcon::Errors => include_root_str!("assets/tag icons/errors.svg"),
        ButtonIcon::Warning => include_root_str!("assets/tag icons/warning.svg"),
        ButtonIcon::Favourite => include_root_str!("assets/Button Icons/Favourite.svg"),
        ButtonIcon::FavouriteFilled => {
            include_root_str!("assets/Button Icons/Favourite Filled.svg")
        }
        ButtonIcon::FileExplorer => include_root_str!("assets/Button Icons/File Explorer.svg"),
        ButtonIcon::Filter => include_root_str!("assets/Button Icons/Filter.svg"),
        ButtonIcon::Find => include_root_str!("assets/Button Icons/Find.svg"),
        ButtonIcon::Replace => include_root_str!("assets/Button Icons/Replace.svg"),
        ButtonIcon::Search => include_root_str!("assets/Button Icons/search.svg"),
        ButtonIcon::SearchBar => include_root_str!("assets/Button Icons/Search Bar Icon.svg"),
        ButtonIcon::Function => include_root_str!("assets/Button Icons/Function.svg"),
        ButtonIcon::Garbage => include_root_str!("assets/Button Icons/Garbage.svg"),
        ButtonIcon::Git => include_root_str!("assets/Button Icons/Git.svg"),
        ButtonIcon::GitHub => include_root_str!("assets/Button Icons/GitHub.svg"),
        ButtonIcon::Group => include_root_str!("assets/Button Icons/Group.svg"),
        ButtonIcon::HaloMods => include_root_str!("assets/Button Icons/Halo Mods.svg"),
        ButtonIcon::InsertRow => include_root_str!("assets/Button Icons/Insert Row.svg"),
        ButtonIcon::InsertRowBelow => include_root_str!("assets/Button Icons/Insert Row (below).svg"),
        ButtonIcon::Json => include_root_str!("assets/Button Icons/JSON.svg"),
        ButtonIcon::Loop => include_root_str!("assets/Button Icons/Loop.svg"),
        ButtonIcon::Mute => include_root_str!("assets/Button Icons/mute.svg"),
        ButtonIcon::Shuffle => include_root_str!("assets/Button Icons/Shuffle.svg"),
        ButtonIcon::SkipBack => include_root_str!("assets/Button Icons/Skip Back.svg"),
        ButtonIcon::SkipForward => include_root_str!("assets/Button Icons/Skip Forward.svg"),
        ButtonIcon::Volume => include_root_str!("assets/Button Icons/volume.svg"),
        ButtonIcon::Markers => include_root_str!("assets/tag icons/markers.svg"),
        ButtonIcon::MarkersLookup => include_root_str!("assets/Button Icons/Markers.svg"),
        ButtonIcon::MaterialsLookup => include_root_str!("assets/tag icons/material_effects.svg"),
        ButtonIcon::Model => include_root_str!("assets/Button Icons/Model.svg"),
        ButtonIcon::JumpTo => include_root_str!("assets/Button Icons/Jump To.svg"),
        ButtonIcon::JumpBack => include_root_str!("assets/Button Icons/Jump Back.svg"),
        ButtonIcon::JumpUp => include_root_str!("assets/Button Icons/Jump Up.svg"),
        ButtonIcon::JumpDown => include_root_str!("assets/Button Icons/Jump Down.svg"),
        ButtonIcon::Left => include_root_str!("assets/Button Icons/Left.svg"),
        ButtonIcon::ListDropdownLeft => {
            include_root_str!("assets/Button Icons/List Dropdown - Left.svg")
        }
        ButtonIcon::ListDropdownRight => {
            include_root_str!("assets/Button Icons/List Dropdown - Right.svg")
        }
        ButtonIcon::Move => include_root_str!("assets/Button Icons/Move.svg"),
        ButtonIcon::Port => include_root_str!("assets/Button Icons/Port.svg"),
        ButtonIcon::FixDependencies => include_root_str!("assets/Button Icons/Fix Dependencies.svg"),
        ButtonIcon::AllGood => include_root_str!("assets/Button Icons/All Good.svg"),
        ButtonIcon::Opened => include_root_str!("assets/Button Icons/Opened.svg"),
        ButtonIcon::Other => include_root_str!("assets/Button Icons/Other.svg"),
        ButtonIcon::Pause => include_root_str!("assets/Button Icons/Pause.svg"),
        ButtonIcon::Pin => include_root_str!("assets/Button Icons/Pin.svg"),
        ButtonIcon::Play => include_root_str!("assets/Button Icons/Play.svg"),
        ButtonIcon::Remove => include_root_str!("assets/Button Icons/Remove.svg"),
        ButtonIcon::Refresh => include_root_str!("assets/Button Icons/Refresh.svg"),
        ButtonIcon::RenderModel => include_root_str!("assets/tag icons/render_model.svg"),
        ButtonIcon::Rename => include_root_str!("assets/Button Icons/Rename.svg"),
        ButtonIcon::Right => include_root_str!("assets/Button Icons/Right.svg"),
        ButtonIcon::Save => include_root_str!("assets/Button Icons/Save.svg"),
        ButtonIcon::SaveAll => include_root_str!("assets/Button Icons/Save All.svg"),
        ButtonIcon::Settings => include_root_str!("assets/Button Icons/Settings.svg"),
        ButtonIcon::Sort => include_root_str!("assets/Button Icons/Sort.svg"),
        ButtonIcon::Stop => include_root_str!("assets/Button Icons/Stop.svg"),
        ButtonIcon::Tag => include_root_str!("assets/Button Icons/Tag.svg"),
        ButtonIcon::Poke => include_root_str!("assets/Button Icons/Poke.svg"),
        ButtonIcon::Template => include_root_str!("assets/Button Icons/Template.svg"),
        ButtonIcon::ToolInspect => include_root_str!("assets/Button Icons/tool-inspect.svg"),
        ButtonIcon::ToolPose => include_root_str!("assets/Button Icons/tool-pose.svg"),
        ButtonIcon::ToolMove => include_root_str!("assets/Button Icons/tool-move.svg"),
        ButtonIcon::ToolRotate => include_root_str!("assets/Button Icons/tool-rotate.svg"),
        ButtonIcon::ToolScale => include_root_str!("assets/Button Icons/tool-scale.svg"),
        ButtonIcon::NewTag => include_root_str!("assets/Button Icons/New Tag.svg"),
        ButtonIcon::TableView => include_root_str!("assets/Button Icons/Table View.svg"),
        ButtonIcon::View => include_root_str!("assets/Button Icons/View.svg"),
        ButtonIcon::Shading => include_root_str!("assets/Button Icons/shading.svg"),
        ButtonIcon::Bitmap => {
            // fixed: light themes draw a different picture, chosen by appearance
            if is_dark_mode() {
                include_root_str!("assets/tag icons/bitmap.svg")
            } else {
                include_root_str!("assets/tag icons/bitmap_lightmode.svg")
            }
        }
        ButtonIcon::NavigationPane => include_root_str!("assets/Button Icons/Navigation Pane.svg"),
        ButtonIcon::FolderClosed => include_root_str!("assets/Button Icons/Folder - closed.svg"),
        ButtonIcon::FolderOpen => include_root_str!("assets/Button Icons/Folder - open.svg"),
    }
}

pub(in crate::app) fn paint_button_icon_at(ui: &Ui, icon: ButtonIcon, rect: egui::Rect, color: Color32) {
    let (ink, alpha) = icon_ink(color);
    paint_icon_tinted(ui, icon, rect, ink, alpha);
}

/// `color` split for recolouring an SVG: its straight colour, opaque, to
/// write into the artwork, and its alpha as a tint to paint the image with.
/// An SVG colour carries no alpha, and a `Color32`'s own channels are
/// premultiplied, so writing them in as they were drew a see-through theme
/// colour as an opaque darker one, beside text drawn faded.
pub(in crate::app) fn icon_ink(color: Color32) -> (Color32, Color32) {
    let [r, g, b, a] = color.to_srgba_unmultiplied();
    (Color32::from_rgb(r, g, b), Color32::from_white_alpha(a))
}

/// Paint `icon` recolored to `color` into `rect`, multiplied by `tint`, as
/// `egui::Image::paint_at` would: the rect rounded to pixels and the SVG
/// rasterized at exactly that pixel size.
fn paint_icon_tinted(ui: &Ui, icon: ButtonIcon, rect: egui::Rect, color: Color32, tint: Color32) {
    use egui::emath::GuiRounding as _;
    let pixels_per_point = ui.pixels_per_point();
    let rect = rect.round_to_pixels(pixels_per_point);
    let pixels = (pixels_per_point * rect.size()).round();
    if let Some(texture) = icon_texture(ui.ctx(), icon, color, rect.width(), pixels) {
        let uv = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
        ui.painter().image(texture, rect, uv, tint);
        return;
    }
    let uri = button_icon_uri(ui.ctx(), icon, color, rect.width());
    super::recoloured_icons::note_recoloured_uri(&uri);
    egui::Image::from_bytes(uri, colorized_icon_bytes(icon, color))
        .fit_to_exact_size(rect.size())
        .tint(tint)
        .paint_at(ui, rect);
}

/// The textures of recolored icons, by icon, color and pixel size, with the
/// pass each was last painted in. Kept in the egui context whose textures
/// they are.
///
/// The cache owns the handles, so a texture lives as long as its entry.
/// Keeping only the id of a texture egui's loader made let it be freed under
/// us: the loader drops an SVG's sizes that were not asked for in the last
/// pass once a URI has two, and a cached id never asks again. The icon then
/// painted nothing for the rest of the session.
#[derive(Clone, Default)]
struct IconTextures(HashMap<IconTextureKey, (egui::TextureHandle, u64)>);

/// An icon, its ink, its size in pixels and the backdrop it was darkened
/// for, if any.
type IconTextureKey = (ButtonIcon, Color32, u32, u32, Option<Color32>);

/// Passes an icon texture may go unpainted before a miss sweeps it out,
/// so sizes left behind by a zoom or a monitor change do not pile up.
const ICON_TEXTURE_UNUSED_PASSES: u64 = 600;

/// The texture of `icon` recolored to `color` at `pixels`, once egui has
/// rasterized it. Icons are painted on every frame, a dozen to a block
/// header, and each used to format its URI and have egui's loaders hash it
/// to find the texture; this is a lookup of a small key instead.
fn icon_texture(
    ctx: &egui::Context,
    icon: ButtonIcon,
    color: Color32,
    size: f32,
    pixels: Vec2,
) -> Option<egui::TextureId> {
    let key = (icon, color, pixels.x as u32, pixels.y as u32, icon_backdrop());
    let id = egui::Id::unique("baboon_icon_textures");
    let pass = ctx.cumulative_pass_nr();
    let cached = ctx.data_mut(|data| {
        let (texture, last_used) = data.get_temp_mut_or_default::<IconTextures>(id).0.get_mut(&key)?;
        *last_used = pass;
        Some(texture.id())
    });
    if cached.is_some() {
        return cached;
    }
    let uri = button_icon_uri(ctx, icon, color, size);
    super::recoloured_icons::note_recoloured_uri(&uri);
    ctx.include_bytes(uri.clone(), colorized_icon_bytes(icon, color));
    let size_hint = egui::load::SizeHint::Size {
        width: key.2,
        height: key.3,
        maintain_aspect_ratio: false,
    };
    let Ok(egui::load::ImagePoll::Ready { image }) = ctx.try_load_image(&uri, size_hint) else {
        return None;
    };
    let texture = ctx.load_texture(uri, image, egui::TextureOptions::default());
    let texture_id = texture.id();
    ctx.data_mut(|data| {
        let textures = &mut data.get_temp_mut_or_default::<IconTextures>(id).0;
        textures.retain(|_, (_, last_used)| pass <= *last_used + ICON_TEXTURE_UNUSED_PASSES);
        textures.insert(key, (texture, pass));
    });
    Some(texture_id)
}

pub(in crate::app) fn button_icon_image(
    ui: &Ui,
    icon: ButtonIcon,
    color: Color32,
    size: f32,
) -> egui::Image<'static> {
    let (ink, alpha) = icon_ink(icon_color(icon, color));
    let svg = colorized_icon_bytes(icon, ink);
    let uri = button_icon_uri(ui.ctx(), icon, ink, size);
    super::recoloured_icons::note_recoloured_uri(&uri);
    egui::Image::from_bytes(uri, svg)
        .fit_to_exact_size(Vec2::splat(size))
        .tint(alpha)
}

pub(in crate::app) fn icon_text_button(
    ui: &mut Ui,
    icon: ButtonIcon,
    label: impl Into<egui::WidgetText>,
    enabled: bool,
) -> egui::Response {
    let image = button_icon_image(ui, icon, text_dark(), BUTTON_ICON_SIZE);
    ui.add_enabled(
        enabled,
        egui::Button::image_and_text(image, label).min_size(Vec2::new(0.0, BUTTON_HEIGHT)),
    )
}

/// A button's accent: a colored fill that marks what it does. Destructive is
/// the red of the Delete icon, for actions to take with care.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum ButtonAccent {
    Destructive,
}

impl ButtonAccent {
    pub(in crate::app) fn color(self) -> Color32 {
        match self {
            ButtonAccent::Destructive => button_destructive_accent(),
        }
    }

    /// The accent at a neutral button's opacity for the same state, so an
    /// accented button idles, hovers and presses like the others.
    fn fill(self, alpha: u8) -> Color32 {
        let [r, g, b, _] = self.color().to_srgba_unmultiplied();
        Color32::from_rgba_unmultiplied(r, g, b, alpha)
    }
}

/// [`icon_text_button`] with an accent fill. Its icon is drawn in the text
/// color, even one with a color of its own, so it reads on the fill.
pub(in crate::app) fn accent_icon_text_button(
    ui: &mut Ui,
    accent: ButtonAccent,
    icon: ButtonIcon,
    label: impl Into<egui::WidgetText>,
    enabled: bool,
) -> egui::Response {
    ui.scope(|ui| {
        accent_visuals(ui, accent);
        let (color, alpha) = icon_ink(text_dark());
        let uri = mono_icon_uri(ui.ctx(), icon, color);
        super::recoloured_icons::note_recoloured_uri(&uri);
        let image = egui::Image::from_bytes(uri, mono_icon_bytes(icon, color))
        .fit_to_exact_size(Vec2::splat(BUTTON_ICON_SIZE))
        .tint(alpha);
        ui.add_enabled(
            enabled,
            egui::Button::image_and_text(image, label).min_size(Vec2::new(0.0, BUTTON_HEIGHT)),
        )
    })
    .inner
}

/// Buttons drawn in `ui` from here take `accent`'s fill and hover border.
fn accent_visuals(ui: &mut Ui, accent: ButtonAccent) {
    let widgets = &mut ui.visuals_mut().widgets;
    widgets.inactive.weak_bg_fill = accent.fill(ACCENT_IDLE_ALPHA);
    widgets.hovered.weak_bg_fill = accent.fill(ACCENT_HOVER_ALPHA);
    widgets.active.weak_bg_fill = accent.fill(ACCENT_HOVER_ALPHA);
    // Hovered and pressed, the border is the accent itself.
    widgets.hovered.bg_stroke.color = accent.color();
    widgets.active.bg_stroke.color = accent.color();
}

/// An accent button's fill: 25% idle, 50% hovered or pressed.
const ACCENT_IDLE_ALPHA: u8 = 64;
const ACCENT_HOVER_ALPHA: u8 = 128;

/// Where [`mono_icon_bytes`] is registered. egui picks its SVG loader by the
/// `.svg` ending, so the marker goes before it.
fn mono_icon_uri(ctx: &egui::Context, icon: ButtonIcon, color: Color32) -> String {
    button_icon_uri(ctx, icon, color, BUTTON_ICON_SIZE).replace(".svg", "-mono.svg")
}

/// Colorized icon SVGs, made once per icon and color.
type IconSvgCache = std::cell::RefCell<HashMap<(ButtonIcon, Color32), Arc<[u8]>>>;
/// [`IconSvgCache`] keyed by the backdrop too: light mode darkens icons'
/// colours to read on it, and each light theme has its own.
type ThemedIconSvgCache = std::cell::RefCell<HashMap<(ButtonIcon, Color32, Option<Color32>), Arc<[u8]>>>;

/// `icon` entirely in `color`, its own accent colors included.
fn mono_icon_bytes(icon: ButtonIcon, color: Color32) -> egui::load::Bytes {
    let bytes = MONO.with(|mono| {
        mono.borrow_mut()
            .entry((icon, color))
            .or_insert_with(|| {
                // Every colour the asset carries goes, whatever it is, so a
                // new accent colour in an asset cannot survive on the fill.
                let svg = recolored_icon_svg(icon, color);
                let ink = svg_color(color);
                let own: Vec<String> = hex_colors(&svg)
                    .into_iter()
                    .filter(|hex| !hex.eq_ignore_ascii_case(&ink))
                    .map(str::to_owned)
                    .collect();
                own.into_iter()
                    .fold(svg, |svg, hex| svg.replace(&hex, &ink))
                    .into_bytes()
                    .into()
            })
            .clone()
    });
    egui::load::Bytes::Shared(bytes)
}

/// Menu shortcuts share a right edge and the same subdued styling throughout the app.
pub(in crate::app) fn shortcut_menu_button(
    ui: &mut Ui,
    label: &str,
    icon: Option<ButtonIcon>,
    modifiers: egui::Modifiers,
    key: egui::Key,
    enabled: bool,
) -> egui::Response {
    let shortcut = shortcut_text(ui.ctx(), modifiers, key);
    let hint = egui::RichText::new(shortcut)
        .color(ui.visuals().text_color().gamma_multiply(0.5));
    let button = match icon {
        Some(icon) => egui::Button::image_and_text(
            button_icon_image(ui, icon, text_dark(), BUTTON_ICON_SIZE),
            label,
        ),
        None => egui::Button::new(label),
    };
    ui.add_enabled(enabled, button.right_text(hint))
}

/// The platform's shortcut notation: Ctrl on Windows/Linux, Command on macOS.
pub(in crate::app) fn shortcut_text(ctx: &egui::Context, modifiers: egui::Modifiers, key: egui::Key) -> String {
    ctx.format_shortcut(&egui::KeyboardShortcut::new(modifiers, key))
}

pub(in crate::app) fn icon_button(
    ui: &mut Ui,
    icon: ButtonIcon,
    tooltip: &str,
    enabled: bool,
    color: Color32,
) -> egui::Response {
    let response = ui.add_enabled(enabled, egui::Button::new("").min_size(ICON_BUTTON_SIZE));
    let icon_rect =
        egui::Rect::from_center_size(response.rect.center(), Vec2::splat(BUTTON_ICON_SIZE));
    // A disabled button fades the whole SVG, accent colors embedded in the
    // asset included, as egui fades a disabled widget. It used to do that by
    // drawing the button in a child `Ui` of its own, which with a dozen of
    // these on every block header was a real share of each frame.
    let (ink, alpha) = icon_ink(icon_color(icon, color));
    let tint = if enabled {
        alpha
    } else {
        alpha.gamma_multiply(ui.visuals().disabled_alpha())
    };
    paint_icon_tinted(ui, icon, icon_rect, ink, tint);
    // The tooltip is the only label an icon has, so a greyed button shows it
    // too; egui's own hover text opens only on an enabled widget.
    response.on_hover_text(tooltip).on_disabled_hover_text(tooltip)
}

/// Repaint a themed checkbox with its hovered visuals when an adjacent icon
/// or label owns the pointer. Icon checkbox rows are assembled from multiple
/// widgets, while a normal text checkbox has one response spanning the row.
pub(in crate::app) fn paint_checkbox_row_hover(ui: &Ui, checkbox_rect: egui::Rect, checked: bool) {
    if !ui.is_enabled() {
        return;
    }
    let glyph = egui::Rect::from_center_size(
        egui::pos2(checkbox_rect.left() + 8.0, checkbox_rect.center().y),
        Vec2::splat(16.0),
    );
    paint_checkbox_at(ui, glyph, checked, true);
}

pub(in crate::app) fn icon_for_foundation_button(label: &str) -> Option<ButtonIcon> {
    match label {
        "Add" => Some(ButtonIcon::Add),
        "..." => Some(ButtonIcon::Browse),
        "Open" => Some(ButtonIcon::Open),
        "Import" => Some(ButtonIcon::Import),
        "Clear" => Some(ButtonIcon::Clear),
        "f()" => Some(ButtonIcon::Function),
        "Insert" => Some(ButtonIcon::InsertRow),
        "Duplicate" => Some(ButtonIcon::Duplicate),
        "Delete" => Some(ButtonIcon::Remove),
        "Delete all" => Some(ButtonIcon::Garbage),
        _ => None,
    }
}

fn icon_color(icon: ButtonIcon, fallback: Color32) -> Color32 {
    match icon {
        ButtonIcon::Clear | ButtonIcon::Garbage | ButtonIcon::Remove => destructive_icon(),
        _ => fallback,
    }
}

/// [`colorized_icon_svg`], made once per icon and color. Icons are painted
/// every frame and egui drops the bytes it is handed once it has the texture,
/// so rebuilding the SVG each time (five passes over its text) was all waste:
/// a sixth of a frame with one weapon tag open.
fn colorized_icon_bytes(icon: ButtonIcon, color: Color32) -> egui::load::Bytes {
    let bytes = COLORIZED.with(|colorized| {
        colorized
            .borrow_mut()
            .entry((icon, color, icon_backdrop()))
            .or_insert_with(|| colorized_icon_svg(icon, color).into_bytes().into())
            .clone()
    });
    egui::load::Bytes::Shared(bytes)
}

/// [`recolored_icon_svg`], with the icon's own colours darkened in light
/// mode, as tag icons are, so a green Add or a yellow star still reads on a
/// white button. `color`, the icon's ink, is left as it is.
fn colorized_icon_svg(icon: ButtonIcon, color: Color32) -> String {
    let svg = recolored_icon_svg(icon, color);
    let Some(backdrop) = icon_backdrop() else {
        return svg;
    };
    let [r, g, b, _] = backdrop.to_array();
    let ink = svg_color(color);
    let own: Vec<&str> = hex_colors(button_icon_svg(icon))
        .into_iter()
        .filter(|hex| !hex.eq_ignore_ascii_case(&ink))
        .collect();
    own.into_iter().fold(svg, |svg, hex| {
        svg.replace(hex, &darken_for_light_mode(hex, [r, g, b]))
    })
}

/// Each distinct `#RRGGBB` colour written in `svg`, in the order they first
/// appear.
fn hex_colors(svg: &str) -> Vec<&str> {
    let mut colors: Vec<&str> = Vec::new();
    for (at, _) in svg.match_indices('#') {
        if let Some(hex) = svg.get(at..at + 7)
            && hex[1..].bytes().all(|byte| byte.is_ascii_hexdigit())
            && !colors.contains(&hex)
        {
            colors.push(hex);
        }
    }
    colors
}

/// `icon` with its ink in `color`, its own accent colours kept.
fn recolored_icon_svg(icon: ButtonIcon, color: Color32) -> String {
    if matches!(
        icon,
        ButtonIcon::ChangeAdded
            | ButtonIcon::ChangeModified
            | ButtonIcon::ChangeMoved
            | ButtonIcon::ChangeRemoved
            | ButtonIcon::ChangeSame
    ) {
        // These state badges carry their own semantic colors and outline.
        return button_icon_svg(icon).to_owned();
    }
    let color = svg_color(color);
    let source = match icon {
        ButtonIcon::CloseTab => button_icon_svg(icon).replace("#EB4747", "currentColor"),
        ButtonIcon::AddWorkspace => button_icon_svg(icon).replace("#7EEB47", "currentColor"),
        ButtonIcon::MaterialsLookup => button_icon_svg(icon).replace("#60DF20", "currentColor"),
        _ => button_icon_svg(icon).to_owned(),
    };
    source
        .replace("currentColor", &color)
        .replace("#A3C0C2", &color)
        .replace("#5CCC33", &color)
        .replace("white", &color)
        .replace("black", &color)
}

fn button_icon_uri(ctx: &egui::Context, icon: ButtonIcon, color: Color32, size: f32) -> String {
    button_icon_uri_for_pixels_per_point_and_size(icon, color, ctx.pixels_per_point(), size)
}

/// The same selectable style as egui's text-only sort options, with an
/// optional leading icon. Parent layout controls whether the row fills width.
pub(in crate::app) fn selectable_option_button(
    ui: &mut Ui,
    icon: Option<ButtonIcon>,
    label: impl Into<egui::WidgetText>,
    selected: bool,
) -> egui::Response {
    let image = icon.map(|icon| button_icon_image(ui, icon, text_dark(), BUTTON_ICON_SIZE));
    ui.add(egui::Button::opt_image_and_text(image, Some(label.into()))
        .selected(selected).frame_when_inactive(selected).frame(true)
        .right_text("").wrap_mode(egui::TextWrapMode::Extend)
        .min_size(Vec2::new(0.0, BUTTON_HEIGHT)))
}

pub(in crate::app) fn selectable_icon_text_button(
    ui: &mut Ui,
    icon: ButtonIcon,
    label: impl Into<egui::WidgetText>,
    selected: bool,
) -> egui::Response {
    selectable_option_button(ui, Some(icon), label, selected)
}

/// A button that stays on once clicked, such as Find's Filter Results:
/// framed and filled like any button while off, in the selection colour
/// while on. [`selectable_icon_text_button`] is for options in a menu,
/// which show no frame until chosen.
pub(in crate::app) fn toggle_icon_text_button(
    ui: &mut Ui,
    icon: ButtonIcon,
    label: impl Into<egui::WidgetText>,
    on: bool,
) -> egui::Response {
    let image = button_icon_image(ui, icon, text_dark(), BUTTON_ICON_SIZE);
    ui.add(egui::Button::image_and_text(image, label)
        .selected(on)
        .min_size(Vec2::new(0.0, BUTTON_HEIGHT)))
}

pub(in crate::app) fn selectable_icon_button(
    ui: &mut Ui,
    icon: ButtonIcon,
    tooltip: &str,
    selected: bool,
    enabled: bool,
) -> egui::Response {
    ui.scope(|ui| {
        if selected {
            let selection = ui.visuals().selection;
            let widgets = &mut ui.visuals_mut().widgets;
            widgets.inactive.weak_bg_fill = selection.bg_fill;
            widgets.inactive.bg_stroke = selection.stroke;
            widgets.hovered.weak_bg_fill = selection.bg_fill;
            widgets.active.weak_bg_fill = selection.bg_fill;
        }
        icon_button(ui, icon, tooltip, enabled, text_dark())
    })
    .inner
}

pub(in crate::app) fn selectable_text_button(
    ui: &mut Ui,
    label: impl Into<egui::WidgetText>,
    selected: bool,
) -> egui::Response {
    selectable_option_button(ui, None, label, selected)
}

/// Keep an open dropdown visibly engaged even when the pointer is in its menu.
/// Restore the parent style before drawing the popup or neighboring controls.
pub(in crate::app) fn with_open_dropdown_visuals<R>(
    ui: &mut Ui,
    popup_id: Option<egui::Id>,
    draw_button: impl FnOnce(&mut Ui) -> R,
) -> R {
    // Every caller names its popup: a guessed automatic id shifts in nested
    // rows (see `dropdown_popup_id`), so a missing one just draws plainly.
    let Some(popup_id) = popup_id else {
        return draw_button(ui);
    };
    if !egui::Popup::is_id_open(ui.ctx(), popup_id) {
        return draw_button(ui);
    }
    let previous_style = ui.style().clone();
    let mut open = ui.visuals().widgets.open;
    // Ordinary buttons paint weak_bg_fill; value dropdowns paint bg_fill.
    open.weak_bg_fill = open.bg_fill;
    let widgets = &mut ui.visuals_mut().widgets;
    widgets.inactive = open;
    widgets.hovered = open;
    widgets.active = open;
    let result = draw_button(ui);
    ui.set_style(previous_style);
    result
}

/// The id of a dropdown's menu, from what the dropdown shows (`salt`: its
/// label, or its icon and tooltip) and the scope it is drawn in.
///
/// `salt` names the *kind* of trigger (its icon, or a fixed name) and must
/// stay the same from frame to frame. Never a label that shows state: a
/// dropdown whose label is its current value (the snapshot scale, a picked
/// option) would get a new id, and close, the moment the value changed.
///
/// The menu's id used to come from the button's automatic id, which counts
/// the widgets drawn before it. In nested rows (block headers, say) a row
/// appearing above shifted the count, and an open menu closed or jumped to
/// another row's button. A scope id does not count siblings, so it stays put;
/// identical dropdowns in one scope are told apart by the order they are
/// drawn in this pass, which only changes when one like them comes or goes.
fn dropdown_popup_id(ui: &Ui, salt: impl std::hash::Hash + std::fmt::Debug) -> egui::Id {
    let base = ui.scope_id().with("dropdown popup").with(salt);
    let pass = ui.ctx().cumulative_pass_nr();
    let occurrences = egui::Id::NULL.with("dropdown popup occurrences");
    let occurrence = ui.ctx().data_mut(|data| {
        let (seen_pass, counts) =
            data.get_temp_mut_or_default::<(u64, HashMap<egui::Id, u32>)>(occurrences);
        if *seen_pass != pass {
            *seen_pass = pass;
            counts.clear();
        }
        let count = counts.entry(base).or_insert(0);
        let occurrence = *count;
        *count += 1;
        occurrence
    });
    let id = if occurrence == 0 { base } else { base.with(occurrence) };
    // Tests open a dropdown's popup by the id it was given.
    #[cfg(test)]
    ui.ctx().data_mut(|data| data.insert_temp(last_dropdown_popup_id_key(), id));
    id
}

#[cfg(test)]
fn last_dropdown_popup_id_key() -> egui::Id {
    egui::Id::NULL.with("last dropdown popup id")
}

fn dropdown_menu_button<R>(
    ui: &mut Ui,
    salt: impl std::hash::Hash + std::fmt::Debug,
    button: egui::Button<'_>,
    contents: impl FnOnce(&mut Ui) -> R,
) -> (egui::Response, Option<egui::InnerResponse<R>>) {
    let popup_id = dropdown_popup_id(ui, salt);
    let response = with_open_dropdown_visuals(ui, Some(popup_id), |ui| ui.add(button));
    let config = menu_config();
    let inner = egui::Popup::menu(&response)
        .id(popup_id)
        .close_behavior(config.close_behavior)
        .style(config.style.clone())
        .info(egui::UiStackInfo::new(egui::UiKind::Menu)
            .with_tag_value(egui::containers::menu::MenuConfig::MENU_CONFIG_TAG, config))
        .show(contents);
    (response, inner)
}

/// A split button: `icon` and `label` on its main half, which does the
/// button's own thing, and a chevron half joined to it that opens `contents`
/// as a menu. Drawn in a right-to-left row, as the headers lay theirs out.
/// Returns the main half's response, the chevron's, and what the menu
/// returned, if open.
pub(in crate::app) fn split_icon_dropdown_button<R>(
    ui: &mut Ui,
    icon: ButtonIcon,
    label: &str,
    enabled: bool,
    contents: impl FnOnce(&mut Ui) -> R,
) -> (egui::Response, egui::Response, Option<R>) {
    let rounding = ui.visuals().widgets.inactive.corner_radius;
    let outer = rounding.nw.max(rounding.ne);
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        // Right to left: the chevron first, then the main half on its left.
        let chevron = egui::Button::new("")
            .min_size(Vec2::new(22.0, BUTTON_HEIGHT))
            .corner_radius(egui::CornerRadius { nw: 0, sw: 0, ne: outer, se: outer });
        let (chevron, menu) = dropdown_menu_button(ui, icon, chevron, contents);
        let rect = egui::Rect::from_center_size(chevron.rect.center(), Vec2::splat(BUTTON_ICON_SIZE));
        paint_button_icon_at(ui, ButtonIcon::Down, rect, text_dark());
        let image = button_icon_image(ui, icon, text_dark(), BUTTON_ICON_SIZE);
        let main = ui.add_enabled(
            enabled,
            egui::Button::image_and_text(image, label)
                .min_size(Vec2::new(0.0, BUTTON_HEIGHT))
                .corner_radius(egui::CornerRadius { nw: outer, sw: outer, ne: 0, se: 0 }),
        );
        // The seam between the halves.
        let seam = egui::Rect::from_min_max(
            egui::pos2(chevron.rect.left(), chevron.rect.top() + 4.0),
            egui::pos2(chevron.rect.left(), chevron.rect.bottom() - 4.0),
        );
        ui.painter().vline(seam.left(), seam.y_range(), ui.visuals().widgets.noninteractive.bg_stroke);
        (main, chevron, menu.map(|menu| menu.inner))
    })
    .inner
}

/// Shift only the popup anchor so its frame edge aligns with the real button.
fn aligned_menu_custom_button<R>(
    ui: &mut Ui,
    salt: impl std::hash::Hash + std::fmt::Debug,
    button: egui::Button<'_>,
    right_aligned_width: Option<f32>,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<Option<R>> {
    let popup_id = dropdown_popup_id(ui, salt);
    let button_response = with_open_dropdown_visuals(ui, Some(popup_id), |ui| ui.add(button));
    let mut positioning_response = button_response.clone();
    let frame_left = Frame::menu(ui.style()).total_margin().left;
    positioning_response.rect.min.x = right_aligned_width
        .map_or(positioning_response.rect.min.x + frame_left, |width| {
            button_response.rect.right() - width + frame_left
        });
    // As `egui::containers::menu::MenuButton` opens its menu, in the menu
    // bar's style, but placed by the shifted response.
    let config = menu_config();
    let inner = egui::Popup::menu(&positioning_response)
        .id(popup_id)
        .close_behavior(config.close_behavior)
        .style(config.style.clone())
        .info(
            egui::UiStackInfo::new(egui::UiKind::Menu)
                .with_tag_value(egui::containers::menu::MenuConfig::MENU_CONFIG_TAG, config),
        )
        .show(add_contents);
    egui::InnerResponse::new(inner.map(|response| response.inner), button_response)
}

/// How every Baboon menu closes: when an item asks it to (`ui.close()`), or
/// on a click outside it, as egui 0.29 closed menus. egui 0.36 closes a menu
/// on any click inside it by default, so ticking a checkbox in one shut it.
/// Submenus inherit it from the menu they open in.
pub(in crate::app) fn menu_config() -> egui::containers::menu::MenuConfig {
    egui::containers::menu::MenuConfig::new()
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .style(|style: &mut egui::Style| {
            egui::containers::menu::menu_style(style);
            let fill = context_menu_hover();
            style.visuals.widgets.hovered.weak_bg_fill = fill;
            style.visuals.widgets.open.weak_bg_fill = fill;
        })
}

/// Close the menu `ui` is in, as egui 0.29's `Ui::close_menu` did; outside a
/// menu it does nothing. egui 0.36's `Ui::close` instead closes the nearest
/// closable container, which outside a menu is a collapsing header or the
/// window the code sits in.
pub(in crate::app) fn close_menu(ui: &Ui) {
    if egui::containers::menu::is_in_menu(ui) {
        ui.close_kind(egui::UiKind::Menu);
    }
}

/// `response`'s right-click menu, closing as [`menu_config`] describes.
pub(in crate::app) fn context_menu(
    response: &egui::Response,
    add_contents: impl FnOnce(&mut Ui),
) -> Option<egui::InnerResponse<()>> {
    egui::Popup::context_menu(response)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .style(menu_config().style)
        .show(add_contents)
}

pub(in crate::app) fn aligned_menu_button<R>(
    ui: &mut Ui,
    title: impl Into<egui::WidgetText>,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<Option<R>> {
    let title = title.into();
    let previous_padding = ui.spacing().button_padding.x;
    ui.spacing_mut().button_padding.x = 8.0;
    let menu = aligned_menu_custom_button(ui, "aligned menu", egui::Button::new(title), None, add_contents);
    ui.spacing_mut().button_padding.x = previous_padding;
    menu
}

/// A menu trigger with the same fixed square geometry as the app's other
/// icon-only buttons. `Ui::menu_image_button` derives its size from theme
/// padding, which allowed these controls to drift away from 24×24.
pub(in crate::app) fn icon_menu_button<R>(
    ui: &mut Ui,
    icon: ButtonIcon,
    tooltip: &str,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> egui::Response {
    let menu = aligned_menu_custom_button(
        ui,
        icon,
        egui::Button::new("").min_size(ICON_BUTTON_SIZE),
        None,
        add_contents,
    );
    let icon_rect =
        egui::Rect::from_center_size(menu.response.rect.center(), Vec2::splat(BUTTON_ICON_SIZE));
    paint_button_icon_at(ui, icon, icon_rect, text_dark());
    menu.response.on_hover_text(tooltip)
}

/// A menu trigger showing only an icon and the dropdown chevron, for a menu
/// whose icon says enough.
pub(in crate::app) fn icon_dropdown_button<R>(
    ui: &mut Ui,
    icon: ButtonIcon,
    tooltip: &str,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<Option<R>> {
    let button = egui::Button::new("").min_size(Vec2::new(44.0, BUTTON_HEIGHT));
    let (response, inner) = dropdown_menu_button(ui, icon, button, add_contents);
    for (icon, center_x) in [
        (icon, response.rect.left() + 13.0),
        (ButtonIcon::Down, response.rect.right() - 12.0),
    ] {
        let rect = egui::Rect::from_center_size(
            egui::pos2(center_x, response.rect.center().y),
            Vec2::splat(BUTTON_ICON_SIZE),
        );
        paint_button_icon_at(ui, icon, rect, text_dark());
    }
    let response = response.on_hover_text(tooltip);
    egui::InnerResponse::new(inner.map(|inner| inner.inner), response)
}

/// Picker trigger with an optional leading image and the standard dropdown chevron.
pub(in crate::app) fn text_dropdown_button<R>(
    ui: &mut Ui,
    label: &str,
    image: Option<egui::Image<'_>>,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<Option<R>> {
    let button = match image {
        Some(image) => egui::Button::image_and_text(image, label),
        None => egui::Button::new(label),
    }.right_text("    ")
        .min_size(Vec2::new(0.0, BUTTON_HEIGHT));
    let (response, inner) = dropdown_menu_button(ui, "text dropdown", button, add_contents);
    let chevron = egui::Rect::from_center_size(
        egui::pos2(response.rect.right() - 12.0, response.rect.center().y),
        Vec2::splat(BUTTON_ICON_SIZE),
    );
    paint_button_icon_at(ui, ButtonIcon::Down, chevron, text_dark());
    egui::InnerResponse::new(inner.map(|inner| inner.inner), response)
}

pub(in crate::app) fn icon_text_dropdown_button<R>(
    ui: &mut Ui,
    icon: ButtonIcon,
    label: &str,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<Option<R>> {
    icon_text_dropdown_button_sized(ui, icon, label, None, add_contents)
}

pub(in crate::app) fn fixed_width_icon_text_dropdown_button<R>(
    ui: &mut Ui,
    icon: ButtonIcon,
    label: &str,
    width: f32,
    add_contents: impl FnOnce(&mut ValueComboUi<'_>) -> R,
) -> egui::InnerResponse<Option<R>> {
    let mut rect = ui.available_rect_before_wrap();
    rect.set_width(width);
    ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
        icon_text_dropdown_button_sized(ui, icon, label, Some(width), |ui| {
            value_dropdown_contents(ui, ui.spacing().combo_height, add_contents)
        })
    }).inner
}

/// An icon-and-text menu button `width` wide whatever its label, so a label
/// that changes never moves the buttons beside it. The menu is a plain one,
/// at least as wide as the button.
pub(in crate::app) fn fixed_width_icon_text_menu_button<R>(
    ui: &mut Ui,
    icon: ButtonIcon,
    label: &str,
    width: f32,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<Option<R>> {
    icon_text_dropdown_button_sized(ui, icon, label, Some(width), add_contents)
}

fn icon_text_dropdown_button_sized<R>(
    ui: &mut Ui,
    icon: ButtonIcon,
    label: &str,
    width: Option<f32>,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<Option<R>> {
    let button = match width {
        // A truncated label stops short of the chevron painted at the right.
        Some(width) => egui::Button::new(format!("     {label}"))
            .right_text(chevron_room(DROPDOWN_CHEVRON_INSET + BUTTON_ICON_SIZE / 2.0 - ui.spacing().button_padding.x))
            .min_size(Vec2::new(width, BUTTON_HEIGHT))
            .truncate(),
        None => egui::Button::new(format!("     {label}      ")),
    };
    let menu = if width.is_some() {
        let popup_id = dropdown_popup_id(ui, icon);
        let response = with_open_dropdown_visuals(ui, Some(popup_id), |ui| ui.add(button));
        let frame = Frame::menu(ui.style());
        let content_width = (response.rect.width() - frame.total_margin().sum().x).max(0.0);
        let mut anchor = response.clone();
        anchor.rect.min.x += frame.total_margin().left;
        let config = menu_config();
        let inner = egui::Popup::menu(&anchor)
            .id(popup_id)
            .close_behavior(config.close_behavior)
            .style(config.style.clone())
            .frame(frame)
            .width(response.rect.width())
            .info(
                egui::UiStackInfo::new(egui::UiKind::Menu)
                    .with_tag_value(egui::containers::menu::MenuConfig::MENU_CONFIG_TAG, config),
            )
            .show(|ui| {
                // The trigger stays fixed; the menu can grow for longer labels.
                ui.set_min_width(content_width);
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                add_contents(ui)
            });
        egui::InnerResponse::new(inner.map(|inner| inner.inner), response)
    } else {
        let (response, inner) = dropdown_menu_button(ui, icon, button, add_contents);
        egui::InnerResponse::new(inner.map(|inner| inner.inner), response)
    };
    let icon_rect = egui::Rect::from_center_size(
        egui::pos2(
            menu.response.rect.left() + 13.0,
            menu.response.rect.center().y,
        ),
        Vec2::splat(BUTTON_ICON_SIZE),
    );
    let chevron_rect = egui::Rect::from_center_size(
        egui::pos2(
            menu.response.rect.right() - DROPDOWN_CHEVRON_INSET,
            menu.response.rect.center().y,
        ),
        Vec2::splat(BUTTON_ICON_SIZE),
    );
    paint_button_icon_at(ui, icon, icon_rect, text_dark());
    paint_button_icon_at(ui, ButtonIcon::Down, chevron_rect, text_dark());
    menu
}

/// How far in from a dropdown trigger's right edge its chevron is centred.
const DROPDOWN_CHEVRON_INSET: f32 = 12.0;

/// A blank atom `width` wide at a trigger's right, keeping the room for an
/// arrow painted over the button afterwards, so a truncated label stops short
/// of it. A run of spaces kept the room only as wide as the font made it.
pub(in crate::app) fn chevron_room(width: f32) -> egui::Atom<'static> {
    egui::Atom::custom(egui::IdSalt::new("dropdown chevron room"), Vec2::new(width.max(0.0), 0.0))
}

/// An icon-and-text dropdown whose popup is anchored to the trigger's right
/// edge. Preview headers use this when their actions sit against the pane edge.
pub(in crate::app) fn right_aligned_icon_text_dropdown_button<R>(
    ui: &mut Ui,
    icon: ButtonIcon,
    label: &str,
    popup_width: f32,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<Option<R>> {
    // `popup_width` describes the content area set by the caller. Include the
    // menu frame margins when positioning so the visible outer edge, not just
    // the content edge, lands on the trigger's right edge.
    let menu_margin = Frame::menu(ui.style()).total_margin();
    let popup_outer_width = popup_width + menu_margin.left + menu_margin.right;
    let menu = aligned_menu_custom_button(
        ui,
        icon,
        egui::Button::new(format!("     {label}      ")),
        Some(popup_outer_width),
        add_contents,
    );
    let icon_rect = egui::Rect::from_center_size(
        egui::pos2(
            menu.response.rect.left() + 13.0,
            menu.response.rect.center().y,
        ),
        Vec2::splat(BUTTON_ICON_SIZE),
    );
    let chevron_rect = egui::Rect::from_center_size(
        egui::pos2(
            menu.response.rect.right() - DROPDOWN_CHEVRON_INSET,
            menu.response.rect.center().y,
        ),
        Vec2::splat(BUTTON_ICON_SIZE),
    );
    paint_button_icon_at(ui, icon, icon_rect, text_dark());
    paint_button_icon_at(ui, ButtonIcon::Down, chevron_rect, text_dark());
    menu
}

/// Header action menus sit against the right edge of their pane. Align their
/// popup's outer right edge to the trigger instead of using the usual left
/// edge anchor.
pub(in crate::app) fn right_aligned_icon_menu_button<R>(
    ui: &mut Ui,
    icon: ButtonIcon,
    tooltip: &str,
    popup_width: f32,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> egui::Response {
    let menu = aligned_menu_custom_button(
        ui,
        icon,
        egui::Button::new("").min_size(ICON_BUTTON_SIZE),
        Some(popup_width),
        add_contents,
    );
    let icon_rect =
        egui::Rect::from_center_size(menu.response.rect.center(), Vec2::splat(BUTTON_ICON_SIZE));
    paint_button_icon_at(ui, icon, icon_rect, text_dark());
    menu.response.on_hover_text(tooltip)
}

pub(in crate::app) fn paint_submenu_icon(ui: &Ui, response: &egui::Response, opens_left: bool) {
    let color = if ui.is_enabled() {
        text_dark()
    } else {
        ui.visuals().widgets.noninteractive.fg_stroke.color
    };
    let rect = egui::Rect::from_center_size(
        egui::pos2(response.rect.right() - 12.0, response.rect.center().y),
        Vec2::splat(16.0),
    );
    let icon = if opens_left {
        ButtonIcon::ListDropdownLeft
    } else {
        ButtonIcon::ListDropdownRight
    };
    let image = button_icon_image(ui, icon, color, 16.0);
    image.paint_at(ui, rect);
}

pub(in crate::app) fn right_opening_menu_button<R>(
    ui: &mut Ui,
    label: impl Into<egui::WidgetText>,
    popup_width: f32,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<Option<R>> {
    nested_menu_button(ui, label.into().text(), popup_width, false, add_contents)
}

pub(in crate::app) fn left_opening_menu_button<R>(
    ui: &mut Ui,
    label: &str,
    popup_width: f32,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> Option<R> {
    nested_menu_button(ui, label, popup_width, true, add_contents).inner
}

/// egui's own nested menu keeps child clicks in the parent menu hierarchy.
/// The earlier detached Area looked right but lost clicks when the parent
/// treated them as outside clicks.
fn nested_menu_button<R>(
    ui: &mut Ui,
    label: &str,
    popup_width: f32,
    opens_left: bool,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<Option<R>> {
    let original_visuals = ui.visuals().clone();
    let original_menu_spacing = ui.spacing().menu_spacing;
    if opens_left {
        let margin = Frame::menu(ui.style()).total_margin();
        let parent_width = ui.max_rect().width() + margin.left + margin.right;
        let child_width = popup_width + margin.left + margin.right;
        ui.spacing_mut().menu_spacing = -(parent_width + child_width + original_menu_spacing);
    }
    {
        let visuals = ui.visuals_mut();
        visuals.override_text_color = Some(Color32::TRANSPARENT);
        for widget in [
            &mut visuals.widgets.inactive,
            &mut visuals.widgets.hovered,
            &mut visuals.widgets.active,
            &mut visuals.widgets.open,
            &mut visuals.widgets.noninteractive,
        ] {
            widget.fg_stroke.color = Color32::TRANSPARENT;
        }
    }
    let text = egui::RichText::new(label).color(Color32::TRANSPARENT);
    let contents = |ui: &mut Ui| {
        ui.set_min_width(popup_width);
        add_contents(ui)
    };
    // Inside a menu this is a submenu, which takes that menu's config. On its
    // own it is a menu of its own and needs Baboon's: with egui 0.36's
    // default it closed on any click inside, its scrollbar included, so only
    // one item could be picked per opening.
    let menu = if egui::containers::menu::is_in_menu(ui) {
        ui.menu_button(text, contents)
    } else {
        let (response, inner) = egui::containers::menu::MenuButton::new(text)
            .config(menu_config())
            .ui(ui, contents);
        egui::InnerResponse::new(inner.map(|inner| inner.inner), response)
    };
    *ui.visuals_mut() = original_visuals;
    ui.spacing_mut().menu_spacing = original_menu_spacing;
    let color = if ui.is_enabled() {
        text_dark()
    } else {
        ui.visuals().widgets.noninteractive.fg_stroke.color
    };
    ui.painter().text(
        egui::pos2(
            menu.response.rect.left() + 8.0,
            menu.response.rect.center().y,
        ),
        Align2::LEFT_CENTER,
        label,
        egui::TextStyle::Button.resolve(ui.style()),
        color,
    );
    paint_submenu_icon(ui, &menu.response, opens_left);
    menu
}

#[cfg(test)]
fn button_icon_uri_for_pixels_per_point(
    icon: ButtonIcon,
    color: Color32,
    pixels_per_point: f32,
) -> String {
    button_icon_uri_for_pixels_per_point_and_size(icon, color, pixels_per_point, BUTTON_ICON_SIZE)
}

fn button_icon_uri_for_pixels_per_point_and_size(
    icon: ButtonIcon,
    color: Color32,
    pixels_per_point: f32,
    size: f32,
) -> String {
    let dpi = icon_dpi_bucket(pixels_per_point);
    let pixels = (size * pixels_per_point).round().max(1.0) as u32;
    format!(
        "bytes://baboon_button_icons/{:?}-{:02x}{:02x}{:02x}{:02x}-dpi{dpi}-{pixels}px{}.svg",
        icon,
        color.r(),
        color.g(),
        color.b(),
        color.a(),
        icon_backdrop().map_or(String::new(), |on| format!("-on{:02x}{:02x}{:02x}", on.r(), on.g(), on.b()))
    )
}

/// `color` as an SVG's `#rrggbb`. Its alpha is dropped, so a colour that may
/// be see-through goes through [`icon_ink`] first.
fn svg_color(color: Color32) -> String {
    format!("#{:02x}{:02x}{:02x}", color.r(), color.g(), color.b())
}

fn icon_dpi_bucket(pixels_per_point: f32) -> u32 {
    (pixels_per_point * 100.0).round().max(1.0) as u32
}

std::thread_local! {
    static MONO: IconSvgCache = std::cell::RefCell::new(HashMap::new());
    static COLORIZED: ThemedIconSvgCache = std::cell::RefCell::new(HashMap::new());
}

/// Drops every cached icon texture, for a theme that changed colours. Each is
/// keyed by its colour, so after a change none would be asked for again, yet
/// each stayed until 600 passes without use swept it out; dragging a colour
/// in the Theme Editor piled up a set per step.
pub(super) fn forget_icon_textures(ctx: &egui::Context) {
    let id = egui::Id::unique("baboon_icon_textures");
    ctx.data_mut(|data| data.remove::<IconTextures>(id));
}

/// Empties the recoloured button-icon SVGs, for a theme that changed colours.
/// The textures made from them go with [`forget_icon_textures`].
pub(super) fn forget_button_icon_svgs() {
    MONO.with(|cache| cache.borrow_mut().clear());
    COLORIZED.with(|cache| cache.borrow_mut().clear());
}

#[cfg(test)]
mod tests {
    //! Icon recolouring, and how the icon buttons and menus behave.

    use super::*;

    #[test]
    fn a_destructive_accent_fills_red_at_neutral_opacities_and_draws_its_icon_in_one_color() {
        let accent = ButtonAccent::Destructive;
        assert!(
            button_icon_svg(ButtonIcon::Garbage).contains("#EB4747"),
            "the accent is the icon's own red"
        );
        assert_eq!(accent.color(), Color32::from_rgb(0xEB, 0x47, 0x47));
        for alpha in [ACCENT_IDLE_ALPHA, ACCENT_HOVER_ALPHA] {
            assert_eq!(accent.fill(alpha).a(), alpha);
        }
        assert_eq!(
            (ACCENT_IDLE_ALPHA, ACCENT_HOVER_ALPHA),
            (64, 128),
            "25% idle, 50% hovered"
        );
        let uri = mono_icon_uri(
            &egui::Context::default(),
            ButtonIcon::Garbage,
            Color32::WHITE,
        );
        assert!(uri.ends_with(".svg"), "egui loads it as an SVG: {uri}");
        assert_ne!(
            uri,
            button_icon_uri(
                &egui::Context::default(),
                ButtonIcon::Garbage,
                Color32::WHITE,
                BUTTON_ICON_SIZE
            )
        );
        let white = Color32::WHITE;
        let svg = String::from_utf8(mono_icon_bytes(ButtonIcon::Garbage, white).to_vec()).unwrap();
        assert!(!svg.contains("#EB4747"));
        assert!(svg.contains("#ffffff"));
    }

    /// The accent button draws its icon wholly in the ink, whatever colours
    /// the asset carries: Replace's arrow is a yellow no fixed list named.
    #[test]
    fn an_accent_icon_keeps_no_colour_but_its_ink() {
        let ink = Color32::from_rgb(1, 2, 3);
        for icon in [ButtonIcon::Garbage, ButtonIcon::Replace] {
            let svg = String::from_utf8(mono_icon_bytes(icon, ink).to_vec()).unwrap();
            assert_eq!(hex_colors(&svg), vec!["#010203"], "{icon:?} keeps a colour of its own");
        }
        assert!(button_icon_svg(ButtonIcon::Replace).contains("#FFD138"));
    }

    /// A see-through theme colour recolours an icon in its straight colour,
    /// with its alpha left for the tint: white at half opacity is white
    /// faded, not an opaque grey.
    #[test]
    fn a_see_through_icon_colour_is_written_straight_and_tinted_by_its_alpha() {
        let half_white = Color32::from_rgba_unmultiplied(255, 255, 255, 128);
        assert_eq!(icon_ink(half_white), (Color32::WHITE, Color32::from_white_alpha(128)));
        assert_eq!(svg_color(icon_ink(half_white).0), "#ffffff");
        let opaque = Color32::from_rgb(17, 34, 51);
        assert_eq!(icon_ink(opaque), (opaque, Color32::WHITE));
    }

    #[test]
    fn tab_close_uses_the_current_color_while_clear_keeps_its_destructive_color() {
        let color=Color32::from_rgb(17,34,51);
        assert_eq!(icon_color(ButtonIcon::CloseTab,color),color);
        let svg=recolored_icon_svg(ButtonIcon::CloseTab,color);
        assert!(svg.contains("#112233"));assert!(!svg.contains("#EB4747"));
        assert!(recolored_icon_svg(ButtonIcon::Clear,color).contains("#EB4747"));
    }

    #[test]
    fn dropdown_triggers_share_open_styling_without_moving_their_contents() {
        for kind in 0..6 {
            let ctx = egui::Context::default();
            ctx.set_global_style(foundation_style());
            let open_fill = Color32::from_rgb(47, 88, 131);
            ctx.global_style_mut(|style| {
                style.visuals.widgets.open.bg_fill = open_fill;
                style.visuals.widgets.open.bg_stroke = Stroke::new(2.0, Color32::WHITE);
            });
            let picker_id = egui::Id::unique("block_picker_open_style");
            let frame = || {
                let mut trigger = None;
                let output = crate::app::run_ui_test(&ctx, Default::default(), |ui| {
                    let response = match kind {
                        0 => text_dropdown_button(ui, "Pick", None, |ui| { ui.label("Menu item"); }).response,
                        1 => icon_text_dropdown_button(ui, ButtonIcon::Other, "Pick", |ui| { ui.label("Menu item"); }).response,
                        2 => fixed_width_icon_text_dropdown_button(ui, ButtonIcon::Other, "Pick", 180.0, |ui| { ui.label("Menu item"); }).response,
                        3 => icon_menu_button(ui, ButtonIcon::Other, "Pick", |ui| { ui.label("Menu item"); }),
                        4 => aligned_menu_button(ui, "Pick", |ui| { ui.label("Menu item"); }).response,
                        _ => {
                            let response = crate::app::editor::fields::picker_button(ui, picker_id, "Pick", Some(3), 180.0, text_dark(), true);
                            egui::Popup::from_response(&response).id(picker_id).open_memory(None).show(|ui| { ui.label("Menu item"); });
                            response
                        }
                    };
                    trigger = Some(response);
                });
                let trigger = trigger.unwrap();
                let open_background = output.shapes.iter().any(|shape| matches!(&shape.shape,
                    egui::Shape::Rect(rect) if rect.rect.contains(trigger.rect.center()) && rect.fill == open_fill));
                let text_pos = output.shapes.iter().find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text().trim() == "Pick" => Some(text.pos), _ => None,
                });
                (trigger, open_background, text_pos)
            };
            frame();
            let idle = frame();
            assert!(!idle.1);
            // Dropdowns open by the scope-based id they were drawn with; the
            // others by egui's own id for their response.
            let popup_id = if kind == 5 {
                picker_id
            } else {
                ctx.data(|data| data.get_temp::<egui::Id>(super::last_dropdown_popup_id_key()))
                    .unwrap_or_else(|| egui::Popup::default_response_id(&idle.0))
            };
            egui::Popup::open_id(&ctx, popup_id);
            frame();
            let open = frame();
            assert!(open.1, "trigger kind {kind} uses the open palette with the pointer away");
            assert_eq!(open.0.rect, idle.0.rect, "opening must preserve the trigger bounds");
            assert_eq!(open.2, idle.2, "opening must preserve the label position");
            egui::Popup::close_id(&ctx, popup_id);
            assert!(!frame().1, "closing restores the normal palette");
        }
    }

    /// A dropdown's menu keeps its id when a row appears above it in the
    /// same scope, where the button's automatic id would shift; two alike in
    /// one scope still get ids of their own.
    #[test]
    fn a_dropdown_menu_id_survives_a_row_appearing_above_it() {
        let ctx = egui::Context::default();
        let mut seen = Vec::new();
        for rows_above in [0, 3] {
            let mut ids = None;
            let _ = crate::app::run_ui_test(&ctx, Default::default(), |ui| {
                for row in 0..rows_above {
                    ui.label(format!("row {row}"));
                }
                ids = Some((
                    dropdown_popup_id(ui, ButtonIcon::Down),
                    dropdown_popup_id(ui, ButtonIcon::Down),
                ));
            });
            seen.push(ids.unwrap());
        }
        assert_eq!(seen[0], seen[1], "rows above do not move the menu");
        assert_ne!(seen[0].0, seen[0].1, "two alike in one scope are told apart");
    }

    #[test]
    fn marker_view_icon_keeps_its_blue_color() {
        let svg = recolored_icon_svg(ButtonIcon::Markers, Color32::from_rgb(1, 2, 3));
        assert!(svg.contains("#00B2FF"), "View marker artwork must retain its original blue");
    }

    /// Light mode darkens a button icon's own washed-out colours (Add's
    /// green, Favorite's yellow) and leaves one that already reads.
    #[test]
    fn light_mode_darkens_a_button_icons_own_colors() {
        let backdrop = [235, 229, 224];
        for faint in ["#7EEB47", "#FFD138", "#47AEEB"] {
            assert_ne!(darken_for_light_mode(faint, backdrop).to_uppercase(), faint);
        }
        assert_eq!(darken_for_light_mode("#1C1815", backdrop), "#1c1815");
    }

    /// A recoloured button icon in a light theme has its own colours
    /// darkened and its ink left as given, even an ink too faint to read on
    /// the backdrop; in a dark theme its own colours stay as drawn.
    #[test]
    fn a_light_theme_darkens_a_button_icons_own_colours_but_not_its_ink() {
        let faint_ink = Color32::from_rgb(200, 200, 200);
        assert!(button_icon_svg(ButtonIcon::Open).contains("#47AEEB"));
        assert!(button_icon_svg(ButtonIcon::Open).contains("currentColor"));
        with_built_in(themes::BuiltIn::Light, || {
            let svg = colorized_icon_svg(ButtonIcon::Open, faint_ink);
            assert!(!svg.contains("#47AEEB"), "the icon's blue is darkened: {svg}");
            assert!(svg.contains("#c8c8c8"), "the ink is left as given: {svg}");
        });
        with_built_in(themes::BuiltIn::Dark, || {
            let svg = colorized_icon_svg(ButtonIcon::Open, faint_ink);
            assert!(svg.contains("#47AEEB"), "dark mode keeps the icon's blue: {svg}");
        });
    }

    #[test]
    fn colorized_icon_replaces_current_color() {
        for icon in [ButtonIcon::Open, ButtonIcon::MarkersLookup, ButtonIcon::MaterialsLookup] {
            let svg = colorized_icon_svg(icon, Color32::from_rgb(1, 2, 3));
            assert!(svg.contains("#010203"));
            assert!(!svg.contains("currentColor"));
        }
        // Materials Lookup's green is where its ink goes, so it takes the
        // colour as well.
        assert!(button_icon_svg(ButtonIcon::MaterialsLookup).contains("#60DF20"));
        let svg = colorized_icon_svg(ButtonIcon::MaterialsLookup, Color32::from_rgb(1, 2, 3));
        assert!(!svg.contains("#60DF20"));
    }

    /// Painting an icon again hands egui the bytes made the first time, not
    /// a fresh recoloring: icons are painted on every frame.
    #[test]
    fn a_colorized_icon_is_made_once_per_color() {
        let shared = |color| match colorized_icon_bytes(ButtonIcon::Open, color) {
            egui::load::Bytes::Shared(bytes) => bytes,
            egui::load::Bytes::Static(_) => panic!("a recolored icon is not static"),
        };
        let first = shared(Color32::from_rgb(1, 2, 3));
        assert_eq!(
            &*first,
            colorized_icon_svg(ButtonIcon::Open, Color32::from_rgb(1, 2, 3)).as_bytes()
        );
        assert!(Arc::ptr_eq(&first, &shared(Color32::from_rgb(1, 2, 3))));
        let other = shared(Color32::from_rgb(4, 5, 6));
        assert!(!Arc::ptr_eq(&first, &other));
        assert!(std::str::from_utf8(&other).unwrap().contains("#040506"));
    }

    #[test]
    fn submenu_directions_use_distinct_assets() {
        assert_ne!(
            button_icon_svg(ButtonIcon::ListDropdownLeft),
            button_icon_svg(ButtonIcon::ListDropdownRight)
        );
    }

    #[test]
    fn button_icon_uri_changes_with_pixels_per_point() {
        let low = button_icon_uri_for_pixels_per_point(ButtonIcon::Open, Color32::WHITE, 1.0);
        let high = button_icon_uri_for_pixels_per_point(ButtonIcon::Open, Color32::WHITE, 2.0);
        assert_ne!(low, high);
        assert!(low.contains("dpi100"));
        assert!(high.contains("dpi200"));
    }

    #[test]
    fn button_icon_uri_changes_with_rendered_size() {
        let small = button_icon_uri_for_pixels_per_point_and_size(
            ButtonIcon::FolderOpen,
            Color32::WHITE,
            1.0,
            16.0,
        );
        let large = button_icon_uri_for_pixels_per_point_and_size(
            ButtonIcon::FolderOpen,
            Color32::WHITE,
            1.0,
            32.0,
        );
        assert_ne!(small, large);
        assert!(large.contains("32px"));
    }

    #[test]
    fn fixed_language_trigger_has_a_content_sized_popup_with_trigger_width_as_minimum() {
        for longest in ["French","Chinese (Traditional)"] {
            let ctx=egui::Context::default();
            crate::app::Baboon::configure_context(&ctx);
            let mut trigger=egui::Rect::NOTHING;
            let mut popup_width=0.0_f32;
            let mut needed_width=0.0_f32;
            let mut time=0.0;
            let mut frame=|events:Vec<egui::Event>| {
                time+=0.1;
                crate::app::run_ui_test(&ctx,egui::RawInput {
                    screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,Vec2::new(800.0,600.0))),
                    events,time:Some(time),..Default::default()
                },|ui| {
                    trigger=fixed_width_icon_text_dropdown_button(ui,ButtonIcon::Localization,"English",120.0,|ui| {
                        let font=TextStyle::Button.resolve(ui.style());
                        needed_width=ui.painter().layout_no_wrap(longest.into(),font,text_dark()).size().x
                            +2.0*ui.spacing().button_padding.x;
                        let _ = ui.selectable_label(false,"English");
                        let _ = ui.selectable_label(false,longest);
                        popup_width=ui.min_rect().width()+Frame::menu(ui.style()).total_margin().sum().x;
                        assert!(ui.min_rect().width()>=needed_width,"menu must fit the full language name");
                    }).response.rect;
                });
                trigger
            };
            frame(vec![]);
            let at=frame(vec![]).center();
            frame(vec![egui::Event::PointerMoved(at)]);
            for pressed in [true,false] {frame(vec![egui::Event::PointerButton {
                pos:at,button:egui::PointerButton::Primary,pressed,modifiers:Default::default(),
            }]);}
            for _ in 0..3 {frame(vec![]);}
            assert!((trigger.width()-120.0).abs()<0.1,"long entries must not resize the trigger");
            assert!(popup_width>=120.0,"short entries keep the trigger-width minimum");
            if longest.contains("Traditional") {assert!(popup_width>120.0,"long languages expand the popup");}
        }
    }

    /// A fixed-width trigger keeps room for its chevron, so a label too long
    /// for it is cut short of the chevron rather than running under it.
    #[test]
    fn a_truncated_fixed_width_label_stops_short_of_the_chevron() {
        let ctx = egui::Context::default();
        crate::app::Baboon::configure_context(&ctx);
        let mut trigger = egui::Rect::NOTHING;
        let mut label_right = None;
        for pass in 0..3 {
            let output = crate::app::run_ui_test(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(800.0, 600.0))),
                    time: Some(f64::from(pass) * 0.1),
                    ..Default::default()
                },
                |ui| {
                    trigger = fixed_width_icon_text_dropdown_button(
                        ui,
                        ButtonIcon::Localization,
                        "Chinese (Traditional)",
                        120.0,
                        |_| {},
                    )
                    .response
                    .rect;
                },
            );
            label_right = output.shapes.iter().find_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) if text.galley.text().trim_start().starts_with("Chin") => {
                    Some(text.galley.rect.translate(text.pos.to_vec2()).right())
                }
                _ => None,
            });
        }
        let label_right = label_right.expect("the label is painted");
        let chevron_left = trigger.right() - DROPDOWN_CHEVRON_INSET - BUTTON_ICON_SIZE / 2.0;
        assert!(
            label_right <= chevron_left + 0.5,
            "the label ends at {label_right}, under the chevron from {chevron_left}"
        );
    }

    /// A menu opened from a button of its own stays open when an item in it
    /// is clicked, as every Baboon menu does, so several can be picked in one
    /// opening. With egui 0.36's default it closed on any click inside.
    #[test]
    fn a_standalone_menu_stays_open_after_a_pick() {
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::app::foundation_fonts());
        let mut picks = 0;
        let mut time = 0.0;
        let mut frame = |events: Vec<egui::Event>, picks: &mut i32| -> Vec<(String, egui::Rect)> {
            time += 0.1;
            let output = crate::app::run_ui_test(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(800.0, 600.0))),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        right_opening_menu_button(ui, "Add", 200.0, |ui| {
                            for item in ["first item", "second item"] {
                                if ui.button(item).clicked() {
                                    *picks += 1;
                                }
                            }
                        });
                    });
                },
            );
            output
                .shapes
                .iter()
                .filter_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(text) => Some((text.galley.text().to_owned(), text.galley.rect.translate(text.pos.to_vec2()))),
                    _ => None,
                })
                .collect()
        };
        fn click(
            frame: &mut impl FnMut(Vec<egui::Event>, &mut i32) -> Vec<(String, egui::Rect)>,
            at: egui::Pos2,
            picks: &mut i32,
        ) -> Vec<(String, egui::Rect)> {
            for step in 1..=3 {
                frame(vec![egui::Event::PointerMoved(at - egui::vec2(0.0, 3.0 - step as f32))], picks);
            }
            for pressed in [true, false] {
                frame(
                    vec![egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE }],
                    picks,
                );
            }
            frame(Vec::new(), picks)
        }
        let find = |shown: &[(String, egui::Rect)], text: &str| shown.iter().find(|(shown, _)| shown == text).map(|(_, rect)| rect.center());
        frame(Vec::new(), &mut picks);
        let shown = frame(Vec::new(), &mut picks);
        let button = find(&shown, "Add").expect("the menu button");
        let shown = click(&mut frame, button, &mut picks);
        let first = find(&shown, "first item").expect("the menu opened");
        let shown = click(&mut frame, first, &mut picks);
        assert_eq!(picks, 1);
        assert!(find(&shown, "second item").is_some(), "the menu is still open");
    }

    /// A cached icon keeps its texture after a text button showing the same
    /// icon comes and goes, as the shader editor's Clear button does when a
    /// color picker's "Cancel" closes. The button sizes its image at a second
    /// size hint of the same URI, and once it is gone egui's loader frees
    /// every size of that URI nobody asked for in the last pass; with only an
    /// id cached, the icon painted nothing from then on.
    #[test]
    fn a_cached_icon_survives_a_text_button_with_the_same_icon_closing() {
        let ctx = egui::Context::default();
        egui_extras::install_image_loaders(&ctx);
        let mut painted = Vec::new();
        let mut freed = Vec::new();
        for pass in 0..6 {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(400.0, 300.0))),
                    time: Some(pass as f64 / 60.0),
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        let rect = egui::Rect::from_min_size(egui::pos2(20.0, 20.0), Vec2::splat(BUTTON_ICON_SIZE));
                        paint_button_icon_at(ui, ButtonIcon::Clear, rect, destructive_icon());
                        if (1..3).contains(&pass) {
                            ui.add_space(40.0);
                            icon_text_button(ui, ButtonIcon::Clear, "Cancel", true);
                        }
                    });
                },
            );
            freed.extend(output.textures_delta.free.iter().copied());
            output.textures_delta.clear();
            let icon_textures = ctx.data(|data| {
                data.get_temp::<IconTextures>(egui::Id::unique("baboon_icon_textures")).unwrap_or_default()
            });
            painted.extend(icon_textures.0.values().map(|(texture, _)| texture.id()));
        }
        painted.dedup();
        assert_eq!(painted.len(), 1, "one texture for the one cached icon: {painted:?}");
        assert!(!freed.contains(&painted[0]), "the cached icon's texture was freed: {freed:?}");
        assert!(ctx.tex_manager().read().meta(painted[0]).is_some());
    }
}
