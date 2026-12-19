//! A laid-out HUD turned into what the GPU draws: one quad per widget, with
//! the shader, bitmap and colour and scalar inputs the game would give it.

use blam_sim::render::render_blend_dx9::Dx9Blend;
use blam_tags::render_method::AlphaBlendMode;
use std::collections::HashMap;
use std::sync::Arc;

use blam_tags::bitmap::{Bitmap, BitmapDefinition};

use super::layout::{Affine, GameStates, Motion, Values, curvature_basis, lay_out, safe_area, still_moving};
use super::read::{Layer, Curvature, HudDefinition, HudGlobals, Render, ScreenMode};
use blam_sim::bitmaps::bitmap_images::Gen3Bitmap;

/// Image `index` of the bitmap at `path`, as a HUD widget samples it: the
/// engine's decode, kept once per load. The GPU takes the bitmap's own
/// blocks at their whole size where it has them (`gpu::upload_stored`).
pub(crate) fn read_hud_bitmap(reader: &TagReader, path: &str, index: i16) -> Option<Gen3Bitmap> {
    reader.read_gen3_bitmap(path, index, blam_tags::bitmap::SamplerKind::Texture2D)
}
use blam_sim::bitmaps::bitmap_images::Image;
use super::pass::HudPass;
use crate::app::model_preview::load::TagReader;

/// The image a bitmap widget shows and the part of it its sprite covers.
#[derive(Clone)]
pub(crate) struct WidgetImage {
    /// The decoded image: the GPU keeps its texture by this `Arc`.
    pub(crate) bitmap: Gen3Bitmap,
    /// The texture coordinates' scale (xy) and offset (zw).
    pub(crate) uv: [f32; 4],
    /// Its size on the virtual screen: the sprite's size in texels, or a
    /// half or third of it in a bitmap made double or triple sized (as the
    /// HUD's meters and reticles are, to stay sharp as they grow).
    pub(crate) size: [f32; 2],
    /// What its origin reaches across: its size, less the sheet's
    /// `sprite spacing` on each side for a sprite cut from a sheet.
    pub(crate) reach: [f32; 2],
    /// For a meter's ticks, numbered in the bitmap's blue channel, how many
    /// whole ones it shows: the rounds it holds.
    pub(crate) meter_rounds: Option<u32>,
}

/// How many rounds a meter's image shows: its highest tick number (its
/// blue value, 1 to 255) among ticks lying wholly inside its part of the
/// bitmap. A tick the crop cuts through is not one of them.
pub(crate) fn meter_rounds(image: &WidgetImage) -> Option<u32> {
    let Image::Flat(texture) = image.bitmap.0.as_ref() else {
        return None;
    };
    let (width, height) = (texture.width, texture.height);
    let [scale_x, scale_y, left, top] = image.uv;
    let span = |from: f32, to: f32, size: usize| {
        let start = ((from * size as f32).round().max(0.0) as usize).min(size);
        let end = (((from + to) * size as f32).round().max(0.0) as usize).clamp(start, size);
        (start, end)
    };
    let (x0, x1) = span(left, scale_x, width);
    let (y0, y1) = span(top, scale_y, height);
    let mut whole = [true; 256];
    let mut seen = [false; 256];
    for y in y0..y1 {
        for x in x0..x1 {
            let texel = &texture.rgba[(y * width + x) * 4..][..4];
            let (blue, alpha) = (usize::from(texel[2]), texel[3]);
            if blue == 0 || alpha == 0 {
                continue;
            }
            seen[blue] = true;
            if x == x0 || x + 1 == x1 {
                whole[blue] = false;
            }
        }
    }
    (1..256).rev().find(|&tick| seen[tick] && whole[tick]).map(|tick| tick as u32)
}

/// The image of `sequence` in the bitmap at `path`: the `manual` pixels of
/// it when given, else its first sprite where it has sprites, else its
/// first image whole.
pub(crate) fn widget_image(
    reader: &TagReader,
    path: &str,
    sequence: usize,
    manual: Option<[f32; 4]>,
) -> Option<WidgetImage> {
    widget_frame(reader, path, sequence, 0, manual)
}

/// Frame `frame` of a widget's sequence, or `None` where the sequence has
/// no such frame. Halo 2 keeps an Elite's version of a plate as a
/// sequence's second frame, beside the Chief's.
pub(crate) fn widget_frame(
    reader: &TagReader,
    path: &str,
    sequence: usize,
    frame: usize,
    manual: Option<[f32; 4]>,
) -> Option<WidgetImage> {
    let tag = reader.load(path, "bitmap", *b"bitm").ok()?;
    let definition = BitmapDefinition::from_tag(&tag);
    // A bitmap made double or triple sized, to stay sharp as it grows,
    // draws at a half or a third of its texels; manual coordinates count
    // in those smaller units.
    let sized = |flag| super::read::has_flag(tag.root(), "Flags", flag);
    let texels_per_unit = if sized("bitmap is triple sized") {
        3.0
    } else if sized("bitmap is double sized")
        || super::read_h2::is_half_sized(path)
        // Halo CE's (MCC's) HUD bitmaps made at twice the size.
        || super::read::has_flag(tag.root(), "flags", "hud scale 0.5")
    {
        2.0
    } else {
        1.0
    };
    let found = definition.sequences.get(sequence);
    if frame > 0 && found.is_none_or(|sequence| frame >= sequence.frame_count()) {
        return None;
    }
    let sprite = found.and_then(|sequence| sequence.sprites.get(frame));
    let index = match (sprite, found) {
        (Some(sprite), _) => usize::try_from(sprite.bitmap_index).ok()?,
        (None, Some(sequence)) => usize::try_from(sequence.first_bitmap_index).unwrap_or(0) + frame,
        (None, None) => 0,
    };
    let stored = Bitmap::new(&tag).ok()?;
    let image = stored.image(index)?;
    let (width, height) = (image.width() as f32, image.height() as f32);
    let [left, right, top, bottom] = match manual {
        Some(rect) => {
            let [left, top, right, bottom] = rect.map(|unit| unit * texels_per_unit);
            [left / width, right / width, top / height, bottom / height]
        }
        None => sprite.map_or([0.0, 1.0, 0.0, 1.0], |sprite| sprite.rect()),
    };
    let bitmap = read_hud_bitmap(reader, path, i16::try_from(index).ok()?)?;
    let size = [(right - left) * width / texels_per_unit, (bottom - top) * height / texels_per_unit];
    // A sprite's origin reaches only across its ink, not the padding the
    // sheet keeps around it (`sprite spacing` texels a side, before the
    // bitmap's own sizing): measured in game, the DMR scope's needle and
    // the crosshair dashes. A whole bitmap reaches its edges.
    let padding = match (sprite, manual) {
        (Some(_), None) => tag.root().read_int_any("sprite spacing").map_or(0.0, |spacing| spacing as f32) * 2.0,
        _ => 0.0,
    };
    let reach = size.map(|side| (side - padding).max(0.0));
    Some(WidgetImage {
        bitmap,
        uv: [right - left, bottom - top, left, top],
        size,
        reach,
        meter_rounds: None,
    })
}

/// How the preview draws its widgets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Look {
    /// Through the kit's own HUD shaders, coloured and bent as in game.
    #[default]
    Game,
    /// Each widget's bitmap as it is, flat, as Foundation shows them.
    Bitmaps,
}

/// How a quad blends over what is under it: a Reach, Halo 3 or ODST
/// widget's `render_blend_mode` (the engine's [`AlphaBlendMode`]), or a
/// Halo 2 pass's D3D9 blend, kept whole (equation, factors and constant).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Blend {
    Opaque,
    Gen3(AlphaBlendMode),
    Dx9(Dx9Blend),
}

// A D3D9 blend holds only enums and bytes, so it compares exactly.
impl Eq for Blend {}

impl std::hash::Hash for Blend {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        std::mem::discriminant(self).hash(state);
        match self {
            Self::Opaque => {}
            Self::Gen3(mode) => mode.hash(state),
            Self::Dx9(blend) => {
                (blend.equation as u8, blend.source as u8, blend.destination as u8, blend.constant).hash(state);
            }
        }
    }
}

impl Blend {
    /// Laid over by its alpha: the Bitmaps look, CE's tints.
    pub(crate) const ALPHA: Self = Self::Gen3(AlphaBlendMode::AlphaBlend);

    /// A Halo 2 pass's `alpha-blend`, `None` where it draws opaque.
    fn of_h2(blend: Option<Dx9Blend>) -> Self {
        blend.map_or(Self::Opaque, Self::Dx9)
    }

    /// A widget's `render_blend_mode` by its option name (`"alpha blend"`):
    /// every mode the enum names, laid over by alpha where it names none.
    fn of(name: &str) -> Self {
        match name.parse::<AlphaBlendMode>() {
            Ok(AlphaBlendMode::Opaque) => Self::Opaque,
            Ok(mode) => Self::Gen3(mode),
            Err(_) => Self::ALPHA,
        }
    }
}

/// One quad to draw.
#[derive(Clone)]
pub(crate) struct HudQuad {
    pub(crate) collection: usize,
    pub(crate) widget: usize,
    /// The widget's shader file and its pass, which [`Look::Bitmaps`]
    /// draws without.
    pub(crate) shader: Option<(String, Arc<HudPass>)>,
    pub(crate) image: Option<WidgetImage>,
    /// Where its sprite lands on the virtual screen.
    pub(crate) transform: Affine,
    /// Its origin on the virtual screen.
    pub(crate) origin: [f32; 2],
    /// How far its origin reaches across its sprite: see `LaidOut::share`.
    pub(crate) share: [f32; 2],
    /// Its animation's fade.
    pub(crate) alpha: f32,
    pub(crate) colors: [[f32; 4]; 6],
    pub(crate) scalars: [f32; 6],
    pub(crate) blend: Blend,
    /// A Halo 2 pass's pixel shader constants, by register.
    pub(crate) constants: Vec<(u32, [f32; 4])>,
    /// A Halo 2 shader's own bitmaps, on the slots they sample from.
    pub(crate) maps: Option<super::read_h2::ShaderMaps>,
    /// `no curvature (and on top)`: drawn flat.
    pub(crate) flat: bool,
    /// Its animation slides it along its bitmap, which repeats across.
    pub(crate) wraps: bool,
    /// Edges that stretch out past the screen, per axis (low, high).
    pub(crate) extend: [[bool; 2]; 2],
}

/// What one frame of the HUD draws, back to front.
#[derive(Clone)]
pub(crate) struct HudScene {
    pub(crate) quads: Vec<HudQuad>,
    pub(crate) curvature: Curvature,
    pub(crate) background: [f32; 3],
    pub(crate) look: Look,
    /// A widget on screen is still playing a `time` animation, so the
    /// preview must draw again.
    pub(crate) moving: bool,
    /// Bitmaps drawn larger than their pixels show them as crisp squares,
    /// not smoothed between as the game does.
    pub(crate) crisp_pixels: bool,
}

impl HudScene {
    /// Where a point of the virtual screen lands in a picture `screen`
    /// pixels wide and high, as the HUD's vertex shader puts it: through
    /// the curvature (unless `flat`) and onto the safe area.
    pub(crate) fn project(&self, point: [f32; 2], screen: [f32; 2], flat: bool) -> [f32; 2] {
        let [width, height] = self.curvature.virtual_size;
        let (x, y) = (2.0 * point[0] / width - 1.0, 2.0 * point[1] / height - 1.0);
        let bent = if flat { [x, y] } else { self.bend([x, y]) };
        let [left, top, area_width, area_height] = safe_area(screen, &self.curvature);
        [
            left + area_width * 0.5 * (1.0 + bent[0]),
            top + area_height * 0.5 * (1.0 + bent[1]),
        ]
    }

    /// The point of the virtual screen that [`Self::project`] puts at
    /// `point` of the picture.
    pub(crate) fn unproject(&self, point: [f32; 2], screen: [f32; 2], flat: bool) -> [f32; 2] {
        let [left, top, area_width, area_height] = safe_area(screen, &self.curvature);
        let bent = [
            2.0 * (point[0] - left) / area_width.max(1e-3) - 1.0,
            2.0 * (point[1] - top) / area_height.max(1e-3) - 1.0,
        ];
        let [x, y] = if flat { bent } else { self.unbend(bent) };
        let [width, height] = self.curvature.virtual_size;
        [(x + 1.0) * 0.5 * width, (y + 1.0) * 0.5 * height]
    }

    /// Where the curvature takes a point of the safe area, -1 to 1 from
    /// edge to edge.
    pub(crate) fn bend(&self, [x, y]: [f32; 2]) -> [f32; 2] {
        let basis = curvature_basis(&self.curvature.points);
        let monomials = [x * x * y * y, x * x * y, x * x, x * y * y, x * y, x, y * y, y, 1.0];
        monomials.iter().zip(basis).fold([0.0, 0.0], |sum, (monomial, slot)| {
            [sum[0] + monomial * slot[0], sum[1] + monomial * slot[1]]
        })
    }

    /// The point the curvature takes to `target` (the inverse of
    /// [`Self::bend`]), found by Newton's method from `target` itself: a
    /// gentle curvature is near enough to flat that a few steps settle it.
    pub(crate) fn unbend(&self, target: [f32; 2]) -> [f32; 2] {
        const STEP: f32 = 1e-3;
        let mut point = target;
        for _ in 0..12 {
            let at = self.bend(point);
            let miss = [at[0] - target[0], at[1] - target[1]];
            if miss[0].abs().max(miss[1].abs()) < 1e-5 {
                break;
            }
            let along_x = self.bend([point[0] + STEP, point[1]]);
            let along_y = self.bend([point[0], point[1] + STEP]);
            let [a, c] = [(along_x[0] - at[0]) / STEP, (along_x[1] - at[1]) / STEP];
            let [b, d] = [(along_y[0] - at[0]) / STEP, (along_y[1] - at[1]) / STEP];
            let determinant = a * d - b * c;
            if determinant.abs() < 1e-6 {
                break;
            }
            point[0] -= (d * miss[0] - b * miss[1]) / determinant;
            point[1] -= (a * miss[1] - c * miss[0]) / determinant;
        }
        point
    }
}

/// How far past the virtual screen's edges a sprite is still drawn, as a
/// share of its size: the real screen reaches past the safe area the
/// virtual screen fills.
const MESH_MARGIN: f32 = 0.25;

/// The longest side, in virtual pixels, of one cell of a bent sprite's
/// mesh: fine enough that the curvature bends it smoothly.
const MESH_CELL: f32 = 24.0;

/// The triangles (three local points each, 0 to 1 across the sprite) a quad
/// placed by `transform` draws as on a virtual screen `virtual_size`
/// pixels: the part of the sprite near the screen, in cells small enough
/// to bend with the curvature (unless `flat`). Edges in `extend` (per axis,
/// low and high side) reach on out to the screen's margin, past 0 or 1,
/// where the sprite's edge pixels stretch. The curvature bends each
/// corner, so four corners alone leave a sprite's edges straight; and a
/// sprite reaching far past the screen (the boot-up's grid, 188 screens
/// wide) would put its corners where the curvature's polynomial runs wild.
pub(crate) fn quad_mesh(transform: &Affine, virtual_size: [f32; 2], flat: bool, extend: [[bool; 2]; 2]) -> Vec<[f32; 2]> {
    let [width, height] = virtual_size;
    let ([a, b, _], [c, d, _]) = (transform.x, transform.y);
    let determinant = a * d - b * c;
    // The part of the sprite over the screen and its margin, found by
    // taking the screen's corners back into the sprite.
    let (mut low, mut high) = ([0.0_f32, 0.0], [1.0_f32, 1.0]);
    if determinant.abs() > 1e-6 {
        let [origin_x, origin_y] = transform.apply([0.0, 0.0]);
        let local = |[x, y]: [f32; 2]| {
            let (x, y) = (x - origin_x, y - origin_y);
            [(d * x - b * y) / determinant, (a * y - c * x) / determinant]
        };
        let (margin_x, margin_y) = (width * MESH_MARGIN, height * MESH_MARGIN);
        let corners = [
            [-margin_x, -margin_y],
            [width + margin_x, -margin_y],
            [-margin_x, height + margin_y],
            [width + margin_x, height + margin_y],
        ]
        .map(local);
        for axis in 0..2 {
            let least = corners.iter().map(|corner| corner[axis]).fold(f32::INFINITY, f32::min);
            let most = corners.iter().map(|corner| corner[axis]).fold(f32::NEG_INFINITY, f32::max);
            low[axis] = if extend[axis][0] { least.min(0.0) } else { least.max(0.0) };
            high[axis] = if extend[axis][1] { most.max(1.0) } else { most.min(1.0) };
        }
        if low[0] >= high[0] || low[1] >= high[1] {
            return Vec::new();
        }
    }
    // Where cells break along each axis: at the sprite's own edges where it
    // stretches past them, so the stretched part holds its edge pixels
    // (texture coordinates are held to the sprite per point, and would
    // otherwise smear the sprite across a cell reaching past it), then in
    // cells short enough to bend with the curvature.
    let breaks = |axis: usize| {
        let along = if axis == 0 { [a, c] } else { [b, d] };
        let per_unit = along[0].hypot(along[1]);
        let mut edges = vec![low[axis]];
        edges.extend([0.0, 1.0].into_iter().filter(|&edge| edge > low[axis] && edge < high[axis]));
        edges.push(high[axis]);
        let mut points = vec![low[axis]];
        for pair in edges.windows(2) {
            let cells =
                if flat { 1 } else { ((per_unit * (pair[1] - pair[0]) / MESH_CELL).ceil() as usize).clamp(1, 64) };
            points.extend((1..=cells).map(|cell| pair[0] + (pair[1] - pair[0]) * cell as f32 / cells as f32));
        }
        points
    };
    let (across, down) = (breaks(0), breaks(1));
    let mut triangles = Vec::with_capacity((across.len() - 1) * (down.len() - 1) * 6);
    for rows in down.windows(2) {
        for columns in across.windows(2) {
            let corners =
                [[columns[0], rows[0]], [columns[1], rows[0]], [columns[0], rows[1]], [columns[1], rows[1]]];
            triangles.extend([corners[0], corners[1], corners[2], corners[2], corners[1], corners[3]]);
        }
    }
    triangles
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
/// inputs as the preview's values have them, an animation as 1 and the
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

/// The scalar outputs of `render`. An external input counts against a
/// maximum in output E (a meter's rounds, or 255 for the energy weapons'
/// heat), so where E is more than 1 its share, 0 to 1, reads as that share
/// of the maximum.
/// A meter's scalars with its fill (A over E) counted in rounds, for a
/// meter the game feeds round counts but whose E holds no maximum here
/// (Reach's tags set it `zero`; Halo 3's and ODST's lists have no `zero`,
/// so theirs reads external input A, a share no more than 1): its
/// value (0 to 1) fills that share of the `rounds` its ticks number, as
/// `chud_meter` compares each tick's blue value, n / 255, with A / E.
///
/// `chud_meter_shield` compares each tick's blue value, n, with A and B
/// themselves: ticks up to B (the shield before its recent damage) fill,
/// and those past A (the shield now) flash. Its value and recent damage (0
/// to 1) count in ticks the same way, B as the shield plus its damage.
fn meter_scalars(mut values: [f32; 6], file: Option<&str>, rounds: Option<u32>) -> [f32; 6] {
    let Some(rounds) = rounds.map(|rounds| rounds as f32) else {
        return values;
    };
    let ticks = |share: f32| (share.clamp(0.0, 1.0) * rounds).round() + 0.5;
    match file {
        Some("chud_meter") if values[4] <= 1.0 => {
            values[0] = ticks(values[0]);
            values[4] = 255.0;
        }
        Some("chud_meter_shield") => {
            let shield = values[0];
            values[0] = ticks(shield);
            values[1] = ticks(shield + values[1]);
        }
        _ => {}
    }
    values
}

/// A widget's scalar outputs A to F, from its render data and its
/// external inputs' values.
pub(crate) fn scalars(render: &Render, externals: [f32; 2]) -> [f32; 6] {
    let mut values = render.scalar_outputs.each_ref().map(|name| scalar_value(name, render, externals));
    let maximum = values[4];
    if maximum > 1.0 {
        for (value, name) in values.iter_mut().zip(&render.scalar_outputs) {
            if name.starts_with("external input") {
                *value *= maximum;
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
    /// A Halo 2 widget's Elite version (its sequence's second frame), drawn
    /// in its place while `hud_elite` is on.
    pub(crate) elite_images: &'a HashMap<(usize, usize), WidgetImage>,
    /// Each text widget's string, written out, for this frame's values.
    pub(crate) texts: &'a HashMap<(usize, usize), WidgetImage>,
    /// Each shader file's pass, or why it has none.
    pub(crate) passes: &'a HashMap<String, Result<Arc<HudPass>, String>>,
    /// Each Halo 2 widget's shading, by collection and widget.
    pub(crate) h2_shading: &'a HashMap<(usize, usize), Arc<super::read_h2::H2Shading>>,
    /// Halo 2 widgets distorting the world behind, with no shading here.
    pub(crate) h2_screen_readers: &'a std::collections::HashSet<(usize, usize)>,
}

/// What a scene is drawn for: the screen mode, game state and values, and
/// how it looks.
pub(crate) struct SceneSettings<'a> {
    pub(crate) mode: ScreenMode,
    /// Groups and widgets switched off in the Widgets card.
    pub(crate) hidden: &'a HiddenLayers,
    pub(crate) states: &'a GameStates,
    pub(crate) values: &'a Values,
    /// How widgets move: animated, and booting up.
    pub(crate) motion: Motion,
    pub(crate) look: Look,
    /// Bend the HUD through the globals' curvature, as the game does.
    pub(crate) curved: bool,
    /// Draw the crosshair where the globals lower it, as the games
    /// shipped, not at the centre (MCC's Centered Crosshair setting).
    pub(crate) lowered_crosshair: bool,
    pub(crate) background: [f32; 3],
    /// Show a bitmap's pixels as crisp squares when zoomed in.
    pub(crate) crisp_pixels: bool,
}

/// The widget groups (by collection) and widgets (by collection and
/// widget) the Widgets card has switched off, as layers are in an image
/// editor. A group switched off hides every widget in it.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct HiddenLayers {
    /// Whole HUDs switched off, on a page that shows several.
    pub(crate) huds: std::collections::HashSet<Layer>,
    pub(crate) collections: std::collections::HashSet<usize>,
    pub(crate) widgets: std::collections::HashSet<(usize, usize)>,
}

impl HiddenLayers {
    pub(crate) fn hides(&self, collection: usize, widget: usize) -> bool {
        self.collections.contains(&collection) || self.widgets.contains(&(collection, widget))
    }
}

/// The scene `settings` ask for.
pub(crate) fn build_scene(sources: &HudSources<'_>, settings: &SceneSettings<'_>) -> HudScene {
    let HudSources { hud, globals, images, elite_images, texts, passes, h2_shading, h2_screen_readers } = *sources;
    let SceneSettings { mode, hidden, states, values, motion, look, curved, lowered_crosshair, background, crisp_pixels } = *settings;
    let elite = values.get(super::layout::ELITE) >= 0.5;
    let image_of = |key: &(usize, usize)| {
        elite.then(|| elite_images.get(key)).flatten().or_else(|| images.get(key)).or_else(|| texts.get(key))
    };
    let mut curvature = globals.curvature(mode);
    // ODST lowers the whole middle of its screen in its curvature (its
    // centre point sits 0.17 down, the crosshair location), so its
    // crosshair is lowered already.
    let lowered_by_curvature = curvature.points[4][1].abs() > 1e-3;
    if lowered_crosshair && !lowered_by_curvature {
        // Measured in game (Reach, 1280 by 720): a location of 0.17 lowers
        // the crosshair anchor 98 virtual pixels, 0.8 of the virtual height
        // per unit, before the bend and safe frame.
        let height = curvature.virtual_size[1];
        let [x, y] = globals.crosshair_location;
        curvature.crosshair = [x * height * 0.8, y * height * 0.8];
    }
    let mut laid_out = lay_out(hud, mode, &curvature, states, values, motion, &|collection, widget| {
        image_of(&(collection, widget)).map(|image| (image.size, image.reach))
    });
    laid_out.retain(|quad| {
        !hidden.huds.contains(&hud.collections[quad.collection].layer) && !hidden.hides(quad.collection, quad.widget)
    });
    let moving = motion.animate
        && laid_out.iter().any(|quad| {
            hud.collections[quad.collection].widgets[quad.widget]
                .base
                .active_animation
                .as_ref()
                .is_some_and(|animation| still_moving(animation, motion.clock))
        });
    let quads = laid_out
        .into_iter()
        .filter_map(|quad| {
            let widget = &hud.collections[quad.collection].widgets[quad.widget];
            let render = widget.base.render.clone().unwrap_or_default();
            let h2 = h2_shading.get(&(quad.collection, quad.widget));
            let ce = widget.base.ce.as_ref();
            let shader = match h2 {
                Some(shading) => Some((shading.key.clone(), shading.pass.clone())),
                None if ce.is_some() => super::read_ce::CE_PASS.as_ref().ok().map(|pass| ("ce:hud".to_owned(), Arc::clone(pass))),
                None => globals
                    .shader_file(&render)
                    .and_then(|file| Some((file.to_owned(), passes.get(file)?.as_ref().ok()?.clone()))),
            };
            // Halo 2's widgets draw with shaders of their own kind: until
            // those are read, they show their bitmaps as they are.
            let unshaded = globals.shader_files.is_empty();
            if look == Look::Game && shader.is_none() && !unshaded {
                return None;
            }
            // A distortion of the world behind, which a plain background
            // shows as nothing.
            if look == Look::Game
                && (h2.is_some_and(|shading| shading.reads_screen)
                    || h2_screen_readers.contains(&(quad.collection, quad.widget)))
            {
                return None;
            }
            Some(HudQuad {
                collection: quad.collection,
                widget: quad.widget,
                origin: quad.origin,
                share: quad.share,
                shader,
                image: image_of(&(quad.collection, quad.widget)).cloned().map(|mut image| {
                    // The animation's window, inside the sprite's own.
                    if let Some([scale_x, scale_y, left, top]) = quad.texture {
                        let [sprite_x, sprite_y, sprite_left, sprite_top] = image.uv;
                        image.uv = [
                            sprite_x * scale_x,
                            sprite_y * scale_y,
                            sprite_left + sprite_x * left,
                            sprite_top + sprite_y * top,
                        ];
                    }
                    image
                }),
                transform: quad.transform,
                alpha: quad.alpha,
                colors: render.color_outputs.each_ref().map(|name| color_value(name, &render, globals)),
                scalars: meter_scalars(
                    scalars(&render, values.of(&widget.base)),
                    globals.shader_file(&render),
                    image_of(&(quad.collection, quad.widget)).and_then(|image| image.meter_rounds),
                ),
                blend: match h2 {
                    Some(shading) if look == Look::Game => Blend::of_h2(shading.draw.blend),
                    _ if look == Look::Bitmaps || unshaded => Blend::ALPHA,
                    _ => Blend::of(&render.blend),
                },
                // Halo 2's colours, as they stand once the HUD has settled.
                constants: match (h2, ce) {
                    (Some(shading), _) => shading.constants(0.0, quad.alpha, values.of(&widget.base), values),
                    (None, Some(look)) => look.constants(values.of(&widget.base)[0], quad.alpha),
                    (None, None) => Vec::new(),
                },
                maps: h2.filter(|shading| !shading.maps.maps.is_empty()).map(|shading| shading.maps.clone()),
                flat: widget.base.flat || !curved,
                wraps: quad.texture.is_some(),
                extend: quad.extend,
            })
        })
        .collect();
    HudScene {
        quads,
        curvature,
        background,
        look,
        moving,
        crisp_pixels,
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
        // Partway counts its share of the rounds: the focus rifle's heat at
        // 70% fills 70% of its meter, not one tick.
        assert_eq!(scalars(&render, [0.75, 0.0])[0], 24.0);
    }

    /// Half of a 32-round meter fills ticks 1 to 16 (blue 1/255 to 16/255).
    #[test]
    fn a_meter_fills_its_share_of_its_rounds() {
        let fill = |value: f32| {
            let values = meter_scalars([value, 0.0, 1.0, 0.1, 0.0, value], Some("chud_meter"), Some(32));
            values[0] / values[4]
        };
        assert!(fill(0.5) > 16.0 / 255.0 && fill(0.5) < 17.0 / 255.0);
        assert!(fill(0.0) < 1.0 / 255.0);
        assert!(fill(1.0) > 32.0 / 255.0);
        // Halo 3's and ODST's E reads external input A, the same share as
        // A: still counted in rounds, every tick of a full meter lit.
        let values = meter_scalars([1.0, 0.0, 1.0, 0.1, 1.0, 1.0], Some("chud_meter"), Some(32));
        assert_eq!((values[0], values[4]), (32.5, 255.0));
        // A full shield with no recent damage fills every tick, flashing
        // none; a half one with a quarter just lost fills three quarters,
        // flashing the quarter past half.
        let shield = |value: f32, damage: f32| meter_scalars([value, damage, 0.7, 0.2, 0.0, 1.0], Some("chud_meter_shield"), Some(16));
        assert_eq!(&shield(1.0, 0.0)[..2], [16.5, 16.5]);
        assert_eq!(&shield(0.5, 0.25)[..2], [8.5, 12.5]);
        // A crosshair's scalars are left alone.
        assert_eq!(meter_scalars([0.5; 6], Some("chud_crosshair"), Some(32)), [0.5; 6]);
    }

    /// A group switched off hides all its widgets; a widget switched off
    /// hides only itself.
    #[test]
    fn hidden_layers_hide_a_group_or_one_widget() {
        let mut hidden = HiddenLayers::default();
        hidden.collections.insert(1);
        hidden.widgets.insert((2, 0));
        assert!(hidden.hides(1, 0) && hidden.hides(1, 5));
        assert!(hidden.hides(2, 0) && !hidden.hides(2, 1));
        assert!(!hidden.hides(0, 0));
    }

    /// A small bent sprite splits into cells about 24 pixels across; a flat
    /// one stays one quad; one reaching far past the screen keeps only its
    /// part near the screen, and one wholly off it draws nothing.
    #[test]
    fn a_quad_meshes_the_part_near_the_screen() {
        let size = [1280.0, 720.0];
        let placed = |width: f32, height: f32, left: f32, top: f32| Affine { x: [width, 0.0, left], y: [0.0, height, top] };
        let none = [[false; 2]; 2];
        assert_eq!(quad_mesh(&placed(48.0, 24.0, 100.0, 100.0), size, false, none).len(), 2 * 6);
        assert_eq!(quad_mesh(&placed(48.0, 24.0, 100.0, 100.0), size, true, none).len(), 6);
        // The boot grid: 188 screens wide, centred.
        let grid = quad_mesh(&placed(240_640.0, 200.0, -119_680.0, 260.0), size, false, none);
        let reach = grid.iter().map(|point| point[0]).fold(0.0_f32, f32::max)
            - grid.iter().map(|point| point[0]).fold(1.0_f32, f32::min);
        assert!(reach < 0.01, "{reach}");
        assert!(!grid.is_empty() && grid.len() < 64 * 64 * 6);
        assert!(quad_mesh(&placed(48.0, 24.0, 5000.0, 100.0), size, false, none).is_empty());
        // A scope's quarter, stretching up and left only: out to the
        // margin's top-left, but no further right or down than itself.
        let quarter = quad_mesh(&placed(320.0, 320.0, 320.0, 40.0), size, true, [[true, false], [true, false]]);
        let least = |axis: usize| quarter.iter().map(|point| point[axis]).fold(f32::INFINITY, f32::min);
        let most = |axis: usize| quarter.iter().map(|point| point[axis]).fold(f32::NEG_INFINITY, f32::max);
        assert!((least(0) - (-320.0 - 320.0) / 320.0).abs() < 1e-4, "{}", least(0));
        assert!((least(1) - (-180.0 - 40.0) / 320.0).abs() < 1e-4, "{}", least(1));
        assert_eq!((most(0), most(1)), (1.0, 1.0));
    }

    /// Unbending undoes the bend, inside the safe area and out past it.
    #[test]
    fn unbend_undoes_the_curvature() {
        let mut points = Curvature::flat().points;
        // Reach's widescreen: the edge midpoints pulled in.
        points[1] = [-0.98, 0.0];
        points[3] = [0.0, -0.92];
        points[5] = [0.0, 0.92];
        points[7] = [0.98, 0.0];
        let scene = HudScene {
            quads: Vec::new(),
            curvature: Curvature { points, ..Curvature::flat() },
            background: [0.0; 3],
            look: Look::Game,
            moving: false,
            crisp_pixels: false,
        };
        for target in [[0.0, -1.0], [0.5, 0.9], [-1.1, 1.08]] {
            let back = scene.bend(scene.unbend(target));
            assert!((back[0] - target[0]).abs() < 1e-4 && (back[1] - target[1]).abs() < 1e-4, "{target:?} {back:?}");
        }
        // The top edge's middle, bent in to -0.92, comes from past the
        // virtual screen's edge.
        assert!(scene.unbend([0.0, -1.0])[1] < -1.0);
    }

    #[test]
    fn a_colour_output_reads_its_custom_colour_or_the_skin() {
        let mut render = Render::default();
        render.custom_colors[1] = [0.5, 0.25, 0.0, 1.0];
        let globals = HudGlobals {
            colors: vec![
                ("crosshair enemy)".to_owned(), [1.0, 0.0, 0.0, 1.0]),
                ("highlight background".to_owned(), [0.0, 0.5, 1.0, 1.0]),
            ],
            ..HudGlobals::default()
        };
        assert_eq!(color_value("custom color B", &render, &globals), [0.5, 0.25, 0.0, 1.0]);
        assert_eq!(color_value("crosshair enemy", &render, &globals), [1.0, 0.0, 0.0, 1.0]);
        // Named by its first word, as the meter's render data does.
        assert_eq!(color_value("highlight", &render, &globals), [0.0, 0.5, 1.0, 1.0]);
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
            look: Look::Game,
            moving: false,
            crisp_pixels: false,
        };
        let [x, y] = scene.project([0.0, 0.0], [1000.0, 500.0], false);
        assert!((x - 50.0).abs() < 1e-3 && (y - 25.0).abs() < 1e-3, "{x} {y}");
        let [x, y] = scene.project([1280.0, 720.0], [1000.0, 500.0], false);
        assert!((x - 950.0).abs() < 1e-3 && (y - 475.0).abs() < 1e-3, "{x} {y}");
    }
}
