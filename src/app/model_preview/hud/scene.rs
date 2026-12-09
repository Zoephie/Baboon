//! A laid-out HUD turned into what the GPU draws: one quad per widget, with
//! the shader, bitmap and colour and scalar inputs the game would give it.

use std::collections::HashMap;
use std::sync::Arc;

use blam_tags::bitmap::{Bitmap, BitmapDefinition};

use super::layout::{Affine, GameStates, curvature_basis, default_external, lay_out, safe_area};
use super::read::{Curvature, HudDefinition, HudGlobals, Render, ScreenMode, WidgetKind};
use crate::app::model_preview::gen3::materials::{Gen3Bitmap, read_gen3_bitmap};
use crate::app::model_preview::gen3::shaders::Gen3Pass;
use crate::app::model_preview::load::TagReader;
use crate::core::shader_translate::SamplerKind;

/// The image a bitmap widget shows and the part of it its sprite covers.
#[derive(Clone)]
pub(crate) struct WidgetImage {
    /// `path` and image index: what the texture is kept under.
    pub(crate) key: (String, usize),
    pub(crate) bitmap: Gen3Bitmap,
    /// The texture coordinates' scale (xy) and offset (zw).
    pub(crate) uv: [f32; 4],
    /// The sprite's size in texels, which is its size on the virtual screen.
    pub(crate) size: [f32; 2],
}

/// The image of `sequence` in the bitmap at `path`: its first sprite where
/// it has sprites, else its first image whole.
pub(crate) fn widget_image(reader: &TagReader, path: &str, sequence: usize) -> Option<WidgetImage> {
    let tag = reader.load(path, "bitmap", *b"bitm").ok()?;
    let definition = BitmapDefinition::from_tag(&tag);
    let found = definition.sequences.get(sequence);
    let sprite = found.and_then(|sequence| sequence.sprites.first());
    let index = match (sprite, found) {
        (Some(sprite), _) => usize::try_from(sprite.bitmap_index).ok()?,
        (None, Some(sequence)) => usize::try_from(sequence.first_bitmap_index).unwrap_or(0),
        (None, None) => 0,
    };
    let stored = Bitmap::new(&tag).ok()?;
    let image = stored.image(index)?;
    let (width, height) = (image.width() as f32, image.height() as f32);
    let [left, right, top, bottom] = sprite.map_or([0.0, 1.0, 0.0, 1.0], |sprite| sprite.rect());
    let bitmap = read_gen3_bitmap(reader, path, i16::try_from(index).ok()?, SamplerKind::Texture2D)?;
    Some(WidgetImage {
        key: (path.to_owned(), index),
        bitmap,
        uv: [right - left, bottom - top, left, top],
        size: [(right - left) * width, (bottom - top) * height],
    })
}

/// How a quad blends over what is under it (`render_blend_mode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Blend {
    Opaque,
    Additive,
    Multiply,
    DoubleMultiply,
    PremultipliedAlpha,
    Alpha,
}

impl Blend {
    fn of(name: &str) -> Self {
        match name {
            "opaque" => Self::Opaque,
            "additive" => Self::Additive,
            "multiply" => Self::Multiply,
            "double multiply" => Self::DoubleMultiply,
            "pre multiplied alpha" => Self::PremultipliedAlpha,
            _ => Self::Alpha,
        }
    }
}

/// One quad to draw.
#[derive(Clone)]
pub(crate) struct HudQuad {
    pub(crate) collection: usize,
    pub(crate) widget: usize,
    /// The widget's shader file, which keys its program.
    pub(crate) file: String,
    pub(crate) pass: Arc<Gen3Pass>,
    pub(crate) image: Option<WidgetImage>,
    /// Where its sprite lands on the virtual screen.
    pub(crate) transform: Affine,
    /// Its animation's fade.
    pub(crate) alpha: f32,
    pub(crate) colors: [[f32; 4]; 6],
    pub(crate) scalars: [f32; 6],
    pub(crate) blend: Blend,
    /// `no curvature (and on top)`: drawn flat.
    pub(crate) flat: bool,
}

/// What one frame of the HUD draws, back to front.
#[derive(Clone)]
pub(crate) struct HudScene {
    pub(crate) quads: Vec<HudQuad>,
    pub(crate) curvature: Curvature,
    pub(crate) background: [f32; 3],
}

impl HudScene {
    /// Where a point of the virtual screen lands in a picture `screen`
    /// pixels wide and high, as the HUD's vertex shader puts it: through
    /// the curvature (unless `flat`) and onto the safe area.
    pub(crate) fn project(&self, point: [f32; 2], screen: [f32; 2], flat: bool) -> [f32; 2] {
        let [width, height] = self.curvature.virtual_size;
        let (x, y) = (2.0 * point[0] / width - 1.0, 2.0 * point[1] / height - 1.0);
        let bent = if flat {
            [x, y]
        } else {
            let basis = curvature_basis(&self.curvature.points);
            let monomials = [x * x * y * y, x * x * y, x * x, x * y * y, x * y, x, y * y, y, 1.0];
            monomials.iter().zip(basis).fold([0.0, 0.0], |sum, (monomial, slot)| {
                [sum[0] + monomial * slot[0], sum[1] + monomial * slot[1]]
            })
        };
        let [left, top, area_width, area_height] = safe_area(screen, &self.curvature);
        [
            left + area_width * 0.5 * (1.0 + bent[0]),
            top + area_height * 0.5 * (1.0 + bent[1]),
        ]
    }
}

const LETTERS: [&str; 6] = ["A", "B", "C", "D", "E", "F"];

/// The value a colour output names: a custom colour, else the skin's
/// colour of that name, else white.
fn color_value(name: &str, render: &Render, globals: &HudGlobals) -> [f32; 4] {
    if let Some(letter) = name.strip_prefix("custom color ")
        && let Some(index) = LETTERS.iter().position(|known| *known == letter)
        && index < 4
    {
        return render.custom_colors[index];
    }
    globals.color(name).unwrap_or([1.0; 4])
}

/// The value a scalar output names: a custom scalar, the widget's external
/// inputs as [`default_external`] reads them, an animation as 1 and the
/// flash off.
fn scalar_value(name: &str, render: &Render, externals: [f32; 2]) -> f32 {
    if let Some(letter) = name.strip_prefix("custom scalar ")
        && let Some(index) = LETTERS.iter().position(|known| *known == letter)
        && index < 4
    {
        return render.custom_scalars[index];
    }
    match name {
        "zero" | "flash animation" => 0.0,
        "external input A" => externals[0],
        "external input B" => externals[1],
        _ => 1.0,
    }
}

/// The scalar outputs of `render`. A full external input counts against a
/// maximum in output E (a meter's rounds, say), so where E is more than 1
/// it reads as that maximum.
fn scalars(render: &Render, externals: [f32; 2]) -> [f32; 6] {
    let mut values = render.scalar_outputs.each_ref().map(|name| scalar_value(name, render, externals));
    let maximum = values[4];
    if maximum > 1.0 {
        for (value, name) in values.iter_mut().zip(&render.scalar_outputs) {
            if name.starts_with("external input") && *value == 1.0 {
                *value = maximum;
            }
        }
    }
    values
}

/// The kit's HUD pieces a scene draws from, read once per tag revision.
pub(crate) struct HudSources<'a> {
    pub(crate) hud: &'a HudDefinition,
    pub(crate) globals: &'a HudGlobals,
    /// Each bitmap widget's image, by collection and widget.
    pub(crate) images: &'a HashMap<(usize, usize), WidgetImage>,
    /// Each shader file's pass, or why it has none.
    pub(crate) passes: &'a HashMap<String, Result<Arc<Gen3Pass>, String>>,
}

/// The scene for `mode` and `states`, over `background`, posed by the
/// widgets' animations when `animate` is on.
pub(crate) fn build_scene(
    sources: &HudSources<'_>,
    mode: ScreenMode,
    states: &GameStates,
    animate: bool,
    background: [f32; 3],
) -> HudScene {
    let HudSources { hud, globals, images, passes } = *sources;
    let curvature = globals.curvature(mode);
    let laid_out = lay_out(hud, mode, &curvature, states, animate, &|collection, widget| {
        images.get(&(collection, widget)).map(|image| image.size)
    });
    let quads = laid_out
        .into_iter()
        .filter_map(|quad| {
            let widget = &hud.collections[quad.collection].widgets[quad.widget];
            let render = widget.base.render.clone().unwrap_or_default();
            let file = globals.shader_files.get(render.shader_type)?.clone()?;
            let pass = passes.get(&file)?.as_ref().ok()?.clone();
            debug_assert!(matches!(widget.kind, WidgetKind::Bitmap { .. }));
            Some(HudQuad {
                collection: quad.collection,
                widget: quad.widget,
                file,
                pass,
                image: images.get(&(quad.collection, quad.widget)).cloned(),
                transform: quad.transform,
                alpha: quad.alpha,
                colors: render.color_outputs.each_ref().map(|name| color_value(name, &render, globals)),
                scalars: scalars(&render, widget.base.external_inputs.each_ref().map(|name| default_external(name))),
                blend: Blend::of(&render.blend),
                flat: widget.base.flat,
            })
        })
        .collect();
    HudScene {
        quads,
        curvature,
        background,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_meter_counted_in_rounds_reads_full() {
        let render = Render {
            custom_scalars: [0.0, 0.0, 0.0, 32.0],
            scalar_outputs: ["external input A", "zero", "one", "one", "custom scalar D", "one"].map(str::to_owned),
            ..Render::default()
        };
        assert_eq!(scalars(&render, [1.0, 0.0]), [32.0, 0.0, 1.0, 1.0, 32.0, 1.0]);
        // Bloom and the like stay at rest.
        assert_eq!(scalars(&render, [0.0, 0.0])[0], 0.0);
    }

    #[test]
    fn a_colour_output_reads_its_custom_colour_or_the_skin() {
        let mut render = Render::default();
        render.custom_colors[1] = [0.5, 0.25, 0.0, 1.0];
        let globals = HudGlobals {
            colors: vec![("crosshair enemy)".to_owned(), [1.0, 0.0, 0.0, 1.0])],
            ..HudGlobals::default()
        };
        assert_eq!(color_value("custom color B", &render, &globals), [0.5, 0.25, 0.0, 1.0]);
        assert_eq!(color_value("crosshair enemy", &render, &globals), [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(color_value("color animation A", &render, &globals), [1.0; 4]);
    }

    /// A flat curvature puts the virtual screen's corners on the safe
    /// area's.
    #[test]
    fn the_corners_land_on_the_safe_area() {
        let scene = HudScene {
            quads: Vec::new(),
            curvature: Curvature::flat(),
            background: [0.0; 3],
        };
        let [x, y] = scene.project([0.0, 0.0], [1000.0, 500.0], false);
        assert!((x - 50.0).abs() < 1e-3 && (y - 25.0).abs() < 1e-3, "{x} {y}");
        let [x, y] = scene.project([1280.0, 720.0], [1000.0, 500.0], false);
        assert!((x - 950.0).abs() < 1e-3 && (y - 475.0).abs() < 1e-3, "{x} {y}");
    }
}
