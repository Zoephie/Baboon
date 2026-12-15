//! Shared illustrated loading state for content-sized waits.

use super::*;

const LOADING_SPINNER_SIZE: f32 = 256.0;
const LOADING_TEXT_SPACE: f32 = 64.0;
const LOADING_REVOLUTION_SECONDS: f32 = 4.0;
/// Rotation resamples an already-rasterized SVG texture. Rendering above the
/// display resolution first keeps curves and one-pixel lines clean while they
/// move, especially on fractional Windows display scales such as 150%.
const LOADING_RASTER_SCALE: f32 = 2.0;

/// The colours written in the artwork, which are the dark built-in theme's
/// `loading.*` colours, so the files preview as they draw. Each is replaced
/// by its token's colour in the installed theme.
const SOURCE_PRIMARY: &str = "#BFBFBF";
const SOURCE_SECONDARY: &str = "#808080";
const SOURCE_LINES: &str = "#404040";

/// The backdrop disc's opacity in the artwork, and in light themes, where
/// the same disc over a pale page reads heavier.
const SOURCE_BACKGROUND_OPACITY: &str = "0.4";
const LIGHT_BACKGROUND_OPACITY: &str = "0.25";

const LOADING_BACKGROUND_SVG: &str = include_root_str!("assets/loading/loading-background.svg");
const LOADING_INNER_SVG: &str = include_root_str!("assets/loading/loading-inner.svg");
const LOADING_OUTER_SVG: &str = include_root_str!("assets/loading/loading-outer.svg");

/// The artwork's colours in the installed theme, and its backdrop's
/// opacity: what the recoloured SVGs and their URIs are keyed by. Held as
/// colours, not text, so asking whether the theme changed formats nothing.
#[derive(Clone, Copy, PartialEq)]
struct LoadingColors {
    primary: Color32,
    secondary: Color32,
    lines: Color32,
    background_opacity: &'static str,
}

/// `color` as the artwork spells its colours: `#RRGGBB`, upper case.
fn svg_hex(color: Color32) -> String {
    format!("#{:02X}{:02X}{:02X}", color.r(), color.g(), color.b())
}

impl LoadingColors {
    fn installed() -> Self {
        Self {
            primary: loading_primary(),
            secondary: loading_secondary(),
            lines: loading_lines(),
            // fixed: the backdrop's opacity follows the appearance; it is not a colour
            background_opacity: if is_dark_mode() {
                SOURCE_BACKGROUND_OPACITY
            } else {
                LIGHT_BACKGROUND_OPACITY
            },
        }
    }

    /// Names the colours in an image URI, so artwork in other colours is
    /// another image.
    fn key(&self) -> String {
        format!(
            "{}{}{}-{}",
            &svg_hex(self.primary)[1..],
            &svg_hex(self.secondary)[1..],
            &svg_hex(self.lines)[1..],
            self.background_opacity
        )
    }
}

/// `source` drawn in `colors`. The semantic classes in the SVGs document
/// which artwork uses each colour.
///
/// One pass over the source: replacing the tokens one after another let a
/// theme colour equal to a later token (a primary of `#808080`, say) be
/// replaced again, drawing the primary arcs in the secondary colour.
fn recoloured_loading_svg(source: &str, colors: &LoadingColors) -> String {
    let swaps = [
        (SOURCE_PRIMARY.to_owned(), svg_hex(colors.primary)),
        (SOURCE_SECONDARY.to_owned(), svg_hex(colors.secondary)),
        (SOURCE_LINES.to_owned(), svg_hex(colors.lines)),
        (
            format!("fill-opacity=\"{SOURCE_BACKGROUND_OPACITY}\""),
            format!("fill-opacity=\"{}\"", colors.background_opacity),
        ),
    ];
    let mut out = String::with_capacity(source.len());
    let mut rest = source;
    while let Some((at, from, to)) = swaps
        .iter()
        .filter_map(|(from, to)| rest.find(from.as_str()).map(|at| (at, from, to)))
        .min_by_key(|(at, _, _)| *at)
    {
        out.push_str(&rest[..at]);
        out.push_str(to);
        rest = &rest[at + from.len()..];
    }
    out.push_str(rest);
    out
}

/// The artwork recoloured for one theme, made once per theme rather than per
/// spinner per frame.
struct ThemedArt {
    colors: LoadingColors,
    key: String,
    background: std::sync::Arc<[u8]>,
    outer: std::sync::Arc<[u8]>,
    inner: std::sync::Arc<[u8]>,
    /// The raster sizes and display scales its URIs were made at, so they can
    /// be forgotten when the theme changes.
    rasters: Vec<(u32, f32)>,
}

const LOADING_PARTS: [&str; 3] = ["background", "outer", "inner"];

impl ThemedArt {
    fn new(colors: LoadingColors) -> Self {
        let svg = |source: &str| -> std::sync::Arc<[u8]> {
            recoloured_loading_svg(source, &colors).into_bytes().into()
        };
        Self {
            colors,
            key: colors.key(),
            background: svg(LOADING_BACKGROUND_SVG),
            outer: svg(LOADING_OUTER_SVG),
            inner: svg(LOADING_INNER_SVG),
            rasters: Vec::new(),
        }
    }

    /// Every image URI this theme's artwork has been drawn under.
    fn uris(&self) -> Vec<String> {
        self.rasters
            .iter()
            .flat_map(|&(raster_pixels, pixels_per_point)| {
                LOADING_PARTS.map(|part| {
                    loading_image_uri(part, &self.key, raster_pixels, pixels_per_point)
                })
            })
            .collect()
    }
}

/// Make `slot` hold the artwork for `colors`, and note the raster it is about
/// to be drawn at. Returns the URIs of the theme it replaced, if any.
fn refresh_themed_art(
    slot: &mut Option<ThemedArt>,
    colors: LoadingColors,
    raster: (u32, f32),
) -> (&ThemedArt, Vec<String>) {
    let mut stale = Vec::new();
    if slot.as_ref().is_some_and(|art| art.colors != colors)
        && let Some(old) = slot.take()
    {
        stale = old.uris();
    }
    let art = slot.get_or_insert_with(|| ThemedArt::new(colors));
    if !art.rasters.contains(&raster) {
        art.rasters.push(raster);
    }
    (art, stale)
}

/// The three parts' image URIs and bytes in the installed theme, at
/// `raster_pixels`. The images of a theme that is no longer installed are
/// forgotten: egui keeps every (uri, size) rasterization for the life of the
/// process, and each step of dragging a `loading.*` colour in the Theme
/// Editor is another theme.
fn themed_loading_parts(
    ctx: &egui::Context,
    raster_pixels: u32,
    pixels_per_point: f32,
) -> [(String, std::sync::Arc<[u8]>); 3] {
    std::thread_local! {
        static ART: std::cell::RefCell<Option<ThemedArt>> = const { std::cell::RefCell::new(None) };
    }
    let colors = LoadingColors::installed();
    let (parts, stale) = ART.with(|slot| {
        let mut slot = slot.borrow_mut();
        let (art, stale) = refresh_themed_art(&mut slot, colors, (raster_pixels, pixels_per_point));
        let uri = |part| loading_image_uri(part, &art.key, raster_pixels, pixels_per_point);
        let parts = [
            (uri(LOADING_PARTS[0]), art.background.clone()),
            (uri(LOADING_PARTS[1]), art.outer.clone()),
            (uri(LOADING_PARTS[2]), art.inner.clone()),
        ];
        (parts, stale)
    });
    for uri in &stale {
        ctx.forget_image(uri);
    }
    parts
}

/// The pixel size to rasterize artwork drawn `size` points wide at.
///
/// Rounded up to a quarter-octave step rather than used exactly. egui keeps
/// every (uri, size) rasterization for the life of the process, and makes it
/// on the UI thread, so an exact size gave every thumbnail-slider position and
/// every resize of a small pane its own pair of SVG renders and textures —
/// never freed. The ladder bounds that to a handful per part, and oversamples
/// by between 2x and 2.4x instead of exactly 2x.
fn loading_raster_pixels(size: f32, pixels_per_point: f32) -> u32 {
    let needed = (size * pixels_per_point * LOADING_RASTER_SCALE).max(1.0);
    let quarter_octaves = (needed.log2() * 4.0).ceil();
    2.0_f32.powf(quarter_octaves / 4.0).ceil() as u32
}

fn loading_image_uri(part: &str, theme: &str, raster_pixels: u32, pixels_per_point: f32) -> String {
    let dpi = (pixels_per_point * 100.0).round().max(1.0) as u32;
    format!("bytes://baboon_loading/{part}-{theme}-dpi{dpi}-{raster_pixels}px.svg")
}

fn paint_loading_art(ui: &Ui, rect: egui::Rect, include_background: bool) {
    let size = rect.width().min(rect.height());
    let pixels_per_point = ui.ctx().pixels_per_point();
    let raster_pixels = loading_raster_pixels(size, pixels_per_point);
    let raster_size = Vec2::splat(raster_pixels as f32 / pixels_per_point);
    let [background, outer, inner] = themed_loading_parts(ui.ctx(), raster_pixels, pixels_per_point);

    if include_background {
        egui::Image::from_bytes(background.0, egui::load::Bytes::Shared(background.1))
            .fit_to_exact_size(raster_size)
            .paint_at(ui, rect);
    }

    let seconds = ui.input(|input| input.time) as f32;
    let angle = (seconds * std::f32::consts::TAU / LOADING_REVOLUTION_SECONDS)
        .rem_euclid(std::f32::consts::TAU);
    let center = Vec2::splat(0.5);

    egui::Image::from_bytes(outer.0, egui::load::Bytes::Shared(outer.1))
        .fit_to_exact_size(raster_size)
        .rotate(angle, center)
        .paint_at(ui, rect);

    egui::Image::from_bytes(inner.0, egui::load::Bytes::Shared(inner.1))
        .fit_to_exact_size(raster_size)
        .rotate(-angle, center)
        .paint_at(ui, rect);

    ui.ctx()
        .request_repaint_after(std::time::Duration::from_millis(16));
}

fn paint_loading_spinner(ui: &mut Ui, size: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    paint_loading_art(ui, rect, true);
}

/// Paint only the counter-rotating rings, centered inside an existing preview
/// frame. The transparent 256-point artwork scales down for smaller thumbnails.
pub(in crate::app) fn paint_loading_rings(ui: &Ui, container: egui::Rect) {
    paint_loading_rings_sized(ui, container, LOADING_SPINNER_SIZE);
}

/// Paint the rings-only indicator with an explicit maximum size. Sidebars use
/// a smaller ceiling than previews so the activity reads as secondary to the
/// full illustrated loading state in the main canvas.
pub(in crate::app) fn paint_loading_rings_sized(
    ui: &Ui,
    container: egui::Rect,
    max_size: f32,
) {
    let size = max_size.min(container.width()).min(container.height());
    if size <= 0.0 {
        return;
    }

    let rect = egui::Rect::from_center_size(container.center(), Vec2::splat(size));
    paint_loading_art(ui, rect, false);
}

/// The title's and each progress line's height under the rings, and the gap
/// between the rings and the title.
const CAPTION_TITLE_HEIGHT: f32 = 20.0;
const CAPTION_LINE_HEIGHT: f32 = 17.0;
const CAPTION_GAP: f32 = 8.0;

/// Where [`paint_loading_rings_captioned`] put its parts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::app) struct CaptionedRings {
    /// The rings (empty when the container is too small for any).
    pub rings: egui::Rect,
    /// The title's centre; each further line one line height below.
    pub title_at: egui::Pos2,
}

/// The rings-only indicator (as [`paint_loading_rings`] draws it over a
/// model that is still loading) with `title` and then `lines` under it, the
/// group centred in `container`. Painted, not laid out: a view paints it
/// under its own picture, which covers it once shown.
pub(in crate::app) fn paint_loading_rings_captioned(
    ui: &Ui,
    container: egui::Rect,
    title: &str,
    lines: &[String],
) -> CaptionedRings {
    let text_space = CAPTION_GAP + CAPTION_TITLE_HEIGHT + CAPTION_LINE_HEIGHT * lines.len() as f32;
    let size = LOADING_SPINNER_SIZE
        .min(container.width())
        .min(container.height() - text_space)
        .max(0.0);
    let top = container.center().y - (size + text_space) * 0.5;
    let rings = egui::Rect::from_center_size(
        egui::pos2(container.center().x, top + size * 0.5),
        Vec2::splat(size),
    );
    if size > 0.0 {
        paint_loading_art(ui, rings, false);
    }
    let painter = ui.painter_at(container);
    let title_at = egui::pos2(
        container.center().x,
        top + size + CAPTION_GAP + CAPTION_TITLE_HEIGHT * 0.5,
    );
    painter.text(
        title_at,
        egui::Align2::CENTER_CENTER,
        title,
        egui::FontId::proportional(14.0),
        text_dark(),
    );
    for (n, line) in lines.iter().enumerate() {
        let at = title_at
            + Vec2::new(
                0.0,
                (CAPTION_TITLE_HEIGHT + CAPTION_LINE_HEIGHT) * 0.5 + CAPTION_LINE_HEIGHT * n as f32,
            );
        painter.text(
            at,
            egui::Align2::CENTER_CENTER,
            line,
            egui::FontId::proportional(12.5),
            subtle_dark(),
        );
    }
    CaptionedRings { rings, title_at }
}

/// Draw a loading illustration and its copy as one centered content group.
/// This is intended for a pane or viewport, not compact toolbar activity.
pub(in crate::app) fn centered_loading_state(ui: &mut Ui, title: &str, detail: &str) {
    let available = ui.available_size();
    let spinner_size = LOADING_SPINNER_SIZE
        .min(available.x)
        .min((available.y - LOADING_TEXT_SPACE).max(1.0));
    let content_height = spinner_size + LOADING_TEXT_SPACE;

    ui.with_layout(egui::Layout::top_down(egui::Align::Center), |ui| {
        ui.add_space(((available.y - content_height) * 0.5).max(0.0));
        paint_loading_spinner(ui, spinner_size);
        ui.heading(RichText::new(title).color(text_dark()).strong().italics());
        ui.label(RichText::new(detail).color(subtle_dark()));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn light_palette_replaces_each_dark_loading_token() {
        let dark = format!("{LOADING_BACKGROUND_SVG}{LOADING_INNER_SVG}{LOADING_OUTER_SVG}");
        for class in [
            "loading-primary",
            "loading-secondary",
            "loading-background",
            "loading-lines",
        ] {
            assert!(dark.contains(class), "missing semantic class {class}");
        }

        let light = crate::app::ui_kit::with_built_in(
            crate::app::ui_kit::themes::BuiltIn::Light,
            LoadingColors::installed,
        );
        let combined = recoloured_loading_svg(&dark, &light);

        for expected in ["#333333", "#4D4D4D", "#999999", "fill-opacity=\"0.25\""] {
            assert!(combined.contains(expected), "missing {expected}");
        }
        for dark in ["#BFBFBF", "#808080", "#404040", "fill-opacity=\"0.4\""] {
            assert!(!combined.contains(dark), "left dark token {dark}");
        }
        // The dark built-in's colours are the artwork's own: it draws as drawn.
        let dark_colors = crate::app::ui_kit::with_built_in(
            crate::app::ui_kit::themes::BuiltIn::Dark,
            LoadingColors::installed,
        );
        assert_eq!(recoloured_loading_svg(&dark, &dark_colors), dark);
    }

    #[test]
    fn loading_texture_key_tracks_fractional_display_scale() {
        let pixels = loading_raster_pixels(256.0, 1.5);
        assert_eq!(
            loading_image_uri("outer", "dark", pixels, 1.5),
            "bytes://baboon_loading/outer-dark-dpi150-862px.svg"
        );
    }

    /// Every size the artwork is drawn at — thumbnail cells from the slider's
    /// whole range, panes of any height — lands on a few rasterizations, each
    /// at least twice the display resolution.
    #[test]
    fn loading_rasters_are_bounded_and_oversampled() {
        for pixels_per_point in [1.0, 1.25, 1.5, 2.0, 3.0] {
            let mut rasters = std::collections::BTreeSet::new();
            for quarter_points in 4..=(LOADING_SPINNER_SIZE as u32 * 4) {
                let size = quarter_points as f32 / 4.0;
                let pixels = loading_raster_pixels(size, pixels_per_point);
                let needed = size * pixels_per_point * LOADING_RASTER_SCALE;
                assert!(pixels as f32 >= needed, "{size}pt @{pixels_per_point}x undersampled");
                assert!(pixels as f32 <= needed * 1.2 + 1.0, "{size}pt oversampled to {pixels}px");
                rasters.insert(pixels);
            }
            assert!(
                rasters.len() <= 36,
                "{} rasterizations at {pixels_per_point}x",
                rasters.len()
            );
        }
    }


    /// A theme colour that equals a later token is not replaced again: a
    /// primary of the artwork's own secondary grey stays the primary.
    #[test]
    fn a_theme_colour_equal_to_a_later_token_is_not_recoloured_twice() {
        let colors = LoadingColors {
            primary: Color32::from_rgb(0x80, 0x80, 0x80),
            secondary: Color32::from_rgb(0x40, 0x40, 0x40),
            lines: Color32::from_rgb(0x12, 0x34, 0x56),
            background_opacity: SOURCE_BACKGROUND_OPACITY,
        };
        let source = format!("p {SOURCE_PRIMARY} s {SOURCE_SECONDARY} l {SOURCE_LINES}");
        assert_eq!(
            recoloured_loading_svg(&source, &colors),
            "p #808080 s #404040 l #123456"
        );
    }

    /// Changing the theme hands back every URI the old theme's artwork was
    /// drawn under, so its images can be forgotten; the same theme hands back
    /// nothing.
    #[test]
    fn a_theme_change_releases_the_old_themes_images() {
        let dark = LoadingColors {
            primary: Color32::from_rgb(0xBF, 0xBF, 0xBF),
            secondary: Color32::from_rgb(0x80, 0x80, 0x80),
            lines: Color32::from_rgb(0x40, 0x40, 0x40),
            background_opacity: SOURCE_BACKGROUND_OPACITY,
        };
        let edited = LoadingColors {
            primary: Color32::from_rgb(0xC0, 0xBF, 0xBF),
            ..dark
        };
        let mut slot = None;
        let (_, stale) = refresh_themed_art(&mut slot, dark, (512, 1.0));
        assert!(stale.is_empty());
        let (_, stale) = refresh_themed_art(&mut slot, dark, (862, 1.5));
        assert!(stale.is_empty(), "the same theme forgets nothing");
        let old_key = dark.key();
        let (art, stale) = refresh_themed_art(&mut slot, edited, (512, 1.0));
        assert_eq!(art.key, edited.key());
        assert_eq!(stale.len(), 6, "three parts at each of two rasters");
        assert!(stale.contains(&loading_image_uri("outer", &old_key, 862, 1.5)));
        assert!(stale.contains(&loading_image_uri("background", &old_key, 512, 1.0)));
    }
}
