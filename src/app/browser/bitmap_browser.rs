//! The Bitmap Library: every bitmap in a kit as a searchable thumbnail grid.
//! It owns what is particular to bitmaps — which tags are listed, the
//! picture a thumbnail shows, the extract menu item — and the bitmap hover
//! previews. The grid itself is `thumbnail_library`'s, the pictures and when
//! they are made `thumbnails`'; bitmap decoding, tag reading, and the tab
//! layout belong elsewhere.

use super::*;
use blam_sim::bitmaps::bitmap_header::decode_thumbnail;
use blam_sim::tag_files::{TagKit, Tags};
use blam_tags::bitmap::header::BitmapHeader;
use blam_tags::{TagKey, TagLoadError};
use crate::core::source::store::tag_key;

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

/// Where the rows being drawn get their hover previews: the app's thumbnails
/// and the reader of the kit the rows are of.
#[derive(Clone)]
struct BitmapHoverContext {
    thumbnails: Thumbnails,
    tags: TagKit,
}

fn bitmap_hover_context_id() -> egui::Id {
    egui::Id::unique("bitmap_hover_context")
}

/// The browser rows drawn from here on are of the kit `tags` reads; `None`
/// for a browser without one. Ended by [`end_bitmap_hovers`].
pub(in crate::app) fn begin_bitmap_hovers(ui: &Ui, thumbnails: &Thumbnails, tags: Option<&TagKit>) {
    thumbnails.begin_pass(crate::app::ui_kit::frame_pass(ui.ctx()));
    ui.data_mut(|data| match tags {
        Some(tags) => {
            data.insert_temp(
                bitmap_hover_context_id(),
                BitmapHoverContext { thumbnails: thumbnails.clone(), tags: tags.clone() },
            );
        }
        None => data.remove::<BitmapHoverContext>(bitmap_hover_context_id()),
    });
}

/// The browser's rows are drawn. Its kit's reader does not stay behind in
/// egui's memory, where it would outlive the kit.
pub(super) fn end_bitmap_hovers(ui: &Ui) {
    ui.data_mut(|data| data.remove::<BitmapHoverContext>(bitmap_hover_context_id()));
}

/// The hover preview of the bitmap `entry`: `None` while it is decoded and
/// when it failed.
///
/// Call it for a hovered widget only: asking is what starts a tag read and a
/// decode.
pub(in crate::app) fn bitmap_hover_texture(
    ui: &Ui,
    entry: &TagEntry,
) -> Option<egui::TextureHandle> {
    let BitmapHoverContext { thumbnails, tags } =
        ui.data(|data| data.get_temp::<BitmapHoverContext>(bitmap_hover_context_id()))?;
    // One a grid decoded for a small cell is shown until the hover's own
    // size lands.
    thumbnails.get(&tags, &tag_key(&tags, entry), ThumbnailKind::Bitmap, HOVER_THUMBNAIL_EDGE).texture()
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

/// The first image of the bitmap `key`, at most `edge` pixels on its longer
/// side: its header, then the one stored level that covers `edge`, read by
/// range. Works for every source a kit can be and every game's layout,
/// because `tags` is the kit's own reader.
pub(super) fn bitmap_picture(tags: &Tags, key: &TagKey, edge: u32) -> Result<ThumbnailImage, TagLoadError> {
    let header = tags.runtime::<BitmapHeader>(key, &())?;
    decode_thumbnail(tags, &header, 0, edge)
}

/// The Bitmap Library's [`ThumbnailSource`].
pub(in crate::app) struct Bitmaps;

impl ThumbnailSource for Bitmaps {
    const ID_SALT: &'static str = "bitmap_library";
    const PLURAL: &'static str = "bitmaps";
    const SEARCH_HINT: &'static str = "grass | metal, ^ui, _bump$";
    const INDEXING: &'static str = "Indexing the kit — bitmaps will appear as they are found.";
    const NONE_IN_KIT: &'static str = "No bitmap tags in this workspace.";
    const SINGULAR: &'static str = "bitmap";
    const MENU_ITEM: &'static str = "Extract bitmap images...";
    const MENU_ICON: Option<ButtonIcon> = Some(ButtonIcon::Export);
    const LIBRARY: Library = Library::Bitmaps;
    const KIND: ThumbnailKind = ThumbnailKind::Bitmap;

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

    // The Bitmap Library's non-drawing halves: which tags it lists, how it is
    // searched, and how its pictures fit their cells. What decides how much
    // work the grid does is covered with `thumbnail_library` and `thumbnails`.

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

    /// Decode real bitmaps of every editing kit there is, at the size a grid
    /// cell asks for.
    ///
    /// Which level to read and where its bytes lie can only be got wrong
    /// against shipped tags: off the end of a mip chain, or a level whose
    /// bytes are not there. Needs kits in the `BLAM_TEST_*EK` variables.
    #[test]
    fn real_kit_bitmaps_decode_at_thumbnail_size() {
        const CELL: u32 = 192;
        for game in GameId::ALL {
            let Some((tags, bitmaps)) = crate::app::browser::thumbnails::kit_tags(game, *b"bitm", "bitmap", 40) else {
                continue;
            };
            let mut decoded = 0;
            for key in &bitmaps {
                // Some shipped bitmaps genuinely hold no images: "No preview"
                // in the grid, not a failure here.
                let Ok(image) = bitmap_picture(&tags, key, CELL) else {
                    continue;
                };
                assert!(image.width > 0 && image.height > 0, "{key:?} decoded to an empty image");
                assert_eq!(
                    image.rgba.len(),
                    image.width * image.height * 4,
                    "{key:?} produced a buffer that is not tightly packed RGBA8"
                );
                assert!(
                    image.width <= CELL as usize && image.height <= CELL as usize,
                    "{key:?} came back at {}x{}, larger than the {CELL}px cell asked for",
                    image.width,
                    image.height
                );
                decoded += 1;
            }
            assert!(decoded > 0, "{}: {} bitmaps found and none decoded", game.as_str(), bitmaps.len());
        }
    }
}
