//! The bitmap page: its panel and canvas, what it reads of its tag, and the
//! reimport paths.

use std::hash::{DefaultHasher, Hash, Hasher};

use super::*;
use super::bitmap_paint::paint_page_image;
use super::bitmap_state::{BitmapPageAnswer, BitmapPageJob, LevelPrint, PageImage, PageImageHandle};
use crate::app::ui_kit::wheel::{combo_box_with_wheel_step, combo_popup_just_opened, combo_scroll_next_index, viewport_wheel_zoom};
use super::bitmap_sprites::{
    SpriteCanvas, apply_selection, draw_sequence_sidebar, draw_sprite_view_options, frame_rect,
    paint_image_registration, paint_sprite_overlay, pan_to, playback_selection, selected_sprite,
    selection_rect, selection_summary, split_bitmap_page, tag_sequences,
};
use crate::app::documents::changes::ChangeBatch;
use crate::app::model_preview::next::host::state::host;
use crate::core::source::store::tag_key;
use blam_sim::tag_files::{TagKit, Tags};
use blam_tags::bitmap::{BitmapError, BitmapFault, BitmapFormat, BitmapHeader, BitmapImageDef, PixelEncoding, StoredLevel, decode_level};
use blam_tags::{TagKey, TagLoadError, TagReadList};
use std::fmt::Write as _;

/// The bitmap tag a page draws: the document, its browser entry, the kit's
/// names, and its (document id, edit revision) stamp, which tells the preview
/// when to read the tag again.
#[derive(Clone, Copy)]
pub(in crate::app) struct BitmapPage<'a> {
    pub(in crate::app) tag: &'a TagFile,
    pub(in crate::app) entry: &'a TagEntry,
    pub(in crate::app) names: &'a TagNameIndex,
    pub(in crate::app) stamp: (u64, u64),
}

pub(in crate::app) fn draw_bitmap_tag(
    ui: &mut Ui,
    ctx: &egui::Context,
    page: BitmapPage<'_>,
    preview: &mut BitmapPreviewState,
    expert_mode: bool,
    edit: &mut FieldEditContext<'_>,
) {
    let BitmapPage { tag, entry, names, stamp } = page;
    if expert_mode {
        draw_tag_metadata(ui, tag, entry, names);
    }
    draw_preview_panel_toggle(
        ui,
        &mut preview.active_tab,
        BitmapPanelTab::Fields,
        BitmapPanelTab::Texture,
        "Bitmap Preview",
        ButtonIcon::Bitmap,
    );
    ui.add_space(6.0);

    match preview.active_tab {
        BitmapPanelTab::Fields => {
            ScrollArea::both()
                .id_salt(("bitmap_fields_scroll", edit.view_scope))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_min_width(TAG_FIELD_SCROLL_MIN_WIDTH);
                    draw_struct_fields(ui, tag.root(), 0, "", edit);
                });
        }
        BitmapPanelTab::Texture => draw_bitmap_preview(ui, ctx, edit.tags, entry, preview, stamp),
    }
}

/// Extraction stays available for read-only and packed bitmap tags too.
/// Classic games additionally retain the source color plate used by Tool.
pub(in crate::app) fn draw_bitmap_extract_button(
    ui: &mut Ui,
    entry: &TagEntry,
    game: Option<GameId>,
) -> Option<crate::app::browser::BrowserAction> {
    use crate::app::browser::{BrowserAction, bitmaps_keep_source_images, BITMAP_SOURCE_HOVER};
    let mut action = None;
    if game.is_some_and(bitmaps_keep_source_images) {
        icon_text_dropdown_button(ui, ButtonIcon::Export, "Extract", |ui| {
            if icon_text_button(ui, ButtonIcon::Export, "Bitmap Images…", true).clicked() {
                action = Some(BrowserAction::ExtractBitmap(entry.key.clone()));
                close_menu(ui);
            }
            if icon_text_button(ui, ButtonIcon::Export, "Source Image…", true)
                .on_hover_text(BITMAP_SOURCE_HOVER).clicked()
            {
                action = Some(BrowserAction::ExtractBitmapSource(entry.key.clone()));
                close_menu(ui);
            }
        });
    } else if icon_text_button(ui, ButtonIcon::Export, "Extract", true).clicked() {
        action = Some(BrowserAction::ExtractBitmap(entry.key.clone()));
    }
    action
}

pub(in crate::app) fn bitmap_reimport_data_path(
    entry: &TagEntry,
    tags_root: Option<&Path>,
) -> Option<String> {
    let TagEntryLocation::LooseFile(path) = &entry.location else {
        return None;
    };
    let tags_root = tags_root?;
    let rel = path.strip_prefix(tags_root).ok()?;
    let mut source = rel.to_path_buf();
    source.set_extension("");
    Some(tag_path::relative_tag_path(&source))
}

/// What reimporting a bitmap tag runs: the game's `tool` verb on the tag's
/// source image in the kit's data folder, after recovering that image from
/// the tag when the data folder has none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::app) struct BitmapReimport {
    pub(in crate::app) command: String,
    /// Where to write the source image recovered from the tag first.
    pub(in crate::app) recover_to: Option<PathBuf>,
}

/// The source images `tool` reads for a bitmap, in the order it looks for
/// them: Halo CE and Halo 2 take TIFFs; Halo 3 and later's `bitmap_single`
/// takes any of its image types.
fn bitmap_source_extensions(game: GameId) -> &'static [&'static str] {
    match game {
        GameId::HaloCe | GameId::Halo2 => &["tif", "tiff"],
        _ => &["tif", "tiff", "dds", "pfm", "bmp", "jpg", "jpeg", "tga", "png", "ppm", "dib", "hdr", "pic"],
    }
}

/// How to reimport the bitmap whose tag is at `data_path` (relative, `\`,
/// no extension) in a kit of `game` whose data folder is `data`.
///
/// Each game's tool imports one image with a different verb: Halo CE's
/// `bitmap <path>`, Halo 3 and later's `bitmap_single <path with its
/// extension>`. Halo 2's has none, so its `bitmaps` imports the image's
/// whole folder. `bitmaps` given one image's path, as this used to run,
/// looks for a folder of that name and imports nothing.
///
/// With no source image in the data folder, a Halo CE or Halo 2 tag's own
/// color plate is written there first; later games' tags keep none.
pub(in crate::app) fn bitmap_reimport_plan(game: GameId, data: &Path, data_path: &str) -> Result<BitmapReimport, String> {
    let on_disk = |relative: &str| data.join(tag_path::to_relative(relative));
    let existing = bitmap_source_extensions(game)
        .iter()
        .find(|extension| on_disk(&format!("{data_path}.{extension}")).is_file());
    let classic = matches!(game, GameId::HaloCe | GameId::Halo2);
    let (extension, recover_to) = match existing {
        Some(extension) => (*extension, None),
        None if classic => ("tif", Some(on_disk(&format!("{data_path}.tif")))),
        None => {
            return Err(format!(
                "No source image for {data_path} in the data folder, and this game's bitmap tags don't keep one to recover"
            ));
        }
    };
    let command = match game {
        GameId::HaloCe => format!("tool bitmap \"{data_path}\""),
        GameId::Halo2 => {
            let folder = tag_path::parent(data_path).unwrap_or("");
            format!("tool bitmaps \"{folder}\"")
        }
        _ => format!("tool bitmap_single \"{data_path}.{extension}\""),
    };
    Ok(BitmapReimport { command, recover_to })
}

/// The preview of the bitmap tag at `entry`, read through `tags`. `stamp` is
/// the document's id and edit revision: the page reads again when it moves.
///
/// A worker reads the tag's header and then the one level on show. Until the
/// image asked for lands, the one before stays on screen, so stepping images,
/// playing a sequence across pages, an edit or an undo does not flash a
/// spinner; and a level whose bytes an edit left alone keeps its texture.
pub(in crate::app) fn draw_bitmap_preview(
    ui: &mut Ui,
    ctx: &egui::Context,
    tags: Option<&TagKit>,
    entry: &TagEntry,
    preview: &mut BitmapPreviewState,
    stamp: (u64, u64),
) {
    take_bitmap_page(preview, stamp);
    let support = StoredSupport::of(ctx);
    if let Some(kit) = tags
        && preview.page.job.is_none()
        && wants_bitmap_page(preview, stamp, support)
    {
        ask_for_bitmap_page(ctx, kit, entry, preview, stamp, support);
    }
    if preview.decoded.is_none() {
        if preview.page.job.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(RichText::new("Decoding…").color(subtle_dark()));
            });
        } else {
            ui.colored_label(bitmap_error_text(), "The bitmap cannot be read: its kit is not open.");
        }
        return;
    }

    // A failed decode draws only its error below, without the image and mip
    // steppers, which need a decoded image's counts. Offer a way to the other
    // images and mips from the tag itself, or one bad image would trap the
    // tab on it.
    if matches!(preview.decoded, Some(Err(_))) {
        draw_bitmap_error_selection(ui, preview);
    }
    let sprites = tag_sequences(preview);
    draw_bitmap_preview_data(ui, ctx, preview, true, "Bitmap", sprites.as_deref());
}

impl Baboon {
    /// The tags of `batch` changed: a page that read one of them reads it again
    /// when it is next drawn. Its view, and its picture until then, stay.
    pub(in crate::app) fn bitmap_pages_changed(&mut self, batch: &ChangeBatch) {
        // A kit that was closed since has no pages.
        if self.model.kit_index(batch.kit).is_none() {
            return;
        }
        for preview in self.views[batch.kit].caches.bitmap_previews.values_mut() {
            preview.page.changed(&batch.changes);
        }
    }
}

/// What the GPU that draws the page takes as a tag stores it.
#[derive(Clone, Copy, Debug)]
struct StoredSupport {
    /// It samples block compressed formats.
    blocks: bool,
    /// The longest side of a texture.
    side: u32,
}

impl StoredSupport {
    /// `None` without a graphics device.
    fn of(ctx: &egui::Context) -> Option<Self> {
        let host = host(ctx)?;
        let gpu = host.gpu();
        Some(Self {
            blocks: gpu.features.contains(wgpu::Features::TEXTURE_COMPRESSION_BC),
            side: gpu.limits.max_texture_dimension_2d,
        })
    }

    fn takes(self, format: wgpu::TextureFormat, size: [u32; 2]) -> bool {
        (self.blocks || !format.is_compressed()) && size.iter().all(|side| *side <= self.side)
    }
}

/// The texture format that samples as the engine decodes `level`, texel for
/// texel. Every other format is decoded first: one the GPU has no name for, one
/// it reads into other channels (a normal without its Z, a single channel), or
/// one with bits it would show as alpha (`x8r8g8b8`).
fn stored_format(level: &StoredLevel) -> Option<wgpu::TextureFormat> {
    match (&level.encoding, level.format) {
        (PixelEncoding::Plain, BitmapFormat::Dxt1) => Some(wgpu::TextureFormat::Bc1RgbaUnorm),
        (PixelEncoding::Plain, BitmapFormat::Dxt3) => Some(wgpu::TextureFormat::Bc2RgbaUnorm),
        (PixelEncoding::Plain, BitmapFormat::Dxt5) => Some(wgpu::TextureFormat::Bc3RgbaUnorm),
        (PixelEncoding::Plain, BitmapFormat::Bc7) => Some(wgpu::TextureFormat::Bc7RgbaUnorm),
        (PixelEncoding::Plain, BitmapFormat::A8r8g8b8) => Some(wgpu::TextureFormat::Bgra8Unorm),
        _ => None,
    }
}

/// Takes in what the page's job has read, if it has landed.
fn take_bitmap_page(preview: &mut BitmapPreviewState, current_stamp: (u64, u64)) {
    let Some(job) = &preview.page.job else { return };
    let (wanted, stamp) = (job.wanted, job.stamp);
    let answer = match job.answer.try_recv() {
        Ok(answer) => answer,
        Err(mpsc::TryRecvError::Empty) => return,
        Err(mpsc::TryRecvError::Disconnected) => {
            BitmapPageAnswer::failed(wanted, "The bitmap decode stopped unexpectedly")
        }
    };
    preview.page.job = None;
    if stamp != current_stamp {
        preview.page.waiting.clear();
        return;
    }
    preview.page.landed(answer.reads);
    let Some(level) = answer.level else {
        preview.page.stale = true;
        return;
    };
    if preview.page.stale {
        return;
    }
    preview.page.stamp = Some(stamp);

    // An image or mip past the end was read as the last one: select that, so
    // the selection doesn't stay on a page the tag lost (after an undo, or a
    // reimport with fewer images). Unless another was picked meanwhile, which
    // is asked for next.
    if (preview.image_index, preview.mip_index) == wanted {
        (preview.image_index, preview.mip_index) = answer.read;
    }
    preview.decoded_for = Some(answer.read);
    preview.page.header = answer.header;
    preview.page.counts = answer.counts;
    match level {
        Ok((level, print)) => {
            preview.page.print = Some(print);
            preview.decoded = Some(Ok(level));
        }
        Err(error) => {
            preview.page.print = None;
            preview.decoded = Some(Err(error));
        }
    }
}

/// Whether the tag has to be read again for what the page shows.
fn wants_bitmap_page(preview: &BitmapPreviewState, stamp: (u64, u64), support: Option<StoredSupport>) -> bool {
    let Some(decoded) = &preview.decoded else { return true };
    // A device that replaced a lost one may take less than that one did.
    let refused = || match decoded.as_ref().map(|level| level.image.image()) {
        Ok(PageImage::Stored { format, size, .. }) => support.is_some_and(|gpu| !gpu.takes(*format, *size)),
        Ok(PageImage::Rgba { .. }) | Err(_) => false,
    };
    preview.page.stale
        || preview.page.stamp != Some(stamp)
        || preview.decoded_for != Some((preview.image_index, preview.mip_index))
        || refused()
}

/// Has a worker read the selected image and mip.
fn ask_for_bitmap_page(
    ctx: &egui::Context,
    kit: &TagKit,
    entry: &TagEntry,
    preview: &mut BitmapPreviewState,
    stamp: (u64, u64),
    support: Option<StoredSupport>,
) {
    let wanted = (preview.image_index, preview.mip_index);
    let shown = match (&preview.decoded, preview.page.print) {
        (Some(Ok(level)), Some(print)) => Some((level.clone(), print)),
        _ => None,
    };
    let request = BitmapPageRequest {
        kit: kit.clone(),
        key: tag_key(kit, entry),
        wanted,
        support,
        shown,
    };
    let (sender, answer) = mpsc::channel();
    spawn_worker(
        &sender,
        ctx,
        move || read_bitmap_page(&request),
        move |_| BitmapPageAnswer::failed(wanted, "decoding the bitmap panicked"),
    );
    preview.page.job = Some(BitmapPageJob { answer, wanted, stamp });
}

/// What a worker reads for a page, and what the page has.
struct BitmapPageRequest {
    kit: TagKit,
    key: TagKey,
    /// The image and mip.
    wanted: (usize, usize),
    support: Option<StoredSupport>,
    /// The level on show: its picture is handed back where the one read is the
    /// same.
    shown: Option<(BitmapPageLevel, LevelPrint)>,
}

/// Why a level cannot be shown.
enum LevelFault {
    Tag(TagLoadError),
    Image(String),
}

impl From<TagLoadError> for LevelFault {
    fn from(error: TagLoadError) -> Self {
        Self::Tag(error)
    }
}

impl From<BitmapError> for LevelFault {
    fn from(error: BitmapError) -> Self {
        Self::Image(error.to_string())
    }
}

/// The worker's part of a page: the tag's header, then the wanted level.
fn read_bitmap_page(request: &BitmapPageRequest) -> BitmapPageAnswer {
    let tags = request.kit.tags();
    let mut answer = BitmapPageAnswer {
        header: None,
        read: request.wanted,
        counts: (0, 0),
        level: None,
        reads: TagReadList::default(),
    };
    answer.level = match read_page_level(&tags, request, &mut answer) {
        Ok(level) => Some(Ok(level)),
        Err(LevelFault::Tag(TagLoadError::Changed { .. } | TagLoadError::Cancelled)) => None,
        Err(LevelFault::Tag(error)) => Some(Err(error.to_string())),
        Err(LevelFault::Image(error)) => Some(Err(error)),
    };
    answer.reads = tags.finish();
    answer
}

/// The wanted level; what the header says goes into `answer`. Only the level's
/// own bytes are read, and none where the tag has the pixels it had when the
/// level on show was read.
fn read_page_level(
    tags: &Tags,
    request: &BitmapPageRequest,
    answer: &mut BitmapPageAnswer,
) -> Result<(BitmapPageLevel, LevelPrint), LevelFault> {
    let header = tags.runtime::<BitmapHeader>(&request.key, &())?;
    answer.header = Some(Arc::clone(&header));
    let image_index = clamp_image_index(request.wanted.0, header.images.len());
    let levels = header.levels(image_index as u32);
    let mip_count = levels.len().max(1);
    let mip = request.wanted.1.min(mip_count - 1);
    answer.read = (image_index, mip);
    answer.counts = (header.images.len(), mip_count);

    let Some(image) = header.images.get(image_index) else {
        return Err(LevelFault::Image("bitmap tag has no images".to_owned()));
    };
    let (format_name, type_name) = image_names(tags, &request.key, image_index, image);
    let Some(level) = levels.into_iter().nth(mip).map(first_picture) else {
        return Err(LevelFault::Image(image_fault(image, format_name)));
    };
    let size = [level.width, level.height];
    let as_stored = stored_format(&level).filter(|format| request.support.is_some_and(|gpu| gpu.takes(*format, size)));
    let made = |picture: PageImageHandle, stored: Option<StoredLevel>| BitmapPageLevel {
        width: level.width,
        height: level.height,
        image_count: answer.counts.0,
        mip_count,
        format_name: format_name.unwrap_or_else(|| format!("{:?}", level.format)),
        type_name: type_name.unwrap_or_else(|| "2D texture".to_owned()),
        image: picture,
        stored,
    };

    let read_as = level_shape(&level, as_stored.is_some());
    let pixels = header.pixel_id;
    let place = hash_of(&(&read_as, image_index, image.pixels_offset, image_shape(image)));
    if let Some((shown, print)) = &request.shown
        && (print.pixels, print.place) == (pixels, place)
    {
        return Ok((made(shown.image.clone(), shown.stored.as_ref().map(|_| level.clone())), *print));
    }

    let bytes = tags.read_data(&level.at)?;
    let print = LevelPrint { pixels, place, content: hash_of(&(&read_as, &bytes[..])) };
    if let Some((shown, old)) = &request.shown
        && old.content == print.content
    {
        return Ok((made(shown.image.clone(), shown.stored.as_ref().map(|_| level.clone())), print));
    }
    let Some(format) = as_stored else {
        let decoded = decode_level(&level, &bytes)?;
        let picture = PageImageHandle::new(PageImage::Rgba { size, bytes: decoded.rgba.into() });
        return Ok((made(picture, None), print));
    };
    let needed = level.format.level_bytes(level.width, level.height);
    if (bytes.len() as u64) < needed {
        return Err(LevelFault::Image(format!(
            "bitmap image mip {mip} needs {needed} bytes but only {} were available",
            bytes.len()
        )));
    }
    let picture = PageImageHandle::new(PageImage::Stored { format, size, bytes });
    Ok((made(picture, Some(level.clone())), print))
}

/// The first face, layer or slice of `level`, which is what the canvas shows.
fn first_picture(level: StoredLevel) -> StoredLevel {
    match &level.encoding {
        PixelEncoding::Plain | PixelEncoding::BigEndian(_) => {
            let one = level.format.level_bytes(level.width, level.height) as usize;
            let at = level.at.part(0..one.min(level.at.len()));
            StoredLevel { at, depth: 1, layers: 1, ..level }
        }
        // Found in the whole buffer.
        PixelEncoding::Tiled(_) => StoredLevel { depth: 1, layers: 1, ..level },
        PixelEncoding::Plate { .. } => level,
    }
}

/// All that a level's bytes are read as, in words, and whether they go to the
/// GPU as they are.
fn level_shape(level: &StoredLevel, as_stored: bool) -> String {
    let encoding = match &level.encoding {
        PixelEncoding::Plain => "plain".to_owned(),
        PixelEncoding::BigEndian(swap) => format!("big-endian {swap:?}"),
        PixelEncoding::Tiled(tiling) => format!("{:?} {:?}", tiling.surface, tiling.pair),
        PixelEncoding::Plate { sheet, layout } => format!("{sheet:?} {layout:?}"),
    };
    format!(
        "{:?} {:?} {}x{} mip {} {encoding} {as_stored}",
        level.format, level.palette, level.width, level.height, level.level
    )
}

/// What of an image decides where in its pixels a level lies.
fn image_shape(image: &BitmapImageDef) -> String {
    format!(
        "{}x{}x{} {:?} {} mips",
        image.width,
        image.height,
        image.depth,
        image.bitmap_type.get(),
        image.mipmap_count_excluding_highest
    )
}

fn hash_of(value: &impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

/// An image's format and type as the tag's own options name them.
fn image_names(tags: &Tags, key: &TagKey, index: usize, image: &BitmapImageDef) -> (Option<String>, Option<String>) {
    let Ok(skim) = tags.skim(key) else { return (None, None) };
    let root = skim.root();
    let tiled = image.pixels.as_ref().is_ok_and(|pixels| matches!(pixels.encoding, PixelEncoding::Tiled(_)));
    let blocks = if tiled { ["xenon bitmaps", "bitmaps"] } else { ["bitmaps", "xenon bitmaps"] };
    let element = blocks.into_iter().find_map(|block| root.field(block)?.as_block()?.element(index));
    let Some(element) = element else { return (None, None) };
    (element.read_enum_name("format"), element.read_enum_name("type"))
}

/// Why `image` has no level to show.
fn image_fault(image: &BitmapImageDef, format_name: Option<String>) -> String {
    if image.width == 0 || image.height == 0 {
        return "bitmap image has empty dimensions".to_owned();
    }
    match (&image.pixels, image.format, format_name) {
        (Err(BitmapFault::UnknownFormat), None, Some(name)) => BitmapError::FormatNotSupported(name).to_string(),
        (Err(BitmapFault::UnknownFormat), _, _) => "bitmap image is stored in a way this reader does not know".to_owned(),
        (Err(BitmapFault::TooShort), _, _) => "bitmap image has fewer bytes than its size and format need".to_owned(),
        (Err(BitmapFault::NoPixels), _, _) => "bitmap tag holds no pixels for this image".to_owned(),
        (Ok(_), _, _) => "bitmap image has no level that can be read".to_owned(),
    }
}

/// `image` within a bitmap of `count` images: the last one when past the end.
fn clamp_image_index(image: usize, count: usize) -> usize {
    image.min(count.saturating_sub(1))
}

/// Image and mip steppers for a bitmap whose selected image failed to
/// decode, counted from the tag's header rather than from a decode.
fn draw_bitmap_error_selection(ui: &mut Ui, preview: &mut BitmapPreviewState) {
    let (image_count, mip_count) = preview.page.counts;
    if image_count <= 1 && mip_count <= 1 {
        return;
    }
    ui.horizontal(|ui| {
        if image_count > 1 {
            if ui.add_enabled(preview.image_index > 0, egui::Button::new("◀")).clicked() {
                step_bitmap_selection(preview, -1, 0, image_count, mip_count);
            }
            ui.label(format!("Image {} of {image_count}", preview.image_index.min(image_count - 1) + 1));
            if ui.add_enabled(preview.image_index + 1 < image_count, egui::Button::new("▶")).clicked() {
                step_bitmap_selection(preview, 1, 0, image_count, mip_count);
            }
        }
        if mip_count > 1 {
            if ui.add_enabled(preview.mip_index > 0, egui::Button::new("◀")).clicked() {
                step_bitmap_selection(preview, 0, -1, image_count, mip_count);
            }
            ui.label(format!("Mip {} of {mip_count}", preview.mip_index.min(mip_count - 1) + 1));
            if ui.add_enabled(preview.mip_index + 1 < mip_count, egui::Button::new("▶")).clicked() {
                step_bitmap_selection(preview, 0, 1, image_count, mip_count);
            }
        }
    });
}

/// Move the selected image or mip by one, within the counts. Changing image
/// starts at its largest mip, as the decoded header's stepper does.
fn step_bitmap_selection(
    preview: &mut BitmapPreviewState,
    image_step: isize,
    mip_step: isize,
    image_count: usize,
    mip_count: usize,
) {
    if image_step != 0 {
        preview.image_index = clamp_image_index(preview.image_index.saturating_add_signed(image_step), image_count);
        preview.mip_index = 0;
    } else {
        preview.mip_index = preview
            .mip_index
            .saturating_add_signed(mip_step)
            .min(mip_count.saturating_sub(1));
    }
}

/// Render the level a preview holds with the same controls and canvas as
/// Baboon's bitmap editor. Other asset systems (such as Chimp's Texture2D
/// packages) use this entry point so channel toggles, zooming, backgrounds and
/// pixel inspection stay identical rather than drifting into parallel viewers.
/// `image_label` names the outer selection axis: bitmap tags step through images
/// in a sequence, while Chimp's virtual textures step through layers.
/// `sprites` are a bitmap tag's sequences, which add the Sequences sidebar and
/// draw over the image; none leaves the canvas the whole page.
pub(in crate::app) fn draw_bitmap_preview_data(
    ui: &mut Ui,
    ctx: &egui::Context,
    preview: &mut BitmapPreviewState,
    supports_image_selection: bool,
    image_label: &str,
    sprites: Option<&BitmapHeader>,
) {
    // Move the level out while the panel is drawn. This lets the shared
    // header/body callbacks mutate the rest of the preview state.
    let Some(decoded) = preview.decoded.take() else {
        return;
    };
    let data = match decoded {
        Ok(data) => data,
        Err(error) => {
            ui.colored_label(bitmap_error_text(), &error);
            preview.decoded = Some(Err(error));
            return;
        }
    };

    let source_size = [data.width as usize, data.height as usize];
    let limit = ctx.input(|input| input.max_texture_side.max(1));
    let upload_size = source_size.map(|side| side.min(limit));
    if upload_size != source_size {
        ui.weak(format!(
            "Display limited to {}×{} pixels. The pixel readout uses the original image.",
            upload_size[0], upload_size[1],
        ));
    }

    // A pick in the sidebar or on the canvas, which stops playback; and the
    // frame playback is on, which does not.
    let mut picked = SpritePick::Keep;
    let played = sprites.and_then(|definition| playback_selection(ui, preview, definition));
    let page = sprites.map(|_| split_bitmap_page(ui, preview));
    if let (Some(definition), Some((_, sidebar))) = (sprites, page) {
        draw_sequence_sidebar(ui, sidebar, preview, definition, &mut picked);
    }
    let canvas = sprites.map(|definition| SpriteCanvas {
        definition,
        image: preview.decoded_for.map_or(preview.image_index, |(image, _)| image),
    });
    let has_selection = preview.sprite_selection.is_some();
    let mut draw_section = |ui: &mut Ui, preview: &mut BitmapPreviewState| {
        let header_wrap_width =
            bitmap_header_wrap_width(ui, &data, preview, supports_image_selection, image_label);

        draw_model_preview_section_with_header_wrap(
            ui,
            crate::app::model_preview::SectionKind::Bitmap,
            "Bitmap Preview",
            None,
            header_wrap_width,
            |ui, part| match part {
                ModelPreviewSectionPart::Header => {
                    draw_bitmap_selection_controls(
                        ui,
                        &data,
                        preview,
                        supports_image_selection,
                        image_label,
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        draw_bitmap_view_menu(ui, preview, canvas.is_some());
                        draw_bitmap_camera_menu(ui, preview, has_selection);
                        draw_bitmap_refresh_button(ui, preview);
                        draw_bitmap_header_separator(ui);
                        let previous_spacing = ui.spacing().item_spacing.x;
                        ui.spacing_mut().item_spacing.x = 4.0;
                        // Every toggle is drawn before any click is applied.
                        let actions = BitmapChannel::TOOLBAR.map(|channel| {
                            draw_bitmap_channel_toggle(ui, *channel.flag(preview), channel.icon(), channel.tooltip())
                        });
                        ui.spacing_mut().item_spacing.x = previous_spacing;

                        for (channel, action) in BitmapChannel::TOOLBAR.into_iter().zip(actions) {
                            apply_bitmap_channel_action(preview, channel, action);
                        }
                    });
                }
                ModelPreviewSectionPart::Body => {
                    draw_bitmap_canvas_and_footer(
                        ui,
                        &data,
                        preview,
                        canvas.as_ref(),
                        &mut picked,
                    );
                }
            },
        );
    };
    match page {
        Some((main, _)) => crate::app::ui_kit::dock::in_rect(ui, main, "bitmap_preview_canvas_card", |ui| {
            draw_section(ui, preview)
        }),
        None => draw_section(ui, preview),
    }

    // The steppers only move `image_index` and `mip_index`: the caller sees
    // the level no longer matches them and reads the new one.
    let image_count = data.image_count;
    preview.decoded = Some(Ok(data));
    if let Some(definition) = sprites {
        match picked {
            SpritePick::Select(selection) => {
                preview.sprite_playback = None;
                apply_selection(preview, definition, Some(selection), image_count);
            }
            SpritePick::Clear => {
                preview.sprite_playback = None;
                apply_selection(preview, definition, None, image_count);
            }
            SpritePick::Keep => {
                if let Some(selection) = played {
                    apply_selection(preview, definition, Some(selection), image_count);
                }
            }
        }
    }
}

const REFRESH_BITMAP_LABEL: &str = "Refresh Bitmap";

/// Refresh Bitmap, as Model Preview's Refresh Model: it reads the tag from
/// disk again, after a reimport outside Baboon. Only a bitmap tag's own
/// preview offers it.
fn draw_bitmap_refresh_button(ui: &mut Ui, preview: &mut BitmapPreviewState) {
    let Some(enabled) = preview.refresh else {
        return;
    };
    let response = icon_text_button(ui, ButtonIcon::Refresh, REFRESH_BITMAP_LABEL, enabled)
        .on_hover_text("Load the bitmap again from its tag on disk, as after a reimport outside Baboon.")
        .on_disabled_hover_text(
            "Save or undo your edits first: refreshing reads the tag from disk and would drop them.",
        );
    if response.clicked() {
        preview.refresh_clicked = true;
    }
}

fn bitmap_header_wrap_width(
    ui: &Ui,
    data: &BitmapPageLevel,
    preview: &BitmapPreviewState,
    supports_image_selection: bool,
    image_label: &str,
) -> Option<f32> {
    if !supports_image_selection {
        return None;
    }

    let image_selector = data.image_count > 1;
    let mip_selector = data.mip_count > 1;
    if !image_selector && !mip_selector {
        return None;
    }

    let label_width = |label: &str| {
        ui.painter()
            .layout_no_wrap(
                label.to_owned(),
                TextStyle::Body.resolve(ui.style()),
                foundation_block_text(),
            )
            .size()
            .x
    };
    // Label + two 24 px steppers + 64 px index menu + the three 4 px gaps.
    let selector_width = |label: &str| label_width(label) + 124.0;
    let mut selection_width = 0.0;
    if image_selector {
        selection_width += selector_width(image_label);
    }
    if image_selector && mip_selector {
        selection_width += 33.0; // 16 px + divider + 16 px.
    }
    if mip_selector {
        selection_width += selector_width("Mipmap");
    }

    let menu_width = |label: &str| {
        let text = format!("     {label}      ");
        ui.painter()
            .layout_no_wrap(
                text,
                TextStyle::Button.resolve(ui.style()),
                foundation_block_text(),
            )
            .size()
            .x
            + ui.spacing().button_padding.x * 2.0
    };
    let zoom_label = format!("Zoom: {:.0}%", preview.zoom * 100.0);
    let refresh_width = if preview.refresh.is_some() {
        menu_width(REFRESH_BITMAP_LABEL) + ui.spacing().item_spacing.x
    } else {
        0.0
    };
    let action_width = menu_width("View")
        + menu_width(&zoom_label)
        + refresh_width
        + 4.0 * BUTTON_HEIGHT
        + 3.0 * 4.0
        + 1.0
        + 24.0;

    // Include the section's 8 px inset on both sides and retain an 8 px gap
    // between the selector and action groups at the point where they wrap.
    Some(selection_width + action_width + 24.0)
}

fn draw_bitmap_selection_controls(
    ui: &mut Ui,
    data: &BitmapPageLevel,
    preview: &mut BitmapPreviewState,
    supports_image_selection: bool,
    image_label: &str,
) {
    if !supports_image_selection {
        return;
    }
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        if data.image_count > 1 {
            let next = ui
                .horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    draw_bitmap_index_control(
                        ui,
                        image_label,
                        "bitmap_image_selector",
                        preview.image_index,
                        data.image_count,
                    )
                })
                .inner;
            if next != preview.image_index {
                preview.image_index = next;
                preview.mip_index = 0;
            }
        }
        if data.image_count > 1 && data.mip_count > 1 {
            ui.add_space(16.0);
            draw_bitmap_header_separator(ui);
            ui.add_space(16.0);
        }
        if data.mip_count > 1 {
            let next = ui
                .horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    draw_bitmap_index_control(
                        ui,
                        "Mipmap",
                        "bitmap_mipmap_selector",
                        preview.mip_index,
                        data.mip_count,
                    )
                })
                .inner;
            if next != preview.mip_index {
                preview.mip_index = next;
            }
        }
    });
}

fn draw_bitmap_header_separator(ui: &mut Ui) {
    let (separator_rect, _) = ui.allocate_exact_size(Vec2::new(1.0, BUTTON_HEIGHT), Sense::hover());
    ui.painter().vline(
        separator_rect.center().x,
        separator_rect.y_range(),
        Stroke::new(1.0_f32, foundation_group_edge()),
    );
}

fn draw_bitmap_index_control(
    ui: &mut Ui,
    label: &str,
    id_salt: &'static str,
    selected: usize,
    count: usize,
) -> usize {
    let mut next = selected.min(count.saturating_sub(1));
    ui.label(RichText::new(label).color(foundation_block_text()));
    if foundation_header_stepper_clicked(ui, ButtonIcon::Left, "Previous element", next > 0) {
        next -= 1;
    }
    let mut selected_text = egui::text::LayoutJob::default();
    let font_id = TextStyle::Button.resolve(ui.style());
    selected_text.append(
        &next.to_string(),
        0.0,
        egui::TextFormat {
            font_id: font_id.clone(),
            color: foundation_block_text(),
            ..Default::default()
        },
    );
    selected_text.append(
        &format!("/ {}", count.saturating_sub(1)),
        8.0,
        egui::TextFormat {
            font_id,
            color: foundation_block_text().gamma_multiply(0.5),
            ..Default::default()
        },
    );
    let current = next;
    let (_, wheeled) = combo_box_with_wheel_step(
        ui,
        crate::app::ui_kit::ValueComboBox::from_id_salt((id_salt, count))
            .selected_text(selected_text)
            .width(64.0),
        |ui| {
            let just_opened = combo_popup_just_opened(ui);
            for index in 0..count {
                let row = ui.selectable_value(&mut next, index, format!("{index}"));
                if just_opened && index == selected {
                    row.scroll_to_me(Some(egui::Align::Center));
                }
            }
        },
        |delta| combo_scroll_next_index(current, count, delta),
    );
    if let Some(index) = wheeled {
        next = index;
    }
    if foundation_header_stepper_clicked(ui, ButtonIcon::Right, "Next element", next + 1 < count) {
        next += 1;
    }
    next
}

fn draw_bitmap_view_menu(ui: &mut Ui, preview: &mut BitmapPreviewState, has_sprites: bool) {
    const VIEW_SETTINGS_WIDTH: f32 = 240.0;
    right_aligned_icon_text_dropdown_button(
        ui,
        ButtonIcon::View,
        "View",
        VIEW_SETTINGS_WIDTH,
        |ui| {
            ui.set_width(VIEW_SETTINGS_WIDTH);
            ui.scope(|ui| {
                // The flat-list treatment makes the selected background read
                // like other menu selections. Keep it local: its transparent
                // inactive fill would otherwise erase the checkbox boxes in
                // the Options section below.
                style_list_menu(ui);
                ui.label(
                    RichText::new("Background Color")
                        .strong()
                        .color(text_dark()),
                );
                for bg in BitmapPreviewBg::ALL {
                    ui.selectable_value(&mut preview.bg, bg, bg.label());
                }
            });
            context_menu_separator(ui);
            ui.label(RichText::new("Options").strong().color(text_dark()));
            ui.baboon_checkbox(&mut preview.show_checkerboard, "Show Checkerboard")
                .on_hover_text(
                    "Draw a fixed 4 px checker behind the bitmap to make transparency visible.",
                );
            ui.baboon_checkbox(&mut preview.show_border, "Show Bitmap Border")
                .on_hover_text("Draw a two-pixel contrasting outline outside the bitmap edge.");
            if has_sprites {
                context_menu_separator(ui);
                draw_sprite_view_options(ui, &mut preview.sprite_view);
            }
        },
    );
}

fn draw_bitmap_channel_toggle(
    ui: &mut Ui,
    enabled: bool,
    icon: ButtonIcon,
    tooltip: &str,
) -> BitmapChannelAction {
    let response = ui
        .scope(|ui| {
            if enabled {
                let (active_fill, active_border) = bitmap_channel_colors(icon);
                let widgets = &mut ui.visuals_mut().widgets;
                widgets.inactive.weak_bg_fill = active_fill;
                widgets.hovered.weak_bg_fill = active_fill;
                widgets.active.weak_bg_fill = active_fill;
                widgets.inactive.bg_stroke = Stroke::new(1.0_f32, active_border);
                widgets.hovered.bg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
                widgets.active.bg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
            }
            icon_button(ui, icon, tooltip, true, text_dark())
        })
        .inner;
    if response.clicked() {
        let modifiers = ui.input(|input| input.modifiers);
        if modifiers.alt {
            BitmapChannelAction::Solo
        } else if modifiers.shift {
            BitmapChannelAction::Exclude
        } else {
            BitmapChannelAction::Toggle
        }
    } else {
        BitmapChannelAction::None
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BitmapChannelAction {
    None,
    Toggle,
    Solo,
    Exclude,
}

fn apply_bitmap_channel_action(
    preview: &mut BitmapPreviewState,
    channel: BitmapChannel,
    action: BitmapChannelAction,
) {
    if action == BitmapChannelAction::None {
        return;
    }
    match action {
        BitmapChannelAction::Solo => {
            preview.show_red = false;
            preview.show_green = false;
            preview.show_blue = false;
            preview.show_alpha = false;
        }
        BitmapChannelAction::Exclude => {
            preview.show_red = true;
            preview.show_green = true;
            preview.show_blue = true;
            preview.show_alpha = true;
        }
        BitmapChannelAction::None | BitmapChannelAction::Toggle => {}
    }
    let channel = channel.flag(preview);
    *channel = match action {
        BitmapChannelAction::Solo => true,
        BitmapChannelAction::Exclude => false,
        BitmapChannelAction::Toggle => !*channel,
        BitmapChannelAction::None => *channel,
    };
}

/// One colour channel the preview can show or hide.
#[derive(Clone, Copy, PartialEq, Eq)]
enum BitmapChannel {
    Red,
    Green,
    Blue,
    Alpha,
}

impl BitmapChannel {
    /// The toolbar's order, left to right.
    const TOOLBAR: [Self; 4] = [Self::Alpha, Self::Blue, Self::Green, Self::Red];

    fn icon(self) -> ButtonIcon {
        match self {
            Self::Red => ButtonIcon::ChannelRed,
            Self::Green => ButtonIcon::ChannelGreen,
            Self::Blue => ButtonIcon::ChannelBlue,
            Self::Alpha => ButtonIcon::ChannelAlpha,
        }
    }

    fn tooltip(self) -> &'static str {
        match self {
            Self::Red => "Red channel\nAlt-click: show only this channel\nShift-click: hide only this channel",
            Self::Green => "Green channel\nAlt-click: show only this channel\nShift-click: hide only this channel",
            Self::Blue => "Blue channel\nAlt-click: show only this channel\nShift-click: hide only this channel",
            Self::Alpha => "Alpha channel\nAlt-click: show only this channel\nShift-click: hide only this channel",
        }
    }

    /// Whether the preview shows this channel.
    fn flag(self, preview: &mut BitmapPreviewState) -> &mut bool {
        match self {
            Self::Red => &mut preview.show_red,
            Self::Green => &mut preview.show_green,
            Self::Blue => &mut preview.show_blue,
            Self::Alpha => &mut preview.show_alpha,
        }
    }
}

fn draw_bitmap_camera_menu(ui: &mut Ui, preview: &mut BitmapPreviewState, has_selection: bool) {
    let label = format!("Zoom: {:.0}%", preview.zoom * 100.0);
    const ZOOM_SETTINGS_WIDTH: f32 = 240.0;
    right_aligned_icon_text_dropdown_button(
        ui,
        ButtonIcon::Find,
        &label,
        ZOOM_SETTINGS_WIDTH,
        |ui| {
            ui.set_width(ZOOM_SETTINGS_WIDTH);
            if ui.selectable_label(false, "Fit to View").clicked() {
                preview.zoom_initialized = false;
                preview.pan = Vec2::ZERO;
            }
            if has_selection
                && ui
                    .selectable_label(false, "Frame Selection")
                    .on_hover_text("Zoom to the selected sprite, or the selected sequence's sprites on this image.")
                    .clicked()
            {
                preview.frame_selection = true;
            }
            ui.separator();
            for pct in [25u32, 50, 100, 200, 400] {
                if ui
                    .selectable_label(
                        preview.zoom_initialized && (preview.zoom * 100.0).round() as u32 == pct,
                        format!("{pct}%"),
                    )
                    .clicked()
                {
                    preview.zoom = pct as f32 / 100.0;
                    preview.zoom_initialized = true;
                    preview.pan = Vec2::ZERO;
                }
            }
            ui.separator();
            if ui.button("Reset View").clicked() {
                preview.zoom = 1.0;
                preview.zoom_initialized = true;
                preview.pan = Vec2::ZERO;
            }
        },
    );
}

fn draw_bitmap_canvas_and_footer(
    ui: &mut Ui,
    data: &BitmapPageLevel,
    preview: &mut BitmapPreviewState,
    sprites: Option<&SpriteCanvas<'_>>,
    picked: &mut SpritePick,
) {
    const FOOTER_HEIGHT: f32 = 32.0;
    let image_size = Vec2::new(data.width as f32, data.height as f32);

    // Allocate the whole remaining area as a fixed canvas and handle pan/zoom
    // manually. Using a ScrollArea here causes the scroll wheel to both zoom
    // (our code) and pan the viewport (egui), which fight and "teleport".
    let available = ui.available_size();
    let canvas_size = Vec2::new(available.x, (available.y - FOOTER_HEIGHT).max(1.0));
    let (canvas_rect, canvas_resp) = ui.allocate_exact_size(canvas_size, Sense::click_and_drag());

    // Fit zoom = the scale at which the whole texture fits the canvas (never
    // upscaling past 1:1). It is the initial zoom, but manual zooming may go
    // down to 25% even when a small bitmap already fits at 1:1.
    let fit_zoom = if canvas_rect.width() > 1.0
        && canvas_rect.height() > 1.0
        && image_size.x > 0.0
        && image_size.y > 0.0
    {
        let fit_w = canvas_rect.width() / image_size.x;
        let fit_h = canvas_rect.height() / image_size.y;
        fit_w.min(fit_h).clamp(0.001, 1.0)
    } else {
        0.001
    };

    // On first load, set zoom to fit and center.
    if !preview.zoom_initialized && fit_zoom > 0.001 {
        preview.zoom = fit_zoom;
        preview.pan = Vec2::ZERO;
        preview.zoom_initialized = true;
    }

    // Scroll-to-zoom, anchored at the cursor (the image pixel under the
    // pointer stays fixed). All math is self-contained in this frame, so
    // there's no one-frame feedback lag.
    if let Some(scroll) = viewport_wheel_zoom(ui, &canvas_resp) {
        let old_zoom = preview.zoom;
        let factor = (scroll / 240.0).exp();
        let min_zoom = fit_zoom.min(0.25);
        let new_zoom = (old_zoom * factor).clamp(min_zoom, 32.0);
        if (new_zoom - old_zoom).abs() > f32::EPSILON {
            if let Some(ptr) = ui.input(|i| i.pointer.hover_pos()) {
                // Image top-left in screen space at the current zoom.
                let center = canvas_rect.center();
                let img_tl = center + preview.pan - image_size * old_zoom * 0.5;
                // Pixel coordinate under the cursor.
                let img_px = (ptr - img_tl) / old_zoom;
                // Solve for the pan that keeps img_px under the cursor.
                let new_img_tl = ptr - img_px * new_zoom;
                preview.pan = new_img_tl - center + image_size * new_zoom * 0.5;
            }
            preview.zoom = new_zoom;
        }
    }

    // Drag to pan.
    if canvas_resp.dragged() {
        preview.pan += canvas_resp.drag_delta();
    }

    // Asked from the Camera menu: zoom to the selection.
    if std::mem::take(&mut preview.frame_selection)
        && let Some(canvas) = sprites
        && let Some(selection) = preview.sprite_selection
        && let Some(rect) = selection_rect(canvas.definition, selection, canvas.image)
    {
        let (zoom, pan) = frame_rect(image_size, canvas_rect.size(), rect);
        preview.zoom = zoom;
        preview.pan = pan;
        preview.zoom_initialized = true;
    }

    // A playing sequence held still: its registration point stays at the
    // canvas centre, as the game draws a sprite about it.
    let pinned = preview.sprite_playback.is_some()
        && preview.sprite_view.pin_registration
        && sprites.is_some_and(|canvas| {
            selected_sprite(canvas.definition, preview.sprite_selection).is_some_and(|sprite| {
                preview.pan = pan_to(image_size, preview.zoom, sprite.registration_uv());
                true
            })
        });

    // Clamp the pan so the image always covers the canvas — you can't drag
    // into empty background past the image edge. When the image is smaller
    // than the canvas on an axis (e.g. at fit zoom), it stays centered there.
    // A pinned sequence may sit by the image's edge, so it is left be.
    let draw_size = image_size * preview.zoom;
    if !pinned {
        let half_extra_x = ((draw_size.x - canvas_rect.width()) * 0.5).max(0.0);
        let half_extra_y = ((draw_size.y - canvas_rect.height()) * 0.5).max(0.0);
        preview.pan.x = preview.pan.x.clamp(-half_extra_x, half_extra_x);
        preview.pan.y = preview.pan.y.clamp(-half_extra_y, half_extra_y);
    }

    let img_tl = canvas_rect.center() + preview.pan - draw_size * 0.5;
    let img_rect = egui::Rect::from_min_size(img_tl, draw_size);
    paint_page_image(ui, img_rect, &data.image, preview.view_settings(), preview.channels(), canvas_rect);
    let painter = ui.painter();

    // The sequences over the image, and the sprite under the pointer, which a
    // click selects.
    let hovered = sprites.and_then(|canvas| {
        let clipped = painter.with_clip_rect(canvas_rect);
        if preview.sprite_view.show_image_registration {
            paint_image_registration(&clipped, img_rect, canvas.definition, canvas.image, preview.bg);
        }
        paint_sprite_overlay(&clipped, img_rect, canvas, preview, canvas_resp.hover_pos())
    });
    if canvas_resp.clicked()
        && let Some((sequence, sprite)) = hovered
    {
        preview.scroll_to_selection = true;
        *picked = SpritePick::Select(SpriteSelection {
            block: SequenceBlock::Processed,
            sequence,
            frame: Some(sprite),
        });
    }

    // Under-cursor pixel coordinate + RGBA readout (the image's own pixels,
    // independent of the channel-view toggles).
    if let Some(ptr) = canvas_resp.hover_pos() {
        let img_px = (ptr - img_tl) / preview.zoom;
        let texel = |at: f32| u32::try_from(at.floor() as i64);
        if let (Ok(px), Ok(py)) = (texel(img_px.x), texel(img_px.y))
            && let Some([r, g, b, a]) = data.pixel(px, py)
        {
            let mut text = format!("({px}, {py})  R{r} G{g} B{b} A{a}");
            if let Some((sequence, sprite)) = hovered {
                let _ = write!(text, "  ·  sequence {sequence}, sprite {sprite}");
            }
            let font = egui::FontId::monospace(12.0);
            let galley = painter.layout_no_wrap(text.clone(), font.clone(), text_dark());
            let pad = 5.0;
            let swatch = 12.0;
            let box_w = pad + swatch + 6.0 + galley.size().x + pad;
            let box_h = galley.size().y.max(swatch) + pad * 2.0;
            let box_min =
                egui::pos2(canvas_rect.left() + 6.0, canvas_rect.bottom() - box_h - 6.0);
            let box_rect = egui::Rect::from_min_size(box_min, egui::vec2(box_w, box_h));
            painter.rect_filled(box_rect, 3.0, Color32::from_black_alpha(190)); // fixed: a label box over the image
            let swatch_rect = egui::Rect::from_min_size(
                box_min + egui::vec2(pad, (box_h - swatch) * 0.5),
                egui::vec2(swatch, swatch),
            );
            painter.rect_filled(swatch_rect, 2.0, Color32::from_rgb(r, g, b));
            painter.rect_stroke(
                swatch_rect,
                2.0,
                Stroke::new(1.0_f32, grid_line()),
                egui::StrokeKind::Middle,
            );
            painter.text(
                swatch_rect.right_center() + egui::vec2(6.0, 0.0),
                egui::Align2::LEFT_CENTER,
                text,
                font,
                text_dark(),
            );
        }
    }

    let summary = sprites.zip(preview.sprite_selection).and_then(|(canvas, selection)| {
        let image = canvas.definition.images.get(canvas.image)?;
        selection_summary(
            canvas.definition,
            selection,
            u32::from(image.width),
            u32::from(image.height),
        )
    });
    draw_bitmap_stats_footer(ui, data, summary.as_deref());
}

fn draw_bitmap_stats_footer(ui: &mut Ui, data: &BitmapPageLevel, selection: Option<&str>) {
    const FOOTER_HEIGHT: f32 = 32.0;
    let (footer_rect, _) = ui.allocate_exact_size(
        Vec2::new(ui.available_width().max(1.0), FOOTER_HEIGHT),
        Sense::hover(),
    );
    ui.painter()
        .rect_filled(footer_rect, 0.0, foundation_section_bar());
    ui.painter().hline(
        footer_rect.x_range(),
        footer_rect.top(),
        Stroke::new(1.0_f32, foundation_group_edge()),
    );
    ui.painter().text(
        footer_rect.left_center() + Vec2::new(8.0, 0.0),
        Align2::LEFT_CENTER,
        match selection {
            Some(selection) => format!(
                "{} × {}  ·  {}  ·  {}    {selection}",
                data.width, data.height, data.format_name, data.type_name
            ),
            None => format!(
                "{} × {}  ·  {}  ·  {}",
                data.width, data.height, data.format_name, data.type_name
            ),
        },
        FontId::proportional(10.0),
        foundation_block_text(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::tag_files::test_kits;
    use blam_tags::TagFile;
    use eframe::egui;
    use std::path::PathBuf;

    // Halo 3's `bitmap_formats` options.
    const X8R8G8B8: i16 = 10;
    const A8R8G8B8: i16 = 11;
    const DXT1: i16 = 14;

    /// Everything a page can hand over as stored.
    const ANY_GPU: Option<StoredSupport> = Some(StoredSupport { blocks: true, side: 16384 });

    /// A Halo 3 bitmap tag with one 2D image, without smaller mips, for each
    /// (format option, width, height, pixels).
    fn bitmap_tag(images: &[(i16, i16, i16, &[u8])]) -> TagFile {
        let mut tag = TagFile::new(crate::app::loose_fixture::definition("halo3_mcc", "bitmap")).unwrap();
        let mut root = tag.root_mut();
        let mut pixels = Vec::new();
        let mut field = root.field_mut("bitmaps").unwrap();
        let mut block = field.as_block_mut().unwrap();
        for &(format, width, height, bytes) in images {
            let index = block.add_element();
            let mut image = block.element_mut(index).unwrap();
            let mut set = |name: &str, value| image.field_mut(name).unwrap().set(value).unwrap();
            set("type", TagFieldData::ShortEnum { value: 0, name: None });
            set("format", TagFieldData::ShortEnum { value: format, name: None });
            set("width", TagFieldData::ShortInteger(width));
            set("height", TagFieldData::ShortInteger(height));
            set("depth", TagFieldData::CharInteger(1));
            set("pixels offset", TagFieldData::LongInteger(pixels.len() as i32));
            pixels.extend_from_slice(bytes);
        }
        root.field_mut("processed pixel data").unwrap().set(TagFieldData::Data(pixels)).unwrap();
        tag
    }

    /// The browser entry of the bitmap tag `name`, wherever it is.
    fn entry(name: &str) -> TagEntry {
        TagEntry {
            key: format!("tag:{name}"),
            display_path: name.to_owned(),
            group_tag: u32::from_be_bytes(*b"bitm"),
            group_name: Some("bitmap".into()),
            location: TagEntryLocation::Monolithic { name: name.to_owned(), group_tag: u32::from_be_bytes(*b"bitm") },
        }
    }

    const NAME: &str = "ui\\test";

    fn kit_of(tag: &TagFile) -> TagKit {
        test_kits::documents(GameId::Halo3, vec![(b"bitm", NAME, tag.clone())])
    }

    /// What a worker reads of `entry` for a page with nothing on show.
    fn read(kit: &TagKit, entry: &TagEntry, wanted: (usize, usize), support: Option<StoredSupport>) -> BitmapPageAnswer {
        read_bitmap_page(&BitmapPageRequest {
            kit: kit.clone(),
            key: tag_key(kit, entry),
            wanted,
            support,
            shown: None,
        })
    }

    fn level(answer: BitmapPageAnswer) -> BitmapPageLevel {
        match answer.level {
            Some(Ok((level, _))) => level,
            Some(Err(error)) => panic!("{error}"),
            None => panic!("the tag changed under the job"),
        }
    }

    /// One frame of the page over `kit` at the document's `revision`.
    fn page_frame(ctx: &egui::Context, kit: &TagKit, revision: u64, preview: &mut BitmapPreviewState) {
        let _ = crate::app::run_ui_test(ctx, egui::RawInput::default(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                draw_bitmap_preview(ui, ctx, Some(kit), &entry(NAME), preview, (1, revision));
            });
        });
    }

    /// Frames of the page until it asks for nothing more.
    fn settle(ctx: &egui::Context, kit: &TagKit, revision: u64, preview: &mut BitmapPreviewState) {
        page_frame(ctx, kit, revision, preview);
        while preview.wait_for_page() {
            page_frame(ctx, kit, revision, preview);
        }
    }

    fn shown(preview: &BitmapPreviewState) -> &BitmapPageLevel {
        match &preview.decoded {
            Some(Ok(level)) => level,
            Some(Err(error)) => panic!("{error}"),
            None => panic!("nothing on show"),
        }
    }

    /// The page keeps the very picture, and with it its texture, through an edit
    /// beside the pixels and through undoing it. New pixels replace it, and it
    /// stays on screen until they are read.
    #[test]
    fn only_new_pixels_take_the_picture_off_the_page() {
        let mut tag = bitmap_tag(&[(A8R8G8B8, 2, 2, &[7; 16])]);
        let ctx = egui::Context::default();
        let mut preview = BitmapPreviewState::default();
        let stored = kit_of(&tag);
        page_frame(&ctx, &stored, 0, &mut preview);
        assert!(preview.decoded.is_none() && preview.page.job.is_some(), "decoding, not blocking");
        settle(&ctx, &stored, 0, &mut preview);
        let first = shown(&preview).image.number();
        assert_eq!(shown(&preview).rgba(), [7; 16]);
        assert_eq!((shown(&preview).format_name.as_str(), shown(&preview).type_name.as_str()), ("a8r8g8b8", "2D texture"));

        tag.root_mut().field_mut("bump map height").unwrap().set(TagFieldData::Real(3.0)).unwrap();
        settle(&ctx, &kit_of(&tag), 1, &mut preview);
        assert_eq!(preview.page.header.as_ref().map(|header| header.bump_height), Some(3.0), "the edit was read");
        assert_eq!(shown(&preview).image.number(), first, "an edit beside the pixels decoded them again");
        page_frame(&ctx, &stored, 0, &mut preview);
        assert_eq!(shown(&preview).image.number(), first, "undo blanked the page");
        settle(&ctx, &stored, 0, &mut preview);
        assert_eq!(shown(&preview).image.number(), first, "undo decoded the same pixels again");

        let painted = kit_of(&bitmap_tag(&[(A8R8G8B8, 2, 2, &[9; 16])]));
        page_frame(&ctx, &painted, 2, &mut preview);
        assert_eq!(shown(&preview).image.number(), first, "the picture goes when the next one is read");
        settle(&ctx, &painted, 2, &mut preview);
        assert_ne!(shown(&preview).image.number(), first);
        assert_eq!(shown(&preview).rgba(), [9; 16]);

        settle(&ctx, &kit_of(&bitmap_tag(&[])), 3, &mut preview);
        assert!(matches!(&preview.decoded, Some(Err(error)) if error == "bitmap tag has no images"));
    }

    #[test]
    fn an_answer_from_an_undone_revision_does_not_replace_the_displayed_image() {
        let old = kit_of(&bitmap_tag(&[(A8R8G8B8, 1, 1, &[7; 4])]));
        let edited = kit_of(&bitmap_tag(&[(A8R8G8B8, 1, 1, &[9; 4])]));
        let ctx = egui::Context::default();
        let mut preview = BitmapPreviewState::default();
        settle(&ctx, &old, 0, &mut preview);
        let image = shown(&preview).image.number();
        page_frame(&ctx, &edited, 1, &mut preview);
        assert!(preview.wait_for_page());

        page_frame(&ctx, &old, 2, &mut preview);
        assert_eq!(shown(&preview).image.number(), image);
        settle(&ctx, &old, 2, &mut preview);
        assert_eq!(shown(&preview).image.number(), image);
        assert_eq!(shown(&preview).pixel(0, 0), Some([7; 4]));
    }

    /// Where the GPU samples a format as the engine decodes it, the page keeps
    /// the stored bytes; its pixel readout is still the engine's decode. Sides
    /// that end inside a block are read out like any other.
    #[test]
    fn a_stored_image_reads_out_as_the_engine_decodes_it() {
        let bytes: Vec<u8> = (0..32u8).map(|index| index.wrapping_mul(37)).collect();
        let tag = bitmap_tag(&[(DXT1, 6, 5, &bytes), (A8R8G8B8, 4, 2, &bytes), (X8R8G8B8, 4, 2, &bytes)]);
        let kit = kit_of(&tag);
        for (image, format) in [
            (0, Some(wgpu::TextureFormat::Bc1RgbaUnorm)),
            (1, Some(wgpu::TextureFormat::Bgra8Unorm)),
            // Its fourth byte is no alpha.
            (2, None),
        ] {
            let stored = level(read(&kit, &entry(NAME), (image, 0), ANY_GPU));
            let decoded = level(read(&kit, &entry(NAME), (image, 0), None));
            let kept = match stored.image.image() {
                PageImage::Stored { format, .. } => Some(*format),
                PageImage::Rgba { .. } => None,
            };
            assert_eq!(kept, format, "image {image}");
            assert!(matches!(decoded.image.image(), PageImage::Rgba { .. }), "nothing goes up as stored without a GPU");
            assert_eq!(stored.rgba(), decoded.rgba(), "image {image}");
            let texels = decoded.rgba();
            for (index, texel) in texels.as_chunks::<4>().0.iter().enumerate() {
                let (x, y) = (index as u32 % decoded.width, index as u32 / decoded.width);
                assert_eq!(stored.pixel(x, y), Some(*texel), "image {image} at {x}, {y}");
                assert_eq!(decoded.pixel(x, y), Some(*texel), "image {image} at {x}, {y}");
            }
            assert_eq!(stored.pixel(stored.width, 0), None);
            assert_eq!(stored.pixel(0, stored.height), None);
        }
    }

    /// A page asks for whatever is selected; the answer says what was read, so
    /// a selection past the end does not ask for ever.
    #[test]
    fn a_selection_past_the_end_reads_the_last_image() {
        let kit = kit_of(&bitmap_tag(&[(A8R8G8B8, 1, 1, &[1; 4]), (A8R8G8B8, 1, 1, &[2; 4])]));
        let answer = read(&kit, &entry(NAME), (5, 3), None);
        assert_eq!((answer.read, answer.counts), ((1, 0), (2, 1)));
        assert_eq!(level(answer).rgba(), [2; 4]);
    }

    /// An image that cannot be read says why, and leaves the count of the
    /// others for the steppers.
    #[test]
    fn an_image_without_its_pixels_fails_alone() {
        let kit = kit_of(&bitmap_tag(&[(A8R8G8B8, 1, 1, &[1; 4]), (A8R8G8B8, 4, 4, &[2; 4])]));
        let answer = read(&kit, &entry(NAME), (1, 0), ANY_GPU);
        assert_eq!((answer.read, answer.counts), ((1, 0), (2, 1)));
        assert!(matches!(answer.level, Some(Err(_))));
        assert_eq!(level(read(&kit, &entry(NAME), (0, 0), ANY_GPU)).rgba(), [1; 4]);
    }

    #[test]
    fn an_image_past_the_end_is_asked_for_as_the_last_one() {
        assert_eq!(clamp_image_index(3, 1), 0);
        assert_eq!(clamp_image_index(1, 3), 1);
        assert_eq!(clamp_image_index(5, 0), 0);
    }

    /// From an image that failed to decode, the steppers still move to the
    /// others, and a new image starts at its largest mip.
    #[test]
    fn a_failed_image_can_be_stepped_away_from() {
        let mut preview = BitmapPreviewState { image_index: 2, mip_index: 3, ..Default::default() };
        step_bitmap_selection(&mut preview, -1, 0, 3, 5);
        assert_eq!((preview.image_index, preview.mip_index), (1, 0));
        step_bitmap_selection(&mut preview, 1, 0, 3, 5);
        step_bitmap_selection(&mut preview, 1, 0, 3, 5);
        assert_eq!(preview.image_index, 2, "stops at the last image");
        step_bitmap_selection(&mut preview, 0, 1, 3, 5);
        assert_eq!(preview.mip_index, 1);
    }

    #[test]
    fn bitmap_header_extract_dispatches_the_engines_available_options() {
        use crate::app::browser::BrowserAction;
        for (game, option) in [
            (Some(GameId::HaloCe), Some("Bitmap Images…")),
            (Some(GameId::HaloCe), Some("Source Image…")),
            (Some(GameId::Halo2), Some("Bitmap Images…")),
            (Some(GameId::Halo2), Some("Source Image…")),
            (Some(GameId::Halo3), None),
            (Some(GameId::HaloReach), None),
            (None, None),
        ] {
            let ctx = egui::Context::default();
            Baboon::configure_context(&ctx);
            let entry = TagEntry {
                key: "bitmap_header_test".to_owned(), display_path: "ui/test.bitmap".to_owned(),
                group_tag: u32::from_be_bytes(*b"bitm"), group_name: Some("bitmap".into()),
                location: TagEntryLocation::LooseFile(PathBuf::from("ui/test.bitmap")),
            };
            let mut actions = Vec::new();
            let mut frame = |events| crate::app::run_ui_test(&ctx,
                egui::RawInput { events, ..Default::default() }, |ui| {
                    if let Some(action) = draw_bitmap_extract_button(ui, &entry, game) {
                        actions.push(action);
                    }
                });
            let center = |output: &egui::FullOutput, label: &str| output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text().trim() == label =>
                    Some(text.pos + text.galley.rect.center().to_vec2()),
                _ => None,
            }).expect(label);
            let output = frame(vec![]);
            let trigger = center(&output, "Extract");
            let click = |pos, pressed| vec![egui::Event::PointerMoved(pos), egui::Event::PointerButton {
                pos, pressed, button: egui::PointerButton::Primary, modifiers: Default::default(),
            }];
            frame(click(trigger, true));
            frame(click(trigger, false));
            if let Some(option) = option {
                let output = frame(vec![]);
                let pos = center(&output, option);
                frame(click(pos, true));
                frame(click(pos, false));
            }
            assert_eq!(actions.len(), 1, "{game:?}, {option:?}");
            match &actions[0] {
                BrowserAction::ExtractBitmap(key) => {
                    assert_ne!(option, Some("Source Image…"));
                    assert_eq!(key, &entry.key);
                }
                BrowserAction::ExtractBitmapSource(key) => {
                    assert_eq!(option, Some("Source Image…"));
                    assert_eq!(key, &entry.key);
                }
                _ => panic!("unexpected bitmap header action"),
            }
        }
    }

    #[test]
    fn soloing_a_channel_enables_it_and_disables_the_rest() {
        let mut preview = BitmapPreviewState::default();
        apply_bitmap_channel_action(
            &mut preview,
            BitmapChannel::Blue,
            BitmapChannelAction::Solo,
        );

        assert!(!preview.show_red);
        assert!(!preview.show_green);
        assert!(preview.show_blue);
        assert!(!preview.show_alpha);
    }

    #[test]
    fn excluding_a_channel_disables_it_and_enables_the_rest() {
        let mut preview = BitmapPreviewState {
            show_red: false,
            show_green: false,
            show_blue: false,
            show_alpha: false,
            ..Default::default()
        };
        apply_bitmap_channel_action(
            &mut preview,
            BitmapChannel::Green,
            BitmapChannelAction::Exclude,
        );

        assert!(preview.show_red);
        assert!(!preview.show_green);
        assert!(preview.show_blue);
        assert!(preview.show_alpha);
    }

    #[test]
    fn active_channel_fills_are_explicitly_forty_percent() {
        assert_eq!(
            bitmap_channel_colors(ButtonIcon::ChannelRed)
                .0
                .to_array(),
            [102, 0, 0, 102]
        );
        assert_eq!(
            bitmap_channel_colors(ButtonIcon::ChannelGreen)
                .0
                .to_array(),
            [0, 102, 0, 102]
        );
        assert_eq!(
            bitmap_channel_colors(ButtonIcon::ChannelBlue)
                .0
                .to_array(),
            [0, 0, 102, 102]
        );
    }

    // The bitmap preview shows a bump map as a normal map, not as noise.
    //
    // `tool.exe` bakes bump/zbump sources into tangent-space normals stored as
    // `dxn` (BC5) with signed channels on PC. Reading them unsigned rotates
    // every texel by half the range, and until the engine reconstructed Z the
    // blue channel was a flat 128 — so the panel drew colour noise on a dead
    // plane and *Extract Bitmap* wrote the same thing to TIFF.
    //
    // The decode itself is the engine's, and `blam-tags` covers it directly.
    // What this asserts is the page's half: that it reads the level through the
    // tag's header (which is what distinguishes the two `dxn` encodings) and
    // hands the decoder the bytes it expects.
    //
    // Skips silently when no H3 editing kit is present.

    /// A tag whose whole point is that it is a bump map, in a folder every
    /// H3EK install ships.
    const BUMP_TAG: &str = "levels\\dlc\\bunkerworld\\bitmaps\\nature\\grassdirt_bump";

    #[test]
    fn h3_bump_bitmap_previews_as_a_normal_map() {
        let Some(kit) = test_kits::kit(GameId::Halo3) else { return };
        let entry = entry(BUMP_TAG);
        if !kit.tags().exists(&tag_key(&kit, &entry)) {
            eprintln!("skipping: {BUMP_TAG} not in this kit");
            return;
        }
        let preview = level(read(&kit, &entry, (0, 0), ANY_GPU));
        let rgba = preview.rgba();

        // The panel's format label keeps showing what the tag says, even
        // though the decoder was handed the signed reading of it.
        assert_eq!(preview.format_name, "dxn");

        // Stored X/Y must fit inside the unit circle — the precondition for
        // the third component to mean anything. A wrongly-signed decode puts
        // most texels well outside it.
        let mut inside = 0usize;
        for px in rgba.as_chunks::<4>().0.iter() {
            let x = px[0] as f32 / 127.5 - 1.0;
            let y = px[1] as f32 / 127.5 - 1.0;
            // Slack absorbs the byte round-trip on an exactly-flat texel.
            if x * x + y * y <= 1.02 {
                inside += 1;
            }
        }
        let texels = rgba.len() / 4;
        let ratio = inside as f32 / texels as f32;
        assert!(
            ratio > 0.95,
            "only {:.1}% of texels form a valid normal — the preview is decoding \
         `dxn` with the wrong signedness",
            ratio * 100.0,
        );

        // Z is derived per texel, so a constant blue plane means it was never
        // derived — the symptom that made extracted normal maps unusable.
        let blues: Vec<u8> = rgba.as_chunks::<4>().0.iter().map(|px| px[2]).collect();
        assert!(
            blues.iter().any(|&b| b != blues[0]),
            "blue channel is a constant {} — Z was not reconstructed",
            blues[0],
        );
    }

    /// The channel buttons, by the mask the canvas is drawn with.
    #[test]
    fn a_page_starts_opaque_and_shows_the_channels_picked() {
        let mut preview = BitmapPreviewState::default();
        assert!(preview.show_checkerboard);
        assert!(preview.show_border);
        let rgb = preview.channels();
        assert!(rgb.red && rgb.green && rgb.blue && !rgb.alpha, "{rgb:?}");
        apply_bitmap_channel_action(&mut preview, BitmapChannel::Alpha, BitmapChannelAction::Toggle);
        assert!(preview.channels().alpha);
        apply_bitmap_channel_action(&mut preview, BitmapChannel::Green, BitmapChannelAction::Exclude);
        let mask = preview.channels();
        assert!(mask.red && !mask.green && mask.blue && mask.alpha, "{mask:?}");
    }

    /// A data folder holding `files` (relative, `/`-separated).
    fn data_folder(files: &[&str]) -> std::path::PathBuf {
        let data = crate::core::test_kits::unique_temp_dir("bitmap_reimport");
        for file in files {
            let path = data.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, b"").unwrap();
        }
        data
    }

    /// Each game imports one bitmap with its own verb. `tool bitmaps` on
    /// one image's path, as reimport used to run, imports nothing: it looks
    /// for a folder of that name.
    #[test]
    fn each_game_reimports_one_bitmap_with_its_own_verb() {
        let data = data_folder(&["objects/rock/bitmaps/rock.tif", "objects/glass/bitmaps/glass.png"]);
        let plan = |game, path: &str| bitmap_reimport_plan(game, &data, path).unwrap();
        let rock = "objects\\rock\\bitmaps\\rock";
        assert_eq!(plan(GameId::HaloCe, rock).command, "tool bitmap \"objects\\rock\\bitmaps\\rock\"");
        assert_eq!(plan(GameId::Halo2, rock).command, "tool bitmaps \"objects\\rock\\bitmaps\"");
        assert_eq!(plan(GameId::Halo3, rock).command, "tool bitmap_single \"objects\\rock\\bitmaps\\rock.tif\"");
        assert_eq!(plan(GameId::HaloReach, "objects\\glass\\bitmaps\\glass").command, "tool bitmap_single \"objects\\glass\\bitmaps\\glass.png\"");
        for game in [GameId::HaloCe, GameId::Halo2, GameId::Halo3, GameId::HaloReach] {
            assert_eq!(plan(game, rock).recover_to, None, "{game:?}: the source is there");
            assert_ne!(plan(game, rock).command, "tool bitmaps \"objects\\rock\\bitmaps\\rock\"");
        }
        std::fs::remove_dir_all(&data).ok();
    }

    /// A Halo CE or Halo 2 source image missing from the data folder is
    /// recovered from the tag into it first; a later game's tag keeps none.
    #[test]
    fn a_missing_source_is_recovered_only_where_the_tag_keeps_one() {
        let data = data_folder(&[]);
        let rock = "objects\\rock\\bitmaps\\rock";
        for game in [GameId::HaloCe, GameId::Halo2] {
            let plan = bitmap_reimport_plan(game, &data, rock).unwrap();
            assert_eq!(plan.recover_to, Some(data.join("objects").join("rock").join("bitmaps").join("rock.tif")), "{game:?}");
        }
        let error = bitmap_reimport_plan(GameId::Halo3, &data, rock).unwrap_err();
        assert!(error.contains("don't keep one"), "{error}");
        std::fs::remove_dir_all(&data).ok();
    }


    /// One frame of the image-index control over `count` images at `selected`,
    /// with the pointer at `pointer` and, when `wheel` is set, one notch down
    /// the list. Returns the index the control gives back, whether the notch
    /// was left in the input for the panel, and where it painted `0/ {count-1}`.
    fn index_control_frame(
        ctx: &egui::Context,
        pointer: Option<egui::Pos2>,
        wheel: bool,
        selected: usize,
        count: usize,
    ) -> (usize, bool, Option<egui::Rect>) {
        let mut events = Vec::new();
        if let Some(pointer) = pointer {
            events.push(egui::Event::PointerMoved(pointer));
        }
        if wheel {
            events.push(egui::Event::MouseWheel {
                source: egui::MouseWheelSource::Unknown,
                phase: egui::TouchPhase::Move,
                unit: egui::MouseWheelUnit::Line,
                delta: egui::Vec2::new(0.0, -1.0),
                modifiers: Default::default(),
            });
        }
        let (mut next, mut wheel_left) = (selected, false);
        let output = crate::app::run_ui_test(
            ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::new(400.0, 200.0))),
                events,
                ..Default::default()
            },
            |ui| {
                crate::app::ui_kit::wheel::begin_wheel_gesture(ctx);
                egui::CentralPanel::default().show(ui, |ui| {
                    ui.horizontal(|ui| {
                        next = draw_bitmap_index_control(ui, "Image", "index_control_wheel", selected, count);
                    });
                    wheel_left = ui.input(|input| {
                        input.events.iter().any(|event| matches!(event, egui::Event::MouseWheel { .. }))
                    });
                });
                crate::app::ui_kit::wheel::end_wheel_gesture(ctx);
            },
        );
        let shown = format!("{selected}/ {}", count.saturating_sub(1));
        (next, wheel_left, crate::app::text_rect(&output, &shown))
    }

    /// A bitmap with one image leaves a wheel turned over its index control to
    /// the panel: the control used to claim and swallow the gesture before it
    /// knew it had nowhere to step (the audit's WP05a-S2-03). The same notch
    /// over a three-image control steps it, the disagreeing case.
    #[test]
    fn a_single_image_index_control_leaves_the_wheel_to_the_panel() {
        for (count, stepped, left) in [(1, 0, true), (3, 1, false)] {
            let ctx = egui::Context::default();
            let (_, _, shown) = index_control_frame(&ctx, None, false, 0, count);
            let pointer = shown.expect("the control paints its index").center();
            index_control_frame(&ctx, Some(pointer), false, 0, count);
            let (next, wheel_left, _) = index_control_frame(&ctx, Some(pointer), true, 0, count);
            assert_eq!(next, stepped, "{count} image(s): the notch stepped to the wrong index");
            assert_eq!(wheel_left, left, "{count} image(s): the notch went to the wrong owner");
        }
    }
}
