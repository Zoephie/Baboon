//! Baboon colors, typography, spacing, and reusable egui style helpers.

use super::*;

/// Match the content inset of neighboring menu buttons without shifting tables.
pub(in crate::app) fn menu_control_margin(ui: &Ui) -> egui::Margin {
    let inset = if egui::containers::menu::is_in_menu(ui) {
        ui.spacing().button_padding.x.round() as i8
    } else {
        0
    };
    egui::Margin::symmetric(inset, 0)
}

/// Shared dimensions for ordinary, single-line application buttons.
pub(in crate::app) const BUTTON_HEIGHT: f32 = 24.0;
pub(in crate::app) const BUTTON_ICON_SIZE: f32 = 16.0;
pub(in crate::app) const ICON_BUTTON_SIZE: Vec2 = Vec2::new(24.0, 24.0);
/// Horizontal inset for text-only buttons. Icon-only buttons use their fixed
/// 24×24 frame, leaving four points around the 16×16 glyph.
pub(in crate::app) const BUTTON_TEXT_PADDING_X: f32 = 8.0;

/// Shared full-width menu row styling for action menus and value pickers.
pub(in crate::app) fn style_list_menu(ui: &mut Ui) {
    ui.spacing_mut().item_spacing = Vec2::new(0.0, 1.0);
    ui.spacing_mut().button_padding = Vec2::new(8.0, 4.0);
    ui.spacing_mut().interact_size.y = 28.0;
    ui.visuals_mut().override_text_color = Some(text_dark());
    ui.visuals_mut().widgets.inactive.bg_fill = Color32::TRANSPARENT;
    ui.visuals_mut().widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
    ui.visuals_mut().widgets.hovered.bg_fill = context_menu_hover();
    ui.visuals_mut().widgets.hovered.weak_bg_fill = context_menu_hover();
    ui.visuals_mut().widgets.hovered.bg_stroke = Stroke::NONE;
    ui.visuals_mut().widgets.active.bg_fill = context_menu_hover();
    ui.visuals_mut().widgets.active.weak_bg_fill = context_menu_hover();
    ui.visuals_mut().widgets.active.bg_stroke = Stroke::NONE;
}
/// Visual separation between an icon and its label: two points of spacing
/// plus the label's four-point inner inset from the design specification.
pub(in crate::app) const BUTTON_ICON_TEXT_GAP: f32 = 6.0;
pub(in crate::app) const ALPHA_CHECKER_TILE_SIZE: usize = 4;
pub(in crate::app) const ALPHA_CHECKER_LIGHT_RGBA: [u8; 4] = [255, 255, 255, 13];
pub(in crate::app) const ALPHA_CHECKER_DARK_RGBA: [u8; 4] = [0, 0, 0, 13];

/// Join a header/footer fill to its enclosing frame without separately
/// antialiasing an inset curve against the frame's border. Paint fill and
/// border together at the outer radius, behind the band's controls.
pub(in crate::app) fn paint_frame_band(
    ui: &Ui,
    background: egui::layers::ShapeIdx,
    inner: egui::Rect,
    mut radius: egui::CornerRadius,
    stroke: Stroke,
    fill: Color32,
    header: bool,
) {
    let mut outer = inner.expand2(Vec2::new(stroke.width, 0.0));
    if header {
        outer.min.y -= stroke.width;
        radius.sw = 0;
        radius.se = 0;
    } else {
        outer.max.y += stroke.width;
        radius.nw = 0;
        radius.ne = 0;
    }
    // Move the joined edge beyond the clip, so it adds no horizontal border
    // between the band and the body.
    let mut shape_rect = outer;
    if header { shape_rect.max.y += stroke.width + 1.0; }
    else { shape_rect.min.y -= stroke.width + 1.0; }
    let clip = outer.intersect(ui.clip_rect().expand(stroke.width)).intersect(ui.ctx().content_rect());
    let shape = egui::epaint::RectShape::new(shape_rect, radius, fill, stroke, egui::StrokeKind::Inside);
    ui.ctx().graphics_mut(|graphics| {
        graphics.entry(ui.layer_id()).mutate_shape(background, |paint| {
            paint.clip_rect = clip;
            paint.shape = shape.into();
        });
    });
}

/// A popup's bottom action band, matching its header and reaching the window
/// frame while retaining padded, normally laid out controls.
pub(in crate::app) fn popup_footer<R>(
    ui: &mut Ui,
    contents: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<R> {
    let margin = ui.spacing().window_margin;
    // The band includes the window's side and bottom margins. Count those
    // toward the padding rather than adding them a second time below buttons.
    let padding = 8.max(margin.left).max(margin.right).max(margin.bottom);
    let inset = egui::Margin {
        left: padding - margin.left,
        right: padding - margin.right,
        top: padding,
        bottom: padding - margin.bottom,
    };
    let width = ui.available_width().max(ui.min_rect().right() - ui.next_widget_position().x);
    let fill = ui.painter().add(egui::Shape::Noop);
    let footer = egui::Frame::NONE
        .inner_margin(inset)
        .show(ui, |ui| {
            ui.set_min_width((width - inset.sum().x).max(0.0));
            // A direct with_layout(right_to_left(...)) otherwise takes all
            // remaining popup height. Give action layouts a content-sized row;
            // taller controls still expand it naturally.
            ui.horizontal(contents).inner
        });
    let mut band = footer.response.rect;
    band.min.x -= f32::from(margin.left);
    band.max.x += f32::from(margin.right);
    band.max.y += f32::from(margin.bottom);
    // The content clip normally excludes the window's padding. Only the
    // background painter reaches into it, leaving control clipping intact.
    let mut background_ui = ui.new_child(egui::UiBuilder::new().max_rect(footer.response.rect));
    let extra = f32::from(margin.left.max(margin.right).max(margin.bottom))
        + ui.visuals().window_stroke.width;
    background_ui.set_clip_rect(ui.clip_rect().expand(extra).intersect(ui.ctx().content_rect()));
    paint_frame_band(&background_ui, fill, band, ui.visuals().window_corner_radius,
        ui.visuals().window_stroke, foundation_block_bar(), false);
    footer
}

/// The side margins of a window laid out flush to its header and footer
/// bands: padded at the sides, none above or below. Both the window's frame
/// and its `window_margin` take it, so [`window_footer_band`] reaches the
/// frame's edges.
pub(in crate::app) const WINDOW_SIDE_MARGIN: egui::Margin =
    egui::Margin { left: 20, right: 20, top: 0, bottom: 0 };

/// A [`WINDOW_SIDE_MARGIN`] window's frame.
pub(in crate::app) fn side_margin_window_frame(ctx: &egui::Context) -> egui::Frame {
    egui::Frame::window(&ctx.global_style()).inner_margin(WINDOW_SIDE_MARGIN)
}

/// A side-margined window's closing action row: `height` tall, laid out right
/// to left, on a band filled out through the window's side margins to its
/// frame, its bottom corners rounded as the window's.
///
/// Unlike [`popup_footer`], the row is the band: its controls sit centred in
/// `height` with the window's side margins as their padding.
pub(in crate::app) fn window_footer_band<R>(
    ui: &mut Ui,
    height: f32,
    contents: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<R> {
    ui.allocate_ui_with_layout(
        Vec2::new(ui.available_width(), height),
        egui::Layout::right_to_left(egui::Align::Center),
        |ui| {
            let margin = ui.spacing().window_margin;
            let mut background = ui.max_rect();
            background.min.x -= f32::from(margin.left);
            background.max.x += f32::from(margin.right);
            let mut painter = ui.painter().clone();
            painter.set_clip_rect(background.intersect(ui.ctx().content_rect()));
            let mut rounding = ui.visuals().window_corner_radius;
            rounding.nw = 0;
            rounding.ne = 0;
            painter.rect_filled(background, rounding, foundation_block_bar());
            contents(ui)
        },
    )
}

/// The alpha checker's two-by-two tile texture, uploaded once per context
/// and drawn repeating: one textured rect where a swatch used to paint one
/// rect per 4-point tile.
fn alpha_checker_texture(ctx: &egui::Context) -> egui::TextureHandle {
    let id = egui::Id::unique("alpha_checker_texture");
    if let Some(texture) = ctx.data(|data| data.get_temp::<egui::TextureHandle>(id)) {
        return texture;
    }
    let size = ALPHA_CHECKER_TILE_SIZE * 2;
    let mut rgba = Vec::with_capacity(size * size * 4);
    for y in 0..size {
        for x in 0..size {
            let light = (x / ALPHA_CHECKER_TILE_SIZE + y / ALPHA_CHECKER_TILE_SIZE).is_multiple_of(2);
            rgba.extend_from_slice(if light {
                &ALPHA_CHECKER_LIGHT_RGBA
            } else {
                &ALPHA_CHECKER_DARK_RGBA
            });
        }
    }
    let texture = ctx.load_texture(
        "alpha_checker",
        egui::ColorImage::from_rgba_unmultiplied([size, size], &rgba),
        egui::TextureOptions::NEAREST_REPEAT,
    );
    ctx.data_mut(|data| data.insert_temp(id, texture.clone()));
    texture
}

/// The alpha checker over `rect`, its tiles counted from `anchor`: a swatch
/// anchors them at its own corner, the bitmap canvas at the screen's origin
/// so they never zoom or pan with the image.
pub(in crate::app) fn paint_alpha_checker_tiles(painter: &egui::Painter, rect: egui::Rect, anchor: egui::Pos2) {
    let period = (ALPHA_CHECKER_TILE_SIZE * 2) as f32;
    let uv = egui::Rect::from_min_max(
        ((rect.min - anchor) / period).to_pos2(),
        ((rect.max - anchor) / period).to_pos2(),
    );
    painter.image(alpha_checker_texture(painter.ctx()).id(), rect, uv, Color32::WHITE);
}

/// A swatch's alpha checker: the editor background with the checker's tiles
/// over it, counted from the swatch's corner.
pub(in crate::app) fn paint_alpha_checkerboard(painter: &egui::Painter, rect: egui::Rect) {
    painter.rect_filled(rect, 0.0, editor_bg());
    paint_alpha_checker_tiles(painter, rect, rect.min);
}

/// egui's visuals for the installed theme, built once per theme change.
pub(in crate::app) fn foundation_visuals() -> egui::Visuals {
    #[cfg(test)]
    if themes::has_test_colors() {
        return build_foundation_visuals();
    }
    static BUILT: std::sync::Mutex<Option<(u64, egui::Visuals)>> = std::sync::Mutex::new(None);
    let generation = themes::generation();
    let mut built = BUILT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((at, visuals)) = built.as_ref()
        && *at == generation
    {
        return visuals.clone();
    }
    let visuals = build_foundation_visuals();
    *built = Some((generation, visuals.clone()));
    visuals
}

fn build_foundation_visuals() -> egui::Visuals {
    use themes::Token as T;
    let c = themes::color;
    let mut visuals = if is_dark_mode() {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    visuals.override_text_color = Some(c(T::Text));
    // A hovered or pressed widget keeps its size: grown a point on each
    // side, its edge was cut wherever it sat against a clip (a row, a
    // scroll area, a panel). A slider's handle is round, as in egui 0.29.
    visuals.widgets.hovered.expansion = 0.0;
    visuals.widgets.active.expansion = 0.0;
    visuals.handle_shape = egui::style::HandleShape::Circle;
    visuals.panel_fill = c(T::Background);
    visuals.window_fill = c(T::Background);
    visuals.faint_bg_color = c(T::RowBackground);
    visuals.extreme_bg_color = c(T::InputBackground);
    visuals.code.bg_color = c(T::CodeInlineBackground);
    visuals.hyperlink_color = c(T::LinkText);
    visuals.selection.bg_fill = c(T::Accent);
    visuals.selection.stroke = Stroke::new(1.0_f32, c(T::AccentBorder));
    visuals.widgets.noninteractive.bg_fill = c(T::RowBackground);
    visuals.widgets.noninteractive.bg_stroke.color = c(T::Separator);
    // Buttons and combo boxes paint `weak_bg_fill`; sliders and checkboxes
    // `bg_fill`, which a light theme keeps opaque so a slider's rail does not
    // show through its handle. An outline with no colour has no width.
    let outline = |stroke: &mut Stroke, token: T| {
        stroke.color = c(token);
        if stroke.color.a() != 0 {
            stroke.width = 1.0;
        }
    };
    let widgets = &mut visuals.widgets;
    for (widget, fill, weak, border) in [
        (
            &mut widgets.inactive,
            T::ControlBackground,
            T::ButtonBackground,
            T::ButtonBorder,
        ),
        (
            &mut widgets.hovered,
            T::ControlHover,
            T::ButtonHover,
            T::ButtonBorderHover,
        ),
        (
            &mut widgets.active,
            T::ControlActive,
            T::ButtonActive,
            T::ButtonBorderActive,
        ),
    ] {
        widget.bg_fill = c(fill);
        widget.weak_bg_fill = c(weak);
        outline(&mut widget.bg_stroke, border);
    }
    // An open combo box or menu button looks hovered.
    widgets.open.weak_bg_fill = c(T::ButtonHover);
    outline(&mut widgets.open.bg_stroke, T::ButtonBorderOpen);
    // Warnings and errors take the amber and red a field uses for an
    // unapplied or invalid value.
    visuals.warn_fg_color = c(T::StatusWarning);
    visuals.error_fg_color = c(T::StatusError);
    visuals.menu_corner_radius = egui::CornerRadius::same(5);
    visuals.window_stroke = Stroke::new(1.0_f32, c(T::GroupBorder));
    visuals
}

/// Match translucent button colors without showing the slider rail through
/// its handle. Resolve against the surface the controls are drawn on.
pub(in crate::app) fn opaque_widget_fills(visuals: &mut egui::Visuals, background: Color32) {
    visuals.widgets.inactive.bg_fill = background.blend(visuals.widgets.inactive.weak_bg_fill);
    visuals.widgets.hovered.bg_fill = background.blend(visuals.widgets.hovered.weak_bg_fill);
    visuals.widgets.active.bg_fill = background.blend(visuals.widgets.active.weak_bg_fill);
}

/// Consistent styling for empty text-input prompts without changing egui's
/// general weak-text color, which is also used by unrelated disabled UI.
pub(in crate::app) fn placeholder_text(text: impl Into<String>) -> RichText {
    RichText::new(text).color(text_dark().gamma_multiply(0.5))
}

/// Named family used for bold headers (egui has no font-weight API — bold is a
/// separate font). Falls back to the regular family when no bold font is found.
pub(in crate::app) const FOUNDATION_BOLD: &str = "foundation_bold";

/// Name of the last-resort face appended to every family for glyph coverage.
const GLYPH_FALLBACK: &str = "glyph_fallback";

/// Only map immutable system fonts. Files on writable volumes (including
/// user-installed fonts) must remain valid if replaced while the app runs.
#[cfg(target_os = "macos")]
fn system_font_mapping(path: &str) -> Option<memmap2::Mmap> {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::MetadataExt as _;
    if !path.starts_with("/System/Library/Fonts/") {
        return None;
    }
    let file = std::fs::File::open(path).ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() || metadata.dev() != std::fs::metadata("/").ok()?.dev() {
        return None;
    }
    let mut volume = std::mem::MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: query the open file, not a path that can be redirected
    // between the check and the mapping. fstatfs fills volume on success.
    let volume = unsafe {
        if libc::fstatfs(file.as_raw_fd(), volume.as_mut_ptr()) != 0 {
            return None;
        }
        volume.assume_init()
    };
    if volume.f_flags & libc::MNT_RDONLY as u32 == 0 {
        return None;
    }
    // SAFETY: the backing file is on the read-only macOS system volume.
    // OS updates replace the boot snapshot rather than mutating its files.
    unsafe { memmap2::Mmap::map(&file) }.ok()
}

fn system_font(path: &str) -> Option<std::sync::Arc<FontData>> {
    #[cfg(target_os = "macos")]
    if let Some(mapping) = system_font_mapping(path) {
        return Some(std::sync::Arc::new(FontData::from_blob(std::sync::Arc::new(mapping), 0)));
    }
    std::fs::read(path).ok().map(|bytes| std::sync::Arc::new(FontData::from_owned(bytes)))
}

/// System CJK faces are fallbacks, shared between contexts rather than reading
/// the large font collections again whenever a preview creates its own fonts.
fn cjk_font_fallbacks() -> &'static [(String, std::sync::Arc<FontData>)] {
    static FONTS: std::sync::OnceLock<Vec<(String, std::sync::Arc<FontData>)>> = std::sync::OnceLock::new();
    FONTS.get_or_init(|| {
        let mut loaded = std::collections::HashMap::new();
        [
            ("cjk_japanese", &[
                r"C:\Windows\Fonts\YuGothR.ttc",
                r"C:\Windows\Fonts\msgothic.ttc",
                "/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc",
                "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
                "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
            ][..]),
            ("cjk_chinese_simplified", &[
                r"C:\Windows\Fonts\msyh.ttc",
                r"C:\Windows\Fonts\simsun.ttc",
                "/System/Library/Fonts/PingFang.ttc",
                "/System/Library/Fonts/Supplemental/Songti.ttc",
                "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
                "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
            ][..]),
            ("cjk_chinese_traditional", &[
                r"C:\Windows\Fonts\msjh.ttc",
                r"C:\Windows\Fonts\mingliu.ttc",
                "/System/Library/Fonts/PingFang.ttc",
                "/System/Library/Fonts/Supplemental/Songti.ttc",
                "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
                "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
            ][..]),
            ("cjk_korean", &[
                r"C:\Windows\Fonts\malgun.ttf",
                "/System/Library/Fonts/AppleSDGothicNeo.ttc",
                "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
                "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
            ][..]),
        ].into_iter().filter_map(|(name, paths)| {
            let data = paths.iter().find_map(|&path| loaded.entry(path).or_insert_with(|| system_font(path)).clone())?;
            Some((name.to_owned(), data))
        }).collect()
    })
}

pub(in crate::app) fn foundation_fonts() -> FontDefinitions {
    // Read from disk once: the glyph fallback alone is some 22 MB on macOS,
    // and the test suite asks for the fonts about a hundred times. The face
    // data are shared `Arc`s, so a clone copies only the tables.
    static FONTS: std::sync::OnceLock<FontDefinitions> = std::sync::OnceLock::new();
    FONTS.get_or_init(read_foundation_fonts).clone()
}

fn read_foundation_fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    for path in [
        r"C:\Windows\Fonts\micross.ttf",
        r"C:\Windows\Fonts\tahoma.ttf",
        r"C:\Windows\Fonts\segoeui.ttf",
    ] {
        if let Ok(bytes) = std::fs::read(path) {
            fonts.font_data.insert(
                "foundation_ui".to_owned(),
                std::sync::Arc::new(FontData::from_owned(bytes)),
            );
            fonts
                .families
                .entry(FontFamily::Proportional)
                .or_default()
                .insert(0, "foundation_ui".to_owned());
            break;
        }
    }

    // Glyph fallback, appended *last* so it only supplies characters the fonts
    // above lack — the UI keeps the face it already had.
    //
    // Without it the default family on macOS and Linux is Ubuntu-Light plus the
    // two emoji fonts, and none of the three carry the arrows and geometric
    // shapes the UI uses: the modified-tag dot rendered as a tofu box. Windows
    // never showed it, because Segoe/Tahoma above is inserted at index 0 and
    // has them all.
    for path in [
        // Verified to carry every glyph the UI uses that the defaults miss.
        "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
        "/System/Library/Fonts/Apple Symbols.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/truetype/noto/NotoSansSymbols2-Regular.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
        r"C:\Windows\Fonts\seguisym.ttf",
    ] {
        let Some(data) = system_font(path) else {
            continue;
        };
        fonts.font_data.insert(GLYPH_FALLBACK.to_owned(), data);
        for family in [FontFamily::Proportional, FontFamily::Monospace] {
            fonts
                .families
                .entry(family)
                .or_default()
                .push(GLYPH_FALLBACK.to_owned());
        }
        break;
    }

    // The default Latin and symbol faces do not cover Japanese kana, Chinese
    // ideographs or Korean Hangul. Include fallbacks for editable text as well
    // as labels; the bold family below inherits the same coverage.
    for (name, data) in cjk_font_fallbacks() {
        fonts.font_data.insert(name.clone(), data.clone());
        for family in [FontFamily::Proportional, FontFamily::Monospace] {
            fonts.families.entry(family).or_default().push(name.clone());
        }
    }

    // Bold face for headers (Foundation uses FontWeight=Bold). Try common
    // system bold fonts across platforms; gracefully degrade to the regular
    // family if none are present so the named family is always valid.
    let bold_loaded = [
        r"C:\Windows\Fonts\segoeuib.ttf",
        r"C:\Windows\Fonts\tahomabd.ttf",
        r"C:\Windows\Fonts\arialbd.ttf",
        "/System/Library/Fonts/Supplemental/Arial Bold.ttf",
        "/System/Library/Fonts/Supplemental/Tahoma Bold.ttf",
        "/Library/Fonts/Arial Bold.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
    ]
    .iter()
    .any(|path| match system_font(path) {
        Some(data) => {
            fonts.font_data.insert(FOUNDATION_BOLD.to_owned(), data);
            true
        }
        None => false,
    });

    let regular = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    let mut bold_family = Vec::new();
    if bold_loaded {
        bold_family.push(FOUNDATION_BOLD.to_owned());
    }
    bold_family.extend(regular); // glyph fallback (and the whole family if no bold)
    fonts
        .families
        .insert(FontFamily::Name(FOUNDATION_BOLD.into()), bold_family);

    fonts
}

/// A bold [`FontId`] at `size`, for headers. Renders bold where a system bold
/// font was found, otherwise regular weight.
pub(in crate::app) fn bold_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(FOUNDATION_BOLD.into()))
}

pub(in crate::app) fn foundation_style() -> egui::Style {
    let mut style = egui::Style::default();
    style
        .text_styles
        .insert(TextStyle::Heading, FontId::proportional(17.0));
    style
        .text_styles
        .insert(TextStyle::Body, FontId::proportional(12.0));
    style
        .text_styles
        .insert(TextStyle::Button, FontId::proportional(12.0));
    style
        .text_styles
        .insert(TextStyle::Small, FontId::proportional(10.0));
    style
        .text_styles
        .insert(TextStyle::Monospace, FontId::proportional(12.0));
    style.spacing.item_spacing = Vec2::new(4.0, 3.0);
    style.spacing.button_padding = Vec2::new(BUTTON_TEXT_PADDING_X, 2.0);
    style.spacing.icon_spacing = BUTTON_ICON_TEXT_GAP;
    // egui uses `interact_size` as the floor for ordinary controls. Keeping
    // the vertical floor here makes text, icon, and image+text buttons align;
    // dense custom-painted editor cells continue to use their explicit sizes.
    style.spacing.interact_size.y = BUTTON_HEIGHT;
    // egui 0.36 changed these defaults; Baboon keeps egui 0.29's: animations
    // (collapsing, fades, scroll) a twelfth of a second rather than a fifth,
    // scroll areas without a fade at their edges, and window edges that grab
    // for a resize five points out rather than three.
    style.animation_time = 1.0 / 12.0;
    style.spacing.scroll.fade.strength = 0.0;
    style.interaction.resize_grab_radius_side = 5.0;
    style
}

/// The cell margin that lays an `egui_extras` table out as egui 0.37 did.
///
/// Until 0.38 a table put `item_spacing` between its cells and nothing
/// inside them, and its stripes, hover and selection reached half that
/// spacing past each cell. 0.38 pads every cell with
/// `TableStyle::cell_margin` instead (4 × 2 points by default, so rows grew
/// and columns spread out). Half of `ui`'s `item_spacing` on each side keeps
/// the old distances between cells, and the fills where they were. Pair it
/// with `.edge_margin(false)` so the edge cells' contents stay on the table's
/// edges, where 0.37 drew them, rather than moving in by the margin.
pub(in crate::app) fn table_cell_margin(ui: &Ui) -> egui::Margin {
    // Odd spacings are split as egui's `Grid` splits them, so the total stays the same.
    let spacing = ui.spacing().item_spacing.round();
    let half = (spacing * 0.5).floor();
    egui::Margin {
        left: half.x as i8,
        right: (spacing.x - half.x) as i8,
        top: half.y as i8,
        bottom: (spacing.y - half.y) as i8,
    }
}

/// What a window adds around its content: frame margins, stroke and, with a
/// title bar, the title bar. egui 0.29 sized a window by its content; egui
/// 0.36 sizes it by everything it covers. Every window size in Baboon was
/// picked for the content, so [`window_size`] and friends add this back.
fn window_chrome(ctx: &egui::Context, title_bar: bool) -> Vec2 {
    let style = ctx.global_style();
    let frame = Frame::window(&style);
    let mut chrome = frame.total_margin().sum();
    if title_bar {
        // The title row: a heading-font line inside the window margin, then
        // the title frame's own bottom edge.
        let heading =
            ctx.fonts_mut(|fonts| fonts.row_height(&TextStyle::Heading.resolve(&style)));
        let title_edge = frame.inner_margin(0).total_margin().bottom;
        chrome.y += heading + frame.inner_margin.sum().y + title_edge;
    }
    chrome.ceil()
}

/// The outer size egui 0.36 wants for a window whose content is `content`.
pub(in crate::app) fn window_size(ctx: &egui::Context, content: Vec2, title_bar: bool) -> Vec2 {
    content + window_chrome(ctx, title_bar)
}

/// The outer width for a window whose content is `content` wide.
pub(in crate::app) fn window_width(ctx: &egui::Context, content: f32) -> f32 {
    content + window_chrome(ctx, false).x
}

/// The outer height for a window whose content is `content` tall.
pub(in crate::app) fn window_height(ctx: &egui::Context, content: f32, title_bar: bool) -> f32 {
    content + window_chrome(ctx, title_bar).y
}

/// Where the root frame's windows may sit: the screen less the menu bar, the
/// status bar and the terminal. Recorded by the root frame each pass.
fn window_work_area_id() -> egui::Id {
    egui::Id::unique("baboon_window_work_area")
}

pub(in crate::app) fn set_window_work_area(ctx: &egui::Context, rect: egui::Rect) {
    ctx.data_mut(|data| data.insert_temp(window_work_area_id(), rect));
}

/// The rect a window with no position of its own is placed and kept in.
/// egui 0.29 placed such a window below the app's panels; egui 0.36 places it
/// at the top of its constrain rect, which is the whole screen unless set,
/// so it opened over the menu bar.
pub(in crate::app) fn window_work_area(ctx: &egui::Context) -> egui::Rect {
    ctx.data(|data| data.get_temp(window_work_area_id()))
        .unwrap_or_else(|| ctx.content_rect())
}

/// Whether the installed theme is dark.
pub(in crate::app) fn is_dark_mode() -> bool {
    themes::appearance().is_dark()
}

/// Applies the theme `id`, the preferences' choice for an appearance whose
/// built-in is `slot`, before anything draws. The frame calls this every
/// pass; it does work only when the choice or one of the theme's files
/// changed. Gives back a status line to show, when the theme could not be
/// applied or reloaded.
pub(in crate::app) fn apply_theme(id: &str, slot: themes::BuiltIn) -> Option<String> {
    // App tests run frames on many threads, and each thread's first apply
    // installs into the global theme; the theme tests that read it back
    // would see it change under them.
    #[cfg(test)]
    let _lock = themes::install_lock();
    themes::state::with_state(|state| {
        state.apply(id, slot, std::time::Instant::now());
        state.take_status()
    })
}

/// Runs `f` with this thread drawing in the built-in theme `built_in`,
/// whatever the app's frames on other threads install meanwhile.
#[cfg(test)]
pub(in crate::app) fn with_built_in<R>(built_in: themes::BuiltIn, f: impl FnOnce() -> R) -> R {
    themes::with_colors(&built_in.colors(), f)
}

/// What light mode draws icons over, for caches of icons darkened to read on
/// it: the darkest of [`icon_backdrops`], so an icon reads on all of them.
/// `None` in dark mode, which leaves icons as drawn.
pub(in crate::app) fn icon_backdrop() -> Option<Color32> {
    #[cfg(test)]
    if themes::has_test_colors() {
        return build_icon_backdrop();
    }
    // Asked for by every icon drawn, every frame, and it changes only with
    // the theme: kept per theme change, as egui's visuals are.
    std::thread_local! {
        static BUILT: std::cell::Cell<Option<(u64, Option<Color32>)>> = const { std::cell::Cell::new(None) };
    }
    let generation = themes::generation();
    BUILT.with(|built| match built.get() {
        Some((at, backdrop)) if at == generation => backdrop,
        _ => {
            let backdrop = build_icon_backdrop();
            built.set(Some((generation, backdrop)));
            backdrop
        }
    })
}

fn build_icon_backdrop() -> Option<Color32> {
    if is_dark_mode() {
        return None;
    }
    let luminance = themes::color_math::relative_luminance;
    icon_backdrops()
        .into_iter()
        .min_by(|one, other| luminance(*one).total_cmp(&luminance(*other)))
}

/// The light-mode surfaces tag and button icons sit on: the tag tree and
/// tab bar, open pages and active tabs, the input wells of reference fields
/// on either, and the welcome screen's tinted column.
pub(in crate::app) fn icon_backdrops() -> [Color32; 5] {
    [
        left_panel(),
        editor_bg(),
        left_panel().blend(foundation_input()),
        editor_bg().blend(foundation_input()),
        left_panel().blend(welcome_side_panel()),
    ]
}

/// Writes each one-token colour accessor and [`COLOR_ACCESSORS`], the table
/// of their names and tokens the Theme Editor searches, from one list, so a
/// new or renamed accessor is one line.
macro_rules! color_accessors {
    ($($(#[$attr:meta])* $name:ident => $token:ident,)*) => {
        $(
            $(#[$attr])*
            pub(in crate::app) fn $name() -> Color32 {
                themes::color(themes::Token::$token)
            }
        )*

        /// Each colour accessor's name and the token it returns, by name:
        /// what the Theme Editor lists under a token as "Used as".
        pub(in crate::app) const COLOR_ACCESSORS: &[(&str, themes::Token)] =
            &[$((stringify!($name), themes::Token::$token),)*];
    };
}

// The accessors named for where a token's colour is used
// (`save_error_text` is `status.error`), by name.
color_accessors! {
    /// A drop target that will take what is dragged over it, and a search's
    /// result count.
    accept_text => StatusSuccess,
    active_tab => TabActiveBackground,
    active_tab_text => TabActiveText,
    /// The Add icon on a shortcut row.
    add_icon => StatusSuccess,
    /// Colour for a tag that this workspace created, with no counterpart in the
    /// game. Paired with a `+` marker wherever it is used, so the meaning does not
    /// rest on colour alone.
    added_text => DiffAdded,
    added_wash => DiffAddedBackground,
    /// A bitmap that could not be shown.
    bitmap_error_text => StatusError,
    browser_search_bg => BrowserSearchBackground,
    browser_toolbar_active => BrowserToolbarActiveBackground,
    browser_toolbar_bg => BrowserToolbarBackground,
    /// A destructive button's accent: the red of the Garbage and Close Tab icons.
    button_destructive_accent => ButtonDestructive,
    chimp_archive_text => ChimpArchiveText,
    /// Errors and archive names in Chimp's browser.
    chimp_browser_error_text => StatusError,
    /// Errors in Chimp's property editor and save dialog.
    chimp_error_text => StatusError,
    /// Untyped bytes Chimp keeps read-only.
    chimp_raw_value_text => StatusWarning,
    /// The window's frame: the menu bar and the workspace tab bar. Light mode
    /// shares the status bar's peach, so the top and bottom read as one frame
    /// around the warmer workspace.
    chrome_bar => ChromeBackground,
    /// The lines between the window's frame and the workspace: under the menu
    /// bar and over the status bar. Light mode draws them in the focused
    /// tab's border colour; dark mode keeps its divider.
    chrome_edge => ChromeBorder,
    clipboard_copy_mark => ClipboardCopyBorder,
    /// Marks string rows waiting to be pasted: cut rows, then copied rows.
    clipboard_cut_mark => ClipboardCutBorder,
    context_menu_hover => MenuHover,
    /// The well inside a checked checkbox or radio button.
    control_well => ControlWell,
    /// Icons for actions that remove something: Clear, Delete, Remove.
    destructive_icon => ActionDestructive,
    /// The goldenrod a Chimp document tab is tinted toward while it has unsaved
    /// edits.
    dirty_tab_tint => TabModifiedTint,
    disclosure_triangle_blue => TreeFolderClosedIcon,
    disclosure_triangle_green => TreeFolderOpenIcon,
    /// The changed-on-disk banner's border.
    disk_banner_edge => BannerWarningBorder,
    /// The banner across a tag whose file changed on disk while it had unsaved
    /// edits: an amber wash behind the pane's own text colour.
    disk_banner_fill => BannerWarningBackground,
    /// The changed-on-disk banner's warning icon.
    disk_banner_icon => BannerWarningIcon,
    /// The deleted-file banner's border.
    disk_missing_edge => BannerErrorBorder,
    /// The banner across a tag whose file was deleted: a red wash behind the
    /// pane's own text colour.
    disk_missing_fill => BannerErrorBackground,
    /// The deleted-file banner's warning icon, and the dot on its tag's tab.
    disk_missing_icon => BannerErrorIcon,
    editor_bg => Background,
    /// An error message in a window.
    error_text => StatusError,
    /// Expert mode's note in the reference picker.
    expert_mode_text => StatusWarning,
    /// A favourite's filled star.
    favourite_star => FavouriteIcon,
    field_label => FieldLabelText,
    /// A browser filter that cannot match as typed.
    filter_warning_text => StatusWarning,
    /// Errors in the first-run window.
    first_run_error_text => StatusError,
    flag_panel => FlagsBackground,
    flag_panel_edge => FlagsBorder,
    flag_text => FlagsText,
    /// Neutral emphasis for the tab owning the currently focused pane.
    focused_tab_border => FocusBorder,
    foundation_block_bar => BlockHeaderBackground,
    foundation_block_edge => BlockBorder,
    foundation_block_text => BlockHeaderText,
    foundation_blue => AccentText,
    foundation_documentation_bg => CardBackground,
    foundation_flag_hover => FlagsHover,
    foundation_group_bg => GroupBackground,
    foundation_group_edge => GroupBorder,
    foundation_input => InputBackground,
    foundation_input_edge => InputBorder,
    /// Read-only inputs share the palette and fade as a whole in read_only_input_scope.
    foundation_input_read_only => InputBackground,
    /// High-visibility navigation accent used by the filtered block jump. Block
    /// headers are mid-gray in both themes, so one bright cyan works cleanly on
    /// each without colliding with the green structural-edit controls.
    foundation_jump_cyan => BlockJumpIcon,
    foundation_section_bar => SectionHeaderBackground,
    foundation_section_bar_blue => SectionHeaderBlue,
    foundation_section_bar_green => SectionHeaderGreen,
    foundation_section_bar_red => SectionHeaderRed,
    function_grid_line => GraphGrid,
    function_plot_bg => GraphBackground,
    /// A game's placeholder badge in Port Tags, until each game has its own
    /// engine icon.
    game_badge_fill => BadgeGameBackground,
    /// Green for good news worth noticing in passing — an available update sitting
    /// in the status bar. Darkened for the light theme so it stays legible against
    /// a pale background.
    good_news => StatusSuccess,
    graph_band_edge => GraphBandBorder,
    /// The band a function's exclusion range covers, and its edges.
    graph_band_fill => GraphBandBackground,
    /// The box a function graph sits in.
    graph_container_fill => GraphContainerBackground,
    /// A property's Output Modifier panel, a neutral partner to the curve fills its
    /// Input and Range panels use.
    graph_output_fill => GraphOutputFill,
    grid_line => Border,
    group_badge_edge => BadgeBorder,
    /// The four-character group badge beside a tag in the tree.
    group_badge_fill => BadgeBackground,
    group_badge_text => BadgeText,
    /// Read-only and missing notes in Chimp's headers and the New Tag window.
    header_notice_text => StatusWarning,
    /// Behind a block of script in the help window.
    help_code_bg => CodeBackground,
    /// The blue "?" beside a field name with documentation.
    help_cue => FieldHelpText,
    /// The HUD Preview's HUD Area guide: where the game stretches the HUD.
    hud_area_guide => StatusSuccess,
    /// The HUD Preview's Title Safe guide, 10% in from the screen's edges.
    hud_title_safe_guide => StatusWarning,
    /// The filled Import button on the Blam! surface: dark green with white text
    /// in both themes.
    import_button_fill => ButtonPrimaryBackground,
    /// Warnings in the import, compatibility and cache windows.
    import_warning_text => StatusWarning,
    /// Saving over the installed game's containers.
    installed_overwrite_text => StatusError,
    /// Shared error fill for inputs: a subtle red tint in either theme.
    invalid_value_fill => StatusErrorBackground,
    /// Text marking the part of a value that is wrong, legible on
    /// [`invalid_value_fill`] and on an ordinary value box.
    invalid_value_text => StatusError,
    /// The glow behind a block a reference jump landed on.
    jump_glow => BlockJumpHighlight,
    kit_tab_active => KitTabActiveBackground,
    left_panel => PanelBackground,
    /// The loading animation's faint lines.
    loading_lines => LoadingLines,
    /// The loading animation's brightest strokes.
    loading_primary => LoadingPrimary,
    /// The loading animation's middle strokes.
    loading_secondary => LoadingSecondary,
    /// Formatting tags in string list text: `<color …>`, `<br/>`.
    markup_tag_text => SyntaxMarkupTag,
    /// The underline under markup the game won't read the way it looks.
    markup_warning_text => SyntaxMarkupWarning,
    /// A tick for two things that match: an identical tag, a finished step.
    match_tick => StatusSuccess,
    #[cfg(test)]
    material_data_row => ShaderRowDataBackground,
    /// A value box at its default in the material editor.
    #[cfg(test)]
    material_editor_box => MaterialBoxBackground,
    /// A data row in the material editor, which is light in every theme, as Guerilla's is.
    #[cfg(test)]
    material_editor_data_row => MaterialRowDataBackground,
    /// A function row in the material editor.
    #[cfg(test)]
    material_editor_function_row => MaterialRowFunctionBackground,
    /// The material editor's grid lines.
    #[cfg(test)]
    material_editor_grid => MaterialGrid,
    /// Outline of an input in the material editor and colour picker.
    material_editor_input_edge => MaterialInputBorder,
    /// Secondary text in the material editor.
    #[cfg(test)]
    material_editor_muted_text => MaterialTextMuted,
    /// Text in the material editor.
    #[cfg(test)]
    material_editor_text => MaterialText,
    material_function_row => ShaderRowFunctionBackground,
    material_grid_light => ShaderGrid,
    material_input_edge => ShaderInputBorder,
    material_muted_text => ShaderTextMuted,
    #[cfg(test)]
    material_numeric_row => ShaderRowNumericBackground,
    /// The material/shader pane's backing fill. A near-white one bled through
    /// every 1-2px gap between the dark grid's rows and cells in dark mode,
    /// outlining the whole editor; dark mode gets a soft grey in the same family
    /// as the grid lines instead.
    material_panel => ShaderPanelBackground,
    material_panel_edge => ShaderPanelBorder,
    material_ref_row => ShaderRowReferenceBackground,
    material_text => ShaderText,
    /// The Materials card's note that the preview isn't drawing game shaders.
    materials_warning_text => StatusWarning,
    menu_bar => MenuBarBackground,
    /// Hover wash behind a row of a custom menu.
    menu_row_hover => MenuBarItemHover,
    /// Dims the window behind a modal panel.
    modal_scrim => ModalBackdrop,
    /// Colour for a tag or folder holding edits that are not written into the game.
    /// The same goldenrod the workspace tab is tinted with.
    modified_text => DiffModified,
    /// The AI Objectives task table's flag badges: a disabled task's.
    objective_flag_disabled => StatusError,
    /// A task that latches off.
    objective_flag_latch_off => StatusWarning,
    /// A task that latches on.
    objective_flag_latch_on => StatusSuccess,
    /// A single-use task.
    objective_flag_single_use => FieldHelpText,
    /// An open folder's icon in the tag tree.
    open_folder_icon => TreeFolderOpenIcon,
    /// Errors in Chimp's document view and the Model Preview's panels.
    panel_error_text => StatusError,
    /// A sound player's playhead: the theme's highlight, blue in dark mode and
    /// Baboon Orange in light, as the waveform's played part is.
    playhead => AccentText,
    /// The good-news banner's border.
    port_good_edge => BannerSuccessBorder,
    /// Port Tags' good-news banner ("Tag Compatibility"): a green wash behind
    /// the window's own text colour.
    port_good_fill => BannerSuccessBackground,
    progress_fill => ProgressBar,
    /// A progress bar's track and its fill.
    progress_track => ProgressBackground,
    /// A tag saved with a different layout than its definitions (the triangle,
    /// and the "!" painted on it), and the header note on a tag whose edits have
    /// nowhere to be written. Warning-coloured rather than error-coloured: nothing
    /// is wrong, and the tag is fully editable.
    read_only_badge => BadgeReadOnlyBackground,
    read_only_badge_mark => BadgeReadOnlyIcon,
    /// A reference to a tag that is not in the kit.
    reference_missing_text => StatusError,
    /// Colour for a value or element that is going away. Paired with a `-` marker,
    /// so red and green never carry the meaning by themselves.
    removed_text => DiffRemoved,
    /// Background wash behind the shipped side of a diff, and behind the edited
    /// side. Kept dark: the editor draws its own widgets on top, and a strong fill
    /// would fight them rather than frame them.
    removed_wash => DiffRemovedBackground,
    /// Notes that an action will replace or lose something: mods, Chimp,
    /// closing documents, container dumps.
    replace_warning_text => StatusError,
    /// Errors in the git review window.
    review_error_text => StatusError,
    row_type => RowBackground,
    /// A save or close that failed, and a missing source folder.
    save_error_text => StatusError,
    search_active_match_bg => SearchMatchActiveBackground,
    /// Background behind text matching a find, and behind the match the find
    /// is on. Text over either is [`search_match_text`].
    search_match_bg => SearchMatchBackground,
    search_match_text => SearchMatchText,
    /// A settings card, and one holding a setting that does not work.
    settings_card_fill => SettingsCardBackground,
    settings_card_invalid_fill => SettingsCardErrorBackground,
    /// Settings that need attention.
    settings_warning_text => StatusWarning,
    /// Accent on a shader parameter edited away from its template's value.
    shader_modified_accent => ShaderRowModifiedMarker,
    /// The "T" and padlock of a shader row its template locks.
    shader_template_locked => ActionDestructive,
    /// The "T" beside a shader row its template supplies.
    shader_template_supplied => StatusSuccess,
    /// The outline of a slider's rail; none in dark themes.
    slider_rail_edge => SliderRailBorder,
    /// A dark-mode slider's rail: a see-through shade, so it sinks into
    /// whatever it is drawn on, a card's header bar or its body.
    slider_rail_fill => SliderRailBackground,
    status_bar => StatusBarBackground,
    /// A failure on the status line.
    status_bar_error_text => StatusError,
    status_bar_text => StatusBarText,
    /// A caution on the status line.
    status_bar_warning_text => StatusWarning,
    subtle_dark => TextMuted,
    tag_tab_active => TagTabActiveBackground,
    /// The terminal pane's background, dark in both themes.
    terminal_bg => TerminalBackground,
    terminal_error_text => TerminalError,
    terminal_success_text => TerminalSuccess,
    /// Terminal text: ordinary lines, then warnings, errors and successes.
    terminal_text => TerminalText,
    terminal_warning_text => TerminalWarning,
    text_dark => Text,
    /// The strongest text colour: white on dark, black on light. For a hovered
    /// splitter grip and the clear button's cross.
    text_strong => TextStrong,
    /// A rejected draft is visible for correction but is not part of the document.
    unapplied_value_fill => StatusWarningBackground,
    unapplied_value_text => StatusWarning,
    /// A mod-export row with nothing to write.
    unchanged_text => DiffUnchanged,
    /// A shader parameter the template no longer uses.
    unused_value_text => ActionDestructive,
    /// A value lower than the other side's in a tag comparison.
    value_decreased => ActionDestructive,
    /// The welcome screen's left column, over the page. Dark mode shades it;
    /// light mode lays a pale tint over it instead, so it stays light: sand in
    /// the warm theme, the same lightness in grey in the classic one.
    welcome_side_panel => WelcomePanelBackground,
}

/// Keep page content equally inset from its side and bottom borders.
pub(in crate::app) fn pane_content_margin() -> egui::Margin {
    egui::Margin { left: 10, right: 10, top: 8, bottom: 10 }
}

/// Keep an erroneous input's border red even when the input has focus.
pub(in crate::app) fn invalid_value_stroke() -> Stroke {
    Stroke::new(1.0_f32, themes::color(themes::Token::StatusErrorBorder))
}

/// Shared framed color preview for shader parameters and ordinary tag fields.
pub(in crate::app) fn paint_color_preview(ui: &Ui, rect: egui::Rect, color: Color32) {
    // Shader cells own their click responses. Resolve the same button palette
    // without creating a competing interaction or changing the cell's width.
    let hovered = ui.is_enabled() && ui.rect_contains_pointer(rect);
    let visuals = if hovered && ui.input(|input| input.pointer.primary_down()) {
        &ui.visuals().widgets.active
    } else if hovered {
        &ui.visuals().widgets.hovered
    } else {
        &ui.visuals().widgets.inactive
    };
    let frame = rect.expand(visuals.expansion);
    ui.painter().rect_filled(frame, visuals.corner_radius, visuals.weak_bg_fill);
    ui.painter().rect_stroke(frame, visuals.corner_radius, visuals.bg_stroke, egui::StrokeKind::Inside);
    paint_color_preview_fill(ui, rect, color);
}

fn paint_color_preview_fill(ui: &Ui, rect: egui::Rect, color: Color32) {
    let inner = rect.shrink(3.0);
    ui.painter().rect_filled(inner, 0.0, Color32::from_rgb(color.r(), color.g(), color.b()));
    ui.painter().rect_stroke(inner, 0.0, Stroke::new(1.0, Color32::BLACK), egui::StrokeKind::Inside);
}

/// A color swatch with the standard button frame, including themed hover,
/// focus and pressed borders and corner radii.
pub(in crate::app) fn color_preview_button(ui: &mut Ui, size: Vec2, color: Color32) -> egui::Response {
    let response = ui.add_sized(size, egui::Button::new(""));
    paint_color_preview_fill(ui, response.rect, color);
    response
}

pub(in crate::app) fn material_color_swatch_edge(color: Color32) -> Color32 {
    // fixed: weighted in gamma space on purpose; the 80 and 188 thresholds
    // were tuned against these sums, so a linear luminance would change which
    // swatches get the light or dark edge.
    let luminance =
        0.2126 * color.r() as f32 + 0.7152 * color.g() as f32 + 0.0722 * color.b() as f32;
    if luminance < 80.0 {
        Color32::from_rgb(238, 238, 232)
    } else if luminance > 188.0 {
        Color32::from_rgb(24, 24, 22)
    } else {
        material_input_edge()
    }
}

// ---------------------------------------------------------------------------
// Named colours that used to be written inline where they were drawn. Each
// returns exactly what its call sites painted before; the names say what the
// colour is for, so a later change to one role does not drag another along.
// ---------------------------------------------------------------------------

/// The egui theme matching the app's.
pub(in crate::app) fn egui_theme() -> egui::Theme {
    if is_dark_mode() { egui::Theme::Dark } else { egui::Theme::Light }
}

// Diffs and edited tags.

// Badges, highlights and markers.

/// A navigation section's title (Favorites, Shortcuts, Recents) beside its
/// `accent` icon. Light mode writes it in the text colour, since a pale
/// accent such as the favourite star's yellow reads poorly on the light
/// panel.
pub(in crate::app) fn navigation_title_text(accent: Color32) -> Color32 {
    if is_dark_mode() { accent } else { text_dark() }
}

/// A gate task's row in the AI Objectives table's Spaced rows: the row
/// background, darker in either appearance, so a gate stands out from the
/// tasks under it (as the table first drew gates).
pub(in crate::app) fn objective_gate_fill() -> Color32 {
    let row = themes::color(themes::Token::RowBackground);
    let by = if is_dark_mode() { 0.55 } else { 0.88 };
    let scale = |c: u8| (f32::from(c) * by).round() as u8;
    Color32::from_rgba_premultiplied(scale(row.r()), scale(row.g()), scale(row.b()), row.a())
}

/// The outline round the AI Objectives page's priority stripes a hovered
/// chain chip would join or split: white over dark, black over light, at
/// half strength so the stripe's colour still shows.
pub(in crate::app) fn priority_stripe_outline() -> Color32 {
    let ink = if is_dark_mode() { Color32::WHITE } else { Color32::BLACK };
    ink.gamma_multiply(0.5)
}

/// `base` taken `amount` of the way toward `tint`'s hue, at `base`'s own
/// brightness: a tinted band of a striped table stays as light or dark as
/// the band, so the stripes still read.
pub(in crate::app) fn tint_keeping_brightness(base: Color32, tint: Color32, amount: f32) -> Color32 {
    let luma = |colour: Color32| 0.2126 * f32::from(colour.r()) + 0.7152 * f32::from(colour.g()) + 0.0722 * f32::from(colour.b());
    let mixed = base.lerp_to_gamma(tint, amount);
    let scale = luma(base) / luma(mixed).max(1.0);
    let channel = |value: u8| (f32::from(value) * scale).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgba_unmultiplied(channel(mixed.r()), channel(mixed.g()), channel(mixed.b()), base.a())
}

/// Text naming copied or cut rows, in their mark's hue: halfway to the text
/// colour, so a bright yellow or blue still reads on a footer.
pub(in crate::app) fn clipboard_mark_text(mark: Color32) -> Color32 {
    mark.lerp_to_gamma(text_dark(), 0.5)
}

/// Backdrop for coloured marker, joint and error labels over the rendered model.
pub(in crate::app) fn model_helper_label_bg() -> Color32 {
    Color32::from_black_alpha(180)
}

// Function graphs.

/// The two curves of a function graph: the first, then the second.
pub(in crate::app) fn graph_curve(graph: usize) -> Color32 {
    themes::color(if graph == 0 {
        themes::Token::GraphCurvePrimary
    } else {
        themes::Token::GraphCurveSecondary
    })
}

/// The wash under a function graph's curve.
pub(in crate::app) fn graph_curve_fill(graph: usize) -> Color32 {
    themes::color(if graph == 0 {
        themes::Token::GraphCurvePrimaryFill
    } else {
        themes::Token::GraphCurveSecondaryFill
    })
}

// Terminal, progress and help.

// Settings cards.

/// Widgets inside a light settings card get opaque fills over the card's
/// tint, so they read as they do elsewhere; dark cards keep the default.
pub(in crate::app) fn settings_card_widget_fills(ui: &mut Ui) {
    if !ui.visuals().dark_mode {
        let background = editor_bg().blend(settings_card_fill());
        opaque_widget_fills(ui.visuals_mut(), background);
    }
}

// Chimp's JSON view.

/// Syntax colours for JSON text in Chimp's documents.
pub(in crate::app) struct JsonSyntaxColors {
    pub(in crate::app) plain: Color32,
    pub(in crate::app) key: Color32,
    pub(in crate::app) string: Color32,
    pub(in crate::app) path: Color32,
    pub(in crate::app) number: Color32,
    pub(in crate::app) literal: Color32,
    pub(in crate::app) punctuation: Color32,
}

pub(in crate::app) fn json_syntax_colors() -> JsonSyntaxColors {
    use themes::Token as T;
    JsonSyntaxColors {
        plain: themes::color(T::SyntaxPlain),
        key: themes::color(T::SyntaxKey),
        string: themes::color(T::SyntaxString),
        path: themes::color(T::SyntaxPath),
        number: themes::color(T::SyntaxNumber),
        literal: themes::color(T::SyntaxLiteral),
        punctuation: themes::color(T::SyntaxPunctuation),
    }
}

// Bitmap channel buttons.

/// A bitmap channel toggle when on: its 40% fill and its outline, from the
/// `bitmap.channel.*` tokens. The built-in fills are written premultiplied
/// at 40% (`#FF000066` is `(102, 0, 0, 102)`): `from_rgba_unmultiplied`
/// converts saturated colours through linear space, which looks much
/// brighter than a restrained UI fill. Any icon but the four channels gets
/// nothing.
pub(in crate::app) fn bitmap_channel_colors(icon: ButtonIcon) -> (Color32, Color32) {
    use themes::Token as T;
    let (fill, border) = match icon {
        ButtonIcon::ChannelRed => (T::BitmapChannelRedBackground, T::BitmapChannelRedBorder),
        ButtonIcon::ChannelGreen => (T::BitmapChannelGreenBackground, T::BitmapChannelGreenBorder),
        ButtonIcon::ChannelBlue => (T::BitmapChannelBlueBackground, T::BitmapChannelBlueBorder),
        ButtonIcon::ChannelAlpha => (T::BitmapChannelAlphaBackground, T::BitmapChannelAlphaBorder),
        _ => return (Color32::TRANSPARENT, Color32::TRANSPARENT),
    };
    (themes::color(fill), themes::color(border))
}

// Statuses. Every error, warning and success message shares one of three
// colours, invalid_value_text, unapplied_value_text and good_news, each
// legible in both themes; these names say where each is used.
// Warnings that something will be lost or overwritten were red before the
// colours were shared, so they keep the error red rather than amber.

/// The placeholder badge's label.
pub(in crate::app) fn game_badge_text() -> Color32 {
    Color32::WHITE // fixed: white reads on the badge's blue in both themes
}

/// How long a status message stays on the status line before it clears.
/// Without this the last thing that happened sits there indefinitely, which
/// reads as current state long after it stopped being true.
pub(in crate::app) const STATUS_LINGER_SECS: f64 = 5.0;

pub(in crate::app) const FOUNDATION_LABEL_WIDTH: f32 = 280.0;

/// A keyword pill's colours, from its Manage Keywords colour.
pub(in crate::app) struct KeywordPillColours {
    pub(in crate::app) fill: Color32,
    pub(in crate::app) border: Color32,
    pub(in crate::app) dot: Color32,
    pub(in crate::app) text: Color32,
}

/// A keyword pill's colours: its colour's `keyword.*` token tints the fill
/// and border and colours the dot (the built-in dark theme's hues are darker
/// than the light ones'). No colour is grey, so every pill has the same dot
/// and border.
pub(in crate::app) fn keyword_pill_colours(
    colour: Option<crate::core::keyword_catalog::KeywordColour>,
) -> KeywordPillColours {
    use crate::core::keyword_catalog::KeywordColour as K;
    let mix = |base: Color32, over: Color32, amount: f32| {
        let channel = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * amount).round() as u8;
        Color32::from_rgb(
            channel(base.r(), over.r()),
            channel(base.g(), over.g()),
            channel(base.b(), over.b()),
        )
    };
    let background = editor_bg();
    let colour = colour.unwrap_or(K::Grey);
    let dark = is_dark_mode();
    let hue = themes::color(match colour {
        K::Red => themes::Token::KeywordRed,
        K::Orange => themes::Token::KeywordOrange,
        K::Yellow => themes::Token::KeywordYellow,
        K::Green => themes::Token::KeywordGreen,
        K::Teal => themes::Token::KeywordTeal,
        K::Blue => themes::Token::KeywordBlue,
        K::Purple => themes::Token::KeywordPurple,
        K::Pink => themes::Token::KeywordPink,
        K::Grey => themes::Token::KeywordGrey,
    });
    if dark {
        KeywordPillColours {
            fill: mix(background, hue, 0.32),
            border: mix(background, hue, 0.58),
            dot: hue,
            text: mix(Color32::from_rgb(240, 240, 240), hue, 0.18),
        }
    } else {
        KeywordPillColours {
            fill: mix(background, hue, 0.38),
            border: mix(hue, Color32::from_rgb(96, 88, 84), 0.45),
            dot: hue,
            text: mix(Color32::from_rgb(44, 40, 38), hue, 0.22),
        }
    }
}

#[cfg(test)]
mod tests {
    /// A tinted band moves toward the tint's hue but keeps its own
    /// brightness, so a dark band stays darker than a light one, both
    /// tinted; control: plain mixing brightens the dark band past that.
    #[test]
    fn a_tint_keeps_the_bands_brightness() {
        let luma = |colour: Color32| 0.2126 * f32::from(colour.r()) + 0.7152 * f32::from(colour.g()) + 0.0722 * f32::from(colour.b());
        let (dark, light) = (Color32::from_gray(43), Color32::from_gray(55));
        let green = Color32::from_rgb(60, 200, 90);
        for band in [dark, light] {
            let tinted = tint_keeping_brightness(band, green, 0.35);
            assert!((luma(tinted) - luma(band)).abs() <= 1.0, "{band:?} -> {tinted:?}");
            assert!(tinted.g() > tinted.r() && tinted.g() > tinted.b(), "greener: {tinted:?}");
        }
        assert!(luma(tint_keeping_brightness(dark, green, 0.35)) < luma(tint_keeping_brightness(light, green, 0.35)));
        assert!(luma(dark.lerp_to_gamma(green, 0.35)) > luma(light), "mixing alone muddies the bands");
    }

    use super::*;

    /// A swatch's checker is the background and one repeating textured
    /// rect, however large the swatch, with its tiles counted from the
    /// swatch's corner; the texture is uploaded once.
    #[test]
    fn the_alpha_checker_is_one_textured_rect_over_the_background() {
        let ctx = egui::Context::default();
        let output = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
            let rect = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), Vec2::new(84.0, 268.0));
            paint_alpha_checkerboard(ui.painter(), rect);
            paint_alpha_checkerboard(ui.painter(), rect);
        });
        let meshes: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Mesh(mesh) => Some(mesh.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(meshes.len(), 2, "one textured rect per swatch");
        assert_eq!(meshes[0].texture_id, meshes[1].texture_id, "one texture, uploaded once");
        let uvs: Vec<_> = meshes[0].vertices.iter().map(|vertex| vertex.uv).collect();
        assert!(uvs.contains(&egui::pos2(0.0, 0.0)), "tiles start at the swatch's corner: {uvs:?}");
        assert!(uvs.contains(&egui::pos2(84.0 / 8.0, 268.0 / 8.0)), "{uvs:?}");
    }

    /// Rename and Import pass a right-aligned row directly to the footer;
    /// its height must follow the buttons, even in a tall popup.
    #[test]
    fn popup_footer_action_rows_do_not_fill_remaining_window_height() {
        for height in [240.0, 480.0, 720.0] {
            let ctx = egui::Context::default();
            crate::app::Baboon::configure_context(&ctx);
            let mut geometry = None;
            for _ in 0..3 {
                let _ = crate::app::run_ui_test(
                    &ctx,
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            Vec2::new(1200.0, 1000.0),
                        )),
                        ..Default::default()
                    },
                    |root| {
                        egui::Window::new("Footer regression")
                            .title_bar(false)
                            .default_size(Vec2::new(480.0, height))
                            .show(root.ctx(), |ui| {
                                ui.label("Popup body");
                                let mut button = egui::Rect::NOTHING;
                                let footer = popup_footer(ui, |ui| {
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            button = ui.button("Cancel").rect;
                                            let _ = ui.button("Rename");
                                        },
                                    );
                                });
                                geometry = Some((footer.response.rect, button));
                            });
                    },
                );
            }
            let (footer, button) = geometry.expect("popup rendered");
            assert!(
                footer.height() <= button.height() + 16.0,
                "window height {height}: footer height {} for a {}-point button",
                footer.height(),
                button.height()
            );
        }
    }

    #[test]
    fn singleline_text_is_centered_in_taller_fields() {
        for scale in [1.0, 1.5, 2.0] {
            let ctx = egui::Context::default();
            ctx.set_pixels_per_point(scale);
            let mut text = "App name and path".to_owned();
            let _ = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let output = singleline_text_edit(&mut text)
                        .min_size(Vec2::new(200.0, 40.0))
                        .show(ui);
                    let center = output.galley_pos.y + output.galley.size().y * 0.5;
                    assert!((center - output.response.rect.center().y).abs() <= 1.0,
                        "text should be vertically centered at scale {scale}");
                });
            });
        }
    }

    #[test]
    fn installed_cjk_fallbacks_render_in_text_fields_labels_and_headers() {
        let definitions = foundation_fonts();
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        if let (Some(simplified), Some(traditional)) = (
            definitions.font_data.get("cjk_chinese_simplified"),
            definitions.font_data.get("cjk_chinese_traditional"),
        ) {
            assert!(std::sync::Arc::ptr_eq(simplified, traditional));
        }
        let samples: Vec<_> = [
            ("cjk_japanese", "日本語ひらがなカタカナ"),
            ("cjk_chinese_simplified", "简体中文汉语"),
            ("cjk_chinese_traditional", "繁體中文漢語"),
            ("cjk_korean", "한국어한글"),
        ].into_iter().filter(|(name, _)| definitions.font_data.contains_key(*name)).collect();
        // Minimal CI systems need not have optional system language fonts.
        // Exercise actual glyph coverage for every installed fallback.
        let ctx = egui::Context::default();
        ctx.set_fonts(definitions);
        let _ = crate::app::run_ui_test(&ctx, Default::default(), |ui| {
            ui.fonts_mut(|fonts| {
                for family in [FontFamily::Proportional, FontFamily::Monospace, FontFamily::Name(FOUNDATION_BOLD.into())] {
                    let font = FontId::new(12.0, family);
                    for (name, sample) in &samples {
                        assert!(fonts.has_glyphs(&font, sample), "{name} missing glyphs in {font:?}: {sample}");
                        let galley = fonts.layout_no_wrap(sample.to_string(), font.clone(), Color32::WHITE);
                        assert!(galley.size().x > 0.0);
                    }
                }
            });
        });
    }

    #[test]
    fn neutral_button_fills_use_literal_ten_and_twenty_percent_channels() {
        with_built_in(themes::BuiltIn::Dark, || {
            let widgets = foundation_visuals().widgets;
            assert_eq!(widgets.inactive.weak_bg_fill.to_array(), [26, 26, 26, 26]);
            assert_eq!(widgets.hovered.weak_bg_fill.to_array(), [51, 51, 51, 51]);
        });
        // The classic light theme: black at the same opacity.
        with_built_in(themes::BuiltIn::ClassicLight, || {
            assert_eq!(
                foundation_visuals().widgets.inactive.weak_bg_fill,
                Color32::from_black_alpha(26)
            );
        });
        // The warm light theme's menus hover in a warm brown, not black.
        with_built_in(themes::BuiltIn::Light, || {
            let hover = context_menu_hover();
            assert_eq!(hover.a(), 26);
            assert!(hover.r() > hover.g() && hover.g() > hover.b(), "{hover:?}");
        });
    }

    /// WCAG contrast ratio between two opaque colors.
    fn contrast(a: Color32, b: Color32) -> f32 {
        themes::color_math::srgb_contrast([a.r(), a.g(), a.b()], [b.r(), b.g(), b.b()])
    }

    const THEMES: [themes::BuiltIn; 3] = themes::BuiltIn::ALL;

    /// The classic light theme is main's grey look: its panels, pages and
    /// navy accent are the ones Baboon had before the warm theme.
    #[test]
    fn the_classic_light_theme_keeps_the_grey_look() {
        with_built_in(themes::BuiltIn::ClassicLight, || {
            assert_eq!(editor_bg(), Color32::from_rgb(224, 224, 220));
            assert_eq!(left_panel(), Color32::from_rgb(238, 238, 234));
            assert_eq!(row_type(), Color32::from_rgb(219, 219, 216));
            assert_eq!(menu_bar(), row_type(), "the status bar matches the top bar");
            assert_eq!(chrome_bar(), row_type());
            assert_eq!(foundation_blue(), Color32::from_rgb(15, 43, 64));
            assert_eq!(
                foundation_visuals().widgets.inactive.weak_bg_fill,
                Color32::from_black_alpha(26)
            );
            // Blue highlights rather than orange.
            let border = focused_tab_border();
            assert!(border.b() > border.r(), "{border:?}");
        });
        with_built_in(themes::BuiltIn::Light, || {
            assert_eq!(editor_bg(), Color32::from_rgb(242, 241, 240));
            assert_eq!(chrome_bar(), menu_bar());
        });
    }

    /// Selected text reads on the selection in every theme. The classic
    /// theme's old #4B7D9B selection held dark text at about 4:1.
    #[test]
    fn selected_text_reads_on_the_selection_in_every_theme() {
        for built_in in THEMES {
            with_built_in(built_in, || {
                let ratio = contrast(text_dark(), foundation_visuals().selection.bg_fill);
                assert!(ratio >= 4.5, "{built_in:?}: {ratio:.2}");
            });
        }
        let classic_text = with_built_in(themes::BuiltIn::ClassicLight, text_dark);
        assert!(contrast(classic_text, Color32::from_rgb(75, 125, 155)) < 4.5);
    }

    /// Error, warning and success messages read at 4.5:1 on the pages,
    /// panels and status bar they sit on, in every theme. The warm status
    /// bar held the success green at 3.8:1.
    #[test]
    fn status_colours_read_on_every_theme_background() {
        for built_in in THEMES {
            with_built_in(built_in, || {
                for (name, colour) in [
                    ("error", invalid_value_text()),
                    ("warning", unapplied_value_text()),
                    ("success", good_news()),
                ] {
                    for (place, backdrop) in [
                        ("page", editor_bg()),
                        ("panel", left_panel()),
                        ("group", foundation_group_bg()),
                        ("status bar", menu_bar()),
                    ] {
                        let ratio = contrast(colour, backdrop);
                        assert!(
                            ratio >= 4.5,
                            "{name} on the {place}, {built_in:?}: {ratio:.2}"
                        );
                    }
                }
            });
        }
    }

    /// An invalid value's box keeps its text readable in either theme, and
    /// the part marked wrong stands out on it. Foundation's pink under the
    /// dark theme's light text read at about 1.2:1.
    #[test]
    fn invalid_values_stay_readable_in_both_themes() {
        for built_in in THEMES {
            with_built_in(built_in, || {
                let fill = invalid_value_fill();
                assert!(
                    contrast(text_dark(), fill) >= 7.0,
                    "text on the fill, {built_in:?}"
                );
                assert!(
                    contrast(invalid_value_text(), fill) >= 4.5,
                    "marked text on the fill, {built_in:?}"
                );
            });
        }
        let dark_text = with_built_in(themes::BuiltIn::Dark, text_dark);
        assert!(contrast(dark_text, Color32::from_rgb(0xFF, 0xC0, 0xCB)) < 1.5);
        let light_fill = with_built_in(themes::BuiltIn::Light, invalid_value_fill);
        assert_eq!(
            light_fill,
            Color32::from_rgb(255, 240, 240),
            "subtle red tint"
        );
    }

    #[test]
    fn selection_colors_are_lighter_with_a_dark_border_in_light_mode() {
        with_built_in(themes::BuiltIn::Dark, || {
            assert_eq!(
                foundation_visuals().selection.bg_fill,
                Color32::from_rgb(64, 108, 134)
            );
        });
        with_built_in(themes::BuiltIn::Light, || {
            let selection = foundation_visuals().selection;
            assert_eq!(selection.bg_fill, Color32::from_rgb(146, 192, 226));
            assert_eq!(selection.stroke.color, Color32::from_rgb(38, 63, 78));
        });
    }

    #[test]
    fn dark_active_tab_is_lighter_than_every_tab_rack_background() {
        let active = with_built_in(themes::BuiltIn::Dark, active_tab);
        assert_eq!(active, Color32::from_rgb(72, 72, 72));
        assert!(active.r() > 55, "document/Chimp inactive gray");
        assert!(active.r() > 31, "workspace inactive gray");
    }

    #[test]
    fn light_active_tab_keeps_the_existing_menu_bar_color() {
        with_built_in(themes::BuiltIn::Light, || {
            assert_eq!(active_tab(), Color32::from_rgb(229, 204, 178));
        });
    }

    #[test]
    fn filtered_block_jump_uses_the_cyan_navigation_accent() {
        assert_eq!(foundation_jump_cyan(), Color32::from_rgb(77, 208, 225));
    }

    /// A window sized through [`window_size`] gets the content area it asks for,
    /// with a title bar and without, resizable or not, at two heading sizes. The
    /// sizes in Baboon were picked for the content, which is what egui 0.29
    /// sized; egui 0.36 sizes the whole window.
    #[test]
    fn a_window_sized_for_its_content_gets_that_content_area() {
        let content = Vec2::new(400.0, 300.0);
        for heading in [17.0, 24.0] {
            let ctx = egui::Context::default();
            crate::app::Baboon::configure_context(&ctx);
            ctx.global_style_mut(|style| {
                style
                    .text_styles
                    .insert(TextStyle::Heading, FontId::proportional(heading));
            });
            let mut seen = Vec::new();
            for frame in 0..3 {
                seen.clear();
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1600.0, 1000.0),
                    )),
                    time: Some(f64::from(frame)),
                    ..Default::default()
                };
                let _ = crate::app::run_ui_test(&ctx, input, |ui| {
                    let ctx = ui.ctx().clone();
                    for (name, title_bar, resizable) in
                        [("a", true, true), ("b", true, false), ("c", false, true)]
                    {
                        let shown = egui::Window::new(name)
                            .title_bar(title_bar)
                            .resizable(resizable)
                            .default_size(window_size(&ctx, content, title_bar))
                            .default_pos(egui::pos2(100.0, 100.0))
                            .show(&ctx, |ui| {
                                let available = ui.available_size();
                                ui.allocate_space(available);
                                available
                            });
                        seen.push((name, shown.and_then(|shown| shown.inner)));
                    }
                });
            }
            for (name, available) in &seen {
                let available = available.expect("the window drew");
                assert!(
                    (available - content).abs().max_elem() < 1.0,
                    "heading {heading}, window {name}: content {available:?}, asked for {content:?}"
                );
            }
        }
    }

    /// A window with no position of its own opens inside the work area the root
    /// frame records — below the menu bar — as egui 0.29 placed it.
    #[test]
    fn a_window_without_a_position_opens_inside_the_work_area() {
        let ctx = egui::Context::default();
        crate::app::Baboon::configure_context(&ctx);
        let work_area = egui::Rect::from_min_max(egui::pos2(0.0, 29.0), egui::pos2(1600.0, 970.0));
        let mut rect = egui::Rect::NOTHING;
        for frame in 0..3 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1600.0, 1000.0),
                )),
                time: Some(f64::from(frame)),
                ..Default::default()
            };
            let _ = crate::app::run_ui_test(&ctx, input, |ui| {
                set_window_work_area(ui.ctx(), work_area);
                let ctx = ui.ctx().clone();
                rect = egui::Window::new("Unplaced")
                    .constrain_to(window_work_area(&ctx))
                    .show(&ctx, |ui| ui.label("text"))
                    .expect("the window drew")
                    .response
                    .rect;
            });
        }
        assert!(work_area.contains_rect(rect), "{rect:?} is outside {work_area:?}");
        assert!(rect.top() > work_area.top(), "{rect:?}");
    }

    /// How far a drag from `grab` moves a window, with or without a title bar.
    fn window_moved_by_drag(title_bar: bool, grab: Vec2) -> Vec2 {
        let ctx = egui::Context::default();
        crate::app::Baboon::configure_context(&ctx);
        let start = egui::pos2(100.0, 100.0);
        let frame = |events: Vec<egui::Event>, time: f64| {
            let mut rect = egui::Rect::NOTHING;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1600.0, 1000.0),
                )),
                time: Some(time),
                events,
                ..Default::default()
            };
            let _ = crate::app::run_ui_test(&ctx, input, |ui| {
                let ctx = ui.ctx().clone();
                rect = egui::Window::new("Dragged")
                    .title_bar(title_bar)
                    .resizable(false)
                    .default_pos(start)
                    .show(&ctx, |ui| {
                        ui.allocate_space(egui::vec2(300.0, 200.0));
                    })
                    .expect("the window drew")
                    .response
                    .rect;
            });
            rect
        };
        frame(Vec::new(), 0.0);
        let before = frame(Vec::new(), 0.1).min;
        let from = before + grab;
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(vec![egui::Event::PointerMoved(from)], 0.2);
        frame(vec![button(from, true)], 0.3);
        for step in 1..=5 {
            let at = from + egui::vec2(20.0, 10.0) * step as f32;
            frame(vec![egui::Event::PointerMoved(at)], 0.3 + 0.1 * f64::from(step));
        }
        let to = from + egui::vec2(100.0, 50.0);
        frame(vec![button(to, false)], 1.0);
        frame(Vec::new(), 1.1).min - before
    }

    /// egui 0.36 moves a window only by its title bar. A window without one —
    /// Find, Settings, Compare Tags, the color picker — still moves by a drag
    /// anywhere on it, as every window did in 0.29; one with a title bar moves
    /// by the title bar and no longer by its body.
    #[test]
    fn a_window_without_a_title_bar_moves_by_its_body() {
        let body = Vec2::new(150.0, 120.0);
        assert_eq!(window_moved_by_drag(false, body), Vec2::new(100.0, 50.0));
        assert_eq!(window_moved_by_drag(true, body), Vec2::ZERO);
        assert_eq!(window_moved_by_drag(true, Vec2::new(150.0, 10.0)), Vec2::new(100.0, 50.0));
    }

    #[test]
    fn theme_switches_preserve_font_sizes_spacing_and_widget_dimensions() {
        let ctx = egui::Context::default();
        crate::app::Baboon::configure_context(&ctx);
        ctx.set_zoom_factor(1.25);
        let expected = foundation_style();
        let mut previous = None;
        for theme in [egui::Theme::Light, egui::Theme::Dark, egui::Theme::Light] {
            ctx.set_theme(theme);
            let style = ctx.global_style();
            assert_eq!(style.text_styles, expected.text_styles);
            assert_eq!(style.spacing.item_spacing, expected.spacing.item_spacing);
            assert_eq!(style.spacing.button_padding, expected.spacing.button_padding);
            assert_eq!(style.spacing.interact_size, expected.spacing.interact_size);
            assert_eq!(style.visuals.dark_mode, theme == egui::Theme::Dark);
            let mut sizes = None;
            let _ = crate::app::run_ui_test(&ctx, Default::default(), |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    sizes = Some((ui.label("Stable text").rect.size(), ui.button("Stable button").rect.size()));
                });
            });
            if let Some(previous) = previous {
                assert_eq!(sizes, Some(previous));
            }
            previous = sizes;
        }
    }

    /// The egui defaults that changed between 0.29 and 0.36 and that Baboon sets
    /// back to 0.29's. egui 0.36's own defaults differ in each,
    /// which the first assertions check, so this cannot pass by accident.
    #[test]
    fn style_keeps_egui_0_29_defaults_that_0_36_changed() {
        let egui_default = egui::Style::default();
        assert_ne!(egui_default.animation_time, 1.0 / 12.0);
        assert_ne!(egui_default.spacing.scroll.fade.strength, 0.0);
        assert_ne!(egui_default.interaction.resize_grab_radius_side, 5.0);

        let style = foundation_style();
        assert_eq!(style.animation_time, 1.0 / 12.0);
        assert_eq!(style.spacing.scroll.fade.strength, 0.0);
        assert_eq!(style.interaction.resize_grab_radius_side, 5.0);
        // Set the same in either theme; the theme is a global other tests read,
        // so it is left as it is.
        let visuals = foundation_visuals();
        // Not egui 0.29's: hovered and pressed widgets keep their size.
        assert_eq!(visuals.widgets.hovered.expansion, 0.0);
        assert_eq!(visuals.widgets.active.expansion, 0.0);
        assert!(matches!(visuals.handle_shape, egui::style::HandleShape::Circle));
    }

    /// A footer band fills from the window frame's left edge to its right,
    /// through the side margins, and its controls stay inside the margins.
    /// A band painted over the row alone (the disagreeing case) would start
    /// at the content's left edge, `WINDOW_SIDE_MARGIN.left` further in.
    #[test]
    fn a_window_footer_band_reaches_the_frame_through_the_side_margins() {
        let ctx = egui::Context::default();
        ctx.set_global_style(foundation_style());
        let (mut content, mut button) = (egui::Rect::NOTHING, egui::Rect::NOTHING);
        // A window lays itself out unseen on its first pass and paints from
        // its second, without fading in, so the band shows in its own colour.
        let mut pass = || {
            crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
                egui::Window::new("Footer")
                    .title_bar(false)
                    .fade_in(false)
                    .frame(side_margin_window_frame(ui.ctx()))
                    .default_width(300.0)
                    .show(ui.ctx(), |ui| {
                        ui.spacing_mut().window_margin = WINDOW_SIDE_MARGIN;
                        content = ui.max_rect();
                        button = window_footer_band(ui, 40.0, |ui| ui.button("Cancel").rect).inner;
                    });
            })
        };
        pass();
        let output = pass();
        let band = output
            .shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                egui::Shape::Rect(rect) if rect.fill == foundation_block_bar() => Some(rect.rect),
                _ => None,
            })
            .expect("the footer band is painted");
        let side = f32::from(WINDOW_SIDE_MARGIN.left);
        assert_eq!(band.left(), content.left() - side);
        assert_eq!(band.right(), content.right() + side);
        assert_eq!(band.height(), 40.0);
        assert!(button.right() <= content.right(), "the band's controls left the margins");
    }
}
