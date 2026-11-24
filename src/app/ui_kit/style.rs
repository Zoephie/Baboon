//! Baboon colors, typography, spacing, and reusable egui style helpers.
//! It owns this focused support concern; application workflow coordination and unrelated UI behavior belong elsewhere.

use super::*;
use std::sync::atomic::{AtomicBool, Ordering};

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

pub(in crate::app) fn paint_alpha_checkerboard(painter: &egui::Painter, rect: egui::Rect) {
    let tile = ALPHA_CHECKER_TILE_SIZE as f32;
    painter.rect_filled(rect, 0.0, editor_bg());
    let clipped = painter.with_clip_rect(rect);
    let columns = (rect.width() / tile).ceil() as usize;
    let rows = (rect.height() / tile).ceil() as usize;
    for row in 0..rows {
        for column in 0..columns {
            let rgba = if (column + row) % 2 == 0 {
                ALPHA_CHECKER_LIGHT_RGBA
            } else {
                ALPHA_CHECKER_DARK_RGBA
            };
            clipped.rect_filled(
                egui::Rect::from_min_size(
                    rect.min + Vec2::new(column as f32 * tile, row as f32 * tile),
                    Vec2::splat(tile),
                ),
                0.0,
                Color32::from_rgba_unmultiplied(rgba[0], rgba[1], rgba[2], rgba[3]),
            );
        }
    }
}

pub(in crate::app) fn foundation_visuals() -> egui::Visuals {
    let mut visuals = if is_dark_mode() {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    visuals.override_text_color = Some(text_dark());
    // egui 0.29's: a hovered or pressed widget grows a point on each side,
    // and a slider's handle is round.
    visuals.widgets.hovered.expansion = 1.0;
    visuals.widgets.active.expansion = 1.0;
    visuals.handle_shape = egui::style::HandleShape::Circle;
    visuals.panel_fill = editor_bg();
    visuals.window_fill = editor_bg();
    visuals.faint_bg_color = row_type();
    visuals.extreme_bg_color = foundation_input();
    visuals.selection.bg_fill = selection_fill_for(is_dark_mode());
    visuals.selection.stroke = Stroke::new(1.0_f32, selection_stroke_for(is_dark_mode()));
    visuals.widgets.noninteractive.bg_fill = row_type();
    visuals.widgets.inactive.bg_fill = if is_dark_mode() {
        Color32::from_rgb(68, 68, 68)
    } else {
        light(Color32::from_rgb(236, 232, 228), Color32::from_rgb(218, 218, 214))
    };
    // Buttons and combo boxes paint `weak_bg_fill`. Use premultiplied sRGB
    // values for a visually literal 10% neutral overlay; `from_white_alpha`
    // gamma-converts the color channels and reads much brighter on dark bars.
    visuals.widgets.inactive.weak_bg_fill = neutral_button_fill(is_dark_mode(), 26);
    visuals.widgets.hovered.weak_bg_fill = neutral_button_fill(is_dark_mode(), 51);
    visuals.widgets.active.weak_bg_fill = neutral_button_fill(is_dark_mode(), 64);
    visuals.widgets.open.weak_bg_fill = neutral_button_fill(is_dark_mode(), 51);
    visuals.widgets.hovered.bg_fill = if is_dark_mode() {
        Color32::from_rgb(82, 82, 82)
    } else {
        Color32::from_rgb(201, 215, 221)
    };
    visuals.widgets.active.bg_fill = if is_dark_mode() {
        Color32::from_rgb(92, 92, 92)
    } else {
        Color32::from_rgb(188, 207, 216)
    };
    // Warnings and errors take the amber and red a field uses for an
    // unapplied or invalid value, in both themes: egui's own are a harsh
    // orange and a pure red, and its light orange sits close to the warm
    // chrome.
    visuals.warn_fg_color = unapplied_value_text();
    visuals.error_fg_color = invalid_value_text();
    if !is_dark_mode() {
        // Separators and code backgrounds, which egui draws in neutral grey.
        visuals.widgets.noninteractive.bg_stroke.color = grid_line();
        visuals.code_bg_color = row_type();
    }
    if !is_dark_mode() && light_theme() == LightTheme::Warm {
        // Buttons: half-white with a faint warm-grey edge, so they lift off
        // the panel yet keep some of its colour; brighter on hover, dimmer
        // when pressed.
        visuals.widgets.inactive.weak_bg_fill = Color32::from_rgba_unmultiplied(255, 255, 255, 128);
        visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(214, 205, 197));
        visuals.widgets.hovered.weak_bg_fill = Color32::from_rgba_unmultiplied(255, 255, 255, 191);
        visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(190, 178, 168));
        visuals.widgets.active.weak_bg_fill = Color32::from_rgba_unmultiplied(255, 255, 255, 64);
        visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(176, 162, 151));
        visuals.widgets.open.weak_bg_fill = Color32::from_rgba_unmultiplied(255, 255, 255, 191);
        visuals.widgets.open.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(190, 178, 168));
    }
    if !is_dark_mode() {
        // Sliders paint both their rail and handle with bg_fill, while
        // buttons use weak_bg_fill. Share the button palette so the light
        // slider no longer disappears into its surrounding panel.
        opaque_widget_fills(&mut visuals, editor_bg());
    }
    visuals.menu_corner_radius = egui::CornerRadius::same(5);
    visuals.window_stroke = Stroke::new(1.0_f32, foundation_group_edge());
    visuals
}

/// Match translucent button colors without showing the slider rail through
/// its handle. Resolve against the surface the controls are drawn on.
pub(in crate::app) fn opaque_widget_fills(visuals: &mut egui::Visuals, background: Color32) {
    visuals.widgets.inactive.bg_fill = background.blend(visuals.widgets.inactive.weak_bg_fill);
    visuals.widgets.hovered.bg_fill = background.blend(visuals.widgets.hovered.weak_bg_fill);
    visuals.widgets.active.bg_fill = background.blend(visuals.widgets.active.weak_bg_fill);
}

fn neutral_button_fill(dark_mode: bool, alpha: u8) -> Color32 {
    if dark_mode {
        Color32::from_rgba_premultiplied(alpha, alpha, alpha, alpha)
    } else {
        // Warm: a brown rather than black, so light-mode buttons tint the
        // warm panels instead of greying them.
        light(Color32::from_rgba_unmultiplied(70, 32, 8, alpha), Color32::from_black_alpha(alpha))
    }
}

fn selection_fill_for(dark_mode: bool) -> Color32 {
    if dark_mode {
        Color32::from_rgb(64, 108, 134) // #406C86
    } else {
        // A clear blue under the theme's dark text: sky in the warm theme,
        // steel in the classic one.
        light(Color32::from_rgb(146, 192, 226), Color32::from_rgb(158, 192, 222)) // #92C0E2 / #9EC0DE
    }
}

fn selection_stroke_for(dark_mode: bool) -> Color32 {
    if dark_mode {
        Color32::from_rgb(120, 170, 198)
    } else {
        Color32::from_rgb(38, 63, 78) // #263F4E
    }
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

/// System CJK faces are fallbacks, shared between contexts rather than reading
/// the large font collections again whenever a preview creates its own fonts.
fn cjk_font_fallbacks() -> &'static [(String, std::sync::Arc<FontData>)] {
    static FONTS: std::sync::OnceLock<Vec<(String, std::sync::Arc<FontData>)>> = std::sync::OnceLock::new();
    FONTS.get_or_init(|| {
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
            paths.iter().find_map(|path| std::fs::read(path).ok().map(|bytes| (*path, bytes))).map(|(path, bytes)| {
                let mut data = FontData::from_owned(bytes);
                if path.ends_with("YuGothR.ttc") {
                    // Yu Gothic's native metrics place fallback glyphs above
                    // the UI baseline, including the Chinese ideographs it
                    // supplies. Correct this face without moving Malgun or
                    // the Chinese fonts whose baseline already lines up.
                    data.tweak.y_offset_factor = 0.375;
                }
                (name.to_owned(), std::sync::Arc::new(data))
            })
        }).collect()
    })
}

pub(in crate::app) fn foundation_fonts() -> FontDefinitions {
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
        let Ok(bytes) = std::fs::read(path) else {
            continue;
        };
        fonts.font_data.insert(
            GLYPH_FALLBACK.to_owned(),
            std::sync::Arc::new(FontData::from_owned(bytes)),
        );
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
    .any(|path| match std::fs::read(path) {
        Ok(bytes) => {
            fonts.font_data.insert(
                FOUNDATION_BOLD.to_owned(),
                std::sync::Arc::new(FontData::from_owned(bytes)),
            );
            true
        }
        Err(_) => false,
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

static DARK_MODE_ENABLED: AtomicBool = AtomicBool::new(false);

pub(in crate::app) fn set_dark_mode(enabled: bool) {
    DARK_MODE_ENABLED.store(enabled, Ordering::Relaxed);
}

pub(in crate::app) fn is_dark_mode() -> bool {
    #[cfg(test)]
    if let Some((dark, _)) = TEST_THEME.get() {
        return dark;
    }
    DARK_MODE_ENABLED.load(Ordering::Relaxed)
}

#[cfg(test)]
thread_local! {
    /// A theme set for this thread alone: see [`with_theme`].
    static TEST_THEME: std::cell::Cell<Option<(bool, LightTheme)>> = const { std::cell::Cell::new(None) };
}

/// Runs `f` with this thread in a theme, whatever the app's frames on other
/// threads set meanwhile.
#[cfg(test)]
pub(in crate::app) fn with_theme<R>(dark: bool, light: LightTheme, f: impl FnOnce() -> R) -> R {
    let before = TEST_THEME.replace(Some((dark, light)));
    let result = f();
    TEST_THEME.set(before);
    result
}

/// Which look light mode takes: Baboon's warm one, or the classic grey one
/// with blue highlights.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::app) enum LightTheme {
    #[default]
    Warm,
    Classic,
}

impl LightTheme {
    pub(in crate::app) const ALL: [LightTheme; 2] = [LightTheme::Warm, LightTheme::Classic];

    /// The name kept in the preferences file.
    pub(in crate::app) fn key(self) -> &'static str {
        match self {
            LightTheme::Warm => "warm",
            LightTheme::Classic => "classic",
        }
    }

    pub(in crate::app) fn from_key(key: &str) -> Option<LightTheme> {
        LightTheme::ALL.into_iter().find(|theme| theme.key() == key)
    }
}

static CLASSIC_LIGHT: AtomicBool = AtomicBool::new(false);

pub(in crate::app) fn set_light_theme(theme: LightTheme) {
    CLASSIC_LIGHT.store(theme == LightTheme::Classic, Ordering::Relaxed);
}

pub(in crate::app) fn light_theme() -> LightTheme {
    #[cfg(test)]
    if let Some((_, light)) = TEST_THEME.get() {
        return light;
    }
    if CLASSIC_LIGHT.load(Ordering::Relaxed) { LightTheme::Classic } else { LightTheme::Warm }
}

/// A light-mode colour: `warm` in the warm theme, `classic` in the classic
/// one.
fn light(warm: Color32, classic: Color32) -> Color32 {
    match light_theme() {
        LightTheme::Warm => warm,
        LightTheme::Classic => classic,
    }
}

/// What light mode draws icons over, for caches of icons darkened to read on
/// it: the darkest of [`icon_backdrops`], so an icon reads on all of them.
/// `None` in dark mode, which leaves icons as drawn.
pub(in crate::app) fn icon_backdrop() -> Option<Color32> {
    if is_dark_mode() {
        return None;
    }
    let luminance = |colour: Color32| {
        let linear = egui::Rgba::from(colour);
        0.2126 * linear.r() + 0.7152 * linear.g() + 0.0722 * linear.b()
    };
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

pub(in crate::app) fn menu_bar() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(50, 50, 50)
    } else {
        // Classic: the top bar's grey, not main's darker 161, on which the
        // status colours read at about 2.5:1.
        light(Color32::from_rgb(229, 204, 178), Color32::from_rgb(219, 219, 216))
    }
}

/// Fill for the selected tab in every tiled tab rack. In dark mode this must
/// sit visibly above the surrounding 31-55 gray fills; the old menu-bar gray
/// was actually darker than document tabs, which hid the active selection.
/// The lines between the window's frame and the workspace: under the menu
/// bar and over the status bar. Light mode draws them in the focused
/// tab's border colour; dark mode keeps its divider.
pub(in crate::app) fn chrome_edge() -> Color32 {
    if is_dark_mode() || light_theme() == LightTheme::Classic { grid_line() } else { focused_tab_border(false) }
}

/// The window's frame: the menu bar and the workspace tab bar. Light mode
/// shares the status bar's peach, so the top and bottom read as one frame
/// around the warmer workspace.
pub(in crate::app) fn chrome_bar() -> Color32 {
    if is_dark_mode() || light_theme() == LightTheme::Classic { row_type() } else { menu_bar() }
}

pub(in crate::app) fn active_tab() -> Color32 {
    active_tab_for(is_dark_mode())
}

fn active_tab_for(dark_mode: bool) -> Color32 {
    if dark_mode {
        Color32::from_rgb(72, 72, 72)
    } else {
        light(Color32::from_rgb(229, 204, 178), Color32::from_rgb(161, 161, 157))
    }
}

pub(in crate::app) fn foundation_blue() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(134, 184, 213)
    } else {
        light(Color32::from_rgb(180, 68, 12), Color32::from_rgb(15, 43, 64))
    }
}

pub(in crate::app) fn left_panel() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(31, 31, 31)
    } else {
        // Warmer than an open page, lighter than the bars around it.
        light(Color32::from_rgb(235, 229, 224), Color32::from_rgb(238, 238, 234))
    }
}

pub(in crate::app) fn editor_bg() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(40, 40, 40)
    } else {
        light(Color32::from_rgb(242, 241, 240), Color32::from_rgb(224, 224, 220))
    }
}

pub(in crate::app) fn row_type() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(55, 55, 55)
    } else {
        light(Color32::from_rgb(236, 232, 228), Color32::from_rgb(219, 219, 216))
    }
}

pub(in crate::app) fn grid_line() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(82, 82, 82)
    } else {
        light(Color32::from_rgb(222, 214, 207), Color32::from_rgb(180, 180, 174))
    }
}

/// Neutral emphasis for the tab owning the currently focused pane.
pub(in crate::app) fn focused_tab_border(dark_mode: bool) -> Color32 {
    if dark_mode {
        Color32::from_gray(160)
    } else {
        // Marks the focused pane without shouting: a muted Baboon Orange,
        // or in the classic theme a steel blue.
        light(Color32::from_rgb(208, 150, 106), Color32::from_rgb(78, 120, 160))
    }
}

pub(in crate::app) fn foundation_group_bg() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(43, 43, 43)
    } else {
        light(Color32::from_rgb(245, 244, 243), Color32::from_rgb(236, 236, 234))
    }
}

pub(in crate::app) fn foundation_documentation_bg() -> Color32 {
    if is_dark_mode() {
        // Use an explicitly premultiplied sRGB overlay. `from_white_alpha`
        // gamma-expands this value, which makes a nominal 5% white look much
        // brighter than the equivalent design-tool/CSS overlay.
        Color32::from_rgba_premultiplied(13, 13, 13, 13)
    } else {
        // The block headers' sand, half-transparent: on an open page it
        // lands at that sand, and deepens on a darker pane, as the input
        // wells do. Documentation and the kit banner read as warm notes.
        light(Color32::from_rgba_unmultiplied(238, 211, 184, 128), Color32::from_black_alpha(13))
    }
}

pub(in crate::app) fn foundation_group_edge() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(82, 82, 82)
    } else {
        light(Color32::from_rgb(216, 207, 199), Color32::from_rgb(152, 152, 148))
    }
}

pub(in crate::app) fn foundation_section_bar() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(68, 68, 68)
    } else {
        light(Color32::from_rgb(242, 231, 219), Color32::from_rgb(214, 214, 210))
    }
}

pub(in crate::app) fn foundation_block_bar() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(72, 72, 72)
    } else {
        // Keep block headers distinct from the section bar without carrying
        // the dark-theme slab into an otherwise light editor.
        light(Color32::from_rgb(240, 226, 212), Color32::from_rgb(204, 204, 200))
    }
}

pub(in crate::app) fn foundation_block_text() -> Color32 {
    text_dark()
}

/// A sound player's playhead: the theme's highlight, blue in dark mode and
/// Baboon Orange in light, as the waveform's played part is.
pub(in crate::app) fn playhead() -> Color32 {
    foundation_blue()
}

/// High-visibility navigation accent used by the filtered block jump. Block
/// headers are mid-gray in both themes, so one bright cyan works cleanly on
/// each without colliding with the green structural-edit controls.
pub(in crate::app) fn foundation_jump_cyan() -> Color32 {
    Color32::from_rgb(77, 208, 225)
}

fn input_fill_for(dark_mode: bool) -> Color32 {
    // Dark mode: the buttons' literal sRGB overlay, black at about 30%.
    // Light mode: a half-transparent warm sand well, set apart from the
    // pale buttons. On an open page it lands at #F0E2D5; on a darker pane
    // it deepens with it, as the dark theme's overlay does.
    if dark_mode {
        Color32::from_black_alpha(77)
    } else {
        light(Color32::from_rgba_unmultiplied(238, 211, 186, 128), neutral_button_fill(true, 77))
    }
}

pub(in crate::app) fn foundation_input() -> Color32 {
    input_fill_for(is_dark_mode())
}

/// Read-only inputs share the palette and fade as a whole in read_only_input_scope.
pub(in crate::app) fn foundation_input_read_only() -> Color32 {
    foundation_input()
}

/// Keep page content equally inset from its side and bottom borders.
pub(in crate::app) fn pane_content_margin() -> egui::Margin {
    egui::Margin { left: 10, right: 10, top: 8, bottom: 10 }
}

pub(in crate::app) fn foundation_input_edge() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(84, 84, 84)
    } else {
        light(Color32::from_rgb(204, 153, 102), Color32::from_rgb(112, 112, 108))
    }
}

pub(in crate::app) fn text_dark() -> Color32 {
    text_dark_for(is_dark_mode())
}

fn text_dark_for(dark_mode: bool) -> Color32 {
    if dark_mode {
        Color32::from_rgb(242, 242, 242)
    } else {
        light(Color32::from_rgb(28, 24, 21), Color32::from_rgb(25, 25, 24))
    }
}

pub(in crate::app) fn subtle_dark() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(164, 164, 164)
    } else {
        light(Color32::from_rgb(110, 102, 96), Color32::from_rgb(82, 82, 78))
    }
}

/// Green for good news worth noticing in passing — an available update sitting
/// in the status bar. Darkened for the light theme so it stays legible against
/// a pale background.
pub(in crate::app) fn good_news() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(126, 205, 133)
    } else {
        Color32::from_rgb(16, 100, 42)
    }
}

/// Shared error fill for inputs: a subtle red tint in either theme.
pub(in crate::app) fn invalid_value_fill() -> Color32 {
    invalid_value_fill_for(is_dark_mode())
}

fn invalid_value_fill_for(dark_mode: bool) -> Color32 {
    if dark_mode {
        Color32::from_rgb(48, 30, 32)
    } else {
        Color32::from_rgb(255, 240, 240)
    }
}

/// Text marking the part of a value that is wrong, legible on
/// [`invalid_value_fill`] and on an ordinary value box.
pub(in crate::app) fn invalid_value_text() -> Color32 {
    invalid_value_text_for(is_dark_mode())
}

fn invalid_value_text_for(dark_mode: bool) -> Color32 {
    if dark_mode {
        Color32::from_rgb(255, 124, 124)
    } else {
        Color32::from_rgb(166, 35, 45)
    }
}

/// Keep an erroneous input's border red even when the input has focus.
pub(in crate::app) fn invalid_value_stroke() -> Stroke {
    Stroke::new(1.0_f32, if is_dark_mode() {
        Color32::from_rgb(171, 70, 76)
    } else {
        Color32::from_rgb(192, 75, 84)
    })
}

/// A rejected draft is visible for correction but is not part of the document.
pub(in crate::app) fn unapplied_value_fill() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(54, 43, 24)
    } else {
        light(Color32::from_rgb(255, 243, 201), Color32::from_rgb(255, 247, 220))
    }
}

pub(in crate::app) fn unapplied_value_text() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(240, 190, 90)
    } else {
        Color32::from_rgb(122, 80, 0)
    }
}

/// Formatting tags in string list text: `<color …>`, `<br/>`.
pub(in crate::app) fn markup_tag_text() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(197, 146, 230)
    } else {
        Color32::from_rgb(121, 46, 156)
    }
}

/// The underline under markup the game won't read the way it looks.
pub(in crate::app) fn markup_warning_text() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(240, 180, 70)
    } else {
        Color32::from_rgb(176, 104, 0)
    }
}

pub(in crate::app) fn function_plot_bg() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(64, 64, 62)
    } else {
        light(Color32::from_rgb(230, 224, 219), Color32::from_rgb(205, 205, 205))
    }
}

pub(in crate::app) fn function_grid_line() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(132, 132, 126)
    } else {
        light(Color32::from_rgb(118, 108, 100), Color32::from_rgb(92, 92, 88))
    }
}

pub(in crate::app) fn foundation_flag_hover() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(58, 58, 56)
    } else {
        light(Color32::from_rgb(236, 232, 228), Color32::from_rgb(232, 232, 228))
    }
}

/// The material/shader pane's backing fill. A near-white one bled through
/// every 1-2px gap between the dark grid's rows and cells in dark mode,
/// outlining the whole editor; dark mode gets a soft grey in the same family
/// as the grid lines instead.
pub(in crate::app) fn material_panel() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(58, 60, 56)
    } else {
        light(Color32::from_rgb(246, 243, 240), Color32::from_rgb(238, 238, 235))
    }
}

pub(in crate::app) fn material_panel_edge() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(72, 74, 70)
    } else {
        light(Color32::from_rgb(196, 184, 174), Color32::from_rgb(168, 168, 162))
    }
}
pub(in crate::app) const MATERIAL_REF_ROW: Color32 = Color32::from_rgb(166, 205, 166);
pub(in crate::app) const MATERIAL_NUMERIC_ROW: Color32 = Color32::from_rgb(232, 191, 171);
pub(in crate::app) const MATERIAL_DATA_ROW: Color32 = Color32::from_rgb(216, 216, 216);
pub(in crate::app) const MATERIAL_GRID: Color32 = Color32::from_rgb(92, 92, 92);
pub(in crate::app) const MATERIAL_INPUT_EDGE: Color32 = Color32::from_rgb(112, 112, 112);
pub(in crate::app) const MATERIAL_DEFAULT_BOX: Color32 = Color32::from_rgb(224, 224, 224);
pub(in crate::app) const MATERIAL_TEXT: Color32 = Color32::from_rgb(20, 20, 20);
pub(in crate::app) const MATERIAL_MUTED_TEXT: Color32 = Color32::from_rgb(96, 96, 96);
pub(in crate::app) const MATERIAL_FUNCTION_ROW: Color32 = Color32::from_rgb(239, 205, 137);

pub(in crate::app) fn disclosure_triangle_green() -> Color32 {
    Color32::from_rgb(34, 205, 84)
}

pub(in crate::app) fn foundation_block_edge() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(94, 94, 94)
    } else {
        light(Color32::from_rgb(214, 200, 188), Color32::from_rgb(154, 154, 149))
    }
}

pub(in crate::app) fn browser_search_bg() -> Color32 {
    if is_dark_mode() {
        Color32::from_black_alpha(102)
    } else {
        // The input wells' fill, as the keyword field beside it; the classic
        // theme keeps its grey.
        light(foundation_input(), Color32::from_rgba_premultiplied(102, 102, 102, 102))
    }
}

pub(in crate::app) fn browser_toolbar_bg() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(68, 68, 68)
    } else {
        light(Color32::from_rgb(238, 236, 234), Color32::from_rgb(226, 226, 222))
    }
}

pub(in crate::app) fn browser_toolbar_active() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(73, 112, 136)
    } else {
        Color32::from_rgb(93, 137, 158)
    }
}

pub(in crate::app) fn context_menu_hover() -> Color32 {
    neutral_button_fill(is_dark_mode(), 26)
}

pub(in crate::app) fn disclosure_triangle_blue() -> Color32 {
    Color32::from_rgb(24, 111, 205)
}

pub(in crate::app) fn material_ref_row() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(30, 58, 40)
    } else {
        MATERIAL_REF_ROW
    }
}

pub(in crate::app) fn material_numeric_row() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(62, 45, 39)
    } else {
        MATERIAL_NUMERIC_ROW
    }
}

pub(in crate::app) fn material_data_row() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(42, 43, 41)
    } else {
        light(Color32::from_rgb(232, 226, 221), Color32::from_rgb(216, 216, 216))
    }
}

pub(in crate::app) fn material_grid_light() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(54, 56, 52)
    } else {
        light(Color32::from_rgb(218, 210, 203), Color32::from_rgb(198, 198, 192))
    }
}

pub(in crate::app) fn material_input_edge() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(82, 86, 78)
    } else {
        light(Color32::from_rgb(175, 162, 152), Color32::from_rgb(112, 112, 112))
    }
}

pub(in crate::app) fn material_text() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(231, 232, 226)
    } else {
        light(Color32::from_rgb(28, 24, 21), Color32::from_rgb(20, 20, 20))
    }
}

#[cfg(test)]
pub(in crate::app) fn material_text_for_bg(bg: Color32) -> Color32 {
    let luminance = 0.2126 * bg.r() as f32 + 0.7152 * bg.g() as f32 + 0.0722 * bg.b() as f32;
    if luminance < 128.0 {
        Color32::from_gray(232)
    } else {
        Color32::from_gray(20)
    }
}

pub(in crate::app) fn material_muted_text() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(155, 158, 150)
    } else {
        light(Color32::from_rgb(110, 102, 96), Color32::from_rgb(96, 96, 96))
    }
}

pub(in crate::app) fn material_function_row() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(58, 47, 32)
    } else {
        MATERIAL_FUNCTION_ROW
    }
}

pub(in crate::app) fn material_delete_text() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(226, 92, 92)
    } else {
        Color32::DARK_RED
    }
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

pub(in crate::app) const MATERIAL_PARAMETER_SECTIONS: &[&str] = &[
    "ALBEDO",
    "BUMP_MAPPING",
    "MATERIAL_MODEL",
    "ENVIRONMENT_MAPPING",
    "SELF_ILLUMINATION",
    "ATMOSPHERE PROPERTIES",
    "MISC",
];

// ---------------------------------------------------------------------------
// Named colours that used to be written inline where they were drawn. Each
// returns exactly what its call sites painted before; the names say what the
// colour is for, so a later change to one role does not drag another along.
// ---------------------------------------------------------------------------

/// The strongest text colour: white on dark, black on light. For a hovered
/// splitter grip and the clear button's cross.
pub(in crate::app) fn text_strong() -> Color32 {
    if is_dark_mode() { Color32::WHITE } else { Color32::BLACK }
}

/// Hover wash behind a row of a custom menu.
pub(in crate::app) fn menu_row_hover() -> Color32 {
    if is_dark_mode() {
        Color32::from_white_alpha(26)
    } else {
        Color32::from_black_alpha(26)
    }
}

/// Dims the window behind a modal panel.
pub(in crate::app) fn modal_scrim() -> Color32 {
    Color32::from_black_alpha(140)
}

/// Whether the visuals `ui` paints with are the dark ones. For caches keyed
/// by theme, which must follow the visuals they were laid out with.
pub(in crate::app) fn visuals_are_dark(ui: &Ui) -> bool {
    ui.visuals().dark_mode
}

/// The egui theme matching the app's.
pub(in crate::app) fn egui_theme() -> egui::Theme {
    if is_dark_mode() { egui::Theme::Dark } else { egui::Theme::Light }
}

/// [`focused_tab_border`] for the visuals `ui` paints with.
pub(in crate::app) fn focused_tab_border_in(ui: &Ui) -> Color32 {
    focused_tab_border(ui.visuals().dark_mode)
}

// Diffs and edited tags.

/// Colour for a tag that this workspace created, with no counterpart in the
/// game. Paired with a `+` marker wherever it is used, so the meaning does not
/// rest on colour alone.
pub(in crate::app) fn added_text() -> Color32 {
    Color32::from_rgb(126, 186, 108)
}

/// Background wash behind the shipped side of a diff, and behind the edited
/// side. Kept dark: the editor draws its own widgets on top, and a strong fill
/// would fight them rather than frame them.
pub(in crate::app) fn removed_wash() -> Color32 {
    Color32::from_rgb(52, 30, 30)
}

pub(in crate::app) fn added_wash() -> Color32 {
    Color32::from_rgb(28, 46, 32)
}

/// Colour for a value or element that is going away. Paired with a `-` marker,
/// so red and green never carry the meaning by themselves.
pub(in crate::app) fn removed_text() -> Color32 {
    Color32::from_rgb(214, 106, 106)
}

/// Colour for a tag or folder holding edits that are not written into the game.
/// The same goldenrod the workspace tab is tinted with.
pub(in crate::app) fn modified_text() -> Color32 {
    Color32::from_rgb(214, 168, 46)
}

/// A mod-export row with nothing to write.
pub(in crate::app) fn unchanged_text() -> Color32 {
    Color32::from_gray(130)
}

/// The goldenrod a Chimp document tab is tinted toward while it has unsaved
/// edits.
pub(in crate::app) fn dirty_tab_tint() -> Color32 {
    Color32::from_rgb(184, 134, 11)
}

/// Accent on a shader parameter edited away from its template's value.
pub(in crate::app) fn shader_modified_accent() -> Color32 {
    Color32::from_rgb(224, 158, 62)
}

/// A value lower than the other side's in a tag comparison.
pub(in crate::app) fn value_decreased() -> Color32 {
    material_delete_text()
}

/// A tick for two things that match: an identical tag, a finished step.
pub(in crate::app) fn match_tick() -> Color32 {
    good_news()
}

/// An open folder's icon in the tag tree.
pub(in crate::app) fn open_folder_icon() -> Color32 {
    disclosure_triangle_green()
}

/// Icons for actions that remove something: Clear, Delete, Remove.
pub(in crate::app) fn destructive_icon() -> Color32 {
    material_delete_text()
}

/// A shader parameter the template no longer uses.
pub(in crate::app) fn unused_value_text() -> Color32 {
    material_delete_text()
}

// Badges, highlights and markers.

/// The four-character group badge beside a tag in the tree.
// A tag group's badge in Groups view: slate in dark mode, a pale slate in
// light mode.
pub(in crate::app) fn group_badge_fill() -> Color32 {
    if is_dark_mode() { Color32::from_rgb(48, 58, 66) } else { Color32::from_rgb(232, 237, 240) }
}

pub(in crate::app) fn group_badge_edge() -> Color32 {
    if is_dark_mode() { Color32::from_rgb(76, 89, 98) } else { Color32::from_rgb(196, 206, 213) }
}

pub(in crate::app) fn group_badge_text() -> Color32 {
    if is_dark_mode() { Color32::from_rgb(226, 235, 240) } else { Color32::from_rgb(58, 70, 79) }
}

/// The welcome screen's left column, over the page. Dark mode shades it;
/// light mode lays a pale tint over it instead, so it stays light: sand in
/// the warm theme, the same lightness in grey in the classic one.
pub(in crate::app) fn welcome_side_panel() -> Color32 {
    if is_dark_mode() {
        Color32::from_black_alpha(51)
    } else {
        light(
            Color32::from_rgba_unmultiplied(238, 211, 184, 80),
            Color32::from_rgba_unmultiplied(214, 214, 212, 80),
        )
    }
}

/// A navigation section's title (Favorites, Shortcuts, Recents) beside its
/// `accent` icon. Light mode writes it in the text colour, since a pale
/// accent such as the favourite star's yellow reads poorly on the light
/// panel.
pub(in crate::app) fn navigation_title_text(accent: Color32) -> Color32 {
    if is_dark_mode() { accent } else { text_dark() }
}

/// A favourite's filled star.
pub(in crate::app) fn favourite_star() -> Color32 {
    Color32::from_rgb(242, 196, 48)
}

/// Marks string rows waiting to be pasted: cut rows, then copied rows.
pub(in crate::app) fn clipboard_cut_mark() -> Color32 {
    Color32::from_rgb(255, 209, 56)
}

pub(in crate::app) fn clipboard_copy_mark() -> Color32 {
    Color32::from_rgb(71, 174, 235)
}

/// Background behind text matching a find, and behind the match the find
/// is on. Text over either is [`search_match_text`].
pub(in crate::app) fn search_match_bg() -> Color32 {
    Color32::from_rgb(255, 220, 70)
}

pub(in crate::app) fn search_active_match_bg() -> Color32 {
    Color32::from_rgb(255, 168, 38)
}

pub(in crate::app) fn search_match_text() -> Color32 {
    Color32::BLACK
}

/// The glow behind a block a reference jump landed on.
pub(in crate::app) fn jump_glow() -> Color32 {
    Color32::from_rgba_unmultiplied(255, 214, 0, 38)
}

/// The blue "?" beside a field name with documentation.
pub(in crate::app) fn help_cue() -> Color32 {
    Color32::from_rgb(61, 161, 204)
}

/// A tag saved with a different layout than its definitions (the triangle,
/// and the "!" painted on it), and the header note on a tag whose edits have
/// nowhere to be written. Warning-coloured rather than error-coloured: nothing
/// is wrong, and the tag is fully editable.
pub(in crate::app) fn read_only_badge() -> Color32 {
    Color32::from_rgb(210, 145, 60)
}

pub(in crate::app) fn read_only_badge_mark() -> Color32 {
    Color32::from_rgb(30, 30, 30)
}

/// The filled Import button on the Blam! surface: dark green with white text
/// in both themes.
pub(in crate::app) fn import_button_fill() -> Color32 {
    Color32::from_rgb(40, 122, 62)
}

// Function graphs.

/// The two curves of a function graph: the first, then the second.
pub(in crate::app) fn graph_curve(graph: usize) -> Color32 {
    if graph == 0 {
        Color32::from_rgb(42, 190, 72)
    } else {
        Color32::from_rgb(220, 55, 55)
    }
}

/// The wash under a function graph's curve.
pub(in crate::app) fn graph_curve_fill(graph: usize) -> Color32 {
    if graph == 0 {
        Color32::from_rgba_unmultiplied(42, 190, 72, 26)
    } else {
        Color32::from_rgba_unmultiplied(220, 55, 55, 26)
    }
}

/// The box a function graph sits in.
pub(in crate::app) fn graph_container_fill() -> Color32 {
    if is_dark_mode() {
        Color32::from_black_alpha(64)
    } else {
        Color32::BLACK
    }
}

/// The band a function's exclusion range covers, and its edges.
pub(in crate::app) fn graph_band_fill() -> Color32 {
    Color32::from_white_alpha(28)
}

pub(in crate::app) fn graph_band_edge() -> Color32 {
    Color32::from_white_alpha(120)
}

// Terminal, progress and help.

/// The terminal pane's background, dark in both themes.
pub(in crate::app) fn terminal_bg() -> Color32 {
    Color32::from_rgb(24, 24, 23)
}

/// Terminal text: ordinary lines, then warnings, errors and successes.
pub(in crate::app) fn terminal_text() -> Color32 {
    Color32::from_rgb(232, 232, 228)
}

pub(in crate::app) fn terminal_warning_text() -> Color32 {
    Color32::from_rgb(238, 196, 91)
}

pub(in crate::app) fn terminal_error_text() -> Color32 {
    Color32::from_rgb(244, 105, 105)
}

pub(in crate::app) fn terminal_success_text() -> Color32 {
    Color32::from_rgb(123, 184, 137)
}

/// A dark-mode slider's rail: a see-through shade, so it sinks into
/// whatever it is drawn on, a card's header bar or its body.
pub(in crate::app) fn slider_rail_dark() -> Color32 {
    Color32::from_black_alpha(90)
}

/// A progress bar's track and its fill.
pub(in crate::app) fn progress_track() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(31, 31, 30)
    } else {
        light(Color32::from_rgb(226, 208, 194), Color32::from_rgb(215, 215, 210))
    }
}

pub(in crate::app) fn progress_fill() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(69, 111, 132)
    } else {
        Color32::from_rgb(91, 146, 172)
    }
}

/// Behind a block of script in the help window.
pub(in crate::app) fn help_code_bg() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(24, 27, 29)
    } else {
        light(Color32::from_rgb(247, 238, 231), Color32::from_rgb(238, 241, 243))
    }
}

// Settings cards.

/// A settings card, and one holding a setting that does not work.
pub(in crate::app) fn settings_card_fill() -> Color32 {
    settings_card_fill_for(is_dark_mode())
}

fn settings_card_fill_for(dark_mode: bool) -> Color32 {
    if dark_mode {
        Color32::from_rgba_premultiplied(13, 13, 13, 13)
    } else {
        Color32::from_black_alpha(13)
    }
}

pub(in crate::app) fn settings_card_invalid_fill() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(98, 40, 36)
    } else {
        Color32::from_rgb(255, 222, 216)
    }
}

/// Widgets inside a light settings card get opaque fills over the card's
/// tint, so they read as they do elsewhere; dark cards keep the default.
pub(in crate::app) fn settings_card_widget_fills(ui: &mut Ui) {
    if !ui.visuals().dark_mode {
        let background = editor_bg().blend(settings_card_fill_for(false));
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

pub(in crate::app) fn json_syntax_colors(dark_mode: bool) -> JsonSyntaxColors {
    if dark_mode {
        JsonSyntaxColors {
            plain: Color32::from_rgb(210, 214, 222),
            key: Color32::from_rgb(244, 191, 92),
            string: Color32::from_rgb(190, 235, 125),
            path: Color32::from_rgb(232, 157, 222),
            number: Color32::from_rgb(242, 139, 130),
            literal: Color32::from_rgb(105, 190, 255),
            punctuation: Color32::from_rgb(105, 210, 225),
        }
    } else {
        JsonSyntaxColors {
            plain: Color32::from_rgb(45, 50, 58),
            key: Color32::from_rgb(145, 91, 0),
            string: Color32::from_rgb(55, 112, 15),
            path: Color32::from_rgb(154, 52, 136),
            number: Color32::from_rgb(185, 62, 48),
            literal: Color32::from_rgb(0, 104, 178),
            punctuation: Color32::from_rgb(0, 112, 128),
        }
    }
}

// Bitmap channel buttons.

/// A bitmap channel toggle when on: its 40% fill and its icon colour. The
/// premultiplied values are deliberate: `from_rgba_unmultiplied` converts
/// saturated colours through linear space, which looks much brighter than a
/// restrained UI fill.
pub(in crate::app) fn bitmap_channel_colors(icon: ButtonIcon) -> (Color32, Color32) {
    match icon {
        ButtonIcon::ChannelRed => (
            Color32::from_rgba_premultiplied(102, 0, 0, 102),
            Color32::from_rgb(255, 0, 0),
        ),
        ButtonIcon::ChannelGreen => (
            Color32::from_rgba_premultiplied(0, 102, 0, 102),
            Color32::from_rgb(0, 255, 0),
        ),
        ButtonIcon::ChannelBlue => (
            Color32::from_rgba_premultiplied(0, 0, 102, 102),
            Color32::from_rgb(0, 0, 255),
        ),
        ButtonIcon::ChannelAlpha if is_dark_mode() => (
            Color32::from_rgba_premultiplied(102, 102, 102, 102),
            Color32::WHITE,
        ),
        ButtonIcon::ChannelAlpha => (
            Color32::from_rgba_premultiplied(0, 0, 0, 102),
            Color32::BLACK,
        ),
        _ => (Color32::TRANSPARENT, Color32::TRANSPARENT),
    }
}

// Statuses. Every error, warning and success message shares one of three
// colours, invalid_value_text, unapplied_value_text and good_news, each
// legible in both themes; these names say where each is used.
// Warnings that something will be lost or overwritten were red before the
// colours were shared, so they keep the error red rather than amber.

/// Warnings in the import, compatibility and cache windows.
pub(in crate::app) fn import_warning_text() -> Color32 {
    unapplied_value_text()
}

/// Notes that an action will replace or lose something: mods, Chimp,
/// closing documents, container dumps.
pub(in crate::app) fn replace_warning_text() -> Color32 {
    invalid_value_text()
}

/// Errors in Chimp's property editor and save dialog.
pub(in crate::app) fn chimp_error_text() -> Color32 {
    invalid_value_text()
}

/// A save or close that failed, and a missing source folder.
pub(in crate::app) fn save_error_text() -> Color32 {
    invalid_value_text()
}

/// Saving over the installed game's containers.
pub(in crate::app) fn installed_overwrite_text() -> Color32 {
    invalid_value_text()
}

/// Errors in Chimp's document view and the Model Preview's panels.
pub(in crate::app) fn panel_error_text() -> Color32 {
    invalid_value_text()
}

/// A bitmap that could not be shown.
pub(in crate::app) fn bitmap_error_text() -> Color32 {
    invalid_value_text()
}

/// A game's placeholder badge in Port Tags, until each game has its own
/// engine icon.
pub(in crate::app) fn game_badge_fill() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(52, 92, 140)
    } else {
        Color32::from_rgb(70, 120, 180)
    }
}

/// The placeholder badge's label.
pub(in crate::app) fn game_badge_text() -> Color32 {
    Color32::WHITE // fixed: white reads on the badge's blue in both themes
}

/// Port Tags' good-news banner ("Tag Compatibility"): a green wash behind
/// the window's own text colour.
pub(in crate::app) fn port_good_fill() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(38, 66, 40)
    } else {
        Color32::from_rgb(222, 242, 222)
    }
}

/// The good-news banner's border.
pub(in crate::app) fn port_good_edge() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(70, 130, 74)
    } else {
        Color32::from_rgb(120, 190, 124)
    }
}

/// The banner across a tag whose file changed on disk while it had unsaved
/// edits: an amber wash behind the pane's own text colour.
pub(in crate::app) fn disk_banner_fill() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(72, 56, 22)
    } else {
        Color32::from_rgb(252, 240, 204)
    }
}

/// The changed-on-disk banner's border.
pub(in crate::app) fn disk_banner_edge() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(140, 104, 32)
    } else {
        Color32::from_rgb(222, 176, 72)
    }
}

/// The changed-on-disk banner's warning icon.
pub(in crate::app) fn disk_banner_icon() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(242, 196, 48)
    } else {
        Color32::from_rgb(176, 120, 0)
    }
}

/// The banner across a tag whose file was deleted: a red wash behind the
/// pane's own text colour.
pub(in crate::app) fn disk_missing_fill() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(78, 32, 30)
    } else {
        Color32::from_rgb(252, 226, 223)
    }
}

/// The deleted-file banner's border.
pub(in crate::app) fn disk_missing_edge() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(158, 62, 56)
    } else {
        Color32::from_rgb(224, 128, 118)
    }
}

/// The deleted-file banner's warning icon, and the dot on its tag's tab.
pub(in crate::app) fn disk_missing_icon() -> Color32 {
    if is_dark_mode() {
        Color32::from_rgb(240, 92, 80)
    } else {
        Color32::from_rgb(200, 48, 38)
    }
}

/// Read-only and missing notes in Chimp's headers and the New Tag window.
pub(in crate::app) fn header_notice_text() -> Color32 {
    unapplied_value_text()
}

/// A browser filter that cannot match as typed.
pub(in crate::app) fn filter_warning_text() -> Color32 {
    unapplied_value_text()
}

/// Settings that need attention.
pub(in crate::app) fn settings_warning_text() -> Color32 {
    unapplied_value_text()
}

/// Expert mode's note in the reference picker.
pub(in crate::app) fn expert_mode_text() -> Color32 {
    unapplied_value_text()
}

/// A drop target that will take what is dragged over it, and a search's
/// result count.
pub(in crate::app) fn accept_text() -> Color32 {
    good_news()
}

/// The Add icon on a shortcut row.
pub(in crate::app) fn add_icon() -> Color32 {
    good_news()
}

/// Errors and archive names in Chimp's browser.
pub(in crate::app) fn chimp_browser_error_text() -> Color32 {
    invalid_value_text()
}

pub(in crate::app) fn chimp_archive_text() -> Color32 {
    Color32::from_rgb(210, 150, 70)
}

/// Untyped bytes Chimp keeps read-only.
pub(in crate::app) fn chimp_raw_value_text() -> Color32 {
    unapplied_value_text()
}

/// Errors in the git review window.
pub(in crate::app) fn review_error_text() -> Color32 {
    invalid_value_text()
}

/// Errors in the first-run window.
pub(in crate::app) fn first_run_error_text() -> Color32 {
    invalid_value_text()
}

/// A reference to a tag that is not in the kit.
pub(in crate::app) fn reference_missing_text() -> Color32 {
    invalid_value_text()
}

/// An error message in a window.
pub(in crate::app) fn error_text() -> Color32 {
    invalid_value_text()
}

/// How long a status message stays on the status line before it clears.
/// Without this the last thing that happened sits there indefinitely, which
/// reads as current state long after it stopped being true.
pub(in crate::app) const STATUS_LINGER_SECS: f64 = 5.0;

pub(in crate::app) const FOUNDATION_LABEL_WIDTH: f32 = 280.0;

#[cfg(test)]
mod tests {
    use super::*;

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
    #[cfg(windows)]
    fn installed_cjk_text_is_vertically_centered_with_latin_text() {
        let ctx = egui::Context::default();
        ctx.set_fonts(foundation_fonts());
        let _ = crate::app::run_ui_test(&ctx, Default::default(), |ui| {
            ui.fonts_mut(|fonts| {
                for size in [12.0, 16.0] {
                    let font = FontId::proportional(size);
                    let samples = ["English", "日本語", "简体中文", "繁體中文", "한국어", "汉字體中文", "English 日本語 中文 한국어"];
                    let centers: Vec<_> = samples.iter().map(|sample| {
                        let galley = fonts.layout_no_wrap(sample.to_string(), font.clone(), Color32::WHITE);
                        (sample, galley.mesh_bounds.center().y - galley.size().y * 0.5)
                    }).collect();
                    for (_, center) in &centers[1..] {
                        assert!((center - centers[0].1).abs() <= 1.5, "font size {size}: rendered centers {centers:?}");
                    }
                }
            });
        });
    }

    #[test]
    fn installed_cjk_fallbacks_render_in_text_fields_labels_and_headers() {
        let definitions = foundation_fonts();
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
        assert_eq!(neutral_button_fill(true, 26).to_array(), [26, 26, 26, 26]);
        assert_eq!(neutral_button_fill(true, 51).to_array(), [51, 51, 51, 51]);
        // Warm light mode: a warm brown at the same opacity, not black.
        with_theme(false, LightTheme::Warm, || {
            let light = neutral_button_fill(false, 26);
            assert_eq!(light.a(), 26);
            assert!(light.r() > light.g() && light.g() > light.b(), "{light:?}");
            assert_eq!(neutral_button_fill(false, 51).a(), 51);
        });
    }

    /// WCAG contrast ratio between two opaque colors.
    fn contrast(a: Color32, b: Color32) -> f32 {
        let luminance = |c: Color32| {
            let channel = |v: u8| {
                let v = f32::from(v) / 255.0;
                if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * channel(c.r()) + 0.7152 * channel(c.g()) + 0.0722 * channel(c.b())
        };
        let (x, y) = (luminance(a) + 0.05, luminance(b) + 0.05);
        x.max(y) / x.min(y)
    }

    const THEMES: [(bool, LightTheme); 3] =
        [(false, LightTheme::Warm), (false, LightTheme::Classic), (true, LightTheme::Warm)];

    /// The classic light theme is main's grey look: its panels, pages and
    /// navy accent are the ones Baboon had before the warm theme.
    #[test]
    fn the_classic_light_theme_keeps_the_grey_look() {
        with_theme(false, LightTheme::Classic, || {
            assert_eq!(editor_bg(), Color32::from_rgb(224, 224, 220));
            assert_eq!(left_panel(), Color32::from_rgb(238, 238, 234));
            assert_eq!(row_type(), Color32::from_rgb(219, 219, 216));
            assert_eq!(menu_bar(), row_type(), "the status bar matches the top bar");
            assert_eq!(chrome_bar(), row_type());
            assert_eq!(foundation_blue(), Color32::from_rgb(15, 43, 64));
            assert_eq!(neutral_button_fill(false, 26), Color32::from_black_alpha(26));
            // Blue highlights rather than orange.
            let border = focused_tab_border(false);
            assert!(border.b() > border.r(), "{border:?}");
        });
        with_theme(false, LightTheme::Warm, || {
            assert_eq!(editor_bg(), Color32::from_rgb(242, 241, 240));
            assert_eq!(chrome_bar(), menu_bar());
        });
    }

    /// Selected text reads on the selection in every theme. The classic
    /// theme's old #4B7D9B selection held dark text at about 4:1.
    #[test]
    fn selected_text_reads_on_the_selection_in_every_theme() {
        for (dark, light) in THEMES {
            with_theme(dark, light, || {
                let ratio = contrast(text_dark(), selection_fill_for(dark));
                assert!(ratio >= 4.5, "{light:?}, dark {dark}: {ratio:.2}");
            });
        }
        assert!(contrast(text_dark_for(false), Color32::from_rgb(75, 125, 155)) < 4.5);
    }

    /// Error, warning and success messages read at 4.5:1 on the pages,
    /// panels and status bar they sit on, in every theme. The warm status
    /// bar held the success green at 3.8:1.
    #[test]
    fn status_colours_read_on_every_theme_background() {
        for (dark, light) in THEMES {
            with_theme(dark, light, || {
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
                        assert!(ratio >= 4.5, "{name} on the {place}, {light:?}, dark {dark}: {ratio:.2}");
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
        for dark in [false, true] {
            let fill = invalid_value_fill_for(dark);
            assert!(contrast(text_dark_for(dark), fill) >= 7.0, "text on the fill, dark {dark}");
            assert!(contrast(invalid_value_text_for(dark), fill) >= 4.5, "marked text on the fill, dark {dark}");
        }
        assert!(contrast(text_dark_for(true), Color32::from_rgb(0xFF, 0xC0, 0xCB)) < 1.5);
        assert_eq!(invalid_value_fill_for(false), Color32::from_rgb(255, 240, 240), "subtle red tint");
    }

    #[test]
    fn selection_colors_are_lighter_with_a_dark_border_in_light_mode() {
        assert_eq!(selection_fill_for(true), Color32::from_rgb(64, 108, 134));
        with_theme(false, LightTheme::Warm, || {
            assert_eq!(selection_fill_for(false), Color32::from_rgb(146, 192, 226));
            assert_eq!(selection_stroke_for(false), Color32::from_rgb(38, 63, 78));
        });
    }

    // Unit tests for shared visual-style helpers.
    // It owns test-only characterization and does not participate in runtime application behavior.

    #[test]
    fn material_text_for_bg_chooses_contrasting_foreground() {
        assert_eq!(
            material_text_for_bg(Color32::from_rgb(42, 43, 41)),
            Color32::from_gray(232)
        );
        assert_eq!(
            material_text_for_bg(Color32::from_rgb(232, 191, 171)),
            Color32::from_gray(20)
        );
    }

    #[test]
    fn dark_active_tab_is_lighter_than_every_tab_rack_background() {
        let active = active_tab_for(true);
        assert_eq!(active, Color32::from_rgb(72, 72, 72));
        assert!(active.r() > 55, "document/Chimp inactive gray");
        assert!(active.r() > 31, "workspace inactive gray");
    }

    #[test]
    fn light_active_tab_keeps_the_existing_menu_bar_color() {
        with_theme(false, LightTheme::Warm, || {
            assert_eq!(active_tab_for(false), Color32::from_rgb(229, 204, 178));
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
        assert_ne!(egui::Visuals::light().widgets.hovered.expansion, 1.0);

        let style = foundation_style();
        assert_eq!(style.animation_time, 1.0 / 12.0);
        assert_eq!(style.spacing.scroll.fade.strength, 0.0);
        assert_eq!(style.interaction.resize_grab_radius_side, 5.0);
        // Set the same in either theme; the theme is a global other tests read,
        // so it is left as it is.
        let visuals = foundation_visuals();
        assert_eq!(visuals.widgets.hovered.expansion, 1.0);
        assert_eq!(visuals.widgets.active.expansion, 1.0);
        assert!(matches!(visuals.handle_shape, egui::style::HandleShape::Circle));
    }
}

/// A keyword pill's colours, from its Manage Keywords colour.
pub(in crate::app) struct KeywordPillColours {
    pub(in crate::app) fill: Color32,
    pub(in crate::app) border: Option<Color32>,
    pub(in crate::app) dot: Option<Color32>,
    pub(in crate::app) text: Color32,
}

/// A keyword pill's colours: its colour tints the fill and border and
/// colours the dot, a darker version of each colour for dark mode. No colour
/// is grey, so every pill has the same dot and border.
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
    let hue = match (colour, dark) {
        (K::Red, false) => Color32::from_rgb(238, 120, 120),
        (K::Orange, false) => Color32::from_rgb(238, 170, 112),
        (K::Yellow, false) => Color32::from_rgb(230, 208, 104),
        (K::Green, false) => Color32::from_rgb(112, 212, 112),
        (K::Teal, false) => Color32::from_rgb(104, 214, 186),
        (K::Blue, false) => Color32::from_rgb(120, 170, 238),
        (K::Purple, false) => Color32::from_rgb(170, 136, 238),
        (K::Pink, false) => Color32::from_rgb(236, 128, 200),
        (K::Grey, false) => Color32::from_rgb(172, 172, 172),
        (K::Red, true) => Color32::from_rgb(204, 72, 72),
        (K::Orange, true) => Color32::from_rgb(204, 128, 64),
        (K::Yellow, true) => Color32::from_rgb(192, 170, 64),
        (K::Green, true) => Color32::from_rgb(72, 172, 72),
        (K::Teal, true) => Color32::from_rgb(64, 172, 140),
        (K::Blue, true) => Color32::from_rgb(72, 132, 204),
        (K::Purple, true) => Color32::from_rgb(132, 98, 204),
        (K::Pink, true) => Color32::from_rgb(192, 72, 142),
        (K::Grey, true) => Color32::from_rgb(128, 128, 128),
    };
    if dark {
        KeywordPillColours {
            fill: mix(background, hue, 0.32),
            border: Some(mix(background, hue, 0.58)),
            dot: Some(hue),
            text: mix(Color32::from_rgb(240, 240, 240), hue, 0.18),
        }
    } else {
        KeywordPillColours {
            fill: mix(background, hue, 0.38),
            border: Some(mix(hue, Color32::from_rgb(96, 88, 84), 0.45)),
            dot: Some(hue),
            text: mix(Color32::from_rgb(44, 40, 38), hue, 0.22),
        }
    }
}
