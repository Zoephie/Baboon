//! The bitmap preview's state: the tab it shows, its background and view
//! settings, the level it shows, and what its page has read of the tag.

use std::sync::Weak;

use blam_tags::bitmap::{BitmapHeader, PixelId, StoredLevel, decode_level};
use blam_tags::{ChangedParts, TagBytes, TagChange, TagReadList};

use super::*;
use super::bitmap_paint::ChannelMask;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(in crate::app) enum BitmapPanelTab {
    #[default]
    Fields,
    Texture,
}

/// Background fill behind the bitmap preview image. Helps judge alpha edges
/// against light/dark/saturated backdrops.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum BitmapPreviewBg {
    DarkGray,
    Black,
    White,
    Magenta,
}

impl BitmapPreviewBg {
    pub(in crate::app) const ALL: [Self; 4] =
        [Self::White, Self::DarkGray, Self::Black, Self::Magenta];

    pub(in crate::app) fn color(self) -> egui::Color32 {
        match self {
            // Match the dark-mode page background rather than the lighter
            // Foundation section/header surfaces.
            Self::DarkGray => egui::Color32::from_rgb(40, 40, 40), // fixed: a backdrop the user picks
            Self::Black => egui::Color32::BLACK,
            Self::White => egui::Color32::WHITE,
            Self::Magenta => egui::Color32::from_rgb(255, 0, 255), // fixed: a backdrop the user picks
        }
    }

    pub(in crate::app) fn label(self) -> &'static str {
        match self {
            Self::DarkGray => "Dark Grey",
            Self::Black => "Black",
            Self::White => "White",
            Self::Magenta => "Magenta",
        }
    }

    pub(in crate::app) fn as_str(self) -> &'static str {
        match self {
            Self::DarkGray => "dark_gray",
            Self::Black => "black",
            Self::White => "white",
            Self::Magenta => "magenta",
        }
    }

    pub(in crate::app) fn from_str(value: &str) -> Option<Self> {
        match value {
            "dark_gray" => Some(Self::DarkGray),
            "black" => Some(Self::Black),
            "white" => Some(Self::White),
            "magenta" => Some(Self::Magenta),
            _ => None,
        }
    }
}

/// The Sequences sidebar's width, in points, before it is dragged.
pub(in crate::app) const DEFAULT_BITMAP_SIDEBAR_WIDTH: f32 = 300.0;
/// The narrowest the sidebar is dragged to, and the widest it is saved at.
pub(in crate::app) const MIN_BITMAP_SIDEBAR_WIDTH: f32 = 220.0;
pub(in crate::app) const MAX_BITMAP_SIDEBAR_WIDTH: f32 = 800.0;
/// The sequence playback rate before it is changed, and its range, in frames
/// a second. The bitmap holds no rate of its own: whatever draws it sets one.
pub(in crate::app) const DEFAULT_SPRITE_PLAYBACK_FPS: u32 = 15;
pub(in crate::app) const MAX_SPRITE_PLAYBACK_FPS: u32 = 60;

/// View choices shared by every bitmap preview and persisted between sessions.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::app) struct BitmapPreviewViewSettings {
    pub(in crate::app) bg: BitmapPreviewBg,
    pub(in crate::app) show_checkerboard: bool,
    pub(in crate::app) show_border: bool,
    /// The Sequences sidebar's width.
    pub(in crate::app) sidebar_width: f32,
    pub(in crate::app) sprites: SpriteOverlaySettings,
}

impl Default for BitmapPreviewViewSettings {
    fn default() -> Self {
        Self {
            bg: BitmapPreviewBg::DarkGray,
            show_checkerboard: true,
            show_border: true,
            sidebar_width: DEFAULT_BITMAP_SIDEBAR_WIDTH,
            sprites: SpriteOverlaySettings::default(),
        }
    }
}

/// What the canvas draws over a bitmap's sprites, and how a sequence plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) struct SpriteOverlaySettings {
    /// A faint outline round every sprite on the shown image.
    pub(in crate::app) show_all: bool,
    /// The selected sprite's rect less the tag's `sprite spacing`, as the
    /// game's HUD and antennas read it.
    pub(in crate::app) show_content: bool,
    /// A cross at the selected sprite's registration point.
    pub(in crate::app) show_registration: bool,
    /// A mark at the shown image's own `registration point`.
    pub(in crate::app) show_image_registration: bool,
    /// While a sequence plays, keep its registration point still on screen.
    pub(in crate::app) pin_registration: bool,
    pub(in crate::app) playback_fps: u32,
}

impl Default for SpriteOverlaySettings {
    fn default() -> Self {
        Self {
            show_all: true,
            show_content: false,
            show_registration: true,
            show_image_registration: false,
            pin_registration: true,
            playback_fps: DEFAULT_SPRITE_PLAYBACK_FPS,
        }
    }
}

/// An image as stored, or as RGBA8 for formats the GPU cannot sample.
pub(in crate::app) enum PageImage {
    /// One level of one face in `format`'s own rows: rows of 4 × 4 blocks where
    /// it is block compressed, so `size` need not be a multiple of a block.
    Stored { format: wgpu::TextureFormat, size: [u32; 2], bytes: TagBytes },
    Rgba { size: [u32; 2], bytes: Arc<[u8]> },
}

/// A [`PageImage`] and the number under which the paint callback finds its
/// texture. The callback keeps `Weak`s beside its textures: with the last
/// handle the texture goes at the next draw.
#[derive(Clone)]
pub(in crate::app) struct PageImageHandle(Arc<(u64, PageImage)>);

impl PageImageHandle {
    pub(in crate::app) fn new(image: PageImage) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(Arc::new((NEXT.fetch_add(1, Ordering::Relaxed), image)))
    }

    pub(in crate::app) fn image(&self) -> &PageImage {
        &self.0.1
    }

    /// Never given twice in one run of the program.
    pub(super) fn number(&self) -> u64 {
        self.0.0
    }

    pub(super) fn downgrade(&self) -> Weak<(u64, PageImage)> {
        Arc::downgrade(&self.0)
    }
}

/// One level of one image as the bitmap viewer shows it, with what its tag or
/// package says of it.
#[derive(Clone)]
pub(in crate::app) struct BitmapPageLevel {
    pub(in crate::app) width: u32,
    pub(in crate::app) height: u32,
    pub(in crate::app) image_count: usize,
    /// How many mips the shown image has, at least 1.
    pub(in crate::app) mip_count: usize,
    pub(in crate::app) format_name: String,
    pub(in crate::app) type_name: String,
    pub(in crate::app) image: PageImageHandle,
    /// The tag's level behind an image kept as stored. `None` for one that is
    /// RGBA8 already.
    pub(in crate::app) stored: Option<StoredLevel>,
}

impl BitmapPageLevel {
    /// The texel at (`x`, `y`) as the engine decodes it, whichever way the
    /// image is drawn. Of a stored image only the block it lies in is decoded.
    pub(in crate::app) fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let texel = |rgba: &[u8], width: u32, x: u32, y: u32| {
            rgba.as_chunks::<4>().0.get(y as usize * width as usize + x as usize).copied()
        };
        match self.image.image() {
            PageImage::Rgba { bytes, .. } => texel(bytes, self.width, x, y),
            PageImage::Stored { format, bytes, .. } => {
                let stored = self.stored.as_ref()?;
                let (across, down) = format.block_dimensions();
                let length = stored.format.level_bytes(across, down) as usize;
                let block = (y / down) as usize * self.width.div_ceil(across) as usize + (x / across) as usize;
                let start = block.checked_mul(length)?;
                let block = bytes.get(start..start.checked_add(length)?)?;
                let level = StoredLevel { width: across, height: down, depth: 1, layers: 1, ..stored.clone() };
                let decoded = decode_level(&level, block).ok()?;
                texel(&decoded.rgba, across, x % across, y % down)
            }
        }
    }

    /// The whole level as the engine decodes it.
    #[cfg(test)]
    pub(in crate::app) fn rgba(&self) -> Vec<u8> {
        match self.image.image() {
            PageImage::Rgba { bytes, .. } => bytes.to_vec(),
            PageImage::Stored { bytes, .. } => {
                let stored = self.stored.as_ref().expect("a stored image names its level");
                decode_level(stored, bytes).expect("a level on show decodes").rgba
            }
        }
    }
}

/// What tells whether two levels are one picture, in whatever versions of the
/// tag they were found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct LevelPrint {
    /// The tag's pixels. With the same `place` in the same pixels nothing has
    /// to be read to know that the picture is the same.
    pub(super) pixels: PixelId,
    /// Where in the pixels the level lies and how it is stored.
    pub(super) place: u64,
    /// The level's bytes and how they are stored: the answer where the tag's
    /// pixels have another id, as after the first edit of a file.
    pub(super) content: u64,
}

/// What a job read for a bitmap tag's page.
pub(super) struct BitmapPageAnswer {
    pub(super) header: Option<Arc<BitmapHeader>>,
    /// The image and mip read: the last ones there are, where the page asked
    /// for one past the end.
    pub(super) read: (usize, usize),
    /// How many images the tag has, and how many mips that image.
    pub(super) counts: (usize, usize),
    /// `None`: the tag changed under the job, and the page keeps what it has.
    pub(super) level: Option<Result<(BitmapPageLevel, LevelPrint), String>>,
    pub(super) reads: TagReadList,
}

impl BitmapPageAnswer {
    /// The answer of a job that was asked for `wanted` and ended without one.
    pub(super) fn failed(wanted: (usize, usize), error: &str) -> Self {
        Self {
            header: None,
            read: wanted,
            counts: (0, 0),
            level: Some(Err(error.to_owned())),
            reads: TagReadList::default(),
        }
    }
}

/// The job that reads for a page.
pub(super) struct BitmapPageJob {
    pub(super) answer: Receiver<BitmapPageAnswer>,
    /// The image and mip asked for.
    pub(super) wanted: (usize, usize),
    /// The document's id and revision when it was asked.
    pub(super) stamp: (u64, u64),
}

/// What a bitmap tag's page holds of its tag between frames. Empty for a
/// picture that is no tag's.
#[derive(Default)]
pub(super) struct BitmapPageReads {
    /// One at a time. What is asked for meanwhile is read when it has landed,
    /// so a sequence that plays faster than its images are read still moves.
    pub(super) job: Option<BitmapPageJob>,
    /// The tag's sequences, sprites and images.
    pub(super) header: Option<Arc<BitmapHeader>>,
    /// How many images the tag has, and how many mips the selected one: the
    /// steppers of an image that could not be shown count by them.
    pub(super) counts: (usize, usize),
    pub(super) print: Option<LevelPrint>,
    /// The document's id and revision the page was read at.
    pub(super) stamp: Option<(u64, u64)>,
    pub(super) reads: TagReadList,
    /// Something of `reads` is another version by now.
    pub(super) stale: bool,
    /// Changes published while `job` runs: only its answer tells which of
    /// them it has seen.
    pub(super) waiting: Vec<TagChange>,
}

impl BitmapPageReads {
    /// Takes in changes of the page's kit: one the page has not read marks it
    /// for the next draw.
    pub(super) fn changed(&mut self, changes: &[TagChange]) {
        if self.job.is_some() {
            self.waiting.extend_from_slice(changes);
        }
        for change in changes {
            self.stale |= is_news(&mut self.reads, change);
        }
    }

    /// Holds what `job` read, and the changes that came while it ran against it.
    pub(super) fn landed(&mut self, mut reads: TagReadList) {
        self.stale = false;
        for change in std::mem::take(&mut self.waiting) {
            self.stale |= is_news(&mut reads, &change);
        }
        self.reads = reads;
    }
}

/// Whether `change` makes what was read out of date. The same content under a
/// new version (a save) is noted in `reads` and is none.
fn is_news(reads: &mut TagReadList, change: &TagChange) -> bool {
    if !reads.affected_by(change) {
        return false;
    }
    if change.parts == ChangedParts::Nothing
        && reads.get(&change.tag).is_some_and(|read| read.same(&change.from))
    {
        reads.set(&change.tag, change.to.clone());
        return false;
    }
    true
}

/// Cross-frame bitmap view controls, and the level on show.
pub(in crate::app) struct BitmapPreviewState {
    pub(in crate::app) active_tab: BitmapPanelTab,
    pub(in crate::app) show_red: bool,
    pub(in crate::app) show_green: bool,
    pub(in crate::app) show_blue: bool,
    pub(in crate::app) show_alpha: bool,
    /// Draw a subtle fixed-size checker behind the image to expose alpha.
    pub(in crate::app) show_checkerboard: bool,
    /// Draw a high-contrast two-pixel outline just outside the image bounds.
    pub(in crate::app) show_border: bool,
    /// The level on show, or why there is none. It stays until another one
    /// takes its place, through edits and undo too.
    pub(in crate::app) decoded: Option<Result<BitmapPageLevel, String>>,
    /// The image and mip `decoded` is of. When it is not the one selected,
    /// the caller reads that one and shows this meanwhile.
    pub(in crate::app) decoded_for: Option<(usize, usize)>,
    /// What the page of a bitmap tag has read of it.
    pub(super) page: BitmapPageReads,
    pub(in crate::app) zoom: f32,
    /// Pan offset of the image center relative to the canvas center, in
    /// screen pixels. Updated by drag-to-pan and zoom-to-cursor.
    pub(in crate::app) pan: Vec2,
    /// False until zoom is initialized to fit the image on first decode.
    pub(in crate::app) zoom_initialized: bool,
    /// Background fill behind the previewed image.
    pub(in crate::app) bg: BitmapPreviewBg,
    /// Selected image (sequence) index and mipmap level being previewed.
    pub(in crate::app) image_index: usize,
    pub(in crate::app) mip_index: usize,
    /// The Sequences sidebar's width.
    pub(in crate::app) sidebar_width: f32,
    pub(in crate::app) sprite_view: SpriteOverlaySettings,
    /// The sequence or sprite picked in the sidebar or on the canvas.
    pub(in crate::app) sprite_selection: Option<SpriteSelection>,
    /// When the selected sequence started playing, if it is playing.
    pub(in crate::app) sprite_playback: Option<SpritePlayback>,
    /// The Sequences card's filter.
    pub(in crate::app) sequence_filter: String,
    /// Asked from the Camera menu: zoom to the selection on the next frame.
    pub(in crate::app) frame_selection: bool,
    /// A sprite was picked on the canvas: the sidebar scrolls to its row.
    pub(in crate::app) scroll_to_selection: bool,
    /// Whether the header shows Refresh Bitmap, and whether it can be
    /// clicked: a bitmap tag's pane sets it each frame, greyed out while the
    /// tag has unsaved edits or is being read; other previews leave it off.
    pub(in crate::app) refresh: Option<bool>,
    /// Refresh Bitmap was clicked: the pane reads the tag from disk again.
    pub(in crate::app) refresh_clicked: bool,
    /// Where the Sequences tab is, on a bitmap with sequences
    /// (`ui_kit::pane_grid`), the saved layout it shows, and one picked, laid
    /// out when the panes next draw.
    pub(in crate::app) panes: crate::app::ui_kit::pane_grid::GridState,
    pub(in crate::app) layout_pick: crate::app::ui_kit::pane_layouts::LayoutPick,
    pub(in crate::app) pending_layout: Option<crate::app::ui_kit::pane_layouts::LayoutChange>,
}

/// Which block a selection is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum SequenceBlock {
    /// `sequences[]`, what tool built and the game reads.
    Processed,
    /// `manual_sequences[]`, authored windows in repeat space.
    Manual,
}

/// A sequence, or one frame of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) struct SpriteSelection {
    pub(in crate::app) block: SequenceBlock,
    pub(in crate::app) sequence: usize,
    /// The sprite, or the frame of a sequence without sprites; none for the
    /// whole sequence.
    pub(in crate::app) frame: Option<usize>,
}

/// What one draw picked in the Sequences sidebar or on the canvas.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum SpritePick {
    /// Nothing: the selection stays as it is.
    Keep,
    /// A sequence card's Reset: nothing is selected.
    Clear,
    /// A sequence, or one frame of it.
    Select(SpriteSelection),
}

/// A sequence playing from `frame` at `started`, in seconds of UI time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::app) struct SpritePlayback {
    pub(in crate::app) started: f64,
    pub(in crate::app) frame: usize,
}

impl Default for BitmapPreviewState {
    fn default() -> Self {
        Self {
            active_tab: BitmapPanelTab::Fields,
            show_red: true,
            show_green: true,
            show_blue: true,
            show_alpha: false,
            show_checkerboard: true,
            show_border: true,
            decoded: None,
            decoded_for: None,
            page: BitmapPageReads::default(),
            zoom: 1.0,
            pan: Vec2::ZERO,
            zoom_initialized: false,
            bg: BitmapPreviewBg::DarkGray,
            image_index: 0,
            mip_index: 0,
            sidebar_width: DEFAULT_BITMAP_SIDEBAR_WIDTH,
            sprite_view: SpriteOverlaySettings::default(),
            sprite_selection: None,
            sprite_playback: None,
            sequence_filter: String::new(),
            frame_selection: false,
            scroll_to_selection: false,
            refresh: None,
            refresh_clicked: false,
            panes: super::bitmap_sprites::new_sequence_grid(),
            layout_pick: Default::default(),
            pending_layout: None,
        }
    }
}

impl BitmapPreviewState {
    pub(in crate::app) fn apply_view_settings(&mut self, settings: BitmapPreviewViewSettings) {
        self.bg = settings.bg;
        self.show_checkerboard = settings.show_checkerboard;
        self.show_border = settings.show_border;
        self.sidebar_width = settings.sidebar_width;
        self.sprite_view = settings.sprites;
    }

    pub(in crate::app) fn view_settings(&self) -> BitmapPreviewViewSettings {
        BitmapPreviewViewSettings {
            bg: self.bg,
            show_checkerboard: self.show_checkerboard,
            show_border: self.show_border,
            sidebar_width: self.sidebar_width,
            sprites: self.sprite_view,
        }
    }

    /// Which channels the canvas shows.
    pub(super) fn channels(&self) -> ChannelMask {
        ChannelMask { red: self.show_red, green: self.show_green, blue: self.show_blue, alpha: self.show_alpha }
    }

    /// Waits until the page's job has answered, for the next frame to take in.
    /// Whether there was one.
    #[cfg(test)]
    pub(super) fn wait_for_page(&mut self) -> bool {
        let Some(job) = &mut self.page.job else { return false };
        let answer = job.answer.recv().expect("the page's job answers");
        let (sender, receiver) = mpsc::channel();
        sender.send(answer).expect("the receiver is here");
        job.answer = receiver;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_tags::{ChangeCause, StoreId, TagFileName, TagKey, TagVersion};

    fn key(name: &str) -> TagKey {
        let store = StoreId::of(Path::new("bitmap_page_kit"), Some(GameId::Halo3), None);
        TagKey::of(store, &TagFileName::new(u32::from_be_bytes(*b"bitm"), "bitmap", name))
    }

    fn at(revision: u64) -> TagVersion {
        TagVersion::Document { id: 1, revision }
    }

    fn change(name: &str, from: u64, to: u64, parts: ChangedParts) -> TagChange {
        TagChange { tag: key(name), from: at(from), to: at(to), parts, cause: ChangeCause::Edit, settled: true }
    }

    fn read_at(revision: u64) -> TagReadList {
        let mut reads = TagReadList::default();
        reads.set(&key("rock"), at(revision));
        reads
    }

    #[test]
    fn only_new_content_of_a_tag_it_read_makes_a_page_stale() {
        let mut page = BitmapPageReads { reads: read_at(0), ..Default::default() };
        page.changed(&[change("grass", 0, 1, ChangedParts::Whole)]);
        assert!(!page.stale, "another tag");
        page.changed(&[change("rock", 0, 1, ChangedParts::Nothing)]);
        assert!(!page.stale, "a save");
        assert!(page.reads.get(&key("rock")).is_some_and(|version| version.same(&at(1))));
        page.changed(&[change("rock", 1, 2, ChangedParts::Whole)]);
        assert!(page.stale);
        page.landed(read_at(2));
        assert!(!page.stale);
    }

    /// A change that comes while the job reads counts only if the job did not
    /// see it.
    #[test]
    fn a_change_under_the_job_is_held_against_what_it_read() {
        for (seen, stale) in [(1, false), (0, true)] {
            let (_sender, answer) = mpsc::channel();
            let mut page = BitmapPageReads {
                job: Some(BitmapPageJob { answer, wanted: (0, 0), stamp: (1, 0) }),
                ..Default::default()
            };
            page.changed(&[change("rock", 0, 1, ChangedParts::Whole)]);
            page.job = None;
            page.landed(read_at(seen));
            assert_eq!(page.stale, stale, "the job read revision {seen}");
            assert!(page.waiting.is_empty());
        }
    }
}
