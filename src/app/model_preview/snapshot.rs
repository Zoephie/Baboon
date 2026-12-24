//! A snapshot of a preview: what its viewport shows, drawn again at a size of
//! its own and copied to the clipboard. An object comes without its
//! background, a level as it stands.
//!
//! The renderer draws it (`blam_render::main::screenshot`), one tile an app
//! frame, so the app goes on meanwhile. The lines of the helpers are part of
//! every tile. Their texts are egui's, which no tile holds: they are laid out
//! here for the snapshot's own pixels ([`SnapshotPhase::write_texts`]) and
//! painted into the finished image on the clipboard's worker.
//!
//! Where one stands is [`SnapshotPhase`], a part of the tab: closing the tab
//! drops it, and that cancels it.

use std::sync::{Arc, Mutex, PoisonError};

use blam_render::main::preview_load::LoadedPreview;
use blam_render::main::screenshot::{Snapshot, SnapshotBackground, SnapshotProgress, SnapshotRequest};
use blam_render::render::views::render_view::ViewportResources;
use blam_render::render::views::render_view_frame::ViewId;
use blam_sim::render::render_view::View;
use eframe::egui;

use super::next::host::{state::host, view::ViewHost};
use super::state::PreviewTab;
use crate::app::status::Status;
use crate::app::ui_kit::pace;

/// Where a tab's snapshot is.
#[derive(Default)]
pub(in crate::app) enum SnapshotPhase {
    #[default]
    Idle,
    /// A large snapshot waiting on a second press, at this size.
    Confirming([u32; 2]),
    /// Being drawn: `done` of its `total` tiles are.
    Drawing { still: Box<Still>, done: u32, total: u32 },
    /// Being written to the clipboard; what to say once it is.
    Saving(Arc<Mutex<Option<Status>>>),
    /// Finished, or refused: what the tab has yet to say.
    Message(Status),
}

/// A snapshot in the renderer's hands.
pub(in crate::app) struct Still {
    snapshot: Snapshot,
    pane: ViewId,
    device: u64,
    /// What it shows, for the texts laid over it.
    view: View,
    size: [u32; 2],
    /// Its size over the viewport's.
    scale: f32,
    texts: Option<Texts>,
}

impl SnapshotPhase {
    /// A snapshot is on its way: no second one until it has landed.
    pub(in crate::app) fn busy(&self) -> bool {
        matches!(self, Self::Drawing { .. } | Self::Saving(_))
    }

    /// Take what is left to say, and be idle again.
    pub(in crate::app) fn take_message(&mut self) -> Option<Status> {
        match std::mem::take(self) {
            Self::Message(status) => Some(status),
            other @ (Self::Idle | Self::Confirming(_) | Self::Drawing { .. } | Self::Saving(_)) => {
                *self = other;
                None
            }
        }
    }

    /// The button was pressed: start a snapshot of the pane drawn last, at
    /// `size` (`scale` times its picture's). A very large one asks for a
    /// second press first, and one that no memory holds is refused; what to
    /// say of either comes back.
    pub(in crate::app) fn press(&mut self, views: &ViewHost, shown: Option<&LoadedPreview>, size: [u32; 2], scale: f32, background: SnapshotBackground) -> Option<Status> {
        if self.busy() {
            return None;
        }
        let confirmed = matches!(self, Self::Confirming(asked) if *asked == size);
        *self = Self::Idle;
        if let Some(refusal) = snapshot_refusal(size) {
            return Some(Status::warning(refusal));
        }
        if snapshot_bytes(size) > LARGE_SNAPSHOT_BYTES && !confirmed {
            *self = Self::Confirming(size);
            let [width, height] = size;
            return Some(Status::warning(format!(
                "A {width} × {height} snapshot is {}: press the camera again to copy it",
                gigabytes(snapshot_bytes(size))
            )));
        }
        let started = shown.zip(views.last_pane()).and_then(|(shown, pane)| {
            let view = views.frame(pane)?.view;
            let device = views.device_of(pane)?;
            let snapshot = views.snapshot(pane, &shown.world, SnapshotRequest { size, background })?;
            Some(Still { snapshot, pane, device, view, size, scale, texts: None })
        });
        match started {
            Some(still) => {
                *self = Self::Drawing { still: Box::new(still), done: 0, total: 1 };
                None
            }
            None => Some(Status::warning(NOTHING_DRAWN)),
        }
    }

    /// Only the pane that supplied the captured view can supply its labels.
    pub(in crate::app) fn draws_pane(&self, pane: ViewId) -> bool {
        matches!(self, Self::Drawing { still, .. } if still.pane == pane)
    }

    /// Lay the helpers' texts over a snapshot that was just started: each
    /// `(place in the world, text, color)`, as the viewport's own labels show
    /// them. The page calls it with what it paints over the picture; once a
    /// snapshot has its texts, and while none is drawn, it does nothing.
    pub(in crate::app) fn write_texts<'t>(&mut self, ctx: &egui::Context, texts: impl IntoIterator<Item = ([f32; 3], &'t str, egui::Color32)>) {
        let Self::Drawing { still, .. } = self else { return };
        if still.texts.is_none() {
            still.texts = Texts::lay_out(ctx, &still.view, still.size, still.scale, texts);
        }
    }
}

/// Said, and shown on the button, while there is no picture to copy.
pub(in crate::app) const NOTHING_DRAWN: &str = "The preview has drawn nothing to copy yet";

/// Carry `tab`'s snapshot on by an app frame: one tile, or the clipboard's
/// answer. `Baboon::update_previews` calls it once for every tab.
pub(in crate::app) fn advance(ctx: &egui::Context, tab: &mut PreviewTab, viewport: &mut ViewportResources) {
    advance_with_mesh(ctx, tab, None, viewport);
}

/// A Chimp tab keeps its world beside the tab's state.
pub(in crate::app) fn advance_with_mesh(
    ctx: &egui::Context,
    tab: &mut PreviewTab,
    mesh: Option<&LoadedPreview>,
    viewport: &mut ViewportResources,
) {
    let next = match std::mem::take(&mut tab.snapshot) {
        SnapshotPhase::Drawing { still, .. } if host(ctx).is_some_and(|host| host.generation() != still.device) => {
            SnapshotPhase::Message(Status::warning("The graphics device was replaced before the snapshot finished"))
        }
        SnapshotPhase::Drawing { mut still, .. } => match mesh.or_else(|| tab.shown()) {
            Some(shown) => match still.snapshot.advance(&shown.world, viewport) {
                SnapshotProgress::Drawing { done, total } => {
                    pace::answer(ctx);
                    SnapshotPhase::Drawing { still, done, total }
                }
                SnapshotProgress::Done { size: [width, height], rgba, notes } => {
                    let image = SnapshotImage { width: width as usize, height: height as usize, rgba };
                    SnapshotPhase::Saving(copy_to_clipboard(image, still.texts, notes, ctx))
                }
                SnapshotProgress::Failed(why) => SnapshotPhase::Message(Status::error(format!("Could not snapshot the preview: {why}"))),
            },
            None => SnapshotPhase::Message(Status::warning("The preview was reloaded before its snapshot was drawn")),
        },
        SnapshotPhase::Saving(slot) => {
            let said = slot.lock().unwrap_or_else(PoisonError::into_inner).take();
            match said {
                Some(status) => SnapshotPhase::Message(status),
                None => SnapshotPhase::Saving(slot),
            }
        }
        same @ (SnapshotPhase::Idle | SnapshotPhase::Confirming(_) | SnapshotPhase::Message(_)) => same,
    };
    tab.snapshot = next;
    if let Some(status) = tab.snapshot.take_message() {
        tab.asks.status = Some(status);
    }
}

/// The picture the tab drew last, in pixels. `None`: it has drawn none.
pub(in crate::app) fn picture_size(views: &ViewHost) -> Option<[u32; 2]> {
    views.frame(views.last_pane()?).map(|frame| frame.view.size)
}

/// A picture of `picture` pixels scaled by `scale`, in whole pixels, at least
/// one each way.
pub(in crate::app) fn snapshot_size(picture: [u32; 2], scale: f32) -> [u32; 2] {
    picture.map(|edge| ((edge as f32 * scale).round() as u32).max(1))
}

/// Bytes of image past which a snapshot asks first: about 4 GB at its peak,
/// with the copies the clipboard makes.
pub(in crate::app) const LARGE_SNAPSHOT_BYTES: u64 = 1 << 30;

/// The bytes an image of `size` takes, as RGBA.
pub(in crate::app) fn snapshot_bytes(size: [u32; 2]) -> u64 {
    u64::from(size[0]) * u64::from(size[1]) * 4
}

/// `bytes` as gigabytes, to one place.
pub(in crate::app) fn gigabytes(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / 1e9)
}

/// The largest side a snapshot may have, in pixels.
const MOST_SNAPSHOT_SIDE: u32 = 1 << 16;

/// The most bytes a snapshot's image may take. A refused allocation aborts
/// the app with every unsaved tag in it, so a larger one is refused before
/// anything is drawn.
const MOST_SNAPSHOT_BYTES: u64 = 8 << 30;

/// Why a snapshot of `size` cannot be taken at all, or `None` when it can.
fn snapshot_refusal(size: [u32; 2]) -> Option<String> {
    let [width, height] = size;
    (width > MOST_SNAPSHOT_SIDE || height > MOST_SNAPSHOT_SIDE || snapshot_bytes(size) > MOST_SNAPSHOT_BYTES).then(|| {
        format!(
            "A {width} × {height} snapshot is too large: the most is {MOST_SNAPSHOT_SIDE} pixels a side and {}",
            gigabytes(MOST_SNAPSHOT_BYTES)
        )
    })
}

/// A snapshot's image: straight-alpha RGBA, top row first.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct SnapshotImage {
    pub(in crate::app) width: usize,
    pub(in crate::app) height: usize,
    pub(in crate::app) rgba: Vec<u8>,
}

impl SnapshotImage {
    /// Lay a shape over the image inside `area` (`[left, top, right,
    /// bottom]`, pixels): `paint` gives the color (0 to 255) and the cover (0
    /// to 1) at the middle of each pixel.
    fn cover(&mut self, area: [f32; 4], paint: impl Fn(f32, f32) -> ([f32; 3], f32)) {
        let span = |from: f32, to: f32, most: usize| (from.floor().max(0.0) as usize).min(most)..(to.ceil().max(0.0) as usize).min(most);
        for y in span(area[1], area[3], self.height) {
            for x in span(area[0], area[2], self.width) {
                let (color, cover) = paint(x as f32 + 0.5, y as f32 + 0.5);
                let at = (y * self.width + x) * 4;
                if let Some(pixel) = self.rgba.get_mut(at..at + 4) {
                    lay_over(pixel, color, cover);
                }
            }
        }
    }
}

/// `color` with `cover` over `under`, a straight-alpha pixel.
fn lay_over(under: &mut [u8], color: [f32; 3], cover: f32) {
    let below = f32::from(under[3]) / 255.0 * (1.0 - cover);
    let alpha = cover + below;
    if cover <= 0.0 || alpha <= 0.0 {
        return;
    }
    for (channel, over) in under.iter_mut().zip(color) {
        *channel = ((over * cover + f32::from(*channel) * below) / alpha).round().clamp(0.0, 255.0) as u8;
    }
    under[3] = (alpha * 255.0).round().clamp(0.0, 255.0) as u8;
}

/// The helpers' texts, laid out for one snapshot: a dark box each, and the
/// letters in it, cut from egui's font atlas.
struct Texts {
    atlas: egui::ColorImage,
    labels: Vec<Label>,
}

/// One text, in the image's pixels.
struct Label {
    /// `[left, top, right, bottom]`.
    area: [f32; 4],
    corner: f32,
    color: egui::Color32,
    letters: Vec<Letter>,
}

/// One letter: where it goes in the image, and where it is in the atlas.
struct Letter {
    area: [f32; 4],
    texels: [f32; 4],
}

/// The viewport's own label, in points: letters of 10 points in a box beside
/// what they name.
const LETTER_POINTS: f32 = 10.0;
const BESIDE: [f32; 2] = [7.0, -7.0];
const PADDING: [f32; 2] = [4.0, 1.0];
const LEAST_TEXT_HEIGHT: f32 = 14.0;
const CORNER_POINTS: f32 = 2.0;
/// How much of the picture the box hides.
const BOX_COVER: f32 = 180.0 / 255.0;
/// How far letters are drawn finer than on screen. Past it they are enlarged:
/// egui keeps every size it draws in one atlas.
const FINEST: f32 = 12.0;

impl Texts {
    /// For a snapshot of `view` at `size`, `scale` times the viewport's.
    /// `None` when none of `texts` lies in the picture.
    fn lay_out<'t>(
        ctx: &egui::Context,
        view: &View,
        size: [u32; 2],
        scale: f32,
        texts: impl IntoIterator<Item = ([f32; 3], &'t str, egui::Color32)>,
    ) -> Option<Self> {
        let [width, height] = size.map(|edge| edge as f32);
        let placed: Vec<_> = texts
            .into_iter()
            .filter_map(|(at, text, color)| {
                let [x, y, _, w] = view.clip(at);
                // Behind the eye.
                if w <= 1e-4 {
                    return None;
                }
                let place = [(x / w * 0.5 + 0.5) * width, (0.5 - y / w * 0.5) * height];
                ((0.0..=width).contains(&place[0]) && (0.0..=height).contains(&place[1])).then_some((place, text, color))
            })
            .collect();
        if placed.is_empty() {
            return None;
        }
        let pixels_per_point = ctx.pixels_per_point();
        // The image's pixels for a point of the viewport, and how much finer
        // the letters are laid out for them.
        let point = pixels_per_point * scale;
        let finer = scale.clamp(1.0 / FINEST, FINEST);
        let texts = ctx.fonts_mut(|fonts| {
            let labels = placed
                .into_iter()
                .map(|(place, text, color)| {
                    let galley = fonts.layout_no_wrap(text.to_owned(), egui::FontId::proportional(LETTER_POINTS * finer), color);
                    let [left, top] = std::array::from_fn(|axis| (place[axis] + BESIDE[axis] * point).round());
                    let inside = [galley.size().x / finer, (galley.size().y / finer).max(LEAST_TEXT_HEIGHT)];
                    let area = [left, top, left + (inside[0] + 2.0 * PADDING[0]) * point, top + (inside[1] + 2.0 * PADDING[1]) * point];
                    let origin = [(left + PADDING[0] * point).round(), (top + PADDING[1] * point).round()];
                    // Pixels of the image for a pixel of the laid out text: 1
                    // unless the letters are enlarged.
                    let enlarged = scale / finer;
                    let letters = galley
                        .rows
                        .iter()
                        .flat_map(|row| row.row.glyphs.iter().map(move |glyph| (row.pos, glyph)))
                        .filter(|(_, glyph)| !glyph.uv_rect.is_nothing())
                        .map(|(row, glyph)| {
                            let uv = glyph.uv_rect;
                            let corner = row.to_vec2() + glyph.pos.to_vec2() + uv.offset;
                            let x = origin[0] + (corner.x * pixels_per_point).round() * enlarged;
                            let y = origin[1] + (corner.y * pixels_per_point).round() * enlarged;
                            let texels = [uv.min[0], uv.min[1], uv.max[0], uv.max[1]].map(f32::from);
                            let area = [x, y, x + (texels[2] - texels[0]) * enlarged, y + (texels[3] - texels[1]) * enlarged];
                            Letter { area, texels }
                        })
                        .collect();
                    Label { area, corner: CORNER_POINTS * point, color, letters }
                })
                .collect();
            // Read once all letters are in it.
            Texts { atlas: fonts.image(), labels }
        });
        Some(texts)
    }

    fn paint(&self, image: &mut SnapshotImage) {
        for label in &self.labels {
            let [left, top, right, bottom] = label.area;
            image.cover(label.area, |x, y| ([0.0; 3], BOX_COVER * rounded(label.area, label.corner, [x, y])));
            let [red, green, blue, alpha] = label.color.to_srgba_unmultiplied().map(f32::from);
            for letter in &label.letters {
                let [x0, y0, x1, y1] = letter.area;
                let [u0, v0, u1, v1] = letter.texels;
                let inside = [x0.max(left), y0.max(top), x1.min(right), y1.min(bottom)];
                image.cover(inside, |x, y| {
                    let u = u0 + (x - x0) / (x1 - x0) * (u1 - u0);
                    let v = v0 + (y - y0) / (y1 - y0) * (v1 - v0);
                    ([red, green, blue], self.ink(letter.texels, [u, v]) * alpha / 255.0)
                });
            }
        }
    }

    /// How much ink the atlas has at `at`, between the four texels around it,
    /// none of them outside the letter's own `texels`.
    fn ink(&self, texels: [f32; 4], at: [f32; 2]) -> f32 {
        let [width, height] = [self.atlas.width(), self.atlas.height()];
        let axis = |at: f32, from: f32, to: f32| {
            let last = (to - 1.0).max(from);
            let at = (at - 0.5).clamp(from, last);
            let low = at.floor();
            (low as usize, (low + 1.0).min(last) as usize, at - low)
        };
        let (x0, x1, tx) = axis(at[0], texels[0], texels[2]);
        let (y0, y1, ty) = axis(at[1], texels[1], texels[3]);
        let ink = |x: usize, y: usize| if x < width && y < height { f32::from(self.atlas[(x, y)].a()) / 255.0 } else { 0.0 };
        let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
        mix(mix(ink(x0, y0), ink(x1, y0), tx), mix(ink(x0, y1), ink(x1, y1), tx), ty)
    }
}

/// How much of the pixel at `at` a box with rounded corners covers.
fn rounded(area: [f32; 4], corner: f32, at: [f32; 2]) -> f32 {
    let outside: [f32; 2] = std::array::from_fn(|axis| {
        let (from, to) = (area[axis], area[axis + 2]);
        (at[axis] - (from + to) * 0.5).abs() - ((to - from) * 0.5 - corner)
    });
    let distance = outside[0].max(0.0).hypot(outside[1].max(0.0)) + outside[0].max(outside[1]).min(0.0) - corner;
    (0.5 - distance).clamp(0.0, 1.0)
}

/// Copy `image` to the clipboard on a worker, `texts` painted over it first,
/// and say when it has, or why it couldn't. The clipboard stays open for the
/// app's life: on X11 and Wayland a copy lasts only as long as its owner does.
fn copy_to_clipboard(image: SnapshotImage, texts: Option<Texts>, notes: Vec<String>, ctx: &egui::Context) -> Arc<Mutex<Option<Status>>> {
    let done = Arc::new(Mutex::new(None));
    let (slot, ctx) = (Arc::clone(&done), ctx.clone());
    crate::app::shell::spawn_background("copying the preview to the clipboard", move || {
        let (width, height) = (image.width, image.height);
        // A panic still says so, or the snapshot would wait on it forever.
        let written = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut image = image;
            if let Some(texts) = texts {
                texts.paint(&mut image);
            }
            write_clipboard(image)
        }))
        .unwrap_or_else(|panic| Err(blam_render::main::load_pool::panic_detail(panic.as_ref()).to_owned()));
        *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(copied_message(width, height, written, &notes));
        pace::answer(&ctx);
    });
    done
}

/// What the status bar says once a snapshot is copied, or not: with what went
/// wrong drawing it, so a picture drawn without something says so rather than
/// passing as the viewport's.
fn copied_message(width: usize, height: usize, written: Result<(), String>, notes: &[String]) -> Status {
    let mut message = match written {
        Ok(()) => Status::info(format!("Copied the preview to the clipboard ({width} × {height})")),
        Err(error) => Status::error(format!("Could not copy the preview to the clipboard: {error}")),
    };
    for note in notes {
        message.push_str(". ");
        message.push_str(note);
    }
    message
}

#[cfg(not(test))]
fn write_clipboard(image: SnapshotImage) -> Result<(), String> {
    static CLIPBOARD: Mutex<Option<arboard::Clipboard>> = Mutex::new(None);
    let mut held = CLIPBOARD.lock().unwrap_or_else(PoisonError::into_inner);
    let clipboard = match &mut *held {
        Some(clipboard) => clipboard,
        none => none.insert(arboard::Clipboard::new().map_err(|error| error.to_string())?),
    };
    clipboard
        .set_image(arboard::ImageData { width: image.width, height: image.height, bytes: image.rgba.into() })
        .map_err(|error| error.to_string())
}

/// Under test, what would have gone to the clipboard, so a test can read it
/// and the suite never overwrites the machine's clipboard.
#[cfg(test)]
pub(in crate::app) static TEST_CLIPBOARD: Mutex<Option<SnapshotImage>> = Mutex::new(None);

#[cfg(test)]
fn write_clipboard(image: SnapshotImage) -> Result<(), String> {
    *TEST_CLIPBOARD.lock().unwrap_or_else(PoisonError::into_inner) = Some(image);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What went wrong drawing a snapshot reaches the message once it is
    /// copied; with nothing, the message is the plain one.
    #[test]
    fn a_snapshot_drawn_without_something_says_so_when_copied() {
        assert_eq!(copied_message(2, 1, Ok(()), &[]).text(), "Copied the preview to the clipboard (2 × 1)");
        let notes = ["no pipeline for a shader".to_owned()];
        let message = copied_message(2, 1, Ok(()), &notes);
        assert!(message.text().starts_with("Copied the preview to the clipboard (2 × 1)"), "{}", message.text());
        assert!(message.text().contains(&notes[0]), "{}", message.text());
    }

    #[test]
    fn a_snapshot_too_large_for_memory_is_refused() {
        assert_eq!(snapshot_size([1600, 900], 2.5), [4000, 2250]);
        assert_eq!(snapshot_size([10, 10], 0.001), [1, 1], "never nothing");
        assert_eq!(snapshot_refusal([4000, 2250]), None);
        assert!(snapshot_refusal([MOST_SNAPSHOT_SIDE + 1, 4]).is_some());
        assert!(snapshot_refusal([60_000, 60_000]).is_some(), "14 GB");
        // A scale past any number of pixels saturates, and is refused.
        assert!(snapshot_refusal(snapshot_size([1600, 900], 1.0e30)).is_some());
    }

    #[test]
    fn a_message_is_said_once() {
        let mut phase = SnapshotPhase::Message(Status::info("copied"));
        assert_eq!(phase.take_message(), Some(Status::info("copied")));
        assert!(matches!(phase, SnapshotPhase::Idle));
        let mut asking = SnapshotPhase::Confirming([2, 1]);
        assert_eq!(asking.take_message(), None);
        assert!(matches!(asking, SnapshotPhase::Confirming([2, 1])), "it still waits");
    }

    /// Letters go over the picture where it is empty and where it is not:
    /// over nothing they are the image's cover, over a surface they mix.
    #[test]
    fn a_text_is_laid_over_clear_and_covered_pixels() {
        // Two texels: ink on the left, none on the right.
        let atlas = egui::ColorImage::new([2, 1], vec![egui::Color32::WHITE, egui::Color32::TRANSPARENT]);
        let letter = Letter { area: [1.0, 0.0, 3.0, 1.0], texels: [0.0, 0.0, 2.0, 1.0] };
        let label = Label { area: [0.0, 0.0, 4.0, 1.0], corner: 0.0, color: egui::Color32::WHITE, letters: vec![letter] };
        let mut image = SnapshotImage { width: 5, height: 1, rgba: vec![0; 5 * 4] };
        image.rgba[2 * 4..3 * 4].copy_from_slice(&[255, 0, 0, 255]);
        Texts { atlas, labels: vec![label] }.paint(&mut image);
        let pixel = |x: usize| <[u8; 4]>::try_from(&image.rgba[x * 4..x * 4 + 4]).expect("four bytes");
        assert_eq!(pixel(0), [0, 0, 0, 180], "the box over nothing");
        assert_eq!(pixel(1), [255; 4], "ink");
        assert_eq!(pixel(2), [75, 0, 0, 255], "the box over red");
        assert_eq!(pixel(4), [0; 4], "outside it");
    }

    /// The helpers' texts land where their points are on the screen, beside
    /// them as the viewport's own labels stand, at the snapshot's scale; one
    /// whose point is out of the picture is left out. (The helpers' lines are
    /// drawn in the frame's tiles: blam-render's
    /// `the_snapshot_has_the_helpers_shown_over_the_frame` and
    /// `a_tiled_snapshot_puts_the_helpers_where_an_untiled_one_does`.)
    #[test]
    fn snapshot_helpers_land_where_they_are_on_screen() {
        use blam_sim::render::render_view::MAT4_IDENTITY;
        let ctx = egui::Context::default();
        // egui has fonts from its first pass on.
        let _ = crate::app::run_ui_test(&ctx, Default::default(), |_| {});
        let ppp = ctx.pixels_per_point();
        // Clip space is the world's: x and y run -1 to 1 across the picture.
        let view = View { size: [200, 100], view: MAT4_IDENTITY, projection: MAT4_IDENTITY, ..View::default() };
        let texts = [([0.0, 0.0, 0.5], "middle", egui::Color32::WHITE), ([0.5, 0.5, 0.5], "up right", egui::Color32::WHITE), ([3.0, 0.0, 0.5], "outside", egui::Color32::WHITE)];
        for scale in [1.0, 2.0] {
            let size = [200.0 * scale, 100.0 * scale];
            let laid = Texts::lay_out(&ctx, &view, size.map(|edge| edge as u32), scale, texts).expect("two lie in the picture");
            assert_eq!(laid.labels.len(), 2, "at {scale}x the one outside is left out");
            let point = ppp * scale;
            for (label, [x, y]) in laid.labels.iter().zip([[0.5, 0.5], [0.75, 0.25]]) {
                let place = [x * size[0], y * size[1]];
                let wanted = [(place[0] + BESIDE[0] * point).round(), (place[1] + BESIDE[1] * point).round()];
                assert_eq!(label.area[..2], wanted, "at {scale}x the box stands beside its point {place:?}");
            }
        }
        // Painted, the box covers the picture beside the middle point, and
        // the point itself is left clear.
        let laid = Texts::lay_out(&ctx, &view, [200, 100], 1.0, texts).expect("laid out");
        let mut image = SnapshotImage { width: 200, height: 100, rgba: vec![0; 200 * 100 * 4] };
        laid.paint(&mut image);
        let alpha = |x: f32, y: f32| image.rgba[(y as usize * 200 + x as usize) * 4 + 3];
        let [left, top, right, bottom] = laid.labels[0].area;
        assert!(alpha((left + right) / 2.0, (top + bottom) / 2.0) > 0, "the box, beside its point");
        assert_eq!(alpha(100.0 - 3.0, 50.0 + 3.0), 0, "the point's other side is clear");
    }

    #[test]
    fn a_box_is_round_at_its_corners() {
        let area = [0.0, 0.0, 20.0, 10.0];
        assert_eq!(rounded(area, 4.0, [10.0, 5.0]), 1.0);
        assert_eq!(rounded(area, 4.0, [0.5, 0.5]), 0.0, "cut off");
        assert_eq!(rounded(area, 4.0, [0.5, 5.0]), 1.0, "a side is whole");
    }
}
