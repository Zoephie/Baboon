//! The one cache of recoloured icon textures: button icons, tag icons, tiny
//! game icons, the close button and the selection controls, each keyed by
//! what it was drawn from, its colour and its size in pixels.
//!
//! The cache rasterises each SVG itself and owns the texture made from it, so
//! a texture lives as long as its entry. No icon goes through egui's image
//! loaders: they kept a copy of the bytes, the decoded image and the texture
//! of every URI they were handed, and an icon's URI carried its colours, so
//! each colour a theme was ever drawn in stayed for the session. Keeping only
//! the id of a texture a loader made was no answer either: the loader frees
//! an SVG's sizes that were not asked for in the last pass once a URI has
//! two, and a cached id never asks again, so the icon painted nothing.
//!
//! An entry not painted for [`UNUSED_PASSES`] passes is swept out on the next
//! miss, so sizes left behind by a zoom or a monitor change do not pile up,
//! and `recoloured_icons` empties the cache once a theme change settles, so
//! a colour dragged in the Theme Editor does not keep a set per step.

use super::button_icons::ButtonIcon;
use super::selection_art::SelectionState;
use eframe::egui;
use egui::Color32;
use std::collections::HashMap;

/// What an icon's SVG is made from, beside its colour: the artwork, and any
/// other colour or state written into it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum IconId {
    /// A button icon with its ink in the key's colour and its own colours
    /// darkened against `backdrop` (light mode only).
    Button { icon: ButtonIcon, backdrop: Option<Color32> },
    /// A button icon entirely in the key's colour, its own colours included.
    ButtonMono(ButtonIcon),
    /// A tag icon, by name, with `currentColor` in the key's colour and its
    /// own colours darkened against `backdrop` (light mode only).
    Tag { name: &'static str, backdrop: Option<[u8; 3]> },
    /// A tag icon as drawn, needing no colour.
    TagAsDrawn(&'static str),
    /// A tag icon drawn all in the key's colour.
    TagIn(&'static str),
    /// A game's tiny engine icon, by name, on a dark or a light disc.
    TinyGame { name: &'static str, dark: bool },
    /// The tab close mark, hovered or not.
    Close { hovered: bool },
    /// A checkbox or radio glyph, its foreground in the key's colour.
    Selection {
        state: SelectionState,
        hovered: bool,
        well: Color32,
        accent: Color32,
    },
}

/// An icon, the colour written into it and its size in pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct IconKey {
    pub(super) id: IconId,
    pub(super) color: Color32,
    pub(super) pixels: [u32; 2],
}

/// Passes an icon texture may go unpainted before a miss sweeps it out.
const UNUSED_PASSES: u64 = 600;

/// A cached texture, the source size egui's own loader would have reported
/// for it, and the pass it was last asked for in.
#[derive(Clone)]
struct Entry {
    texture: egui::TextureHandle,
    source_size: egui::Vec2,
    last_used: u64,
}

/// The textures of recoloured icons, kept in the egui context whose textures
/// they are.
#[derive(Clone, Default)]
struct IconTextures(HashMap<IconKey, Entry>);

fn cache_id() -> egui::Id {
    egui::Id::unique("baboon_icon_textures")
}

/// The texture of `key`, rasterised from `svg` the first time it is asked
/// for. Icons are painted on every frame, a dozen to a block header, so a hit
/// is a lookup of a small key; `svg` runs only on a miss.
pub(super) fn icon_texture(
    ctx: &egui::Context,
    key: IconKey,
    svg: impl FnOnce() -> String,
) -> egui::load::SizedTexture {
    let pass = crate::app::ui_kit::frame_pass(ctx);
    let cached = ctx.data_mut(|data| {
        let entry = data.get_temp_mut_or_default::<IconTextures>(cache_id()).0.get_mut(&key)?;
        entry.last_used = pass;
        Some(egui::load::SizedTexture::new(entry.texture.id(), entry.source_size))
    });
    if let Some(cached) = cached {
        return cached;
    }
    // A broken SVG paints nothing, as egui's loader painted nothing for it,
    // but still takes its entry so it is not rasterised again every frame.
    let image = rasterize(svg().as_bytes(), key.pixels).unwrap_or_else(|_| {
        egui::ColorImage::filled([1, 1], Color32::TRANSPARENT).with_source_size(egui::Vec2::splat(16.0))
    });
    let source_size = image.source_size();
    let texture = ctx.load_texture(format!("baboon_icon/{key:?}"), image, egui::TextureOptions::default());
    let sized = egui::load::SizedTexture::new(texture.id(), source_size);
    ctx.data_mut(|data| {
        let textures = &mut data.get_temp_mut_or_default::<IconTextures>(cache_id()).0;
        textures.retain(|_, entry| pass <= entry.last_used + UNUSED_PASSES);
        textures.insert(key, Entry { texture, source_size, last_used: pass });
    });
    sized
}

/// `svg` rasterised at exactly `pixels`, as egui's SVG loader rasterises it
/// for `Image::paint_at`.
pub(super) fn rasterize(svg: &[u8], pixels: [u32; 2]) -> Result<egui::ColorImage, String> {
    let [width, height] = pixels;
    egui_extras::image::load_svg_bytes_with_size(
        svg,
        egui::load::SizeHint::Size { width, height, maintain_aspect_ratio: false },
        &Default::default(),
    )
}

/// Paints the icon `id` in `color` into `rect`, multiplied by `tint`, as
/// `egui::Image::paint_at` would: the rect rounded to pixels and the SVG
/// rasterised at exactly that pixel size.
pub(super) fn paint_icon(
    ui: &egui::Ui,
    id: IconId,
    color: Color32,
    rect: egui::Rect,
    tint: Color32,
    svg: impl FnOnce() -> String,
) {
    use egui::emath::GuiRounding as _;
    let pixels_per_point = ui.pixels_per_point();
    let rect = rect.round_to_pixels(pixels_per_point);
    let pixels = (pixels_per_point * rect.size()).round();
    let key = IconKey { id, color, pixels: [pixels.x as u32, pixels.y as u32] };
    let texture = icon_texture(ui.ctx(), key, svg);
    let uv = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
    ui.painter().image(texture.id, rect, uv, tint);
}

/// The icon `id` in `color` as an image, rasterised for `size` points at the
/// display's scale, as egui's loader rasterised an image fitted to that size.
/// The image's fit is left to the caller.
pub(super) fn icon_image(
    ctx: &egui::Context,
    id: IconId,
    color: Color32,
    size: f32,
    svg: impl FnOnce() -> String,
) -> egui::Image<'static> {
    let pixels = (size * ctx.pixels_per_point()).round().max(1.0) as u32;
    let key = IconKey { id, color, pixels: [pixels; 2] };
    egui::Image::new(icon_texture(ctx, key, svg))
}

/// Drops every cached icon texture, for a theme that changed colours. Each is
/// keyed by its colour, so after a change none would be asked for again, yet
/// each stayed until [`UNUSED_PASSES`] passes without use swept it out.
pub(super) fn clear(ctx: &egui::Context) {
    ctx.data_mut(|data| data.remove::<IconTextures>(cache_id()));
}

/// The textures the cache holds, by key.
#[cfg(test)]
pub(super) fn cached(ctx: &egui::Context) -> Vec<(IconKey, egui::TextureId)> {
    ctx.data(|data| {
        data.get_temp::<IconTextures>(cache_id())
            .map(|textures| textures.0.iter().map(|(key, entry)| (*key, entry.texture.id())).collect())
            .unwrap_or_default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(color: Color32, pixels: u32) -> IconKey {
        IconKey { id: IconId::Close { hovered: false }, color, pixels: [pixels; 2] }
    }

    fn close_svg() -> String {
        include_root_str!("assets/Button Icons/Close.svg").replace("currentColor", "#ffffff")
    }

    /// Each key is rasterised once, a new colour or size is its own entry,
    /// and emptying the cache frees what it held.
    #[test]
    fn an_icon_is_rasterised_once_per_colour_and_size() {
        let ctx = egui::Context::default();
        let mut made = 0;
        let mut ids = Vec::new();
        for _ in 0..3 {
            ids.push(icon_texture(&ctx, key(Color32::WHITE, 16), || {
                made += 1;
                close_svg()
            }).id);
        }
        ids.dedup();
        assert_eq!((made, ids.len()), (1, 1));
        icon_texture(&ctx, key(Color32::BLACK, 16), close_svg);
        icon_texture(&ctx, key(Color32::WHITE, 32), close_svg);
        assert_eq!(cached(&ctx).len(), 3);
        let held = ctx.tex_manager().read().num_allocated();
        clear(&ctx);
        assert!(cached(&ctx).is_empty());
        assert_eq!(ctx.tex_manager().read().num_allocated(), held - 3, "the cache owned its textures");
    }

    /// The texture is the SVG rasterised at the key's pixels, with the
    /// artwork's own size as its source size, as egui's loader made it.
    #[test]
    fn a_texture_is_the_svg_at_the_keys_pixels() {
        let ctx = egui::Context::default();
        let texture = icon_texture(&ctx, key(Color32::WHITE, 24), close_svg);
        assert_eq!(texture.size, egui::Vec2::splat(16.0));
        let meta = ctx.tex_manager().read().meta(texture.id).cloned().unwrap();
        assert_eq!(meta.resolution, [24, 24]);
        assert_eq!(rasterize(close_svg().as_bytes(), [24, 24]).unwrap().resolution(), [24, 24]);
    }

    /// Icons drawn in many colours, as a colour dragged in the Theme Editor
    /// draws them, keep a bounded number of textures: the cache empties once
    /// the theme settles, and egui frees what it held.
    #[test]
    fn many_colours_keep_a_bounded_number_of_textures() {
        let ctx = egui::Context::default();
        let before = ctx.tex_manager().read().num_allocated();
        let mut most = 0;
        for step in 0..300_u32 {
            let color = Color32::from_rgb(step as u8, (step / 256) as u8, 7);
            icon_texture(&ctx, key(color, 16), close_svg);
            super::super::recoloured_icons::forget_recoloured_icons();
            super::super::recoloured_icons::forget_icon_images(&ctx);
            most = most.max(cached(&ctx).len());
        }
        assert!(most <= 121, "a drag kept {most} colourings");
        for _ in 0..20 {
            super::super::recoloured_icons::forget_icon_images(&ctx);
        }
        assert!(cached(&ctx).is_empty(), "the settled theme let the old colours go");
        assert_eq!(ctx.tex_manager().read().num_allocated(), before);
    }

    /// An entry not asked for in [`UNUSED_PASSES`] passes is swept out by
    /// the next miss.
    #[test]
    fn an_unpainted_icon_is_swept_out_by_a_later_miss() {
        let ctx = egui::Context::default();
        icon_texture(&ctx, key(Color32::WHITE, 16), close_svg);
        for _ in 0..=UNUSED_PASSES {
            let _ = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |_| {});
        }
        icon_texture(&ctx, key(Color32::BLACK, 16), close_svg);
        let keys: Vec<IconKey> = cached(&ctx).into_iter().map(|(key, _)| key).collect();
        assert_eq!(keys, vec![key(Color32::BLACK, 16)]);
    }
}
