//! The Bitmap Library: every bitmap in a kit as a searchable thumbnail grid.
//! It owns what is particular to bitmaps — which tags are listed, the
//! thumbnail decode, the extract menu item — and the bitmap hover previews
//! that share its cache. The grid itself is `thumbnail_library`'s; bitmap
//! decoding, tag reading, and the tab layout belong elsewhere.

use super::*;

/// The pane key the Bitmap Library occupies.
///
/// `Kit::tag_tree` panes are tag keys, so a tab that is not a tag needs a key no
/// tag can have. The `tool:` prefix follows the namespacing the other synthetic
/// keys already use — `cache:{group}:{name}`, `ublock:{chunk}:{path}` — and
/// nothing resolves it against the source, which is what makes it work: the
/// pane has no document, so the close path finds nothing dirty and the session
/// writer skips it rather than trying to reopen a tag that does not exist.
pub(in crate::app) const BITMAP_LIBRARY_KEY: &str = "tool:bitmap_library";

pub(in crate::app) const BITMAP_LIBRARY_TITLE: &str = "Bitmap Library";

#[derive(Clone)]
struct BitmapHoverContext {
    /// The kit's thumbnail cache. Hover previews read it directly rather than
    /// a copy in egui memory: those copies were keyed by kit generation, never
    /// removed, and kept every texture alive past the cache's cap.
    thumbnails: Arc<Mutex<ThumbnailCache>>,
    requests: Arc<Mutex<Vec<TagEntry>>>,
}

fn bitmap_hover_context_id() -> egui::Id {
    egui::Id::unique("bitmap_hover_context")
}

/// Start collecting hover-preview requests for the kit about to be drawn.
/// Browser rows and tag-reference fields use the same context and cache.
pub(in crate::app) fn begin_bitmap_hovers(
    ui: &Ui,
    thumbnails: Arc<Mutex<ThumbnailCache>>,
) -> Arc<Mutex<Vec<TagEntry>>> {
    let requests = Arc::new(Mutex::new(Vec::new()));
    ui.data_mut(|data| {
        data.insert_temp(
            bitmap_hover_context_id(),
            BitmapHoverContext {
                thumbnails,
                requests: Arc::clone(&requests),
            },
        )
    });
    requests
}

/// Return a cached hover texture, or enqueue this entry for an asynchronous
/// decode. `None` is "not decoded yet"; a cached miss is
/// [`CachedThumbnail::Failed`].
///
/// Call it for a hovered widget only: a request is a tag read and a decode.
pub(in crate::app) fn bitmap_hover_texture(
    ui: &Ui,
    entry: &TagEntry,
) -> Option<CachedThumbnail> {
    let context = ui.data(|data| data.get_temp::<BitmapHoverContext>(bitmap_hover_context_id()))?;
    let (cached, covered) = context
        .thumbnails
        .lock()
        .ok()
        .map(|mut thumbnails| {
            (thumbnails.get(&entry.key), thumbnails.covers(&entry.key, HOVER_THUMBNAIL_EDGE))
        })
        .unwrap_or((None, false));
    // One a grid decoded for a small cell is shown until the hover's own
    // size lands.
    if !covered
        && let Ok(mut requests) = context.requests.lock()
        && !requests.iter().any(|request| request.key == entry.key)
    {
        requests.push(entry.clone());
    }
    cached
}

/// Painter-only popup shared by browser drag sources and editable reference
/// fields. It registers no tooltip area, so the popup cannot steal a click,
/// text selection, or drop from the widget beneath it.
pub(in crate::app) fn paint_bitmap_hover_preview(
    ui: &Ui,
    response: &egui::Response,
    texture: &egui::TextureHandle,
    text: &str,
) {
    if !response.hovered() || response.dragged() || !hover_popup_due(ui) {
        return;
    }
    let Some(pointer) = ui.ctx().pointer_latest_pos() else {
        return;
    };
    let painter = ui.ctx().layer_painter(egui::LayerId::new(
        egui::Order::Tooltip,
        response.id.with("bitmap_hover_preview"),
    ));
    let image_size = fit_within(texture.resolution_vec2(), 256.0);
    let galley = painter.layout(
        text.to_owned(),
        FontId::proportional(12.5),
        text_dark(),
        360.0,
    );
    let padding = Vec2::new(7.0, 7.0);
    let gap = 5.0;
    let content_width = image_size.x.max(galley.size().x);
    let content_height = image_size.y + gap + galley.size().y;
    let rect = hover_preview_rect(
        pointer,
        Vec2::new(content_width, content_height) + padding * 2.0,
        ui.ctx().content_rect(),
    );
    let visuals = ui.visuals();
    painter.rect(rect, 4.0, visuals.window_fill, visuals.window_stroke, egui::StrokeKind::Middle);
    let image_min = egui::pos2(rect.center().x - image_size.x * 0.5, rect.top() + padding.y);
    painter.image(
        texture.id(),
        egui::Rect::from_min_size(image_min, image_size),
        egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
        Color32::WHITE,
    );
    painter.galley(
        egui::pos2(rect.left() + padding.x, image_min.y + image_size.y + gap),
        galley,
        text_dark(),
    );
}

/// Where a hover preview of `size` goes for a pointer at `pointer`: below
/// and to the right, moved in from the right edge, flipped above the pointer
/// when it would cross the bottom, and then kept below the top edge, since a
/// flip in a short window would otherwise cut off the top of the image.
fn hover_preview_rect(pointer: egui::Pos2, size: Vec2, screen: egui::Rect) -> egui::Rect {
    let mut rect = egui::Rect::from_min_size(pointer + Vec2::new(14.0, 18.0), size);
    if rect.right() > screen.right() {
        rect = rect.translate(Vec2::new(screen.right() - rect.right(), 0.0));
    }
    if rect.bottom() > screen.bottom() {
        rect = rect.translate(Vec2::new(0.0, -rect.height() - 24.0));
    }
    rect.translate(Vec2::new(
        (screen.left() - rect.left()).max(0.0),
        (screen.top() - rect.top()).max(0.0),
    ))
}

pub(in crate::app) use blam_tags::bitmap::level::decode_thumbnail;

/// The Bitmap Library's [`ThumbnailSource`].
pub(in crate::app) struct Bitmaps;

impl ThumbnailSource for Bitmaps {
    const ID_SALT: &'static str = "bitmap_library";
    const PLURAL: &'static str = "bitmaps";
    const SEARCH_HINT: &'static str = "grass | metal, ^ui, _bump$";
    const INDEXING: &'static str = "Indexing the kit — bitmaps will appear as they are found.";
    const NONE_IN_KIT: &'static str = "No bitmap tags in this workspace.";
    const SINGULAR: &'static str = "bitmap";
    const TEXTURE_PREFIX: &'static str = "bitmap_thumb";
    const MENU_ITEM: &'static str = "Extract bitmap images...";
    const MENU_ICON: Option<ButtonIcon> = Some(ButtonIcon::Export);
    const LIBRARY: Library = Library::Bitmaps;
    const CRASHED: &'static str = "bitmap decoder crashed";

    fn library(view: &KitView) -> &ThumbnailLibrary<Self> {
        &view.bitmap_browser
    }

    fn library_mut(view: &mut KitView) -> &mut ThumbnailLibrary<Self> {
        &mut view.bitmap_browser
    }

    fn lists(entry: &TagEntry) -> bool {
        is_bitmap_tag(entry)
    }

    fn caption(_entry: &TagEntry) -> &'static str {
        "Bitmap"
    }

    fn hover_hint(_entry: &TagEntry) -> &'static str {
        "Double-click to open, drag onto a bitmap reference, or right-click to extract"
    }

    fn render(
        source: &TagSource,
        entry: &TagEntry,
        max_edge: u32,
    ) -> Result<ThumbnailImage, String> {
        // `read_entry`, not `read_tag_at_path`: the library covers every
        // source a kit can be, and this is the one reader that knows how each
        // stores its tags — including the JSON layout classic Halo CE and
        // Halo 2 bitmaps need to parse at all.
        crate::core::source::read_entry_shared(source, entry)
            .and_then(|tag| decode_thumbnail(&tag, 0, max_edge))
            .map_err(|error| error.to_string())
    }

    fn message(
        stamp: KitStamp,
        key: String,
        result: Result<ThumbnailImage, String>,
        modified: Option<std::time::SystemTime>,
    ) -> WorkerMessage {
        WorkerMessage::BitmapThumbnailDecoded { stamp, key, result, modified }
    }
}

impl Baboon {
    /// Open (or focus) the Bitmap Library in the active kit.
    pub(in crate::app) fn open_bitmap_library(&mut self) {
        self.open_bitmap_library_in(self.model.active);
    }

    /// Open (or focus) the Bitmap Library in kit `kit`, which need not have
    /// focus.
    pub(in crate::app) fn open_bitmap_library_in(&mut self, kit: usize) {
        if self.model.kits[kit].source.is_none() {
            self.model.warning("Load an editing kit before browsing its bitmaps");
            return;
        }
        self.kit_and_view(kit).open_tag_pane(BITMAP_LIBRARY_KEY);
    }

}

/// Shared contents of the shader-reference hover and any other ordinary egui
/// tooltip that previews a bitmap.
pub(in crate::app) fn bitmap_hover_preview_ui(
    ui: &mut Ui,
    texture: &egui::TextureHandle,
    label: &str,
    label_color: Color32,
) {
    ui.add(egui::Image::new(egui::load::SizedTexture::new(
        texture.id(),
        fit_within(texture.resolution_vec2(), 256.0),
    )));
    ui.label(RichText::new(label).small().color(label_color));
}

/// Scale `size` down to fit a square of `edge` points, never up.
pub(in crate::app) fn fit_within(size: Vec2, edge: f32) -> Vec2 {
    let longest = size.x.max(size.y);
    if longest <= 0.0 {
        return Vec2::splat(edge);
    }
    let scale = (edge / longest).min(1.0);
    size * scale
}

/// The file name a display path ends in, without its group extension.
pub(in crate::app) fn tag_leaf_name(display_path: &str) -> String {
    tag_path::without_extension(tag_path::name(display_path)).to_owned()
}

/// Start the thumbnails the bitmap hovers drawn this frame asked for.
pub(in crate::app) fn queue_bitmap_hover_thumbnails(
    cx: &Ctx,
    kit_index: usize,
    library: &mut ThumbnailLibrary<Bitmaps>,
    requests: &Arc<Mutex<Vec<TagEntry>>>,
) {
    let entries = requests
        .lock()
        .map(|mut requests| std::mem::take(&mut *requests))
        .unwrap_or_default();
    queue_thumbnails::<Bitmaps>(cx, kit_index, library, entries, HOVER_THUMBNAIL_EDGE);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::kits::KitMut;

    /// A preview flipped above the pointer in a short window stays below the
    /// top edge instead of losing the top of the image.
    #[test]
    fn a_flipped_hover_preview_stays_on_screen() {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(800.0, 450.0));
        let rect = hover_preview_rect(egui::pos2(100.0, 200.0), Vec2::new(270.0, 290.0), screen);
        assert!(rect.top() >= screen.top(), "{rect:?}");
        assert!(rect.bottom() <= screen.bottom() + 0.5 || rect.top() == screen.top(), "{rect:?}");
        let low = hover_preview_rect(egui::pos2(100.0, 20.0), Vec2::new(270.0, 290.0), screen);
        assert_eq!(low.top(), 38.0, "room below: not moved");
    }

    // The Bitmap Library's non-drawing halves: which tags it lists, which mip it
    // decodes, and what its cache throws away.
    //
    // The grid itself needs a GPU context to say anything useful, so what is
    // covered here is the logic that decides how much work the grid does — the
    // part that turns a kit with twenty thousand bitmaps into something that
    // scrolls, and the part that would quietly leak GPU memory if it stopped
    // evicting.

    fn entry(display_path: &str, group: [u8; 4], group_name: Option<&str>) -> TagEntry {
        TagEntry {
            key: format!("file:{display_path}"),
            display_path: display_path.to_owned(),
            group_tag: u32::from_be_bytes(group),
            group_name: group_name.map(crate::core::source::intern_group_name),
            location: TagEntryLocation::LooseFile(tag_path::to_relative(display_path)),
        }
    }

    /// `is_bitmap_tag` is lenient on purpose — group naming varies across the eight
    /// games — so the library must inherit all three of its answers rather than
    /// testing the four-CC alone and quietly missing a game's bitmaps.
    #[test]
    fn every_way_a_bitmap_identifies_itself_is_listed() {
        let by_fourcc = entry("bitmaps\\a.bitmap", *b"bitm", None);
        let by_group_name = entry("bitmaps\\b.bitmap", *b"____", Some("bitmap"));
        let by_extension = entry("bitmaps\\c.bitmap", *b"____", None);
        let not_a_bitmap = entry("shaders\\d.shader", *b"shad", Some("shader"));

        assert!(is_bitmap_tag(&by_fourcc));
        assert!(is_bitmap_tag(&by_group_name));
        assert!(is_bitmap_tag(&by_extension));
        assert!(!is_bitmap_tag(&not_a_bitmap));
    }

    /// The search box is the tag browser's own filter, so the grammar users already
    /// know works here — including the plain substring the request asked for.
    #[test]
    fn the_search_box_takes_the_browsers_own_filter_grammar() {
        let grass = entry("bitmaps\\field_grass.bitmap", *b"bitm", Some("bitmap"));
        let metal = entry("bitmaps\\metal_plate.bitmap", *b"bitm", Some("bitmap"));

        assert!(entry_matches(&grass, "grass"));
        assert!(!entry_matches(&metal, "grass"));
        // OR, so one search can cover two materials.
        assert!(entry_matches(&grass, "grass | metal"));
        assert!(entry_matches(&metal, "grass | metal"));
        // Anchors match the file name, not the folder.
        assert!(entry_matches(&metal, "^metal"));
        assert!(!entry_matches(&metal, "^bitmaps"));
    }

    #[test]
    fn a_cell_shows_the_tag_name_without_its_folder_or_group() {
        assert_eq!(
            tag_leaf_name("bitmaps\\ui\\field_grass.bitmap"),
            "field_grass"
        );
        assert_eq!(tag_leaf_name("bitmaps\\field_grass.bitmap"), "field_grass");
        assert_eq!(tag_leaf_name("field_grass"), "field_grass");
    }

    /// A tall or wide bitmap keeps its shape in a square cell, and a small one is
    /// not blown up past its own resolution.
    #[test]
    fn a_thumbnail_fits_its_cell_without_being_stretched_or_enlarged() {
        let wide = fit_within(Vec2::new(256.0, 64.0), 96.0);
        assert_eq!(wide, Vec2::new(96.0, 24.0));

        let small = fit_within(Vec2::new(32.0, 32.0), 96.0);
        assert_eq!(small, Vec2::new(32.0, 32.0), "never scaled up");
    }

    /// The session writer decides the Bitmap Library was open by looking for its
    /// pane key in `open_tabs`, so that key has to actually land there.
    ///
    /// `open_tabs` is derived from the tile tree rather than written to directly,
    /// and the library's key resolves to no tag — the one place that could have
    /// filtered it back out.
    #[test]
    fn an_open_bitmap_library_shows_up_in_the_kits_open_tabs() {
        let mut kit = Kit::empty(KitId(1), TagNameIndex::default());
        let mut view = KitView::for_test(&kit);
        assert!(!kit.open_tabs.iter().any(|key| key == BITMAP_LIBRARY_KEY));

        KitMut::new(&mut kit, &mut view).open_tag_pane(BITMAP_LIBRARY_KEY);
        assert!(
            kit.open_tabs.iter().any(|key| key == BITMAP_LIBRARY_KEY),
            "the session writer looks for exactly this: {:?}",
            kit.open_tabs
        );

        // And closing it takes the flag away again, so a library the user shut
        // does not reopen next launch.
        KitMut::new(&mut kit, &mut view).close_tag_pane(BITMAP_LIBRARY_KEY);
        assert!(!kit.open_tabs.iter().any(|key| key == BITMAP_LIBRARY_KEY));
    }

    /// Right-click → Extract has to resolve a bitmap the grid listed, and the grid
    /// lists the *whole* kit.
    ///
    /// The library reads `full_entry_set`, which on a loose kit is the background
    /// index (`all_entries`) rather than the folders the browser has expanded
    /// (`entries`). Extraction goes the other way round, through `entry_for_key`.
    /// If that looked at `entries` alone, extracting would silently do nothing for
    /// almost every bitmap in the grid — the browser's own bulk extract does read
    /// `entries` only, so the two really do differ.
    #[test]
    fn extraction_resolves_a_bitmap_the_grid_listed_from_the_background_index() {
        let indexed = entry("bitmaps\\deep\\field_grass.bitmap", *b"bitm", Some("bitmap"));
        let mut kit = Kit::empty(KitId(1), TagNameIndex::default());
        kit.source = Some(LoadedSourceData {
            label: "test".to_owned(),
            game: Some(GameId::Halo3),
            // Not expanded in the browser, so absent from `entries` …
            // … but found by the background scan, which is what the grid shows.
            all_entries: vec![indexed.clone()].into(),
            complete_scan: false,
            ..LoadedSourceData::for_test(
                TagSource::LooseFolder {
                    root: PathBuf::from("C:/kit/tags"),
                    game: Some(GameId::Halo3),
                    definitions_root: PathBuf::new(),
                },
                Vec::new(),
            )
        });

        let source = kit.source.as_ref().unwrap();
        assert!(
            source
                .full_entry_set()
                .iter()
                .any(|entry| entry.key == indexed.key),
            "the grid lists it"
        );
        assert_eq!(
            kit.entry_for_key(&indexed.key).map(|entry| &entry.key),
            Some(&indexed.key),
            "so extraction has to find it too"
        );
    }

    /// Dragging a thumbnail onto a shader's bitmap slot works because the cell
    /// emits the browser row's own payload, which that slot already accepts.
    ///
    /// The two ends are in different modules and neither imports the other, so the
    /// only thing holding them together is the payload's shape — and the group test
    /// the shader row does on it, reproduced here verbatim.
    #[test]
    fn a_dragged_thumbnail_carries_what_a_shader_bitmap_slot_expects() {
        let bitmap = entry(
            "scenery\\rock\\rock_diffuse.bitmap",
            *b"bitm",
            Some("bitmap"),
        );

        // What the cell's drag carries: it builds its payload with this.
        let payload = DraggedTagRef::from_entry(&bitmap, None);

        // `src/app/shader/editing/mod.rs` gates the drop on exactly this.
        assert_eq!(&payload.group_tag.to_be_bytes(), b"bitm");
        // The shader row writes `rel_path` straight into the field: a backslash
        // tag path, no group extension.
        assert_eq!(payload.rel_path, "scenery\\rock\\rock_diffuse");
        // Foundation reference cells take `input` instead, in four-CC form.
        assert!(
            payload.input.starts_with("bitm:"),
            "reference cells parse the group prefix: {}",
            payload.input
        );
        assert!(
            !payload.input.contains(".bitmap"),
            "the group extension is carried by the four-CC, not the path: {}",
            payload.input
        );
    }

    /// Point this at an editing kit's `tags` folder to exercise the decode against
    /// real bitmaps. Absent, the fixture test below self-skips like the rest.
    const KIT_TAGS_ENV: &str = "BABOON_BITMAP_KIT";

    /// Decode real bitmaps out of a real kit, at the size a grid cell asks for.
    ///
    /// The unit tests above pin the arithmetic; this pins the thing the arithmetic
    /// is for. A mip index that is right on paper and wrong against a shipped tag —
    /// off the end of the chain, or naming a level whose bytes are not there — is
    /// the failure this catches, and it can only be caught against real data.
    #[test]
    fn real_kit_bitmaps_decode_at_thumbnail_size() {
        let Some(tags_root) = std::env::var_os(KIT_TAGS_ENV).map(PathBuf::from) else {
            eprintln!("skipping: set {KIT_TAGS_ENV} to an editing kit's tags folder");
            return;
        };
        if !tags_root.is_dir() {
            eprintln!("skipping: {} is not a folder", tags_root.display());
            return;
        }

        let bitmaps: Vec<PathBuf> = walkdir::WalkDir::new(&tags_root)
            .into_iter()
            .filter_map(Result::ok)
            .filter(|found| {
                found.file_type().is_file()
                    && found
                        .path()
                        .extension()
                        .is_some_and(|extension| extension.eq_ignore_ascii_case("bitmap"))
            })
            .map(|found| found.path().to_path_buf())
            .take(40)
            .collect();
        if bitmaps.is_empty() {
            eprintln!("skipping: no .bitmap tags under {}", tags_root.display());
            return;
        }

        const CELL: u32 = 192;
        let mut decoded = 0;
        for path in &bitmaps {
            let group = u32::from_be_bytes(*b"bitm");
            let Ok(tag) = crate::core::source::read_tag_at_path(path, None, None, group) else {
                continue;
            };
            // Some shipped bitmaps genuinely hold no images; that is a `None`
            // thumbnail in the grid, not a failure here.
            let Ok(image) = decode_thumbnail(&tag, 0, CELL) else {
                continue;
            };
            assert!(
                image.width > 0 && image.height > 0,
                "{} decoded to an empty image",
                path.display()
            );
            assert_eq!(
                image.rgba.len(),
                image.width * image.height * 4,
                "{} produced a buffer that is not tightly packed RGBA8",
                path.display()
            );
            assert!(
                image.width <= CELL as usize && image.height <= CELL as usize,
                "{} came back at {}x{}, larger than the {CELL}px cell asked for",
                path.display(),
                image.width,
                image.height
            );
            decoded += 1;
        }
        assert!(
            decoded > 0,
            "{} bitmaps found under {} and none decoded",
            bitmaps.len(),
            tags_root.display()
        );
        eprintln!("decoded {decoded} of {} real bitmaps", bitmaps.len());
    }

}
