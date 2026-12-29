//! A bitmap's sequences and sprites in its preview: the Sequences sidebar,
//! what the canvas draws over the image, picking a sprite on it, and playing a
//! sequence.
//!
//! What the tags hold and how the game reads them is set out in
//! `docs/bitmap-sequence-viewer-research.md`. In short: a processed sprite's
//! rect is a fraction of its image, spacing included, and its registration
//! point an offset from the rect's top-left; a manual sprite is a window in
//! repeat space, read only by decals and GPU particles.

use super::*;
use blam_tags::bitmap::{BitmapHeader, BitmapSequence, BitmapSprite, BitmapType};
use eframe::egui::{Pos2, Rect};
use std::sync::Arc;

use crate::app::ui_kit::dock::{RailIcon, SidebarLimits, TAB_RAIL_WIDTH, in_rect, sidebar_scroll_gutter};
use crate::app::ui_kit::pane_grid::{ColumnSpec, GridSpec, GridState, GridTab, Side};
use crate::app::ui_kit::pane_layouts::{LayoutChange, LayoutKind, LayoutPage, draw_in_menu_strip, draw_layout_menu, split_menu_strip};
use std::fmt::Write as _;

/// More sequences than this, and the Sequences card offers a filter.
const FILTER_FROM: usize = 32;

/// The sidebar's limits; the canvas keeps at least the rest.
const SIDEBAR_LIMITS: SidebarLimits = SidebarLimits {
    min: MIN_BITMAP_SIDEBAR_WIDTH,
    max: MAX_BITMAP_SIDEBAR_WIDTH,
    min_main: 320.0,
    gap: 8.0,
};

/// The header the page read, or none when the tag has neither sequence block.
/// A selection an edit took away goes with it.
pub(in crate::app) fn tag_sequences(preview: &mut BitmapPreviewState) -> Option<Arc<BitmapHeader>> {
    let definition = preview.page.header.clone()?;
    if preview
        .sprite_selection
        .is_some_and(|selection| !selection_exists(&definition, selection))
    {
        preview.sprite_selection = None;
        preview.sprite_playback = None;
    }
    (!definition.sequences.is_empty() || !definition.manual_sequences.is_empty())
        .then_some(definition)
}

/// The sequences of `block`.
pub(in crate::app) fn block_sequences(
    definition: &BitmapHeader,
    block: SequenceBlock,
) -> &[BitmapSequence] {
    match block {
        SequenceBlock::Processed => &definition.sequences,
        SequenceBlock::Manual => &definition.manual_sequences,
    }
}

fn selection_exists(definition: &BitmapHeader, selection: SpriteSelection) -> bool {
    block_sequences(definition, selection.block)
        .get(selection.sequence)
        .is_some_and(|sequence| selection.frame.is_none_or(|frame| frame < sequence.frame_count()))
}

/// The selected sprite, where a sprite is selected.
pub(in crate::app) fn selected_sprite(
    definition: &BitmapHeader,
    selection: Option<SpriteSelection>,
) -> Option<&BitmapSprite> {
    let selection = selection?;
    block_sequences(definition, selection.block)
        .get(selection.sequence)?
        .sprites
        .get(selection.frame?)
}

/// The image a sprite lies on; `None` for a NONE (negative) index, which
/// names no image. Every caller reads it through here, so a NONE sprite is
/// neither taken for image 0 nor hit-tested on any page.
fn sprite_image(sprite: &BitmapSprite) -> Option<usize> {
    usize::try_from(sprite.bitmap_index).ok()
}

/// The image a selection shows: a frame's own; for a whole sequence, the
/// shown one if any of its sprites is on it, else its first frame's.
pub(in crate::app) fn selection_image(
    definition: &BitmapHeader,
    selection: SpriteSelection,
    shown: usize,
) -> Option<usize> {
    let sequence = block_sequences(definition, selection.block).get(selection.sequence)?;
    if selection.block == SequenceBlock::Manual {
        // Manual windows lie on their sprite's image, wrapped.
        let sprite = sequence.sprites.get(selection.frame.unwrap_or(0))?;
        return sprite_image(sprite);
    }
    match selection.frame {
        Some(frame) => Some(sequence.frame_bitmap(frame)),
        None if sequence.sprites.iter().any(|sprite| sprite_image(sprite) == Some(shown)) => {
            Some(shown)
        }
        None => (sequence.frame_count() > 0).then(|| sequence.frame_bitmap(0)),
    }
}

/// Selects `selection`, moving to the image it shows when that is another;
/// the preview decodes it and shows the image before until it lands.
pub(in crate::app) fn apply_selection(
    preview: &mut BitmapPreviewState,
    definition: &BitmapHeader,
    selection: Option<SpriteSelection>,
    image_count: usize,
) {
    preview.sprite_selection = selection;
    let Some(selection) = selection else {
        preview.sprite_playback = None;
        return;
    };
    let Some(image) = selection_image(definition, selection, preview.image_index) else {
        return;
    };
    if image < image_count {
        preview.image_index = image;
    }
}

/// The frame a playing sequence is on at `now`, and how long until the next.
pub(in crate::app) fn playback_frame(
    playback: SpritePlayback,
    fps: u32,
    frame_count: usize,
    now: f64,
) -> (usize, f64) {
    let period = 1.0 / f64::from(fps.max(1));
    let elapsed = (now - playback.started).max(0.0);
    let steps = (elapsed / period).floor();
    let frame = (playback.frame + steps as usize) % frame_count.max(1);
    (frame, period - (elapsed - steps * period))
}

/// Where the selected sequence's playback has got to, if it is playing: the
/// selection to show now. Repaints according to the window's animation pace.
pub(in crate::app) fn playback_selection(
    ui: &Ui,
    preview: &BitmapPreviewState,
    definition: &BitmapHeader,
) -> Option<SpriteSelection> {
    let playback = preview.sprite_playback?;
    let selection = preview.sprite_selection?;
    let count = block_sequences(definition, selection.block)
        .get(selection.sequence)?
        .frame_count();
    if count == 0 {
        return None;
    }
    let now = ui.input(|input| input.time);
    let (frame, _) = playback_frame(playback, preview.sprite_view.playback_fps, count, now);
    crate::app::ui_kit::pace::pace(ui.ctx(), crate::app::ui_kit::pace::Pace::Moving);
    Some(SpriteSelection {
        frame: Some(frame),
        ..selection
    })
}

// ---------------------------------------------------------------------------
// Geometry: what the canvas draws, kept apart from drawing it.
// ---------------------------------------------------------------------------

/// `uv` across the image drawn at `image`.
pub(in crate::app) fn uv_on_screen(image: Rect, [u, v]: [f32; 2]) -> Pos2 {
    egui::pos2(image.left() + u * image.width(), image.top() + v * image.height())
}

/// A `[left, right, top, bottom]` rect across the image drawn at `image`,
/// the right way round even where it is mirrored.
pub(in crate::app) fn uv_rect_on_screen(image: Rect, [left, right, top, bottom]: [f32; 4]) -> Rect {
    Rect::from_two_pos(uv_on_screen(image, [left, top]), uv_on_screen(image, [right, bottom]))
}

/// A sprite's rect less `spacing` pixels on each side of an image `width`
/// by `height`, as the game's HUD and antennas take it; none where the tag
/// stores no spacing or nothing is left.
pub(in crate::app) fn content_rect(
    sprite: &BitmapSprite,
    spacing: i16,
    width: u16,
    height: u16,
) -> Option<[f32; 4]> {
    if spacing <= 0 || width == 0 || height == 0 {
        return None;
    }
    let (x, y) = (f32::from(spacing) / f32::from(width), f32::from(spacing) / f32::from(height));
    let [left, right, top, bottom] = sprite.rect();
    let inset = [left + x, right - x, top + y, bottom - y];
    (inset[1] > inset[0] && inset[3] > inset[2]).then_some(inset)
}

/// A repeat-space window folded back onto the image: up to four pieces,
/// where it crosses an edge, each `[left, right, top, bottom]` within
/// `[0, 1]`. A mirrored window covers the same pieces.
pub(in crate::app) fn wrapped_window(rect: [f32; 4]) -> Vec<[f32; 4]> {
    fn spans(a: f32, b: f32) -> Vec<[f32; 2]> {
        let (low, high) = (a.min(b), a.max(b));
        if !(high - low).is_finite() {
            return Vec::new();
        }
        if high - low >= 1.0 {
            return vec![[0.0, 1.0]];
        }
        let start = low - low.floor();
        let end = start + (high - low);
        if end <= 1.0 {
            vec![[start, end]]
        } else {
            vec![[start, 1.0], [0.0, end - 1.0]]
        }
    }
    let [left, right, top, bottom] = rect;
    let mut pieces = Vec::new();
    for [x0, x1] in spans(left, right) {
        for [y0, y1] in spans(top, bottom) {
            pieces.push([x0, x1, y0, y1]);
        }
    }
    pieces
}

/// The axes a window is mirrored on: `(x, y)`.
pub(in crate::app) fn mirrored(sprite: &BitmapSprite) -> (bool, bool) {
    (sprite.left > sprite.right, sprite.top > sprite.bottom)
}

/// The processed sprite under `uv` on image `image`: the smallest whose rect
/// holds it, as `(sequence, sprite)`.
pub(in crate::app) fn sprite_at(
    sequences: &[BitmapSequence],
    image: usize,
    [u, v]: [f32; 2],
) -> Option<(usize, usize)> {
    let mut best: Option<((usize, usize), f32)> = None;
    for (sequence_index, sequence) in sequences.iter().enumerate() {
        for (sprite_index, sprite) in sequence.sprites.iter().enumerate() {
            if sprite_image(sprite) != Some(image) {
                continue;
            }
            let [left, right, top, bottom] = sprite.rect();
            let (x0, x1, y0, y1) = (left.min(right), left.max(right), top.min(bottom), top.max(bottom));
            if u < x0 || u > x1 || v < y0 || v > y1 {
                continue;
            }
            let area = (x1 - x0) * (y1 - y0);
            if best.is_none_or(|(_, smallest)| area < smallest) {
                best = Some(((sequence_index, sprite_index), area));
            }
        }
    }
    best.map(|(found, _)| found)
}

/// The zoom and pan that fit `rect` (a fraction of an image `image_size`
/// pixels) into a canvas `canvas` points across with a margin, centred. Pan
/// is the image centre's offset from the canvas centre, as the canvas keeps
/// it.
pub(in crate::app) fn frame_rect(image_size: Vec2, canvas: Vec2, rect: [f32; 4]) -> (f32, Vec2) {
    let [left, right, top, bottom] = rect;
    let size = Vec2::new((right - left).abs() * image_size.x, (bottom - top).abs() * image_size.y);
    let zoom = if size.x > 0.0 && size.y > 0.0 {
        (canvas.x / (size.x * 1.25)).min(canvas.y / (size.y * 1.25)).clamp(0.25, 32.0)
    } else {
        1.0
    };
    let centre = Vec2::new((left + right) * 0.5 * image_size.x, (top + bottom) * 0.5 * image_size.y);
    (zoom, image_size * zoom * 0.5 - centre * zoom)
}

/// The pan that puts `uv` of an image `image_size` pixels at the canvas
/// centre at `zoom`.
pub(in crate::app) fn pan_to(image_size: Vec2, zoom: f32, [u, v]: [f32; 2]) -> Vec2 {
    image_size * zoom * 0.5 - Vec2::new(u * image_size.x, v * image_size.y) * zoom
}

/// The selection's rect to frame: its sprite, or its sequence's sprites on
/// image `image` together.
pub(in crate::app) fn selection_rect(
    definition: &BitmapHeader,
    selection: SpriteSelection,
    image: usize,
) -> Option<[f32; 4]> {
    let sequence = block_sequences(definition, selection.block).get(selection.sequence)?;
    let sprites: Vec<&BitmapSprite> = match selection.frame {
        Some(frame) => sequence.sprites.get(frame).into_iter().collect(),
        None => sequence
            .sprites
            .iter()
            .filter(|sprite| sprite_image(sprite) == Some(image))
            .collect(),
    };
    let rects: Vec<[f32; 4]> = sprites
        .iter()
        .flat_map(|sprite| match selection.block {
            SequenceBlock::Processed => vec![sprite.rect()],
            SequenceBlock::Manual => wrapped_window(sprite.rect()),
        })
        .collect();
    rects.into_iter().reduce(|a, b| {
        [
            a[0].min(a[1]).min(b[0].min(b[1])),
            a[0].max(a[1]).max(b[0].max(b[1])),
            a[2].min(a[3]).min(b[2].min(b[3])),
            a[2].max(a[3]).max(b[2].max(b[3])),
        ]
    })
}

// ---------------------------------------------------------------------------
// The canvas overlay.
// ---------------------------------------------------------------------------

/// What the canvas needs to draw over the image and pick on it.
pub(in crate::app) struct SpriteCanvas<'a> {
    pub(in crate::app) definition: &'a BitmapHeader,
    /// The shown image.
    pub(in crate::app) image: usize,
}

/// Selected-sprite amber, the same on every background.
// fixed: marks over the sprite sheet image
const SELECTED: Color32 = Color32::from_rgb(255, 190, 40);
/// The content rect and the image's registration point.
// fixed: as above
const SECONDARY: Color32 = Color32::from_rgb(70, 200, 255);

fn halo(bg: BitmapPreviewBg) -> Color32 {
    if bg == BitmapPreviewBg::White {
        // fixed: a halo against the backdrop the user picked
        Color32::from_white_alpha(200)
    } else {
        // fixed: as above
        Color32::from_black_alpha(200)
    }
}

fn faint(bg: BitmapPreviewBg, alpha: u8) -> Color32 {
    if bg == BitmapPreviewBg::White {
        Color32::from_black_alpha(alpha)
    } else {
        Color32::from_white_alpha(alpha)
    }
}

fn dashed_rect(painter: &egui::Painter, rect: Rect, color: Color32, bg: BitmapPreviewBg) {
    let corners = [
        rect.left_top(),
        rect.right_top(),
        rect.right_bottom(),
        rect.left_bottom(),
        rect.left_top(),
    ];
    painter.add(egui::Shape::line(corners.to_vec(), Stroke::new(3.0_f32, halo(bg))));
    painter.extend(egui::Shape::dashed_line(&corners, Stroke::new(1.5_f32, color), 5.0, 3.0));
}

fn cross(painter: &egui::Painter, at: Pos2, color: Color32, bg: BitmapPreviewBg) {
    for (width, stroke_color) in [(3.0_f32, halo(bg)), (1.5, color)] {
        let stroke = Stroke::new(width, stroke_color);
        painter.line_segment([at - egui::vec2(7.0, 0.0), at + egui::vec2(7.0, 0.0)], stroke);
        painter.line_segment([at - egui::vec2(0.0, 7.0), at + egui::vec2(0.0, 7.0)], stroke);
    }
    painter.circle_stroke(at, 3.0, Stroke::new(1.5_f32, color));
}

fn diamond(painter: &egui::Painter, at: Pos2, color: Color32, bg: BitmapPreviewBg) {
    let points = vec![
        at + egui::vec2(0.0, -6.0),
        at + egui::vec2(6.0, 0.0),
        at + egui::vec2(0.0, 6.0),
        at + egui::vec2(-6.0, 0.0),
    ];
    painter.add(egui::Shape::closed_line(points.clone(), Stroke::new(3.0_f32, halo(bg))));
    painter.add(egui::Shape::closed_line(points, Stroke::new(1.5_f32, color)));
}

/// Draws the overlay over the image drawn at `image_rect`, clipped to the
/// canvas, and says which sprite the pointer at `hover` is over.
pub(in crate::app) fn paint_sprite_overlay(
    painter: &egui::Painter,
    image_rect: Rect,
    canvas: &SpriteCanvas<'_>,
    preview: &BitmapPreviewState,
    hover: Option<Pos2>,
) -> Option<(usize, usize)> {
    let definition = canvas.definition;
    let view = preview.sprite_view;
    let bg = preview.bg;
    let hovered = hover.and_then(|pointer| {
        let uv = (pointer - image_rect.min) / image_rect.size();
        sprite_at(&definition.sequences, canvas.image, [uv.x, uv.y])
    });
    let selection = preview.sprite_selection;
    let processed_selection = selection.filter(|selection| selection.block == SequenceBlock::Processed);

    for (sequence_index, sequence) in definition.sequences.iter().enumerate() {
        for (sprite_index, sprite) in sequence.sprites.iter().enumerate() {
            if sprite_image(sprite) != Some(canvas.image) {
                continue;
            }
            let rect = uv_rect_on_screen(image_rect, sprite.rect());
            let in_selection = processed_selection.is_some_and(|selection| {
                selection.sequence == sequence_index
                    && selection.frame.is_none_or(|frame| frame == sprite_index)
            });
            if in_selection {
                continue;
            }
            if hovered == Some((sequence_index, sprite_index)) {
                painter.rect_stroke(rect, 0.0, Stroke::new(1.5_f32, faint(bg, 220)), egui::StrokeKind::Middle);
            } else if view.show_all {
                painter.rect_stroke(rect, 0.0, Stroke::new(1.0_f32, faint(bg, 90)), egui::StrokeKind::Middle);
            }
        }
    }

    let Some(selection) = selection else {
        return hovered;
    };
    let Some(sequence) = block_sequences(definition, selection.block).get(selection.sequence) else {
        return hovered;
    };
    let chosen: Vec<&BitmapSprite> = match selection.frame {
        Some(frame) => sequence.sprites.get(frame).into_iter().collect(),
        None => sequence.sprites.iter().collect(),
    };
    for sprite in chosen {
        if sprite_image(sprite) != Some(canvas.image) {
            continue;
        }
        match selection.block {
            SequenceBlock::Processed => {
                dashed_rect(painter, uv_rect_on_screen(image_rect, sprite.rect()), SELECTED, bg);
                if selection.frame.is_none() {
                    continue;
                }
                if view.show_content {
                    let image = definition.images.get(canvas.image);
                    if let Some(inset) = image.and_then(|image| {
                        content_rect(sprite, definition.sprite_spacing, image.width, image.height)
                    }) {
                        painter.rect_stroke(
                            uv_rect_on_screen(image_rect, inset),
                            0.0,
                            Stroke::new(1.0_f32, SECONDARY),
                            egui::StrokeKind::Middle,
                        );
                    }
                }
                if view.show_registration {
                    cross(painter, uv_on_screen(image_rect, sprite.registration_uv()), SELECTED, bg);
                }
            }
            SequenceBlock::Manual => {
                for piece in wrapped_window(sprite.rect()) {
                    dashed_rect(painter, uv_rect_on_screen(image_rect, piece), SELECTED, bg);
                }
            }
        }
    }
    hovered
}

/// Marks the shown image's own `registration point`, in pixels, where it
/// means something: not on a cube map, whose generated ones hold garbage,
/// and not at the origin H3 and later write when it was never set.
pub(in crate::app) fn paint_image_registration(
    painter: &egui::Painter,
    image_rect: Rect,
    definition: &BitmapHeader,
    image: usize,
    bg: BitmapPreviewBg,
) {
    let Some(image_def) = definition.images.get(image) else {
        return;
    };
    let point = image_def.registration_point;
    let is_cube = image_def.bitmap_type.get() == BitmapType::CubeMap;
    if is_cube || (point.x == 0 && point.y == 0) || image_def.width == 0 || image_def.height == 0 {
        return;
    }
    let uv = [
        f32::from(point.x) / f32::from(image_def.width),
        f32::from(point.y) / f32::from(image_def.height),
    ];
    diamond(painter, uv_on_screen(image_rect, uv), SECONDARY, bg);
}

/// The footer's words for the selection on an image `width` by `height`.
pub(in crate::app) fn selection_summary(
    definition: &BitmapHeader,
    selection: SpriteSelection,
    width: u32,
    height: u32,
) -> Option<String> {
    let sequence = block_sequences(definition, selection.block).get(selection.sequence)?;
    let block = match selection.block {
        SequenceBlock::Processed => "Sequence",
        SequenceBlock::Manual => "Manual sequence",
    };
    let Some(frame) = selection.frame else {
        return Some(format!("{block} {}", selection.sequence));
    };
    let Some(sprite) = sequence.sprites.get(frame) else {
        return Some(format!(
            "{block} {}  ·  frame {frame}  ·  image {}",
            selection.sequence,
            sequence.frame_bitmap(frame)
        ));
    };
    if selection.block == SequenceBlock::Manual {
        let flips = match mirrored(sprite) {
            (true, true) => "  ·  mirrored on both axes",
            (true, false) => "  ·  mirrored across",
            (false, true) => "  ·  mirrored down",
            (false, false) => "",
        };
        return Some(format!(
            "{block} {}  ·  window {frame}  ·  {:.3}–{:.3} × {:.3}–{:.3}{flips}",
            selection.sequence, sprite.left, sprite.right, sprite.top, sprite.bottom
        ));
    }
    let [left, right, top, bottom] = sprite.pixel_rect(width, height);
    let [x, y] = sprite.registration_uv();
    Some(format!(
        "{block} {}  ·  sprite {frame}  ·  {} × {} at ({}, {})  ·  registration ({}, {})  ·  image {}",
        selection.sequence,
        pixels(right - left),
        pixels(bottom - top),
        pixels(left),
        pixels(top),
        pixels(x * width as f32),
        pixels(y * height as f32),
        sprite.bitmap_index
    ))
}

/// A pixel measure: whole where it is whole, else to a tenth.
fn pixels(value: f32) -> String {
    if (value - value.round()).abs() < 0.01 {
        format!("{}", value.round() as i64)
    } else {
        format!("{value:.1}")
    }
}

// ---------------------------------------------------------------------------
// The sidebar.
// ---------------------------------------------------------------------------

/// The Sequences tab's column: as wide as the sidebar was, its strip aside.
const SEQUENCE_GRID: GridSpec = [
    ColumnSpec { limits: COLUMN_LIMITS, fold_below: 0.0 },
    ColumnSpec { limits: COLUMN_LIMITS, fold_below: 0.0 },
];

const COLUMN_LIMITS: SidebarLimits = SidebarLimits {
    min: SIDEBAR_LIMITS.min + TAB_RAIL_WIDTH,
    max: SIDEBAR_LIMITS.max + TAB_RAIL_WIDTH,
    ..SIDEBAR_LIMITS
};

/// The Sequences tab where it starts: right of the canvas.
pub(in crate::app) fn new_sequence_grid() -> GridState {
    GridState::new([DEFAULT_BITMAP_SIDEBAR_WIDTH + TAB_RAIL_WIDTH; 2])
}

fn sequence_tabs() -> [GridTab; 1] {
    [GridTab {
        id: "sequences",
        title: "Sequences",
        icon: RailIcon::Tag(*b"bitm"),
        home: Side::Right,
        shown: true,
        least_width: 0.0,
    }]
}

/// A bitmap page with sequences, on the shared pane grid: the menu row
/// along the top with the Layout menu, and the Sequences tab, which moves
/// to either side of the canvas. A selection picked in it is left in
/// `picked`. Where the canvas's card goes.
pub(in crate::app) fn draw_sequence_panes(
    ui: &mut Ui,
    preview: &mut BitmapPreviewState,
    definition: &BitmapHeader,
    picked: &mut SpritePick,
) -> Rect {
    let size = Vec2::new(ui.available_width().max(1.0), ui.available_height().max(1.0));
    let (page, _) = ui.allocate_exact_size(size, Sense::hover());
    let (menus, page) = split_menu_strip(page);
    let tabs = sequence_tabs();
    // The preferences keep the right column's width; a layout picked, or a
    // new page's default, has its own.
    preview.panes.set_width(Side::Right, preview.sidebar_width + TAB_RAIL_WIDTH);
    if let Some(change) = preview.layout_pick.start(ui.ctx(), LayoutKind::Bitmap) {
        preview.pending_layout = Some(change);
    }
    match preview.pending_layout.take() {
        Some(LayoutChange::Standard) => preview.panes = new_sequence_grid(),
        Some(LayoutChange::Apply(saved)) => preview.panes = GridState::restore(&saved, &tabs),
        None => {}
    }
    let layout = preview.panes.layout(&SEQUENCE_GRID, page, &tabs);
    let panes = &preview.panes;
    preview.layout_pick.settle(|| panes.save(Vec::new()));
    draw_in_menu_strip(ui, menus, "bitmap_preview_menus", |ui| {
        let panes = &preview.panes;
        let page = LayoutPage { kind: LayoutKind::Bitmap, matches: &|saved| panes.matches(saved), now: &|| panes.save(Vec::new()), sides: panes.side_shapes() };
        if let Some(change) = draw_layout_menu(ui, &page, &mut preview.layout_pick, false) {
            preview.pending_layout = Some(change);
            ui.ctx().request_repaint();
        }
    });
    // Out of the state while the tab, which takes all of it, draws.
    let mut grid = std::mem::replace(&mut preview.panes, new_sequence_grid());
    let mut reset = false;
    grid.draw(
        ui,
        "bitmap_sequences",
        &SEQUENCE_GRID,
        &layout,
        &tabs,
        // Its scroll bar in the pane's padding, as the other previews' tabs.
        &mut |ui, _| draw_sequence_sidebar(ui, ui.max_rect() + egui::Margin { right: 8, ..Default::default() }, preview, definition, picked),
        &mut |ui, _| {
            if ui.button("Reset layout").on_hover_text("Sequences back at the right of the bitmap.").clicked() {
                reset = true;
                crate::app::ui_kit::button_icons::close_menu(ui);
            }
        },
    );
    if reset {
        grid = new_sequence_grid();
    }
    preview.sidebar_width = (grid.width(Side::Right) - TAB_RAIL_WIDTH).clamp(SIDEBAR_LIMITS.min, SIDEBAR_LIMITS.max);
    preview.panes = grid;
    layout.main
}

/// The Sequences sidebar in `rect`: its cards scroll together. A selection
/// picked in it is left in `picked`.
pub(in crate::app) fn draw_sequence_sidebar(
    ui: &mut Ui,
    rect: Rect,
    preview: &mut BitmapPreviewState,
    definition: &BitmapHeader,
    picked: &mut SpritePick,
) {
    in_rect(ui, rect, "bitmap_sequences_sidebar", |ui| {
        let gutter = sidebar_scroll_gutter(ui);
        crate::app::ScrollArea::vertical()
            .id_salt("bitmap_sequences_body")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                egui::Frame::NONE
                    .inner_margin(egui::Margin {
                        right: gutter as i8,
                        ..Default::default()
                    })
                    .show(ui, |ui| {
                        ui.add_space(-(8.0 - ui.spacing().item_spacing.y).max(0.0));
                        if !definition.sequences.is_empty() {
                            draw_sequence_card(ui, preview, definition, SequenceBlock::Processed, picked);
                        }
                        if !definition.manual_sequences.is_empty() {
                            draw_sequence_card(ui, preview, definition, SequenceBlock::Manual, picked);
                        }
                        preview.scroll_to_selection = false;
                    });
            });
    });
}

fn draw_sequence_card(
    ui: &mut Ui,
    preview: &mut BitmapPreviewState,
    definition: &BitmapHeader,
    block: SequenceBlock,
    picked: &mut SpritePick,
) {
    let (title, salt) = match block {
        SequenceBlock::Processed => ("Sequences", "bitmap_sequences_card"),
        SequenceBlock::Manual => ("Manual Sequences", "bitmap_manual_sequences_card"),
    };
    let sequences = block_sequences(definition, block);
    let selected_here = preview.sprite_selection.filter(|selection| selection.block == block);
    let reset = draw_resettable_box(ui, title, salt, selected_here.is_some(), |ui, part| match part {
        BoxPart::Controls => {
            if block == SequenceBlock::Processed {
                draw_playback_controls(ui, preview, definition);
            }
        }
        BoxPart::Trailing => {}
        BoxPart::Body => {
            if block == SequenceBlock::Manual {
                ui.label(
                    RichText::new(
                        "Authored input that tool does not read. Decals pick from these, and GPU \
                         particles take their frames from them; the windows repeat across the image.",
                    )
                    .small()
                    .color(subtle_dark()),
                );
                ui.add_space(4.0);
            }
            // The filter applies only while its box is shown: once edits or
            // an undo bring the list down past the threshold, the box goes,
            // and a filter left in it would hide sequences with no way to
            // clear it.
            let filtering = block == SequenceBlock::Processed && sequences.len() > FILTER_FROM;
            if filtering {
                ui.add(
                    egui::TextEdit::singleline(&mut preview.sequence_filter)
                        .hint_text(placeholder_text("Filter by index or name"))
                        .desired_width(f32::INFINITY),
                );
                ui.add_space(4.0);
            }
            let filter = if filtering { preview.sequence_filter.trim().to_lowercase() } else { String::new() };
            for (index, sequence) in sequences.iter().enumerate() {
                if !filter.is_empty()
                    && !sequence_matches(index, sequence, &filter)
                {
                    continue;
                }
                draw_sequence_row(
                    ui,
                    preview.sprite_selection,
                    preview.scroll_to_selection,
                    ListedSequence { block, index, sequence },
                    definition,
                    picked,
                );
            }
        }
    });
    if reset {
        *picked = SpritePick::Clear;
    }
}

fn sequence_matches(index: usize, sequence: &BitmapSequence, filter: &str) -> bool {
    index.to_string().starts_with(filter)
        || sequence
            .display_name()
            .is_some_and(|name| name.to_lowercase().contains(filter))
}

/// The pages a sequence's sprites lie on, for a sheet spread over more than
/// one: "image 2", "images 0–7".
fn sequence_pages(sequence: &BitmapSequence) -> Option<String> {
    let low = sequence.sprites.iter().map(|sprite| sprite.bitmap_index).min()?;
    let high = sequence.sprites.iter().map(|sprite| sprite.bitmap_index).max()?;
    Some(if low == high {
        format!("image {low}")
    } else {
        format!("images {low}–{high}")
    })
}

/// A sequence a row lists: the block it is in, its index there, and the
/// sequence.
#[derive(Clone, Copy)]
struct ListedSequence<'a> {
    block: SequenceBlock,
    index: usize,
    sequence: &'a BitmapSequence,
}

fn draw_sequence_row(
    ui: &mut Ui,
    selection: Option<SpriteSelection>,
    scroll_to: bool,
    listed: ListedSequence<'_>,
    definition: &BitmapHeader,
    picked: &mut SpritePick,
) {
    let ListedSequence { block, index, sequence } = listed;
    let is_selected = selection.is_some_and(|selection| selection.block == block && selection.sequence == index);
    let frames = sequence.frame_count();
    let noun = match (block, sequence.sprites.is_empty()) {
        (SequenceBlock::Manual, _) => "window",
        (_, false) => "sprite",
        (_, true) => "frame",
    };
    let mut label = format!("{index}");
    if let Some(name) = sequence.display_name() {
        let _ = write!(label, "  {name}");
    }
    let _ = write!(label, "  ·  {frames} {noun}{}", if frames == 1 { "" } else { "s" });
    if block == SequenceBlock::Processed
        && definition.images.len() > 1
        && let Some(pages) = sequence_pages(sequence)
    {
        let _ = write!(label, "  ·  {pages}");
    }
    let whole = is_selected && selection.is_some_and(|selection| selection.frame.is_none());
    let row = ui.add_enabled(
        frames > 0,
        egui::Button::selectable(whole, label).min_size(Vec2::new(ui.available_width(), 0.0)),
    );
    if whole && scroll_to {
        row.scroll_to_me(Some(egui::Align::Center));
    }
    if row.clicked() {
        *picked = SpritePick::Select(SpriteSelection {
            block,
            sequence: index,
            frame: None,
        });
    }
    if !is_selected {
        return;
    }
    // The selected sequence lists its frames beneath it.
    ui.indent(("bitmap_sequence_frames", block == SequenceBlock::Manual, index), |ui| {
        for frame in 0..frames {
            let chosen = selection.is_some_and(|selection| selection.frame == Some(frame));
            let text = match sequence.sprites.get(frame) {
                Some(sprite) if block == SequenceBlock::Manual => {
                    let flips = match mirrored(sprite) {
                        (false, false) => "",
                        _ => "  ·  mirrored",
                    };
                    format!("Window {frame}{flips}")
                }
                Some(sprite) => {
                    let image = sprite_image(sprite).and_then(|index| definition.images.get(index));
                    let size = image.map_or(String::new(), |image| {
                        let [left, right, top, bottom] =
                            sprite.pixel_rect(u32::from(image.width), u32::from(image.height));
                        format!("  ·  {} × {}", pixels(right - left), pixels(bottom - top))
                    });
                    let page = if definition.images.len() > 1 {
                        format!("  ·  image {}", sprite.bitmap_index)
                    } else {
                        String::new()
                    };
                    format!("Sprite {frame}{size}{page}")
                }
                None => format!("Frame {frame}  ·  image {}", sequence.frame_bitmap(frame)),
            };
            let row = ui.add(egui::Button::selectable(chosen, text).min_size(Vec2::new(ui.available_width(), 0.0)));
            if chosen && scroll_to {
                row.scroll_to_me(Some(egui::Align::Center));
            }
            if row.clicked() {
                *picked = SpritePick::Select(SpriteSelection {
                    block,
                    sequence: index,
                    frame: Some(frame),
                });
            }
        }
    });
}

/// Play and Pause for the selected sequence, and the rate it plays at.
fn draw_playback_controls(ui: &mut Ui, preview: &mut BitmapPreviewState, definition: &BitmapHeader) {
    let selection = preview
        .sprite_selection
        .filter(|selection| selection.block == SequenceBlock::Processed);
    let playable = selection.is_some_and(|selection| {
        definition
            .sequences
            .get(selection.sequence)
            .is_some_and(|sequence| sequence.frame_count() > 1)
    });
    ui.spacing_mut().item_spacing.x = 4.0;
    let playing = preview.sprite_playback.is_some();
    if selectable_icon_button(ui, ButtonIcon::Play, "Play the selected sequence", playing, playable)
        .clicked()
        && let Some(selection) = selection
    {
        // Playing takes over the selection from here; it is not a pick.
        let frame = selection.frame.unwrap_or(0);
        preview.sprite_playback = Some(SpritePlayback {
            started: ui.input(|input| input.time),
            frame,
        });
        preview.sprite_selection = Some(SpriteSelection {
            frame: Some(frame),
            ..selection
        });
    }
    if selectable_icon_button(ui, ButtonIcon::Pause, "Pause", false, playing).clicked() {
        preview.sprite_playback = None;
    }
    let mut fps = preview.sprite_view.playback_fps;
    ui.add_sized(
        Vec2::new(56.0, BUTTON_HEIGHT),
        egui::DragValue::new(&mut fps)
            .range(1..=MAX_SPRITE_PLAYBACK_FPS)
            .suffix(" fps"),
    )
    .on_hover_text("The rate the preview plays at. A bitmap holds no rate: whatever draws it sets one.");
    if fps != preview.sprite_view.playback_fps {
        // Keep the frame playing now, from now on, at the new rate.
        if let (Some(playback), Some(selection)) = (preview.sprite_playback, selection)
            && let Some(sequence) = definition.sequences.get(selection.sequence)
        {
            let now = ui.input(|input| input.time);
            let (frame, _) = playback_frame(playback, preview.sprite_view.playback_fps, sequence.frame_count(), now);
            preview.sprite_playback = Some(SpritePlayback { started: now, frame });
        }
        preview.sprite_view.playback_fps = fps;
    }
}

/// The View menu's sprite options.
pub(in crate::app) fn draw_sprite_view_options(ui: &mut Ui, view: &mut SpriteOverlaySettings) {
    ui.label(RichText::new("Sprites").strong().color(text_dark()));
    ui.baboon_checkbox(&mut view.show_all, "Outline Every Sprite")
        .on_hover_text("A faint outline round every sprite on the shown image.");
    ui.baboon_checkbox(&mut view.show_registration, "Show Registration Point")
        .on_hover_text("A cross where the selected sprite hangs from: its rect's top-left plus the stored offset.");
    ui.baboon_checkbox(&mut view.show_content, "Show Spacing Inset")
        .on_hover_text(
            "The selected sprite less the tag's sprite spacing on each side, as the HUD and antennas \
             read it. Tool includes the spacing in every sprite's rect.",
        );
    ui.baboon_checkbox(&mut view.show_image_registration, "Show Image Registration Point")
        .on_hover_text("A diamond at the shown image's own registration point, in pixels. Not drawn for cube maps.");
    ui.baboon_checkbox(&mut view.pin_registration, "Hold Still While Playing")
        .on_hover_text("Keep the playing sequence's registration point at the middle of the canvas, as the game draws it.");
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::tag_files::{TagKit, test_kits};

    fn sprite(bitmap_index: i16, rect: [f32; 4], registration: [f32; 2]) -> BitmapSprite {
        let [left, right, top, bottom] = rect;
        BitmapSprite {
            bitmap_index,
            left,
            right,
            top,
            bottom,
            registration_point: registration,
        }
    }

    fn sequence(sprites: Vec<BitmapSprite>) -> BitmapSequence {
        BitmapSequence {
            sprites,
            ..Default::default()
        }
    }

    /// The header of a tag that has these sequences and nothing else.
    fn header(sequences: Vec<BitmapSequence>) -> BitmapHeader {
        BitmapHeader { sequences, ..Default::default() }
    }

    fn close(a: [f32; 4], b: [f32; 4]) -> bool {
        a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-5)
    }

    #[test]
    fn a_none_sprite_lies_on_no_image() {
        assert_eq!(sprite_image(&sprite(-1, [0.0; 4], [0.0; 2])), None);
        assert_eq!(sprite_image(&sprite(2, [0.0; 4], [0.0; 2])), Some(2));
    }

    #[test]
    fn a_rect_lands_on_the_image_wherever_it_is_drawn() {
        let image = Rect::from_min_size(egui::pos2(100.0, 50.0), Vec2::new(400.0, 200.0));
        assert_eq!(
            uv_rect_on_screen(image, [0.25, 0.5, 0.5, 1.0]),
            Rect::from_min_max(egui::pos2(200.0, 150.0), egui::pos2(300.0, 250.0))
        );
        // Mirrored, it covers the same ground.
        assert_eq!(
            uv_rect_on_screen(image, [0.5, 0.25, 1.0, 0.5]),
            uv_rect_on_screen(image, [0.25, 0.5, 0.5, 1.0])
        );
        // A rect overhanging the image by its spacing reaches past its edge.
        assert!(uv_rect_on_screen(image, [-0.01, 0.5, 0.0, 1.0]).left() < image.left());
    }

    #[test]
    fn the_spacing_inset_takes_the_stored_spacing_off_each_side() {
        let wide = sprite(0, [0.0, 0.5, 0.25, 0.75], [0.0; 2]);
        assert!(close(
            content_rect(&wide, 4, 256, 128).unwrap(),
            [4.0 / 256.0, 0.5 - 4.0 / 256.0, 0.25 + 4.0 / 128.0, 0.75 - 4.0 / 128.0]
        ));
        assert_eq!(content_rect(&wide, 0, 256, 128), None);
        assert_eq!(content_rect(&wide, -1, 256, 128), None);
        // Nothing left inside.
        let thin = sprite(0, [0.0, 0.02, 0.0, 1.0], [0.0; 2]);
        assert_eq!(content_rect(&thin, 4, 256, 128), None);
    }

    #[test]
    fn a_window_inside_one_repeat_folds_to_one_piece() {
        assert!(close(
            wrapped_window([5.25, 5.5, 3.125, 3.375])[0],
            [0.25, 0.5, 0.125, 0.375]
        ));
        assert_eq!(wrapped_window([5.25, 5.5, 3.125, 3.375]).len(), 1);
    }

    #[test]
    fn a_window_across_a_corner_folds_to_four_pieces() {
        let pieces = wrapped_window([5.75, 6.25, 0.875, 1.125]);
        assert_eq!(pieces.len(), 4);
        assert!(close(pieces[0], [0.75, 1.0, 0.875, 1.0]));
        assert!(close(pieces[3], [0.0, 0.25, 0.0, 0.125]));
        // Mirrored, the same pieces.
        assert_eq!(wrapped_window([6.25, 5.75, 1.125, 0.875]), pieces);
        // A whole repeat or more covers the image.
        assert_eq!(wrapped_window([0.2, 1.2, 0.4, 0.5]), vec![[0.0, 1.0, 0.4, 0.5]]);
    }

    #[test]
    fn a_click_picks_the_smallest_sprite_on_the_shown_image() {
        let sequences = vec![
            sequence(vec![sprite(0, [0.0, 1.0, 0.0, 1.0], [0.5; 2])]),
            sequence(vec![
                sprite(0, [0.0, 0.5, 0.0, 0.5], [0.25; 2]),
                sprite(1, [0.0, 0.25, 0.0, 0.25], [0.1; 2]),
            ]),
        ];
        assert_eq!(sprite_at(&sequences, 0, [0.1, 0.1]), Some((1, 0)));
        assert_eq!(sprite_at(&sequences, 0, [0.75, 0.75]), Some((0, 0)));
        // The smaller one is on another image, so it is not picked here.
        assert_eq!(sprite_at(&sequences, 1, [0.1, 0.1]), Some((1, 1)));
        assert_eq!(sprite_at(&sequences, 1, [0.75, 0.75]), None);
    }

    #[test]
    fn framing_centres_the_rect_and_fits_it() {
        let image = Vec2::new(512.0, 256.0);
        let (zoom, pan) = frame_rect(image, Vec2::new(400.0, 400.0), [0.5, 0.75, 0.5, 1.0]);
        // 128 × 128 pixels with a quarter more room: 400 / 160.
        assert!((zoom - 2.5).abs() < 1e-5);
        // The rect's middle, pixel (320, 192), lands on the canvas centre.
        let image_top_left = Vec2::ZERO + pan - image * zoom * 0.5;
        let centre = image_top_left + Vec2::new(320.0, 192.0) * zoom;
        assert!(centre.length() < 1e-3, "{centre:?}");
        let pinned = pan_to(image, 2.0, [0.25, 0.5]);
        let point = pinned - image * 2.0 * 0.5 + Vec2::new(128.0, 128.0) * 2.0;
        assert!(point.length() < 1e-3, "{point:?}");
    }

    #[test]
    fn playback_steps_at_its_rate_and_wraps() {
        let playback = SpritePlayback {
            started: 10.0,
            frame: 2,
        };
        assert_eq!(playback_frame(playback, 10, 5, 10.0).0, 2);
        assert_eq!(playback_frame(playback, 10, 5, 10.15).0, 3);
        assert_eq!(playback_frame(playback, 10, 5, 10.35).0, 0);
        assert_eq!(playback_frame(playback, 5, 5, 10.35).0, 3);
        let (_, wait) = playback_frame(playback, 10, 5, 10.13);
        assert!((wait - 0.07).abs() < 1e-6, "{wait}");
    }

    #[test]
    fn a_whole_sequence_stays_on_the_shown_image_when_it_has_sprites_there() {
        let definition = header(vec![sequence(vec![
            sprite(2, [0.0, 0.5, 0.0, 0.5], [0.0; 2]),
            sprite(3, [0.0, 0.5, 0.0, 0.5], [0.0; 2]),
        ])]);
        let whole = SpriteSelection {
            block: SequenceBlock::Processed,
            sequence: 0,
            frame: None,
        };
        assert_eq!(selection_image(&definition, whole, 3), Some(3));
        assert_eq!(selection_image(&definition, whole, 0), Some(2));
        let second = SpriteSelection {
            frame: Some(1),
            ..whole
        };
        assert_eq!(selection_image(&definition, second, 0), Some(3));
    }

    #[test]
    fn a_selection_an_edit_took_away_is_dropped() {
        let definition = header(vec![sequence(vec![sprite(0, [0.0, 1.0, 0.0, 1.0], [0.0; 2])])]);
        let in_range = SpriteSelection {
            block: SequenceBlock::Processed,
            sequence: 0,
            frame: Some(0),
        };
        assert!(selection_exists(&definition, in_range));
        assert!(!selection_exists(&definition, SpriteSelection { frame: Some(1), ..in_range }));
        assert!(!selection_exists(&definition, SpriteSelection { sequence: 1, ..in_range }));
        assert!(!selection_exists(
            &definition,
            SpriteSelection {
                block: SequenceBlock::Manual,
                ..in_range
            }
        ));
    }

    /// The bitmap preview drawn headless over a decoded image and its
    /// sequences, with a pointer that moves as a real one does.
    struct Canvas {
        ctx: egui::Context,
        time: f64,
        preview: BitmapPreviewState,
        definition: BitmapHeader,
        image_count: usize,
        /// The canvas's rect, from the last frame.
        canvas: Rect,
        pointer: Pos2,
    }

    impl Canvas {
        fn new(definition: BitmapHeader, image_count: usize) -> Self {
            let mut canvas = Self {
                ctx: egui::Context::default(),
                time: 0.0,
                preview: BitmapPreviewState::default(),
                definition,
                image_count,
                canvas: Rect::NOTHING,
                pointer: Pos2::ZERO,
            };
            canvas.decoded();
            canvas.frame(Vec::new());
            canvas.frame(Vec::new());
            canvas
        }

        /// A 256 × 256 decode of the shown image lands.
        fn decoded(&mut self) {
            self.preview.decoded = Some(Ok(BitmapPageLevel {
                width: 256,
                height: 256,
                image_count: self.image_count,
                mip_count: 1,
                format_name: "a8r8g8b8".to_owned(),
                type_name: "2D texture".to_owned(),
                image: PageImageHandle::new(PageImage::Rgba {
                    size: [256, 256],
                    bytes: vec![128; 256 * 256 * 4].into(),
                }),
                stored: None,
            }));
            self.preview.decoded_for = Some((self.preview.image_index, self.preview.mip_index));
        }

        fn frame(&mut self, events: Vec<egui::Event>) {
            self.time += 1.0 / 60.0;
            let (ctx, preview, definition) = (self.ctx.clone(), &mut self.preview, &self.definition);
            let output = crate::app::run_ui_test(
                &self.ctx,
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1200.0, 700.0))),
                    time: Some(self.time),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        draw_bitmap_preview_data(ui, &ctx, preview, true, "Bitmap", Some(definition));
                    });
                },
            );
            let fill = self.preview.bg.color();
            if let Some(canvas) = output
                .shapes
                .iter()
                .filter_map(|clipped| match &clipped.shape {
                    egui::Shape::Rect(rect) if rect.fill == fill => Some(rect.rect),
                    _ => None,
                })
                .max_by(|a, b| a.area().total_cmp(&b.area()))
            {
                self.canvas = canvas;
            }
        }

        /// Where `uv` of the shown image is on screen.
        fn at(&self, uv: [f32; 2]) -> Pos2 {
            let size = Vec2::splat(256.0) * self.preview.zoom;
            let image = Rect::from_center_size(self.canvas.center() + self.preview.pan, size);
            uv_on_screen(image, uv)
        }

        /// The pointer slides to `to` over three frames.
        fn slide(&mut self, to: Pos2) {
            let from = self.pointer;
            for step in 1..=3 {
                let at = from + (to - from) * (step as f32 / 3.0);
                self.frame(vec![egui::Event::PointerMoved(at)]);
            }
            self.pointer = to;
        }

        fn button(&mut self, pressed: bool) {
            self.frame(vec![egui::Event::PointerButton {
                pos: self.pointer,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::default(),
            }]);
        }

        fn click(&mut self, at: Pos2) {
            self.slide(at);
            self.button(true);
            self.button(false);
            self.frame(Vec::new());
        }
    }

    fn two_quarters() -> BitmapHeader {
        header(vec![
            sequence(vec![sprite(0, [0.0, 0.5, 0.0, 0.5], [0.25, 0.25])]),
            sequence(vec![
                sprite(0, [0.5, 1.0, 0.5, 1.0], [0.25, 0.25]),
                sprite(1, [0.0, 0.5, 0.0, 0.5], [0.25, 0.25]),
            ]),
        ])
    }

    #[test]
    fn clicking_a_sprite_on_the_canvas_selects_it() {
        let mut canvas = Canvas::new(two_quarters(), 2);
        assert!(canvas.canvas.is_positive(), "no canvas drawn");
        canvas.click(canvas.at([0.75, 0.75]));
        assert_eq!(
            canvas.preview.sprite_selection,
            Some(SpriteSelection {
                block: SequenceBlock::Processed,
                sequence: 1,
                frame: Some(0),
            })
        );
        canvas.click(canvas.at([0.25, 0.25]));
        assert_eq!(
            canvas.preview.sprite_selection.map(|selection| (selection.sequence, selection.frame)),
            Some((0, Some(0)))
        );
    }

    #[test]
    fn dragging_across_a_sprite_pans_and_selects_nothing() {
        let mut canvas = Canvas::new(two_quarters(), 2);
        let start = canvas.at([0.75, 0.75]);
        canvas.slide(start);
        canvas.button(true);
        canvas.slide(start + Vec2::new(60.0, 40.0));
        canvas.button(false);
        canvas.frame(Vec::new());
        assert_eq!(canvas.preview.sprite_selection, None);
    }

    #[test]
    fn a_sprite_on_another_image_moves_there_and_stays_selected_through_the_decode() {
        let mut canvas = Canvas::new(two_quarters(), 2);
        apply_selection(
            &mut canvas.preview,
            &canvas.definition.clone(),
            Some(SpriteSelection {
                block: SequenceBlock::Processed,
                sequence: 1,
                frame: Some(1),
            }),
            2,
        );
        assert_eq!(canvas.preview.image_index, 1);
        // Image 0 stays on screen, and drawn for, until image 1 lands.
        canvas.frame(Vec::new());
        assert_eq!(canvas.preview.decoded_for, Some((0, 0)));
        assert!(canvas.preview.decoded.is_some());
        canvas.decoded();
        canvas.frame(Vec::new());
        assert_eq!(canvas.preview.image_index, 1);
        assert_eq!(
            canvas.preview.sprite_selection.map(|selection| (selection.sequence, selection.frame)),
            Some((1, Some(1)))
        );
        // On image 1 only that sprite is there: a click on the other quarter
        // finds nothing and leaves the selection be.
        canvas.click(canvas.at([0.75, 0.75]));
        assert_eq!(
            canvas.preview.sprite_selection.map(|selection| (selection.sequence, selection.frame)),
            Some((1, Some(1)))
        );
    }

    #[test]
    fn playing_steps_through_the_sequence_and_a_pick_stops_it() {
        let mut canvas = Canvas::new(two_quarters(), 2);
        canvas.preview.sprite_selection = Some(SpriteSelection {
            block: SequenceBlock::Processed,
            sequence: 1,
            frame: Some(0),
        });
        canvas.preview.sprite_view.playback_fps = 10;
        canvas.preview.sprite_playback = Some(SpritePlayback {
            started: canvas.time,
            frame: 0,
        });
        // A tenth of a second on, the second sprite, on the second image.
        for _ in 0..7 {
            canvas.frame(Vec::new());
        }
        assert_eq!(canvas.preview.sprite_selection.and_then(|selection| selection.frame), Some(1));
        assert_eq!(canvas.preview.image_index, 1);
        canvas.decoded();
        canvas.frame(Vec::new());
        canvas.click(canvas.at([0.25, 0.25]));
        assert_eq!(canvas.preview.sprite_playback, None);
        assert_eq!(
            canvas.preview.sprite_selection.map(|selection| (selection.sequence, selection.frame)),
            Some((1, Some(1)))
        );
    }

    /// With `BLAM_TEST_HCEEK`: a real sheet opens with its sequences, read
    /// once per revision; picking a sprite on its second page reads that page
    /// and the footer measures it; and an edit that removes the selected
    /// sequence drops the selection and leaves the picture as it is.
    #[test]
    fn kit_sheet_selects_across_pages_and_forgets_an_edited_away_sequence() {
        let tags = crate::core::test_kits::hceek_tags();
        let path = tags.join("ui/hud/bitmaps/combined/hud_msg_icons.bitmap");
        if !path.is_file() {
            eprintln!("skipping: set BLAM_TEST_HCEEK to a Halo CE kit's tags folder");
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut tag = crate::core::source::read_tag_at_path(
            &path,
            Some(crate::core::game::GameId::HaloCe),
            Some(&definitions),
            u32::from_be_bytes(*b"bitm"),
        )
        .unwrap();
        const NAME: &str = "ui\\hud\\bitmaps\\combined\\hud_msg_icons";
        let entry = crate::core::source::TagEntry {
            key: "tag:hud_msg_icons".to_owned(),
            display_path: NAME.to_owned(),
            group_tag: u32::from_be_bytes(*b"bitm"),
            group_name: None,
            location: crate::core::source::TagEntryLocation::Monolithic {
                name: NAME.to_owned(),
                group_tag: u32::from_be_bytes(*b"bitm"),
            },
        };
        let documents = |tag: &TagFile| test_kits::documents(GameId::HaloCe, vec![(b"bitm", NAME, tag.clone())]);
        let mut preview = BitmapPreviewState::default();

        let ctx = egui::Context::default();
        let mut texts = Vec::new();
        let frame = |preview: &mut BitmapPreviewState, kit: &TagKit, revision: u64, texts: &mut Vec<String>| {
            let output = crate::app::run_ui_test(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1400.0, 800.0))),
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        super::super::bitmap::draw_bitmap_preview(ui, &ctx, Some(kit), &entry, preview, (1, revision));
                    });
                },
            );
            *texts = output
                .shapes
                .iter()
                .filter_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                    _ => None,
                })
                .collect();
        };
        let settle = |preview: &mut BitmapPreviewState, kit: &TagKit, revision: u64, texts: &mut Vec<String>| {
            frame(preview, kit, revision, texts);
            while preview.wait_for_page() {
                frame(preview, kit, revision, texts);
            }
        };
        let kit = documents(&tag);
        settle(&mut preview, &kit, 0, &mut texts);
        assert_eq!(preview.image_index, 0);
        let first = tag_sequences(&mut preview).expect("a sprite sheet");
        assert_eq!(first.sequences.len(), 25);

        // Sequence 7's sprite is on the second page: 378 × 166 at the
        // origin of a 512 × 512 image, hanging from (189, 109).
        apply_selection(
            &mut preview,
            &first,
            Some(SpriteSelection {
                block: SequenceBlock::Processed,
                sequence: 7,
                frame: Some(0),
            }),
            4,
        );
        assert_eq!(preview.image_index, 1);
        // The first page stays on screen while the second is read.
        frame(&mut preview, &kit, 0, &mut texts);
        assert!(preview.decoded.is_some(), "the panel blanked while the next page was read");
        assert!(!texts.iter().any(|text| text == "Decoding…"), "{texts:?}");
        settle(&mut preview, &kit, 0, &mut texts);
        assert_eq!(preview.decoded_for, Some((1, 0)));
        let again = tag_sequences(&mut preview).unwrap();
        assert!(Arc::ptr_eq(&first, &again), "made again from the same version of the tag");
        assert!(
            texts.iter().any(|text| text.contains(
                "Sequence 7  ·  sprite 0  ·  378 × 166 at (0, 0)  ·  registration (189, 109)  ·  image 1"
            )),
            "{texts:?}"
        );

        // Remove the last sequence and select it first: the next revision
        // drops the selection with it, and shows the picture it had.
        preview.sprite_selection = Some(SpriteSelection {
            block: SequenceBlock::Processed,
            sequence: 24,
            frame: Some(0),
        });
        let shown = |preview: &BitmapPreviewState| match &preview.decoded {
            Some(Ok(level)) => level.image.number(),
            _ => panic!("no picture on show"),
        };
        let before = shown(&preview);
        let mut root = tag.root_mut();
        let mut field = root.field_mut("sequences").unwrap();
        field.as_block_mut().unwrap().delete_element(24).unwrap();
        settle(&mut preview, &documents(&tag), 1, &mut texts);
        let edited = tag_sequences(&mut preview).unwrap();
        assert_eq!(edited.sequences.len(), 24);
        assert_eq!(preview.sprite_selection, None);
        assert_eq!(shown(&preview), before, "an edit beside the pixels decoded them again");
    }

    #[test]
    fn the_footer_measures_a_sprite_in_pixels() {
        let definition = header(vec![sequence(vec![sprite(1, [0.0, 0.25, 0.5, 1.0], [0.125, 0.25])])]);
        let selection = SpriteSelection {
            block: SequenceBlock::Processed,
            sequence: 0,
            frame: Some(0),
        };
        assert_eq!(
            selection_summary(&definition, selection, 512, 256).as_deref(),
            Some("Sequence 0  ·  sprite 0  ·  128 × 128 at (0, 128)  ·  registration (64, 192)  ·  image 1")
        );
    }
}
