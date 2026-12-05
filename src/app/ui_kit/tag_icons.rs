//! Tag-group icons: which icon each group draws as in its game, and each
//! recoloured in the theme's text colour and darkened to read on light panels.

use super::*;
use std::fmt::Write as _;

/// A tag-group icon: its name, which keys its texture, and its SVG.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) struct TagIcon {
    pub(in crate::app) name: &'static str,
    pub(in crate::app) svg: &'static str,
}

macro_rules! tag_icon {
    ($name:literal) => {
        TagIcon {
            name: $name,
            svg: include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/assets/tag icons/",
                $name,
                ".svg"
            )),
        }
    };
}

const DEFAULT_ICON: TagIcon = tag_icon!("default_tag");
const SHADER_ICON: TagIcon = tag_icon!("shader");
/// A model's armature, its bones: no group's icon, so every game's model
/// preview shows the same one, Halo CE's too.
pub(in crate::app) const ARMATURE_ICON: TagIcon = tag_icon!("armature");
/// Material effects, for a collision material named on its own.
pub(in crate::app) const MATERIAL_EFFECTS_ICON: TagIcon = tag_icon!("material_effects");

/// A group as its FOURCC and its name.
type IconGroup = (&'static [u8; 4], &'static str);

/// Each icon with the groups it stands for, each as its FOURCC and the
/// group's name. A FOURCC alone is not enough: games reuse them for other
/// groups (`gldf` is Halo 2's `chocolate_mountain` but Reach's
/// `cheap_light`), so a group takes an icon only where its game gives the
/// FOURCC that name. Halo CE's `mode` is named `model` there, and draws as
/// the render model it is.
const GROUP_ICONS: &[(TagIcon, &[IconGroup])] = &[
    (
        tag_icon!("light_volume"),
        &[
            (b"mgs2", "light_volume"),
            (b"MGS2", "light_volume"),
            (b"ltvl", "light_volume_system"),
        ],
    ),
    (tag_icon!("sound_looping"), &[(b"lsnd", "sound_looping")]),
    (tag_icon!("sound_mix"), &[(b"snmx", "sound_mix")]),
    (tag_icon!("lightmap"), &[(b"sLdT", "scenario_lightmap")]),
    (tag_icon!("giant"), &[(b"gint", "giant")]),
    (tag_icon!("cinematic"), &[(b"cine", "cinematic")]),
    (tag_icon!("creature"), &[(b"crea", "creature")]),
    (tag_icon!("flock"), &[(b"flck", "flock")]),
    (tag_icon!("sound_scenery"), &[(b"ssce", "sound_scenery")]),
    (tag_icon!("antenna"), &[(b"ant!", "antenna")]),
    (tag_icon!("cloth"), &[(b"clwd", "cloth")]),
    (
        tag_icon!("Collision Damage"),
        &[(b"cddf", "collision_damage")],
    ),
    (
        tag_icon!("contrail"),
        &[(b"cont", "contrail"), (b"cntl", "contrail_system")],
    ),
    (
        tag_icon!("decal"),
        &[(b"deca", "decal"), (b"decs", "decal_system")],
    ),
    (tag_icon!("flag"), &[(b"flag", "flag")]),
    (tag_icon!("imposter_model"), &[(b"impo", "imposter_model")]),
    (tag_icon!("liquid"), &[(b"tdtl", "liquid")]),
    (
        tag_icon!("material_effects"),
        &[(b"foot", "material_effects")],
    ),
    (
        tag_icon!("particle"),
        &[(b"part", "particle"), (b"prt3", "particle")],
    ),
    (
        tag_icon!("particle_model"),
        &[(b"PRTM", "particle_model"), (b"pmdf", "particle_model")],
    ),
    (
        tag_icon!("particle_physics"),
        &[(b"pmov", "particle_physics")],
    ),
    (
        tag_icon!("screen_effect"),
        &[(b"egor", "screen_effect"), (b"sefc", "area_screen_effect")],
    ),
    (tag_icon!("skeleton_model"), &[(b"skel", "skeleton_model")]),
    (
        tag_icon!("structure_bsp"),
        &[(b"sbsp", "scenario_structure_bsp")],
    ),
    (tag_icon!("actor"), &[(b"actr", "actor")]),
    (tag_icon!("actor_variant"), &[(b"actv", "actor_variant")]),
    (
        tag_icon!("model_animations"),
        &[(b"antr", "model_animations")],
    ),
    (
        tag_icon!("animation_graph"),
        &[(b"jmad", "model_animation_graph")],
    ),
    (tag_icon!("biped"), &[(b"bipd", "biped")]),
    (tag_icon!("bitmap"), &[(b"bitm", "bitmap")]),
    (tag_icon!("camera_track"), &[(b"trak", "camera_track")]),
    (tag_icon!("character"), &[(b"char", "character")]),
    (
        tag_icon!("chocolate_mountain"),
        &[
            (b"gldf", "chocolate_mountain"),
            (b"chmt", "chocolate_mountain_new"),
        ],
    ),
    (
        tag_icon!("collision_model"),
        &[
            (b"coll", "collision_model"),
            (b"coll", "model_collision_geometry"),
        ],
    ),
    (tag_icon!("crate"), &[(b"bloc", "crate")]),
    (tag_icon!("damage_effect"), &[(b"jpt!", "damage_effect")]),
    (
        tag_icon!("default_globals"),
        &[(b"matg", "globals"), (b"chgd", "chud_globals_definition")],
    ),
    (tag_icon!("device_control"), &[(b"ctrl", "device_control")]),
    (tag_icon!("device_machine"), &[(b"mach", "device_machine")]),
    (tag_icon!("dialogue"), &[(b"udlg", "dialogue")]),
    (tag_icon!("effect"), &[(b"effe", "effect")]),
    (tag_icon!("equipment"), &[(b"eqip", "equipment")]),
    (tag_icon!("garbage"), &[(b"garb", "garbage")]),
    (
        tag_icon!("hud_definition"),
        &[
            (b"hudg", "hud_globals"),
            (b"nhdt", "new_hud_definition"),
            (b"chdt", "chud_definition"),
        ],
    ),
    (tag_icon!("lens_flare"), &[(b"lens", "lens_flare")]),
    (tag_icon!("light"), &[(b"ligh", "light")]),
    (tag_icon!("model"), &[(b"hlmt", "model")]),
    (
        tag_icon!("render_model"),
        &[
            (b"mod2", "gbxmodel"),
            (b"mode", "render_model"),
            (b"mode", "model"),
        ],
    ),
    (
        tag_icon!("physics_model"),
        &[(b"phys", "physics"), (b"phmo", "physics_model")],
    ),
    (tag_icon!("projectile"), &[(b"proj", "projectile")]),
    (
        tag_icon!("default_resource"),
        &[
            (b"ai**", "scenario_ai_resource"),
            (b"*ipd", "scenario_bipeds_resource"),
            (b"cin*", "scenario_cinematics_resource"),
            (b"clu*", "scenario_cluster_data_resource"),
            (b"/**/", "scenario_comments_resource"),
            (b"*rea", "scenario_creature_resource"),
            (b"cub*", "scenario_cubemap_resource"),
            (b"dec*", "scenario_decals_resource"),
            (b"dc*s", "scenario_decorators_resource"),
            (b"dgr*", "scenario_devices_resource"),
            (b"dmp*", "scenario_dumplings_resource"),
            (b"*fsc", "scenario_effect_scenery_resource"),
            (b"*qip", "scenario_equipment_resource"),
            (b"*igh", "scenario_lights_resource"),
            (b"prf*", "scenario_performances_resource"),
            (b"sdzg", "scenario_required_resource"),
            (b"*cen", "scenario_scenery_resource"),
            (b"sky*", "scenario_sky_references_resource"),
            (b"*sce", "scenario_sound_scenery_resource"),
            (b"sslt", "scenario_structure_lighting_resource"),
            (b"trg*", "scenario_trigger_volumes_resource"),
            (b"*ehi", "scenario_vehicles_resource"),
            (b"*eap", "scenario_weapons_resource"),
        ],
    ),
    (
        tag_icon!("scenario_hs_source_file"),
        &[
            (b"hsc*", "hsc"),
            (b"hsc*", "scenario_hs_source_file"),
            (b"hsdt", "script"),
            (b"hscn", "script_container"),
        ],
    ),
    (tag_icon!("scenario"), &[(b"scnr", "scenario")]),
    (tag_icon!("scenery"), &[(b"scen", "scenery")]),
    (tag_icon!("shader_pass"), &[(b"spas", "shader_pass")]),
    (
        tag_icon!("shader_template"),
        &[(b"stem", "shader_template")],
    ),
    (tag_icon!("sky"), &[(b"sky ", "sky")]),
    (tag_icon!("sound"), &[(b"snd!", "sound")]),
    (tag_icon!("style"), &[(b"styl", "style")]),
    (
        tag_icon!("unicode_string_list"),
        &[
            (b"ustr", "unicode_string_list"),
            (b"unic", "multilingual_unicode_string_list"),
        ],
    ),
    (tag_icon!("vehicle"), &[(b"vehi", "vehicle")]),
    (tag_icon!("weapon"), &[(b"weap", "weapon")]),
];

/// The icon for `group_tag` in `game`, read from that game's definitions:
/// the group's own icon where it has one, the shader icon for every kind of
/// shader, and the globals icon for otherwise-unassigned globals types.
/// Without a game (or a group) nothing says
/// what a FOURCC means, so it is the default.
pub(in crate::app) fn tag_icon(group_tag: Option<u32>, game: Option<GameId>) -> TagIcon {
    let (Some(group_tag), Some(game)) = (group_tag, game) else {
        return DEFAULT_ICON;
    };
    // Asked for by every tree row every frame, and a function of bundled
    // data alone: looked up once per group and game.
    TAG_ICONS.with(|icons| {
        *icons
            .borrow_mut()
            .entry((group_tag, game))
            .or_insert_with(|| look_up_tag_icon(group_tag, game))
    })
}

/// [`tag_icon`] worked out from the game's definitions.
fn look_up_tag_icon(group_tag: u32, game: GameId) -> TagIcon {
    let groups = crate::app::help::bundled_group_hierarchy(Some(game));
    let Some(name) = groups.name(group_tag) else {
        return DEFAULT_ICON;
    };
    let fourcc = group_tag.to_be_bytes();
    if let Some((icon, _)) = GROUP_ICONS.iter().find(|(_, members)| {
        members
            .iter()
            .any(|(tag, member)| **tag == fourcc && *member == name)
    }) {
        return *icon;
    }
    if is_shader_group(&groups, group_tag, name) {
        return SHADER_ICON;
    }
    if name.contains("globals") {
        return tag_icon!("default_globals");
    }
    DEFAULT_ICON
}

/// Whether a group of this game is a kind of shader: Halo 2's `shader`, or a
/// group that inherits `render_method` (Halo 3 on: terrain, glass, screen,
/// ...) or Halo CE's `shader` (environment, model, the transparent types).
/// By ancestry, so a subclass a game adds gets the icon without being listed.
fn is_shader_group(groups: &crate::app::help::GroupHierarchy, group_tag: u32, name: &str) -> bool {
    (group_tag == u32::from_be_bytes(*b"shad") && name == "shader")
        || groups.is_a(group_tag, u32::from_be_bytes(*b"rm  "))
        || groups.is_a(group_tag, u32::from_be_bytes(*b"shdr"))
}

pub(in crate::app) fn paint_tag_icon_at(
    ui: &Ui,
    group_tag: Option<u32>,
    game: Option<GameId>,
    rect: egui::Rect,
) {
    tag_icon_image(ui.ctx(), tag_icon(group_tag, game), rect.width())
        .fit_to_exact_size(rect.size())
        .paint_at(ui, rect);
}

/// `icon` as an image drawn `size` points wide, rasterized for the display.
pub(in crate::app) fn tag_icon_image(
    ctx: &egui::Context,
    icon: TagIcon,
    size: f32,
) -> egui::Image<'static> {
    let uri = tag_icon_uri_for_pixels_per_point_and_size(icon.name, ctx.pixels_per_point(), size);
    // On light panels the icons' bright colours wash out, so each is
    // darkened, keeping its hue, until it reads against the tag tree's
    // panel, the deepest they sit on.
    let backdrop = icon_backdrop().map(|on| [on.r(), on.g(), on.b()]);
    if icon.svg.contains("currentColor") || backdrop.is_some() {
        let (ink, alpha) = icon_ink(text_dark());
        let [r, g, b, _] = ink.to_array();
        let on = backdrop.map_or(String::new(), |[r, g, b]| format!("-on{r:02x}{g:02x}{b:02x}"));
        let uri = format!("{}-rgb{r:02x}{g:02x}{b:02x}{on}.svg", uri.trim_end_matches(".svg"));
        super::recoloured_icons::note_recoloured_uri(&uri);
        return egui::Image::from_bytes(uri, themed_tag_icon_bytes(icon, [r, g, b], backdrop)).tint(alpha);
    }
    egui::Image::from_bytes(uri, icon.svg.as_bytes())
}

/// The colour `icon` is drawn in: the first `#RRGGBB` its artwork fills with.
/// `None` for an icon in the theme's text colour.
pub(in crate::app) fn tag_icon_accent(icon: TagIcon) -> Option<egui::Color32> {
    let start = icon.svg.find("fill=\"#")? + "fill=\"#".len();
    let hex = icon.svg.get(start..start + 6)?;
    let value = u32::from_str_radix(hex, 16).ok()?;
    Some(egui::Color32::from_rgb(
        (value >> 16) as u8,
        (value >> 8) as u8,
        value as u8,
    ))
}

/// Each tag icon redrawn in a colour, by icon name and that colour.
type ColoredIconBytes =
    std::cell::RefCell<std::collections::HashMap<(&'static str, [u8; 3]), std::sync::Arc<[u8]>>>;

/// `icon` drawn all in `color`, `size` points wide: over a fill of its own
/// accent, say, where the accent itself would not show.
pub(in crate::app) fn tag_icon_image_in(
    ctx: &egui::Context,
    icon: TagIcon,
    size: f32,
    color: egui::Color32,
) -> egui::Image<'static> {
    let uri = tag_icon_uri_for_pixels_per_point_and_size(icon.name, ctx.pixels_per_point(), size);
    let (ink, alpha) = icon_ink(color);
    let [r, g, b, _] = ink.to_array();
    let bytes = COLORED_SVGS.with(|cache| {
        cache
            .borrow_mut()
            .entry((icon.name, [r, g, b]))
            .or_insert_with(|| {
                let to = format!("#{r:02x}{g:02x}{b:02x}");
                let mut svg = icon.svg.replace("currentColor", &to);
                if let Some(accent) = tag_icon_accent(icon) {
                    let [ar, ag, ab, _] = accent.to_array();
                    for from in [
                        format!("#{ar:02X}{ag:02X}{ab:02X}"),
                        format!("#{ar:02x}{ag:02x}{ab:02x}"),
                    ] {
                        svg = svg.replace(&from, &to);
                    }
                }
                svg.into_bytes().into()
            })
            .clone()
    });
    let uri = format!("{}-in{r:02x}{g:02x}{b:02x}.svg", uri.trim_end_matches(".svg"));
    super::recoloured_icons::note_recoloured_uri(&uri);
    egui::Image::from_bytes(uri, bytes).tint(alpha)
}

/// Each tag icon in the theme: its text colour, and the backdrop its own
/// colours are darkened against (light mode only).
type ThemedIconBytes = std::cell::RefCell<
    std::collections::HashMap<(&'static str, [u8; 3], Option<[u8; 3]>), std::sync::Arc<[u8]>>,
>;

/// `icon` with `currentColor` as `rgb`, and, given a `backdrop`, each of its
/// own colours darkened until it reads against that backdrop. The ink is
/// left as it is, as button icons leave theirs, so the icon never draws
/// darker than the text beside it.
fn themed_tag_icon_bytes(
    icon: TagIcon,
    rgb: [u8; 3],
    backdrop: Option<[u8; 3]>,
) -> std::sync::Arc<[u8]> {
    THEMED_SVGS.with(|cache| {
        cache
            .borrow_mut()
            .entry((icon.name, rgb, backdrop))
            .or_insert_with(|| {
                let [r, g, b] = rgb;
                // Darkened before the ink goes in, so only the icon's own
                // colours are.
                let own = match backdrop {
                    Some(backdrop) => darken_hex_colors(icon.svg, backdrop),
                    None => icon.svg.to_owned(),
                };
                own.replace("currentColor", &format!("#{r:02x}{g:02x}{b:02x}"))
                    .into_bytes()
                    .into()
            })
            .clone()
    })
}

/// The contrast an icon's colour needs against its panel: WCAG's minimum
/// for graphics.
const ICON_CONTRAST: f32 = 3.0;

/// `svg` with every `#RRGGBB` darkened as [`readable_on`] does.
fn darken_hex_colors(svg: &str, backdrop: [u8; 3]) -> String {
    let mut out = String::with_capacity(svg.len());
    let mut rest = svg;
    while let Some(at) = rest.find('#') {
        out.push_str(&rest[..at]);
        let value = rest
            .get(at + 1..at + 7)
            .filter(|digits| {
                digits.bytes().all(|byte| byte.is_ascii_hexdigit())
                    && !rest[at + 7..].starts_with(|c: char| c.is_ascii_hexdigit())
            })
            .and_then(|digits| u32::from_str_radix(digits, 16).ok());
        match value {
            Some(value) => {
                let color = [(value >> 16) as u8, (value >> 8) as u8, value as u8];
                let [r, g, b] = readable_on(color, backdrop);
                let _ = write!(out, "#{r:02x}{g:02x}{b:02x}");
                rest = &rest[at + 7..];
            }
            None => {
                out.push('#');
                rest = &rest[at + 1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// `#RRGGBB` darkened as [`readable_on`] does, for a button icon's own
/// colours in light mode.
pub(in crate::app) fn darken_for_light_mode(hex: &str, backdrop: [u8; 3]) -> String {
    darken_hex_colors(hex, backdrop)
}

/// `color`, unchanged if it is white or already reaches [`ICON_CONTRAST`] on
/// `backdrop`, else darkened in OKLab lightness, keeping its hue, until it
/// does.
fn readable_on(color: [u8; 3], backdrop: [u8; 3]) -> [u8; 3] {
    // White is a highlight or a cut-out, never ink to darken.
    if color == [255; 3] || contrast(color, backdrop) >= ICON_CONTRAST {
        return color;
    }
    let [lightness, a, b] = to_oklab(color);
    (1..=100)
        .map(|step| from_oklab([(lightness - step as f32 * 0.01).max(0.0), a, b]))
        .find(|darker| contrast(*darker, backdrop) >= ICON_CONTRAST)
        .unwrap_or(color)
}

fn linear(channel: u8) -> f32 {
    let value = channel as f32 / 255.0;
    if value <= 0.04045 { value / 12.92 } else { ((value + 0.055) / 1.055).powf(2.4) }
}

fn encoded(value: f32) -> u8 {
    let value = if value <= 0.003_130_8 {
        12.92 * value
    } else {
        1.055 * value.max(0.0).powf(1.0 / 2.4) - 0.055
    };
    (value * 255.0).round().clamp(0.0, 255.0) as u8
}

/// WCAG contrast between two sRGB colours.
fn contrast(one: [u8; 3], other: [u8; 3]) -> f32 {
    let luminance =
        |[r, g, b]: [u8; 3]| 0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b);
    let (one, other) = (luminance(one), luminance(other));
    (one.max(other) + 0.05) / (one.min(other) + 0.05)
}

fn to_oklab([r, g, b]: [u8; 3]) -> [f32; 3] {
    let [r, g, b] = [linear(r), linear(g), linear(b)];
    let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    [
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    ]
}

fn from_oklab([lightness, a, b]: [f32; 3]) -> [u8; 3] {
    let l = (lightness + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
    let m = (lightness - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
    let s = (lightness - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
    [
        encoded(4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s),
        encoded(-1.268_438 * l + 2.609_757_4 * m - 0.341_319_38 * s),
        encoded(-0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s),
    ]
}

#[cfg(test)]
fn tag_icon_uri_for_pixels_per_point(icon: &str, pixels_per_point: f32) -> String {
    tag_icon_uri_for_pixels_per_point_and_size(icon, pixels_per_point, 16.0)
}

/// Keyed by icon, not group: one FOURCC draws different icons in different
/// games, and egui keeps the first bytes it is given for a URI.
fn tag_icon_uri_for_pixels_per_point_and_size(
    icon: &str,
    pixels_per_point: f32,
    size: f32,
) -> String {
    let dpi = (pixels_per_point * 100.0).round().max(1.0) as u32;
    let pixels = (size * pixels_per_point).round().max(1.0) as u32;
    format!("bytes://baboon_tag_icons/{icon}-dpi{dpi}-{pixels}px.svg")
}

std::thread_local! {
    static COLORED_SVGS: ColoredIconBytes = Default::default();
    static THEMED_SVGS: ThemedIconBytes = Default::default();
    static TAG_ICONS: std::cell::RefCell<std::collections::HashMap<(u32, GameId), TagIcon>> =
        Default::default();
}

/// Empties the recoloured tag icons, for a theme that changed colours. Their
/// URIs carry their colours; the images egui made from them are forgotten
/// through [`super::recoloured_icons::note_recoloured_uri`].
pub(super) fn forget_tag_icon_svgs() {
    COLORED_SVGS.with(|cache| cache.borrow_mut().clear());
    THEMED_SVGS.with(|cache| cache.borrow_mut().clear());
}

#[cfg(test)]
mod tests {
    //! Which icon each group takes, and how icons are recoloured.

    use super::*;

    fn icon(fourcc: [u8; 4], game: GameId) -> &'static str {
        tag_icon(Some(u32::from_be_bytes(fourcc)), Some(game)).name
    }

    /// A FOURCC means a different group in some games, and each game's tag
    /// takes the icon of what it is there.
    #[test]
    fn a_fourcc_takes_the_icon_of_its_group_in_that_game() {
        // Halo 2's chocolate mountain; Reach's, H4's and H2A's cheap light.
        assert_eq!(icon(*b"gldf", GameId::Halo2), "chocolate_mountain");
        for game in [GameId::HaloReach, GameId::Halo4, GameId::Halo2Amp] {
            assert_eq!(icon(*b"gldf", game), "default_tag", "{game:?}");
        }
        // Halo CE's meter shader; H2A's and H4's structure meta.
        assert_eq!(icon(*b"smet", GameId::HaloCe), "shader");
        assert_eq!(icon(*b"smet", GameId::Halo4), "default_tag");
        assert_eq!(icon(*b"smet", GameId::Halo2Amp), "default_tag");
        // Halo CE's `mode` is named `model` there; `hlmt` is `model` too.
        assert_eq!(icon(*b"mode", GameId::HaloCe), "render_model");
        assert_eq!(icon(*b"mode", GameId::HaloReach), "render_model");
        assert_eq!(icon(*b"hlmt", GameId::HaloReach), "model");
        assert_eq!(icon(*b"mod2", GameId::HaloCe), "render_model");
        // A group a game doesn't have is nothing in it.
        assert_eq!(icon(*b"mod2", GameId::HaloReach), "default_tag");
        assert_eq!(icon(*b"actr", GameId::Halo3), "default_tag");
        // Without a game a FOURCC says nothing.
        assert_eq!(
            tag_icon(Some(u32::from_be_bytes(*b"bipd")), None).name,
            "default_tag"
        );
    }

    /// Every kind of shader in every game draws the shader icon, found by
    /// ancestry: Halo 3 on inherit `render_method`, Halo CE's inherit
    /// `shader`. Groups that only share a name or prefix don't.
    #[test]
    fn every_shader_type_draws_the_shader_icon() {
        for (game, fourccs) in [
            (
                GameId::HaloCe,
                &[
                    b"shdr", b"senv", b"soso", b"schi", b"scex", b"sotr", b"sgla", b"smet",
                    b"spla", b"swat",
                ][..],
            ),
            (GameId::Halo2, &[b"shad"][..]),
            (
                GameId::Halo3,
                &[
                    b"rm  ", b"rmsh", b"rmtr", b"rmw ", b"rmd ", b"rmfl", b"rmhg", b"rmsk",
                    b"rmct", b"rmcs", b"rmb ", b"rmlv", b"?rmp", b"?rmc",
                ][..],
            ),
            (GameId::Halo3Odst, &[b"rmss", b"rmbk"][..]),
            (
                GameId::HaloReach,
                &[b"rmss", b"rmgl", b"rmfu", b"rmfs", b"rmmx", b"rmmm"][..],
            ),
            (GameId::Halo4, &[b"rmwf", b"rmsh"][..]),
            (GameId::CampaignEvolved, &[b"rmsh", b"rmtr"][..]),
        ] {
            for fourcc in fourccs {
                assert_eq!(
                    icon(**fourcc, game),
                    "shader",
                    "{game:?} {:?}",
                    String::from_utf8_lossy(*fourcc)
                );
            }
        }
        for (game, fourcc) in [
            (GameId::HaloReach, b"rmbl"),
            (GameId::HaloReach, b"rmdf"),
            (GameId::HaloReach, b"rmop"),
            (GameId::HaloReach, b"rmt2"),
            (GameId::Halo2, b"slit"),
            (GameId::Halo2, b"pixl"),
            (GameId::Halo3, b"vtsh"),
        ] {
            assert_eq!(
                icon(*fourcc, game),
                "default_tag",
                "{game:?} {:?}",
                String::from_utf8_lossy(fourcc)
            );
        }
        assert_eq!(icon(*b"stem", GameId::Halo2), "shader_template");
        assert_eq!(icon(*b"spas", GameId::Halo2), "shader_pass");
    }

    #[test]
    fn halo_script_source_files_use_the_script_icon_across_games() {
        for game in [
            GameId::Halo2,
            GameId::Halo3,
            GameId::Halo3Odst,
            GameId::HaloReach,
            GameId::CampaignEvolved,
            GameId::Halo2Amp,
            GameId::Halo4,
        ] {
            assert_eq!(icon(*b"hsc*", game), "scenario_hs_source_file", "{game:?}");
        }
    }

    #[test]
    fn globals_fallback_preserves_specific_icons() {
        let mut checked = 0;
        for game in GameId::ALL {
            let groups = crate::app::help::bundled_group_hierarchy(Some(game));
            for name in [
                "ai_dialogue_globals",
                "ai_globals",
                "rasterizer_globals",
                "multiplayer_globals",
                "sound_globals",
            ] {
                if let Some(group) = groups.group_named(name) {
                    assert_eq!(
                        tag_icon(Some(group), Some(game)).name,
                        "default_globals",
                        "{game:?} {name}"
                    );
                    checked += 1;
                }
            }
        }
        assert!(checked > 0);
        assert_eq!(
            icon(*b"hudg", GameId::HaloCe),
            "hud_definition",
            "keep the dedicated HUD globals icon"
        );
        assert_eq!(icon(*b"bitm", GameId::Halo3), "bitmap");
    }

    #[test]
    fn particle_and_imposter_icons_stay_on_the_requested_types() {
        let mut checked = 0;
        for game in GameId::ALL {
            let groups = crate::app::help::bundled_group_hierarchy(Some(game));
            for name in [
                "instance_imposter_definition",
                "particle_system",
                "weather_particle_system",
                "cheap_particle_emitter",
                "particleman",
            ] {
                if let Some(group) = groups.group_named(name) {
                    checked += 1;
                    assert_eq!(
                        tag_icon(Some(group), Some(game)).name,
                        "default_tag",
                        "{game:?} {name}"
                    );
                }
            }
        }
        assert!(checked > 0, "the definitions must contain the tested groups");
    }

    /// The model preview's toggles fill with their icon's colour and draw the
    /// icon over it in white.
    #[test]
    fn a_tag_icon_takes_its_fill_as_its_accent_and_draws_in_another_colour() {
        let icon = tag_icon(Some(u32::from_be_bytes(*b"coll")), Some(GameId::Halo3));
        assert_eq!(tag_icon_accent(icon), Some(egui::Color32::from_rgb(0xED, 0x5E, 0xBE)));
        let ctx = egui::Context::default();
        let image = tag_icon_image_in(&ctx, icon, 16.0, egui::Color32::WHITE);
        let egui::ImageSource::Bytes { bytes, .. } = image.source(&ctx) else {
            panic!("an icon from bytes");
        };
        let svg = std::str::from_utf8(&bytes).unwrap();
        assert!(svg.contains("#ffffff") && !svg.contains("#ED5EBE"), "{svg}");
    }

    #[test]
    fn current_color_icons_reuse_bytes_for_each_theme_color() {
        let icon = tag_icon!("default_tag");
        let dark = themed_tag_icon_bytes(icon, [255; 3], None);
        assert!(std::sync::Arc::ptr_eq(&dark, &themed_tag_icon_bytes(icon, [255; 3], None)));
        let light = themed_tag_icon_bytes(icon, [0; 3], None);
        assert!(!std::sync::Arc::ptr_eq(&dark, &light));
        assert!(std::str::from_utf8(&dark).unwrap().contains("#ffffff"));
        assert!(std::str::from_utf8(&light).unwrap().contains("#000000"));
        assert!(!std::str::from_utf8(&dark).unwrap().contains("currentColor"));
    }

    /// In light mode only an icon's own colours are darkened: its ink, the
    /// theme's text colour, stays as the theme wrote it, even one too faint
    /// to reach 3:1 on the backdrop.
    #[test]
    fn light_mode_leaves_a_tag_icons_ink_undarkened() {
        let icon = tag_icon!("default_tag");
        assert!(icon.svg.contains("currentColor"));
        let backdrop = [235, 229, 224];
        let faint = [0xC8, 0xC8, 0xC8];
        assert!(contrast(faint, backdrop) < ICON_CONTRAST);
        let svg = themed_tag_icon_bytes(icon, faint, Some(backdrop));
        assert!(std::str::from_utf8(&svg).unwrap().contains("#c8c8c8"));
    }

    /// Every `#RRGGBB` an icon paints with, fills, strokes and gradient
    /// stops alike: the colours [`darken_hex_colors`] changes.
    fn painted_colors(svg: &str) -> Vec<[u8; 3]> {
        svg.match_indices('#')
            .filter_map(|(at, _)| {
                let digits = svg.get(at + 1..at + 7)?;
                let whole = digits.bytes().all(|byte| byte.is_ascii_hexdigit())
                    && !svg[at + 7..].starts_with(|c: char| c.is_ascii_hexdigit());
                let value = u32::from_str_radix(digits, 16).ok().filter(|_| whole)?;
                Some([(value >> 16) as u8, (value >> 8) as u8, value as u8])
            })
            .collect()
    }

    /// The colour scan sees strokes and gradient stops, not only fills.
    #[test]
    fn painted_colors_include_strokes_and_gradient_stops() {
        let svg = r##"<path fill="#112233" stroke="#445566"/><stop stop-color="#778899"/><use href="#a"/>"##;
        assert_eq!(painted_colors(svg), vec![[0x11, 0x22, 0x33], [0x44, 0x55, 0x66], [0x77, 0x88, 0x99]]);
    }

    /// On a light backdrop every coloured icon is darkened to read at 3:1,
    /// keeping its hue; one that already reads keeps its colour.
    #[test]
    fn light_mode_icons_darken_until_they_read() {
        let backdrop = [235, 229, 224];
        let yellow = readable_on([0xF8, 0xBE, 0x00], backdrop);
        assert!(contrast(yellow, backdrop) >= ICON_CONTRAST, "{yellow:?}");
        assert!(yellow[0] > yellow[2] && yellow[1] > yellow[2], "still yellow: {yellow:?}");
        assert_eq!(readable_on([0x3A, 0x1C, 0x08], backdrop), [0x3A, 0x1C, 0x08]);
        assert_eq!(readable_on([255; 3], backdrop), [255; 3], "white stays white");
        for (icon, _) in GROUP_ICONS {
            let svg = themed_tag_icon_bytes(*icon, [0; 3], Some(backdrop));
            let svg = std::str::from_utf8(&svg).unwrap();
            for color in painted_colors(svg) {
                assert!(
                    color == [255; 3] || contrast(color, backdrop) >= ICON_CONTRAST - 0.01,
                    "{}: {color:?}",
                    icon.name
                );
            }
        }
        let biped = themed_tag_icon_bytes(tag_icon!("biped"), [0; 3], Some(backdrop));
        assert!(!std::str::from_utf8(&biped).unwrap().to_lowercase().contains("#ff6619"));
    }

    /// In each light theme, every tag icon reads at 3:1 on every surface
    /// icons sit on: the warm theme's tab bar and sand wells, the classic
    /// theme's darker page. Each is darkened for the darkest of them.
    #[test]
    fn light_mode_icons_read_on_every_surface_they_sit_on() {
        use crate::app::ui_kit::{icon_backdrop, icon_backdrops, themes::BuiltIn, with_built_in};
        for theme in [BuiltIn::Light, BuiltIn::ClassicLight] {
            with_built_in(theme, || {
                let rgb = |colour: egui::Color32| [colour.r(), colour.g(), colour.b()];
                let darkest = rgb(icon_backdrop().unwrap());
                for (icon, _) in GROUP_ICONS {
                    let svg = themed_tag_icon_bytes(*icon, [0; 3], Some(darkest));
                    let svg = std::str::from_utf8(&svg).unwrap();
                    for color in painted_colors(svg) {
                        if color == [255; 3] {
                            continue;
                        }
                        for surface in icon_backdrops() {
                            let ratio = contrast(color, rgb(surface));
                            assert!(
                                ratio >= ICON_CONTRAST - 0.01,
                                "{theme:?} {}: {color:?} on {surface:?} at {ratio:.2}",
                                icon.name
                            );
                        }
                    }
                }
            });
        }
    }

    /// Every group the icon table names exists, with that name, in some
    /// game: an entry that matches nothing is a typo or a renamed group.
    #[test]
    fn every_icon_table_entry_names_a_real_group() {
        for (icon, members) in GROUP_ICONS {
            for (fourcc, name) in *members {
                let group_tag = u32::from_be_bytes(**fourcc);
                let mut found = false;
                for game in GameId::ALL {
                    if crate::app::help::bundled_group_hierarchy(Some(game)).name(group_tag)
                        == Some(*name)
                    {
                        found = true;
                        assert_eq!(
                            tag_icon(Some(group_tag), Some(game)).name,
                            icon.name,
                            "{game:?} {name} must use its assigned icon"
                        );
                    }
                }
                assert!(
                    found,
                    "{} {:?} {name}",
                    icon.name,
                    String::from_utf8_lossy(*fourcc)
                );
            }
        }
    }

    #[test]
    fn themed_tag_icons_load_as_svg() {
        let ctx = egui::Context::default();
        egui_extras::install_image_loaders(&ctx);
        for asset in [DEFAULT_ICON, SHADER_ICON]
            .into_iter()
            .chain(GROUP_ICONS.iter().map(|(icon, _)| *icon))
        {
            let icon = tag_icon_image(&ctx, asset, 16.0);
            match icon.load_for_size(&ctx, Vec2::splat(16.0)) {
                Ok(egui::load::TexturePoll::Ready { .. }) => {}
                Ok(_) => panic!("embedded SVG should load immediately"),
                Err(error) => panic!("icon {} failed to load: {error}", asset.name),
            }
        }
    }

    #[test]
    fn tag_icon_uri_changes_with_pixels_per_point() {
        let low = tag_icon_uri_for_pixels_per_point("bipd", 1.0);
        let high = tag_icon_uri_for_pixels_per_point("bipd", 2.0);
        assert_ne!(low, high);
        assert!(low.contains("dpi100"));
        assert!(high.contains("dpi200"));
    }
}
