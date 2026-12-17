//! The Model Preview's snapshot: the frame the viewport shows, drawn again
//! on black and on white, matted into an image with no background in it, and
//! copied to the clipboard (docs/model-preview-snapshot-plan.md).
//!
//! Every pass blends the background in linearly, so each pixel is
//! `C + T · background`. On black it is `C`; on white `C + T`. So both renders
//! give what the model adds and how much of the background shows through,
//! for every game and shading mode, with no shader of theirs changed. The
//! matte runs on the GPU (`renderer::snapshot` on GL, `next::host::snapshot`
//! on wgpu, which takes the same [`SnapshotRequest`] and leaves the same
//! [`SnapshotImage`]); [`matte_pixel`] is the same sum, which the tests hold
//! both shaders to.

use blam_render::render::render::ModelGpuFrame;
use eframe::egui;
use std::sync::{Arc, Mutex};

/// A snapshot asked for: the frame on screen when it was, with the egui
/// helpers drawn over it (markers, armature, bounding sphere), its size,
/// and where its result goes. The viewport's next paint draws it before its
/// own frame, so nothing has moved on.
pub(in crate::app) struct SnapshotRequest {
    pub(in crate::app::model_preview) frame: Arc<ModelGpuFrame>,
    /// In pixels.
    pub(in crate::app) size: [i32; 2],
    /// The helpers, tessellated at the snapshot's pixels per point, in
    /// points over the viewport.
    pub(in crate::app) helpers: Vec<egui::ClippedPrimitive>,
    /// The viewport's size in points, which `helpers` are laid out over.
    pub(in crate::app) points: [f32; 2],
    /// Its size over the viewport's: how many of its pixels make one of the
    /// viewport's, which sizes its margins and its tiles' screen share.
    pub(in crate::app) scale: f32,
    pub(in crate::app) result: Mutex<Option<Result<SnapshotImage, String>>>,
    /// Whether a paint callback has drawn it. A pass egui discards never runs
    /// its callback, so the request rides on every pass until one paints it,
    /// and only that one draws.
    painted: std::sync::atomic::AtomicBool,
    /// What the renderer noted while drawing it that the image does not show,
    /// such as Game Shaders left out of a tile whose target would not make.
    notes: Mutex<Vec<String>>,
}

impl SnapshotRequest {
    pub(in crate::app::model_preview) fn new(
        frame: impl Into<Arc<ModelGpuFrame>>,
        size: [i32; 2],
        helpers: Vec<egui::ClippedPrimitive>,
        points: [f32; 2],
        scale: f32,
    ) -> Arc<Self> {
        Arc::new(Self {
            frame: frame.into(),
            size,
            helpers,
            points,
            scale,
            result: Mutex::new(None),
            painted: std::sync::atomic::AtomicBool::new(false),
            notes: Mutex::new(Vec::new()),
        })
    }

    /// Claim the request for this paint: true for the first paint to ask,
    /// false for every later one.
    pub(in crate::app::model_preview) fn claim_paint(&self) -> bool {
        !self.painted.swap(true, std::sync::atomic::Ordering::AcqRel)
    }

    /// Whether a paint has claimed it yet.
    pub(in crate::app::model_preview) fn painted(&self) -> bool {
        self.painted.load(std::sync::atomic::Ordering::Acquire)
    }

    /// What the paint left, once it has drawn: taken, so it is handled once.
    pub(in crate::app) fn take_result(&self) -> Option<Result<SnapshotImage, String>> {
        self.result.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take()
    }

    pub(in crate::app) fn set_result(&self, result: Result<SnapshotImage, String>) {
        *self.result.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(result);
    }

    /// The renderer's notes from drawing it, taken.
    pub(in crate::app) fn take_notes(&self) -> Vec<String> {
        std::mem::take(&mut *self.notes.lock().unwrap_or_else(std::sync::PoisonError::into_inner))
    }

    pub(in crate::app::model_preview) fn set_notes(&self, notes: Vec<String>) {
        *self.notes.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = notes;
    }
}

/// A snapshot's image: straight-alpha RGBA, top row first.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct SnapshotImage {
    pub(in crate::app) width: usize,
    pub(in crate::app) height: usize,
    pub(in crate::app) rgba: Vec<u8>,
    /// What a tiled draw left to do to it, done by [`Self::finished`] on the
    /// clipboard's worker rather than in the paint callback.
    pub(in crate::app) finish: Option<TiledFinish>,
}

/// What a snapshot drawn in tiles leaves to do once they are put together:
/// the zoom their composites left out, and then the helpers over it.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct TiledFinish {
    /// The composites' field-of-view `view_scale`, which a tile can't apply
    /// (it can't sample its neighbours).
    pub(in crate::app) view_scale: f32,
    /// The egui helpers, matted on their own: straight RGBA the image's size,
    /// top row first. Kept apart so the zoom leaves them where they are on
    /// screen, where an untiled draw paints them after the composite.
    pub(in crate::app) helpers: Option<Vec<u8>>,
}

impl SnapshotImage {
    /// The image with what its tiles left done: zoomed about its centre,
    /// then the helpers over it. As it is when nothing was left.
    pub(in crate::app) fn finished(mut self) -> Self {
        let Some(finish) = self.finish.take() else {
            return self;
        };
        if (finish.view_scale - 1.0).abs() > 1e-4 {
            self = zoom_about_centre(&self, finish.view_scale);
        }
        if let Some(helpers) = finish.helpers {
            over_straight(&mut self.rgba, &helpers);
        }
        self
    }
}

/// `top` over `under`, both straight-alpha RGBA of one size, into `under`:
/// what drawing `top`'s shapes over `under` and matting the two would make.
fn over_straight(under: &mut [u8], top: &[u8]) {
    for (under, top) in under.as_chunks_mut::<4>().0.iter_mut().zip(top.as_chunks::<4>().0) {
        match top[3] {
            0 => continue,
            255 => {
                *under = *top;
                continue;
            }
            _ => {}
        }
        let top_alpha = f32::from(top[3]) / 255.0;
        let under_alpha = f32::from(under[3]) / 255.0 * (1.0 - top_alpha);
        let alpha = top_alpha + under_alpha;
        for channel in 0..3 {
            let colour = f32::from(top[channel]) * top_alpha + f32::from(under[channel]) * under_alpha;
            under[channel] = (colour / alpha).round().clamp(0.0, 255.0) as u8;
        }
        under[3] = (alpha * 255.0).round().clamp(0.0, 255.0) as u8;
    }
}

/// What the viewport drew last pass, kept for a snapshot: the frame, and the
/// egui helpers painted over it (in points from the viewport's corner).
#[derive(Clone)]
pub(in crate::app) struct SnapshotSource {
    /// Shared with the paint that drew it.
    pub(in crate::app::model_preview) frame: Arc<ModelGpuFrame>,
    /// The viewport's size in points.
    pub(in crate::app) points: egui::Vec2,
    pub(in crate::app) pixels_per_point: f32,
    pub(in crate::app) helpers: Vec<egui::epaint::ClippedShape>,
}

impl SnapshotSource {
    /// Whether this source was drawn from the geometry and textures a frame
    /// now shows; after a reload it holds the previous model's frame.
    pub(in crate::app) fn shows(&self, geometry_id: u64, textures_id: u64) -> bool {
        self.frame.geometry_id == geometry_id && self.frame.textures_id == textures_id
    }

    /// The image's size at `scale`, in pixels.
    pub(in crate::app) fn size(&self, scale: f32) -> [i32; 2] {
        snapshot_size(self.points, self.pixels_per_point, scale)
    }

    /// The request for a snapshot of this frame at `scale`: its helpers
    /// tessellated as finely as the image is.
    pub(in crate::app) fn request(&self, ctx: &egui::Context, scale: f32) -> Arc<SnapshotRequest> {
        let pixels_per_point = self.pixels_per_point * scale;
        let helpers = if self.helpers.is_empty() { Vec::new() } else { ctx.tessellate(self.helpers.clone(), pixels_per_point) };
        SnapshotRequest::new(Arc::clone(&self.frame), self.size(scale), helpers, [self.points.x, self.points.y], scale)
    }
}

/// A viewport of `points` at `pixels_per_point`, scaled by `scale`, in whole
/// pixels, at least one each way.
pub(in crate::app) fn snapshot_size(points: egui::Vec2, pixels_per_point: f32, scale: f32) -> [i32; 2] {
    [points.x, points.y].map(|edge| ((edge * pixels_per_point * scale).round() as i32).max(1))
}

/// Bytes of image past which a snapshot asks first: about 4 GB at its peak,
/// with the copies the clipboard makes.
pub(in crate::app) const LARGE_SNAPSHOT_BYTES: u64 = 1 << 30;

/// The bytes an image of `size` takes, as RGBA.
pub(in crate::app) fn snapshot_bytes(size: [i32; 2]) -> u64 {
    size[0].max(0) as u64 * size[1].max(0) as u64 * 4
}

/// The largest side a snapshot may have, in pixels. Past it the tile grid
/// alone would not fit in memory, and the tile arithmetic leaves `i32`.
pub(in crate::app) const MOST_SNAPSHOT_SIDE: i32 = 1 << 16;

/// The most bytes a snapshot's image may take. Its buffer is allocated in
/// the viewport's paint, where a refused allocation aborts the app with every
/// unsaved tag in it, so a larger one is refused before anything is drawn.
pub(in crate::app) const MOST_SNAPSHOT_BYTES: u64 = 8 << 30;

/// Why a snapshot of `size` cannot be taken at all, or `None` when it can.
pub(in crate::app) fn snapshot_refusal(size: [i32; 2]) -> Option<String> {
    let [width, height] = size;
    (width > MOST_SNAPSHOT_SIDE || height > MOST_SNAPSHOT_SIDE || snapshot_bytes(size) > MOST_SNAPSHOT_BYTES).then(|| {
        format!(
            "A {width} × {height} snapshot is too large: the most is {MOST_SNAPSHOT_SIDE} pixels a side and {:.1} GB",
            MOST_SNAPSHOT_BYTES as f64 / 1e9
        )
    })
}

/// Where a snapshot is.
#[derive(Default)]
pub(in crate::app) enum SnapshotPhase {
    #[default]
    Idle,
    /// A large snapshot waiting on a second press, at this size.
    Confirming([i32; 2]),
    /// Asked for this pass: the viewport makes the request from the frame on
    /// screen.
    Asked,
    /// Drawn in the viewport's next paint.
    Drawing(Arc<SnapshotRequest>),
    /// Being written to the clipboard; the message when it is.
    Copying(Arc<Mutex<Option<crate::app::status::Status>>>),
}

impl SnapshotPhase {
    /// Taking a snapshot: the camera waits for it.
    pub(in crate::app) fn busy(&self) -> bool {
        matches!(self, Self::Asked | Self::Drawing(_) | Self::Copying(_))
    }
}

/// Copy `image` to the clipboard on a worker, and say when it has, or why
/// it couldn't. The clipboard stays open for the app's life: on X11 and
/// Wayland a copy lasts only as long as its owner does.
pub(in crate::app) fn copy_to_clipboard(image: SnapshotImage, notes: Vec<String>, ctx: &egui::Context) -> Arc<Mutex<Option<crate::app::status::Status>>> {
    let done = Arc::new(Mutex::new(None));
    let (slot, ctx) = (Arc::clone(&done), ctx.clone());
    crate::app::shell::spawn_background("copying the preview to the clipboard", move || {
        let (width, height) = (image.width, image.height);
        // A panic still says so, or the snapshot would wait on it forever.
        // A tiled image is finished here, off the UI thread: its zoom is a
        // resample of at least 16 MP.
        let written = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| write_clipboard(image.finished())))
            .unwrap_or_else(|panic| Err(crate::app::shell::worker::panic_detail(panic.as_ref()).to_owned()));
        let message = copied_message(width, height, written, &notes);
        *slot.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(message);
        ctx.request_repaint();
    });
    done
}

/// What the status bar says once a snapshot is copied, or not: with what the
/// renderer noted while drawing it, so an image drawn without something
/// (Game Shaders, say) says so rather than passing as the viewport's.
fn copied_message(width: usize, height: usize, written: Result<(), String>, notes: &[String]) -> crate::app::status::Status {
    let mut message = match written {
        Ok(()) => crate::app::status::Status::info(format!("Copied the preview to the clipboard ({width} × {height})")),
        Err(error) => crate::app::status::Status::error(format!("Could not copy the preview to the clipboard: {error}")),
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
    let mut held = CLIPBOARD.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if held.is_none() {
        *held = Some(arboard::Clipboard::new().map_err(|error| error.to_string())?);
    }
    let clipboard = held.as_mut().expect("made above");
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
    *TEST_CLIPBOARD.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(image);
    Ok(())
}

/// `image` zoomed about its centre as a composite's `view_scale` zooms the
/// frame: each pixel shows the one `(place - ½) · view_scale + ½` of the
/// way across, sampled between its neighbours in premultiplied colour, and
/// nothing past the edges. What a tiled snapshot's composites left out,
/// since a tile can't sample its neighbours.
fn zoom_about_centre(image: &SnapshotImage, view_scale: f32) -> SnapshotImage {
    let (width, height) = (image.width, image.height);
    let premultiplied = |x: usize, y: usize| {
        let at = (y * width + x) * 4;
        let alpha = image.rgba[at + 3] as f32 / 255.0;
        [image.rgba[at] as f32 / 255.0 * alpha, image.rgba[at + 1] as f32 / 255.0 * alpha, image.rgba[at + 2] as f32 / 255.0 * alpha, alpha]
    };
    let mut rgba = vec![0u8; image.rgba.len()];
    for y in 0..height {
        for x in 0..width {
            let place = [(x as f32 + 0.5) / width as f32, (y as f32 + 0.5) / height as f32];
            let source = place.map(|axis| (axis - 0.5) * view_scale + 0.5);
            if source.iter().any(|axis| !(0.0..=1.0).contains(axis)) {
                continue;
            }
            let (sx, sy) = (source[0] * width as f32 - 0.5, source[1] * height as f32 - 0.5);
            let (x0, y0) = (sx.floor().max(0.0) as usize, sy.floor().max(0.0) as usize);
            let (x1, y1) = ((x0 + 1).min(width - 1), (y0 + 1).min(height - 1));
            let (fx, fy) = ((sx - x0 as f32).clamp(0.0, 1.0), (sy - y0 as f32).clamp(0.0, 1.0));
            let mix = |a: [f32; 4], b: [f32; 4], t: f32| -> [f32; 4] { std::array::from_fn(|c| a[c] + (b[c] - a[c]) * t) };
            let sample = mix(mix(premultiplied(x0, y0), premultiplied(x1, y0), fx), mix(premultiplied(x0, y1), premultiplied(x1, y1), fx), fy);
            let alpha = sample[3];
            if alpha < 0.5 / 255.0 {
                continue;
            }
            let at = (y * width + x) * 4;
            for channel in 0..3 {
                rgba[at + channel] = ((sample[channel] / alpha).clamp(0.0, 1.0) * 255.0).round() as u8;
            }
            rgba[at + 3] = (alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
        }
    }
    SnapshotImage { width, height, rgba, finish: None }
}

/// One pixel of the matte, as `snapshot_matte.frag` makes it, from the frame
/// drawn on black and on white: straight colour and alpha, each 0 to 1. The
/// shader's oracle in the tests.
#[cfg(test)]
pub(in crate::app) fn matte_pixel(black: [f32; 3], white: [f32; 3]) -> [f32; 4] {
    let c = black.map(|channel| channel.max(0.0));
    let t: [f32; 3] = std::array::from_fn(|at| (white[at] - c[at]).clamp(0.0, 1.0));
    let cover = 1.0 - (t[0] + t[1] + t[2]) / 3.0;
    let alpha = cover.max(c[0].max(c[1]).max(c[2])).clamp(0.0, 1.0);
    if alpha < 0.5 / 255.0 {
        return [0.0; 4];
    }
    [(c[0] / alpha).clamp(0.0, 1.0), (c[1] / alpha).clamp(0.0, 1.0), (c[2] / alpha).clamp(0.0, 1.0), alpha]
}

#[cfg(test)]
mod tests {
    use super::{SnapshotImage, TiledFinish, copied_message, matte_pixel, zoom_about_centre};

    /// A request is drawn by the first paint that runs it, and by no other,
    /// so riding on later passes after a discarded one never draws it twice.
    #[test]
    fn a_snapshot_request_is_painted_once() {
        let state = crate::app::model_preview::state::ModelPreviewState::loaded_empty_for_test("x.vehicle");
        let Some(Ok(data)) = state.data.as_ref() else { unreachable!() };
        let rect = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, eframe::egui::vec2(8.0, 8.0));
        let frame = crate::app::model_preview::frame::build_frame(data, &state, rect, 0.0, [0.0; 3], &[]);
        let request = super::SnapshotRequest::new(frame, [8, 8], Vec::new(), [8.0, 8.0], 1.0);
        assert!(!request.painted());
        assert!(request.claim_paint());
        assert!(request.painted());
        assert!(!request.claim_paint());
    }

    /// A note the renderer raised while drawing the snapshot reaches the
    /// message; with none, the message is the plain one.
    #[test]
    fn a_snapshot_drawn_without_something_says_so_when_copied() {
        assert_eq!(copied_message(2, 1, Ok(()), &[]), "Copied the preview to the clipboard (2 × 1)");
        let notes = ["Game Shaders off: no 4×4 scene target".to_owned()];
        let message = copied_message(2, 1, Ok(()), &notes);
        assert!(message.text().starts_with("Copied the preview to the clipboard (2 × 1)"), "{message}");
        assert!(message.text().contains(&notes[0]), "{message}");
    }

    /// The zoom left out of a tiled snapshot's composites: at 1 nothing
    /// changes; at ½ the middle half fills the image (a centred square
    /// doubles); at 4 the picture shrinks, and past its edge is clear.
    #[test]
    fn a_tiled_snapshots_zoom_is_about_its_centre() {
        // 8 × 8, clear but for a red 2 × 2 square in the middle.
        let mut rgba = vec![0u8; 8 * 8 * 4];
        for (x, y) in [(3, 3), (4, 3), (3, 4), (4, 4)] {
            rgba[(y * 8 + x) * 4..(y * 8 + x) * 4 + 4].copy_from_slice(&[255, 0, 0, 255]);
        }
        let image = SnapshotImage { width: 8, height: 8, rgba, finish: None };
        assert_eq!(zoom_about_centre(&image, 1.0), image, "at 1, as it was");
        let zoomed = zoom_about_centre(&image, 0.5);
        let at = |x: usize, y: usize| zoomed.rgba[(y * 8 + x) * 4..(y * 8 + x) * 4 + 4].to_vec();
        assert_eq!(at(3, 3), [255, 0, 0, 255], "inside the grown square");
        assert_eq!(at(0, 0), [0, 0, 0, 0], "outside it");
        let wider = zoom_about_centre(&image, 4.0);
        assert_eq!(wider.rgba[..4], [0, 0, 0, 0], "past the picture's edge, clear");
    }

    /// A tiled snapshot's helpers go over the picture after its zoom, as an
    /// untiled one's are drawn after the composite that zooms: at
    /// `view_scale` ½ the model grows about the centre and a marker stays on
    /// its pixel, where zooming them together moved it.
    #[test]
    fn a_tiled_snapshots_helpers_go_over_its_zoom_unzoomed() {
        let pixel = |x: usize, y: usize| (y * 8 + x) * 4..(y * 8 + x) * 4 + 4;
        // 8 × 8, clear but for a red 2 × 2 square in the middle.
        let mut model = vec![0u8; 8 * 8 * 4];
        for (x, y) in [(3, 3), (4, 3), (3, 4), (4, 4)] {
            model[pixel(x, y)].copy_from_slice(&[255, 0, 0, 255]);
        }
        // A green marker at (1, 1), and a half-covering one over the square.
        let mut helpers = vec![0u8; 8 * 8 * 4];
        helpers[pixel(1, 1)].copy_from_slice(&[0, 255, 0, 255]);
        helpers[pixel(4, 4)].copy_from_slice(&[0, 255, 0, 128]);
        let image = SnapshotImage {
            width: 8,
            height: 8,
            rgba: model.clone(),
            finish: Some(TiledFinish { view_scale: 0.5, helpers: Some(helpers.clone()) }),
        };
        let done = image.finished();
        assert_eq!(done.finish, None, "finished once");
        assert_eq!(done.rgba[pixel(1, 1)], [0, 255, 0, 255], "the marker on its pixel");
        // (2, 2) is the grown square's edge, which the bilinear zoom blends.
        assert_eq!(done.rgba[pixel(3, 3)], [255, 0, 0, 255], "inside the grown square");
        let over = &done.rgba[pixel(4, 4)];
        assert_eq!(over[3], 255, "half a marker over an opaque square: opaque");
        assert!(over[0].abs_diff(127) <= 1 && over[1].abs_diff(128) <= 1 && over[2] == 0, "{over:?}");

        // What the tiles did before: the helpers zoomed with the model.
        let mut together = model;
        together[pixel(1, 1)].copy_from_slice(&[0, 255, 0, 255]);
        let zoomed = zoom_about_centre(&SnapshotImage { width: 8, height: 8, rgba: together, finish: None }, 0.5);
        assert_ne!(zoomed.rgba[pixel(1, 1)], [0, 255, 0, 255], "zoomed together, the marker moves");

        // With no zoom and no helpers, as drawn.
        let plain = SnapshotImage { width: 1, height: 1, rgba: vec![1, 2, 3, 4], finish: Some(TiledFinish { view_scale: 1.0, helpers: None }) };
        assert_eq!(plain.finished().rgba, [1, 2, 3, 4]);
    }

    fn close(a: [f32; 4], b: [f32; 4]) -> bool {
        a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-5)
    }

    /// Each kind of pixel a frame has, matted: background alone is clear;
    /// an opaque surface is whole; a half-covering one is half; light added
    /// over nothing counts as cover as far as it is bright; a multiply blend
    /// darkens what shows through; an alpha a byte can't show is clear, with
    /// no colour left in it.
    #[test]
    fn the_matte_makes_each_kind_of_pixel() {
        assert_eq!(matte_pixel([0.0; 3], [1.0; 3]), [0.0; 4], "background alone");
        assert!(close(matte_pixel([0.2, 0.4, 0.6], [0.2, 0.4, 0.6]), [0.2, 0.4, 0.6, 1.0]), "opaque");
        // Half a red surface over the background: C = 0.5 red, T = 0.5.
        assert!(close(matte_pixel([0.5, 0.0, 0.0], [1.0, 0.5, 0.5]), [1.0, 0.0, 0.0, 0.5]), "half covered");
        // Light added over nothing: C = glow, T = 1 (clamped on white).
        let glow = matte_pixel([0.3, 0.15, 0.0], [1.0, 1.0, 1.0]);
        assert!(close(glow, [1.0, 0.5, 0.0, 0.3]), "glow: {glow:?}");
        // A multiply blend by 0.25 grey: C = 0, T = 0.25.
        assert!(close(matte_pixel([0.0; 3], [0.25; 3]), [0.0, 0.0, 0.0, 0.75]), "multiply");
        assert_eq!(matte_pixel([0.001, 0.0, 0.0], [1.0, 1.0, 1.0]), [0.0; 4], "below a byte");
    }
}
