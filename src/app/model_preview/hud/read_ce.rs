//! Halo: Combat Evolved's HUDs: a unit's `unit_hud_interface` (its shield
//! and health panels and motion sensor), a weapon's `weapon_hud_interface`
//! (and the child HUD it names) and the `grenade_hud_interface`, read into
//! the preview's widgets.
//!
//! CE draws no shaders: each element is a bitmap's sprite tinted by its
//! colour, or a meter, a bitmap whose alpha orders its pixels so the lit
//! ones show the value. Its screen is flat and 960 units high; an element's
//! offset counts in from its anchor's corner to the same corner of its
//! sprite. A unit HUD's motion sensor always sits at the bottom left.

use std::sync::{Arc, LazyLock};

use blam_tags::{TagField, TagFieldData, TagFile, TagStruct};

use super::read::{
    Base, Collection, Condition, Curvature, FieldsAt, HudDefinition, HudGlobals, Layer, Placement, PlacementWrite, ScreenMode, TextFormat,
    Widget, WidgetKind,
};
use super::pass::HudPass;
use crate::app::model_preview::load::TagReader;

/// The three CE HUD groups a page can be.
pub(crate) const UNHI: u32 = u32::from_be_bytes(*b"unhi");
pub(crate) const WPHI: u32 = u32::from_be_bytes(*b"wphi");
pub(crate) const GRHI: u32 = u32::from_be_bytes(*b"grhi");

/// Whether `group_tag` is one of CE's HUD groups.
pub(crate) fn is_ce_hud(group_tag: u32) -> bool {
    matches!(group_tag, UNHI | WPHI | GRHI)
}

/// The screen's height in CE's units.
const UNITS_HIGH: f32 = 960.0;

/// How far in from the screen's edges CE's anchors sit, across and down:
/// measured on an MCC capture at 1920 by 1080 (the weapon panel, shield
/// panel and crosshair), about 45 by 34 of the original 640 by 480.
const ANCHOR_INSET: [f32; 2] = [88.0, 68.0];

/// Every screen mode: CE's elements have one placement.
const ALL_MODES: u32 = 0xFFFF;

/// How a CE element draws.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum CeLook {
    /// Its sprite, tinted by an ARGB colour.
    Tint([f32; 4]),
    /// A meter: its sprite's pixels lit, in a colour from `min` to `max`
    /// as the value rises, where their brightness (the order they light
    /// in) is within the value of the game value `input`, and the rest in
    /// `empty`.
    Meter { min: [f32; 3], max: [f32; 3], empty: [f32; 4], input: String },
}

impl CeLook {
    /// The pass's constants: `c0` the tint or the lit colour, `c1` the
    /// empty colour, `c2` the meter's value (`x`, 2 for a tinted sprite,
    /// which lights every pixel) and the widget's fade (`w`).
    pub(crate) fn constants(&self, value: f32, alpha: f32) -> Vec<(u32, [f32; 4])> {
        match self {
            CeLook::Tint(tint) => vec![(0, *tint), (1, [0.0; 4]), (2, [2.0, 0.0, 0.0, alpha])],
            CeLook::Meter { min, max, empty, .. } => {
                let value = value.clamp(0.0, 1.0);
                let lit = std::array::from_fn(|channel| if channel == 3 { 1.0 } else { min[channel] + (max[channel] - min[channel]) * value });
                vec![(0, lit), (1, *empty), (2, [value, 0.0, 0.0, alpha])]
            }
        }
    }
}

/// The pass every CE element draws with: its sprite's colour times the
/// tint, or, for a meter, the lit colour where the sprite's brightness
/// (which orders its pixels along the meter: the ammo meters' bullets
/// count up 4, 8, 12... in their A8Y8 bitmaps' luminance) is within the
/// value and the empty colour past it, both through the sprite's alpha,
/// its shape.
/// CE's pass, over the flat screen's vertex stage, or why it couldn't be made.
pub(crate) static CE_PASS: LazyLock<Result<Arc<HudPass>, String>> = LazyLock::new(|| HudPass::flat(CE_PIXEL).map(Arc::new));

pub(crate) const CE_PIXEL: &str = "#version 330
uniform sampler2D s0;
uniform vec4 c0;
uniform vec4 c1;
uniform vec4 c2;
in vec4 v_tc0;
out vec4 out_color;
void main() {
    vec4 texel = texture(s0, v_tc0.xy);
    if (c2.x > 1.5) {
        out_color = texel * c0;
    } else {
        // A meter's pixels light in the order of their brightness, and
        // its alpha is its shape: nothing lights on an empty meter.
        bool lit = c2.x > 0.0 && texel.r <= c2.x + 0.002;
        out_color = lit ? c0 : c1;
        out_color.a *= texel.a;
    }
    out_color.a *= c2.w;
}
";

/// CE's screen in each mode: flat, 960 units high (twice the original
/// 480, which MCC's HUD art, made at twice the size and flagged `hud scale
/// 0.5`, fits at half its texels), the anchors in from the
/// window's edges by [`ANCHOR_INSET`].
pub(crate) fn ce_hud_globals() -> HudGlobals {
    let curvatures = [
        ScreenMode::FullscreenWide,
        ScreenMode::FullscreenStandard,
        ScreenMode::Halfscreen,
        ScreenMode::QuarterscreenWide,
        ScreenMode::QuarterscreenStandard,
    ]
    .into_iter()
    .map(|mode| Curvature {
        modes: mode.bit(),
        virtual_size: [(UNITS_HIGH * mode.aspect()).round(), UNITS_HIGH],
        title_safe: 0.0,
        anchor_inset: ANCHOR_INSET,
        sensor_origin: [ANCHOR_INSET[0], UNITS_HIGH - ANCHOR_INSET[1]],
        ..Curvature::flat()
    })
    .collect();
    HudGlobals { skins: 1, curvatures, ..HudGlobals::default() }
}

/// The HUD in `tag`, a unit's, a weapon's or the grenades', with a weapon
/// HUD's child HUDs (`reader` loads them) after its own elements.
pub(crate) fn read_ce_hud_definition(reader: &TagReader, tag: &TagFile) -> HudDefinition {
    let mut hud = Hud {
        digit_cell: hud_digits(reader)
            .and_then(|(_, digits)| digits.root().read_int_any("bitmap digit width"))
            .map_or(0.0, |width| width as f32),
        ..Hud::default()
    };
    let root = Fields::of(tag.root());
    match tag.group().tag {
        UNHI => hud.unit(&root),
        GRHI => hud.grenades(&root),
        _ => {
            hud.weapon(&root);
            // A weapon's HUD names another whose elements it draws as
            // well; held to a few, as a tag could name itself.
            let mut child = root.reference("child hud");
            for _ in 0..4 {
                let Some(path) = child.take() else { break };
                let Ok(tag) = reader.load(&path, "weapon_hud_interface", *b"wphi") else { break };
                let fields = Fields::of(tag.root());
                hud.child = Some(path);
                hud.weapon(&fields);
                child = fields.reference("child hud");
            }
        }
    }
    HudDefinition { collections: hud.collections }
}

/// The weapon HUDs a CE weapon HUD (`tag`) draws as its children
/// (`child hud`, then the child's own), by path: held to a few, as a tag
/// could name itself.
pub(crate) fn ce_child_huds(reader: &TagReader, tag: &TagFile) -> Vec<String> {
    let mut paths = Vec::new();
    if tag.group().tag != WPHI {
        return paths;
    }
    let mut child = Fields::of(tag.root()).reference("child hud");
    while let Some(path) = child.take() {
        if paths.len() == 4 || paths.contains(&path) {
            break;
        }
        let Ok(tag) = reader.load(&path, "weapon_hud_interface", *b"wphi") else { break };
        child = Fields::of(tag.root()).reference("child hud");
        paths.push(path);
    }
    paths
}

/// The game globals' `hud digits definition`, the `hud_number` every CE
/// number is written with, and its path.
pub(crate) fn hud_digits(reader: &TagReader) -> Option<(String, Arc<TagFile>)> {
    use blam_sim::tag_files::tag_fields::{elements, ref_path};
    let globals = reader.load(r"globals\globals", "globals", *b"matg").ok()?;
    let path = elements(globals.root(), "interface bitmaps")
        .into_iter()
        .find_map(|block| ref_path(block, "hud digits definition"))?;
    let digits = reader.load(&path, "hud_number", *b"hud#").ok()?;
    Some((path, digits))
}

/// The CE HUD at `path`, whichever of the three groups it is.
pub(crate) fn load_ce_hud(reader: &TagReader, path: &str) -> Option<HudDefinition> {
    load_ce_hud_tag(reader, path).map(|tag| read_ce_hud_definition(reader, &tag))
}

/// The CE HUD interface at `path`, whichever of the three it is.
pub(crate) fn load_ce_hud_tag(reader: &TagReader, path: &str) -> Option<Arc<TagFile>> {
    [("unit_hud_interface", *b"unhi"), ("weapon_hud_interface", *b"wphi"), ("grenade_hud_interface", *b"grhi")]
        .into_iter()
        .find_map(|(group, tag)| reader.load(path, group, tag).ok())
}

/// A struct's fields in order, with any unnamed structs' fields in their
/// place: CE's HUD tags repeat an element's fields one after another under
/// the same names, so they are told apart by where they fall.
struct Fields<'a>(Vec<TagField<'a>>);

impl<'a> Fields<'a> {
    fn of(holder: TagStruct<'a>) -> Self {
        let mut fields = Vec::new();
        fn gather<'a>(holder: TagStruct<'a>, fields: &mut Vec<TagField<'a>>) {
            for field in holder.fields() {
                match field.as_struct() {
                    Some(inner) if field.as_block().is_none() => gather(inner, fields),
                    _ => fields.push(field),
                }
            }
        }
        gather(holder, &mut fields);
        Self(fields)
    }

    /// The runs of fields from each `anchor offset` to the next: one
    /// element each.
    fn elements(&self) -> Vec<Fields<'a>> {
        let mut runs: Vec<Fields<'a>> = Vec::new();
        for field in &self.0 {
            if field.name() == "anchor offset" {
                runs.push(Fields(Vec::new()));
            }
            if let Some(run) = runs.last_mut() {
                run.0.push(*field);
            }
        }
        runs
    }

    fn nth(&self, name: &str, nth: usize) -> Option<TagField<'a>> {
        self.0.iter().filter(|field| field.name() == name).nth(nth).copied()
    }

    fn value(&self, name: &str) -> Option<TagFieldData> {
        self.nth(name, 0)?.value()
    }

    fn reference(&self, name: &str) -> Option<String> {
        match self.value(name)? {
            TagFieldData::TagReference(reference) => {
                reference.group_tag_and_name.map(|(_, path)| path).filter(|path| !path.is_empty())
            }
            _ => None,
        }
    }

    /// The `nth` field called `name`'s option, its decorations left off.
    fn option(&self, name: &str, nth: usize) -> String {
        let named = match self.nth(name, nth).and_then(|field| field.value()) {
            Some(TagFieldData::CharEnum { name, .. } | TagFieldData::ShortEnum { name, .. } | TagFieldData::LongEnum { name, .. }) => name,
            _ => None,
        };
        named.map(|name| super::read::plain(&name)).unwrap_or_default()
    }

    fn int(&self, name: &str) -> Option<i64> {
        Some(match self.value(name)? {
            TagFieldData::CharInteger(value) => i64::from(value),
            TagFieldData::ShortInteger(value) => i64::from(value),
            TagFieldData::LongInteger(value) => i64::from(value),
            _ => return None,
        })
    }

    fn real(&self, name: &str) -> f32 {
        match self.value(name) {
            Some(TagFieldData::Real(value)) => value,
            _ => 0.0,
        }
    }

    /// Whether any field called `name` has `option` set.
    fn flag(&self, name: &str, option: &str) -> bool {
        self.0.iter().filter(|field| field.name() == name).any(|field| field.flag(option).is_some_and(|flag| flag.is_set()))
    }

    /// Whether the `n`th field called `name` has `option` set: a struct
    /// with several of one name (a screen effect's mask, convolution,
    /// night-vision and desaturation `flags`) means one of them.
    fn flag_nth(&self, name: &str, n: usize, option: &str) -> bool {
        self.nth(name, n).and_then(|field| field.flag(option)).is_some_and(|flag| flag.is_set())
    }

    fn block(&self, name: &str) -> Vec<Fields<'a>> {
        self.nth(name, 0)
            .and_then(|field| field.as_block())
            .map(|block| block.iter().map(Fields::of).collect())
            .unwrap_or_default()
    }

    fn point(&self, name: &str) -> [f32; 2] {
        match self.value(name) {
            Some(TagFieldData::Point2d(point)) => [f32::from(point.x), f32::from(point.y)],
            _ => [0.0, 0.0],
        }
    }

    /// An 8-bit ARGB colour, packed as the tag keeps it, as 0 to 1 RGBA.
    fn argb(&self, name: &str) -> [f32; 4] {
        match self.value(name) {
            Some(TagFieldData::ArgbColor(color)) => {
                let [a, r, g, b] = color.0.to_be_bytes().map(|channel| f32::from(channel) / 255.0);
                [r, g, b, a]
            }
            _ => [1.0; 4],
        }
    }

    /// An 8-bit RGB colour as 0 to 1.
    fn rgb(&self, name: &str) -> [f32; 3] {
        match self.value(name) {
            Some(TagFieldData::RgbColor(color)) => {
                let [_, r, g, b] = color.0.to_be_bytes().map(|channel| f32::from(channel) / 255.0);
                [r, g, b]
            }
            _ => [1.0; 3],
        }
    }
}

#[derive(Default)]
struct Hud {
    collections: Vec<Collection>,
    /// The digits' `bitmap digit width`: a number's offset is the right
    /// edge of its first digit's cell (measured on an MCC capture: the ammo
    /// and grenade counts sit a cell left of their offsets).
    digit_cell: f32,
    /// The child HUD being read, whose path its widgets' fields carry.
    child: Option<String>,
}

impl Hud {
    fn add(&mut self, group: &str, widget: Option<Widget>) {
        let Some(widget) = widget else { return };
        match self.collections.iter_mut().find(|collection| collection.base.name == group) {
            Some(collection) => collection.widgets.push(widget),
            None => {
                let source = self.collections.len();
                self.collections.push(Collection {
                    base: Base { name: group.to_owned(), ..Base::default() },
                    widgets: vec![widget],
                    source,
                    layer: Layer::default(),
                    datasource: None,
                });
            }
        }
    }

    /// A number, moved to start a digit cell left of its offset.
    fn shift_number(&self, mut widget: Option<Widget>) -> Option<Widget> {
        if let Some(placement) = widget.as_mut().and_then(|widget| widget.base.placements.first_mut()) {
            placement.offset[0] -= self.digit_cell;
            if let Some(write) = &mut placement.write {
                Arc::make_mut(write).shift[0] += self.digit_cell;
            }
        }
        widget
    }

    /// `widget`, its fields found by `steps` (and `run`) in the tag being
    /// read.
    fn at(&self, mut widget: Option<Widget>, steps: &[(&'static str, usize)], run: Option<usize>) -> Option<Widget> {
        if let Some(widget) = &mut widget {
            widget.base.fields_at = Some(Arc::new(FieldsAt { hud: self.child.clone(), steps: steps.to_vec(), run }));
        }
        widget
    }

    /// A unit's: its background, shield and health panels and motion
    /// sensor, in that order, then its auxiliary overlays and meters.
    fn unit(&mut self, root: &Fields<'_>) {
        let anchor = root.option("anchor", 0);
        let named = [
            ("hud background", "panels"),
            ("shield background", "shield"),
            ("shield meter", "shield"),
            ("health background", "health"),
            ("health meter", "health"),
            ("motion sensor background", "motion sensor"),
            ("motion sensor foreground", "motion sensor"),
        ];
        for (index, (fields, (name, group))) in root.elements().iter().zip(named).enumerate() {
            let anchor = if group == "motion sensor" { "bottom left" } else { anchor.as_str() };
            let input = if group == "shield" { "unit shield" } else { "unit health" };
            let widget = element(fields, name, anchor, ("elements", index), input);
            self.add(group, self.at(widget, &[], Some(index)));
        }
        let overlay_anchor = root.option("anchor", 1);
        for (index, overlay) in root.block("overlays").iter().enumerate() {
            let name = format!("overlay {index}");
            let widget = element(overlay, &name, &overlay_anchor, ("overlays", index), "");
            self.add("overlays", self.at(widget, &[("overlays", index)], None));
        }
        for (index, meter) in root.block("meters").iter().enumerate() {
            // Shown only while in use, as the integrated light is.
            if meter.flag("flags", "show only when active") {
                continue;
            }
            let name = meter.option("type", 0);
            for (part, fields) in meter.elements().iter().enumerate() {
                let widget = element(fields, &name, &anchor, ("meters", index * 2 + part), "unit health");
                self.add("meters", self.at(widget, &[("meters", index)], Some(part)));
            }
        }
    }

    /// A weapon's static, meter and overlay elements and its aiming
    /// crosshair.
    fn weapon(&mut self, root: &Fields<'_>) {
        let parent = root.option("anchor", 0);
        let anchor_of = |item: &Fields<'_>| {
            let anchor = item.option("anchor", 0);
            if anchor == "from parent" || anchor.is_empty() { parent.clone() } else { anchor }
        };
        let fullscreen = |item: &Fields<'_>| item.option("can use on map type", 0) != "splitscreen";
        for (index, item) in root.block("static elements").iter().enumerate().filter(|(_, item)| fullscreen(item)) {
            let widget = element(item, &format!("static {index}"), &anchor_of(item), ("static elements", index), "");
            self.add("weapon", self.at(widget, &[("static elements", index)], None));
        }
        for (index, item) in root.block("meter elements").iter().enumerate().filter(|(_, item)| fullscreen(item)) {
            let input = format!("weapon {}", item.option("state attached to", 0));
            let widget = element(item, &format!("meter {index}"), &anchor_of(item), ("meter elements", index), &input);
            self.add("weapon", self.at(widget, &[("meter elements", index)], None));
        }
        for (index, item) in root.block("number elements").iter().enumerate().filter(|(_, item)| fullscreen(item)) {
            // Divided by the clip size, a count of magazines.
            let input = if item.flag("weapon specific flags", "divide number by clip size") {
                "weapon magazines".to_owned()
            } else {
                format!("weapon {}", item.option("state attached to", 0))
            };
            let widget = number(item, &format!("number {index}"), &anchor_of(item), &input, ("number elements", index));
            let widget = self.at(widget, &[("number elements", index)], None);
            self.add("weapon", self.shift_number(widget));
        }
        for (index, item) in root.block("overlay elements").iter().enumerate().filter(|(_, item)| fullscreen(item)) {
            let bitmap = item.reference("Overlay bitmap");
            let anchor = anchor_of(item);
            for (part, overlay) in item.block("Overlays").iter().enumerate().filter(|(_, overlay)| shown_at_rest(overlay)) {
                let name = format!("overlay {index}.{part}");
                let widget = sprite(overlay, &name, &anchor, bitmap.clone(), ("overlay elements", index));
                self.add("weapon", self.at(widget, &[("overlay elements", index), ("Overlays", part)], None));
            }
        }
        // Its scope masks, over the whole screen while zoomed in. Only a
        // mask's alpha darkens: its colours (a grey plate round a white
        // frame) never show, so it draws black.
        for (index, effect) in root.block("screen effect").iter().enumerate() {
            let Some(bitmap) = effect.reference("mask (fullscreen)") else { continue };
            let black = CeLook::Tint([0.0, 0.0, 0.0, 1.0]);
            let mut widget = widget(effect, &format!("scope mask {index}"), "center", bitmap, black, ("screen effect", index));
            widget.base.fills_screen = true;
            widget.base.placements.clear();
            // The mask's own `flags`, the first of the effect's four.
            if effect.flag_nth("flags", 0, "only when zoomed") {
                let zoomed = |name: &str| Condition { name: name.to_owned(), invert: false };
                widget.base.states.active = vec![vec![zoomed("zoom lvl 1"), zoomed("zoom lvl 2")]];
            }
            self.add("scope", Some(widget));
        }
        for (index, crosshair) in root.block("crosshairs").iter().enumerate() {
            if crosshair.option("crosshair type", 0) != "aim" || !fullscreen(crosshair) {
                continue;
            }
            let bitmap = crosshair.reference("Crosshair bitmap");
            for (part, overlay) in crosshair.block("Crosshair overlays").iter().enumerate() {
                if overlay.flag("flags", "show only when zoomed") {
                    continue;
                }
                let name = format!("crosshair {part}");
                let mut widget = sprite(overlay, &name, "crosshair", bitmap.clone(), ("crosshairs", index));
                // A crosshair's colour leaves its alpha at nothing: it
                // shows whole.
                if let Some(Widget { base: Base { ce: Some(CeLook::Tint(tint)), .. }, .. }) = &mut widget
                    && tint[3] == 0.0
                {
                    tint[3] = 1.0;
                }
                self.add("crosshair", self.at(widget, &[("crosshairs", index), ("Crosshair overlays", part)], None));
            }
        }
    }

    /// The grenades': their background and the total's, then the overlays
    /// shown at rest.
    fn grenades(&mut self, root: &Fields<'_>) {
        let anchor = root.option("anchor", 0);
        for (index, fields) in root.elements().iter().take(2).enumerate() {
            let name = if index == 0 { "background" } else { "total background" };
            let widget = element(fields, name, &anchor, ("elements", index), "");
            self.add("grenades", self.at(widget, &[], Some(index)));
        }
        // Then the total's number, the run with no bitmap.
        if let Some(fields) = root.elements().get(2) {
            let widget = number(fields, "count", &anchor, "unit grenade count", ("elements", 2));
            let widget = self.at(widget, &[], Some(2));
            self.add("grenades", self.shift_number(widget));
        }
        let bitmap = root.reference("Overlay bitmap");
        for (index, overlay) in root.block("Overlays").iter().enumerate().filter(|(_, overlay)| shown_at_rest(overlay)) {
            let widget = sprite(overlay, &format!("overlay {index}"), &anchor, bitmap.clone(), ("Overlays", index));
            self.add("grenades", self.at(widget, &[("Overlays", index)], None));
        }
    }
}

/// An element with its own bitmap: a static one (`interface bitmap`,
/// tinted) or a meter (`meter bitmap`, reading `input`).
fn element(fields: &Fields<'_>, name: &str, anchor: &str, source: (&'static str, usize), input: &str) -> Option<Widget> {
    let (bitmap, look) = match fields.reference("meter bitmap") {
        Some(bitmap) => (
            bitmap,
            CeLook::Meter {
                min: fields.rgb("color at meter minimum"),
                max: fields.rgb("color at meter maximum"),
                empty: fields.argb("empty color"),
                input: input.to_owned(),
            },
        ),
        None => {
            let tint = fields.argb("default color");
            // An element with no colour at all draws nothing: the alpha
            // masks some meters are given as statics.
            if tint == [0.0; 4] {
                return None;
            }
            (fields.reference("interface bitmap")?, CeLook::Tint(tint))
        }
    };
    Some(widget(fields, name, anchor, bitmap, look, source))
}

/// A number: the game value `input` written in the game globals' digits
/// (font 0, `hud digits definition`), tinted, with its leading zeros
/// where it asks for them.
fn number(fields: &Fields<'_>, name: &str, anchor: &str, input: &str, source: (&'static str, usize)) -> Option<Widget> {
    let digits = fields.int("maximum number of digits").and_then(|digits| usize::try_from(digits).ok()).unwrap_or(0);
    let decimals = fields.int("number of fractional digits").and_then(|digits| usize::try_from(digits).ok()).unwrap_or(0);
    let format = TextFormat {
        number: true,
        digits: if fields.flag("flags", "show leading zeros") { digits } else { 0 },
        decimals,
        meters: fields.flag("flags", "draw a trailing m"),
        ..TextFormat::default()
    };
    let mut base = Base {
        name: name.to_owned(),
        external_inputs: [input.to_owned(), "zero".to_owned()],
        flat: true,
        placements: vec![place(anchor, fields)],
        ce: Some(CeLook::Tint(fields.argb("default color"))),
        ..Base::default()
    };
    // A number shown only zoomed in (a sniper's range), as a scope mask is.
    if fields.flag("flags", "only show when zoomed") {
        let zoomed = |name: &str| Condition { name: name.to_owned(), invert: false };
        base.states.active = vec![vec![zoomed("zoom lvl 1"), zoomed("zoom lvl 2")]];
    }
    Some(Widget { source, base, kind: WidgetKind::Text { font: 0, input: input.to_owned(), format } })
}

/// An overlay or crosshair: a sprite of a bitmap its block names, tinted.
fn sprite(fields: &Fields<'_>, name: &str, anchor: &str, bitmap: Option<String>, source: (&'static str, usize)) -> Option<Widget> {
    Some(widget(fields, name, anchor, bitmap?, CeLook::Tint(fields.argb("default color")), source))
}

fn widget(fields: &Fields<'_>, name: &str, anchor: &str, bitmap: String, look: CeLook, source: (&'static str, usize)) -> Widget {
    let sequence = fields.int("sequence index").and_then(|index| usize::try_from(index).ok()).unwrap_or(0);
    let input = match &look {
        CeLook::Meter { input, .. } => input.clone(),
        CeLook::Tint(_) => "zero".to_owned(),
    };
    Widget {
        source,
        base: Base {
            name: name.to_owned(),
            external_inputs: [input, "zero".to_owned()],
            flat: true,
            placements: vec![place(anchor, fields)],
            ce: Some(look),
            ..Base::default()
        },
        kind: WidgetKind::Bitmap {
            bitmap: Some(bitmap),
            sequence,
            manual: None,
            mirror_horizontal: false,
            mirror_vertical: false,
            flip: [false, false],
            permute: false,
            extend_border: false,
        },
    }
}

/// Where an element sits: its anchor's corner, the same corner of its
/// sprite, and its offset, counted inward across from that corner and
/// down the screen whichever its corner (measured on an MCC capture: the
/// motion sensor's 20 at the bottom left sits it lower). The centre
/// anchor counts from the sprite's top left.
fn place(anchor: &str, fields: &Fields<'_>) -> Placement {
    let anchor = anchor.replace('_', " ");
    let (x, y) = match anchor.as_str() {
        "top right" => (1.0, -1.0),
        "bottom left" => (-1.0, 1.0),
        "bottom right" => (1.0, 1.0),
        "top center" => (0.0, -1.0),
        "bottom center" => (0.0, 1.0),
        "left center" => (-1.0, 0.0),
        "right center" => (1.0, 0.0),
        "center" | "crosshair" => (0.0, 0.0),
        _ => (-1.0, -1.0),
    };
    // A crosshair centres on the screen's middle; another element anchored
    // there hangs from its sprite's top left.
    let centred = anchor == "center";
    let origin = if centred { [-1.0, -1.0] } else if anchor == "crosshair" { [0.0, 0.0] } else { [x, y] };
    let offset = fields.point("anchor offset");
    // Inward from the right edge is left.
    let inward = |axis: f32, value: f32| if axis > 0.0 { -value } else { value };
    Placement {
        modes: ALL_MODES,
        anchor: if centred { "crosshair".to_owned() } else { anchor },
        origin,
        offset: [inward(x, offset[0]), offset[1]],
        scale: [fields.real("width scale"), fields.real("height scale")],
        index: 0,
        templated: false,
        write: Some(Arc::new(PlacementWrite {
            offset: "anchor offset".to_owned(),
            origin: None,
            sign: [if x > 0.0 { -1.0 } else { 1.0 }, 1.0],
            shift: [0.0, 0.0],
        })),
    }
}

/// Whether an overlay shows with the weapon at rest.
fn shown_at_rest(overlay: &Fields<'_>) -> bool {
    overlay.flag("type", "show always") || overlay.flag("type", "show on default")
}
