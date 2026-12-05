//! G-opt: each option read the old way and by name, over every kit tag of
//! its group.

use super::*;

/// What the code read an option as before reading it by name.
#[derive(Clone, Copy, Debug)]
enum Old {
    /// `value & bit != 0`, read from the field's raw value, so the by-name
    /// read (the option at the named index) is a second path to the bit.
    Bit(i128),
    /// `value == n`. The engine's by-name enum read compares the same raw
    /// value with the named option's index, so for these rows the gate
    /// checks only that the name maps to `n` and that tags holding `n` keep
    /// the name.
    Value(i128),
    /// A set option whose stored name starts with one of these, as
    /// `read_flag_names` and `starts_with` read it; an option the layout
    /// lacks reads unset by name.
    Prefix(&'static [&'static str]),
}

/// G-opt: one option read the old way and by name, over every kit tag of a
/// group. `path` walks blocks to the field: each segment but the last is a
/// block whose every element is read.
struct OptionRow {
    kit: &'static str,
    game: GameId,
    extension: &'static str,
    path: &'static str,
    old: Old,
    name: &'static str,
    /// A control, which must fail in this way, so the gate shows that each
    /// kind of failure can fire.
    control: Option<Fails>,
    /// The option is the one after `name`, for one whose own name another
    /// option shares (`... forward/backward` after each kind of loop).
    after: bool,
    /// What older layouts label the option, tried after `name`.
    older: &'static [&'static str],
}

/// One way a row can fail the gate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fails {
    /// A tag reads one way by number and another by name.
    Disagree,
    /// A tag holds the bit, but the field's list has no option of the name.
    Missing,
    /// The name is another option than the row's number.
    Elsewhere,
    /// The path reaches no tag of the group.
    NoTags,
}

impl OptionRow {
    /// `name`, then its older labels.
    fn labels(&self) -> impl Iterator<Item = &'static str> {
        std::iter::once(self.name).chain(self.older.iter().copied())
    }
}

const fn row(
    kit: &'static str,
    game: GameId,
    extension: &'static str,
    path: &'static str,
    old: Old,
    name: &'static str,
) -> OptionRow {
    OptionRow {
        kit,
        game,
        extension,
        path,
        old,
        name,
        control: None,
        after: false,
        older: &[],
    }
}

/// A row whose option older layouts label otherwise.
const fn labelled(
    kit: &'static str,
    game: GameId,
    extension: &'static str,
    path: &'static str,
    old: Old,
    name: &'static str,
    older: &'static [&'static str],
) -> OptionRow {
    OptionRow {
        older,
        ..row(kit, game, extension, path, old, name)
    }
}

const fn after(
    kit: &'static str,
    game: GameId,
    extension: &'static str,
    path: &'static str,
    old: Old,
    name: &'static str,
) -> OptionRow {
    OptionRow {
        after: true,
        ..row(kit, game, extension, path, old, name)
    }
}

const HCE: (&str, GameId) = ("BLAM_TEST_HCEEK", GameId::HaloCe);
const H2: (&str, GameId) = ("BLAM_TEST_H2EK", GameId::Halo2);
const H3: (&str, GameId) = ("BLAM_TEST_H3EK", GameId::Halo3);
const ODST: (&str, GameId) = ("BLAM_TEST_ODSTEK", GameId::Halo3Odst);
const REACH: (&str, GameId) = ("BLAM_TEST_HREK", GameId::HaloReach);
const H4: (&str, GameId) = ("BLAM_TEST_H4EK", GameId::Halo4);

/// Every option the refactor reads by name, against the number it replaced.
#[rustfmt::skip]
const OPTION_ROWS: &[OptionRow] = &[
    // A control: the wrong name for a bit.
    OptionRow { control: Some(Fails::Elsewhere), ..row(HCE.0, HCE.1, "particle", "flags", Old::Bit(0x1), "dies at rest") },
    // A control: a name no layout lists, on a bit kit tags set.
    OptionRow { control: Some(Fails::Missing), ..row(HCE.0, HCE.1, "particle", "flags", Old::Bit(0x1), "no option has this name") },
    // A control: a prefix that several set options share, against one of
    // them by name.
    OptionRow { control: Some(Fails::Disagree), ..row(H3.0, H3.1, "particle", "appearance flags", Old::Prefix(&["random"]), "random u mirror") },
    // A control: a path that reaches nothing.
    OptionRow { control: Some(Fails::NoTags), ..row(HCE.0, HCE.1, "particle", "no field has this name", Old::Bit(0x1), "can animate backwards") },
    // ce::effects
    row(HCE.0, HCE.1, "particle", "flags", Old::Bit(0x1), "can animate backwards"),
    row(HCE.0, HCE.1, "particle", "flags", Old::Bit(0x2), "animation stops at rest"),
    row(HCE.0, HCE.1, "particle", "flags", Old::Bit(0x4), "animation starts on random frame"),
    row(HCE.0, HCE.1, "particle", "flags", Old::Bit(0x8), "animate once per frame"),
    row(HCE.0, HCE.1, "particle", "flags", Old::Bit(0x10), "dies at rest"),
    row(HCE.0, HCE.1, "particle", "flags", Old::Bit(0x20), "dies on contact with structure"),
    row(HCE.0, HCE.1, "particle", "flags", Old::Bit(0x40), "tint from diffuse texture"),
    row(HCE.0, HCE.1, "particle", "flags", Old::Bit(0x100), "dies on contact with air"),
    row(HCE.0, HCE.1, "particle", "flags", Old::Bit(0x200), "self-illuminated"),
    row(HCE.0, HCE.1, "particle", "flags", Old::Bit(0x400), "random horizontal mirroring"),
    row(HCE.0, HCE.1, "particle", "flags", Old::Bit(0x800), "random vertical mirroring"),
    row(HCE.0, HCE.1, "particle", "shader flags", Old::Bit(0x2), "nonlinear tint"),
    row(HCE.0, HCE.1, "point_physics", "flags", Old::Bit(0x2), "collides with structures"),
    row(HCE.0, HCE.1, "point_physics", "flags", Old::Bit(0x20), "no gravity"),
    row(H2.0, H2.1, "point_physics", "flags", Old::Bit(0x2), "collides with structures"),
    row(H2.0, H2.1, "point_physics", "flags", Old::Bit(0x20), "no gravity"),
    row(HCE.0, HCE.1, "effect", "events/parts/flags", Old::Bit(0x1), "face down regardless of location (decals)"),
    row(HCE.0, HCE.1, "effect", "events/particles/flags", Old::Bit(0x8), "interpolate tint as HSV"),
    row(HCE.0, HCE.1, "effect", "events/particles/flags", Old::Bit(0x10), "... across the long hue path"),
    row(HCE.0, HCE.1, "effect", "events/particles/distribution function", Old::Value(0), "start"),
    row(HCE.0, HCE.1, "effect", "events/particles/distribution function", Old::Value(1), "end"),
    row(HCE.0, HCE.1, "effect", "events/particles/distribution function", Old::Value(2), "constant"),
    row(HCE.0, HCE.1, "effect", "events/particles/distribution function", Old::Value(3), "buildup"),
    row(HCE.0, HCE.1, "effect", "events/particles/distribution function", Old::Value(4), "falloff"),
    row(HCE.0, HCE.1, "effect", "events/particles/distribution function", Old::Value(5), "buildup and falloff"),
    row(HCE.0, HCE.1, "particle", "anchor", Old::Value(0), "with primary"),
    row(HCE.0, HCE.1, "particle", "anchor", Old::Value(1), "with screen space"),
    row(HCE.0, HCE.1, "particle", "anchor", Old::Value(2), "zsprite"),
    // ce::contrails
    row(HCE.0, HCE.1, "contrail", "flags", Old::Bit(0x1), "first point unfaded"),
    row(HCE.0, HCE.1, "contrail", "flags", Old::Bit(0x2), "last point unfaded"),
    row(HCE.0, HCE.1, "contrail", "flags", Old::Bit(0x40), "edge effect fades slowly"),
    row(HCE.0, HCE.1, "contrail", "shader flags", Old::Bit(0x2), "nonlinear tint"),
    row(HCE.0, HCE.1, "contrail", "scale flags", Old::Bit(0x1), "point generation rate"),
    row(HCE.0, HCE.1, "contrail", "scale flags", Old::Bit(0x2), "point velocity"),
    row(HCE.0, HCE.1, "contrail", "scale flags", Old::Bit(0x4), "point velocity delta"),
    row(HCE.0, HCE.1, "contrail", "scale flags", Old::Bit(0x8), "point velocity cone angle"),
    row(HCE.0, HCE.1, "contrail", "scale flags", Old::Bit(0x20), "sequence animation rate"),
    row(HCE.0, HCE.1, "contrail", "scale flags", Old::Bit(0x40), "texture scale u"),
    row(HCE.0, HCE.1, "contrail", "scale flags", Old::Bit(0x80), "texture scale v"),
    row(HCE.0, HCE.1, "contrail", "scale flags", Old::Bit(0x100), "texture animation u"),
    row(HCE.0, HCE.1, "contrail", "scale flags", Old::Bit(0x200), "texture animation v"),
    row(HCE.0, HCE.1, "contrail", "point states/scale flags", Old::Bit(0x1), "duration"),
    row(HCE.0, HCE.1, "contrail", "point states/scale flags", Old::Bit(0x2), "duration delta"),
    row(HCE.0, HCE.1, "contrail", "point states/scale flags", Old::Bit(0x4), "transition duration"),
    row(HCE.0, HCE.1, "contrail", "point states/scale flags", Old::Bit(0x8), "transition duration delta"),
    row(HCE.0, HCE.1, "contrail", "point states/scale flags", Old::Bit(0x10), "width"),
    row(HCE.0, HCE.1, "contrail", "point states/scale flags", Old::Bit(0x20), "color"),
    row(HCE.0, HCE.1, "contrail", "render type", Old::Value(0), "vertical orientation"),
    row(HCE.0, HCE.1, "contrail", "render type", Old::Value(1), "horizontal orientation"),
    row(HCE.0, HCE.1, "contrail", "render type", Old::Value(2), "media mapped"),
    row(HCE.0, HCE.1, "contrail", "render type", Old::Value(3), "ground mapped"),
    row(HCE.0, HCE.1, "contrail", "render type", Old::Value(4), "viewer facing"),
    row(HCE.0, HCE.1, "contrail", "render type", Old::Value(5), "double-marker linked"),
    row(HCE.0, HCE.1, "contrail", "framebuffer fade mode", Old::Value(0), "none"),
    row(HCE.0, HCE.1, "contrail", "framebuffer fade mode", Old::Value(1), "fade when perpendicular"),
    row(HCE.0, HCE.1, "contrail", "framebuffer fade mode", Old::Value(2), "fade when parallel"),
    // ce::widgets
    row(HCE.0, HCE.1, "light_volume", "flags", Old::Bit(0x1), "interpolate color in hsv"),
    row(HCE.0, HCE.1, "light_volume", "flags", Old::Bit(0x2), "...more colors"),
    row(HCE.0, HCE.1, "lightning", "markers/flags", Old::Bit(0x1), "not connected to next marker"),
    row(HCE.0, HCE.1, "lightning", "shader/shader flags", Old::Bit(0x2), "nonlinear tint"),
    row(HCE.0, HCE.1, "bitmap", "type", Old::Value(3), "sprites"),
    row(HCE.0, HCE.1, "glow", "glow flags", Old::Bit(0x1), "modify particle color in range"),
    row(HCE.0, HCE.1, "glow", "glow flags", Old::Bit(0x2), "particles move backwards"),
    row(HCE.0, HCE.1, "glow", "glow flags", Old::Bit(0x4), "particles move in both directions"),
    row(HCE.0, HCE.1, "glow", "glow flags", Old::Bit(0x8), "trailing particles fade over time"),
    row(HCE.0, HCE.1, "glow", "glow flags", Old::Bit(0x10), "trailing particles shrink over time"),
    row(HCE.0, HCE.1, "glow", "glow flags", Old::Bit(0x20), "trailing particles slow over time"),
    row(HCE.0, HCE.1, "glow", "boundary effect", Old::Value(0), "bounce"),
    row(HCE.0, HCE.1, "glow", "boundary effect", Old::Value(1), "wrap"),
    row(HCE.0, HCE.1, "glow", "normal particle distribution", Old::Value(0), "distributed randomly"),
    row(HCE.0, HCE.1, "glow", "normal particle distribution", Old::Value(1), "distributed uniformly"),
    row(HCE.0, HCE.1, "glow", "trailing particle distribution", Old::Value(0), "emit vertically"),
    row(HCE.0, HCE.1, "glow", "trailing particle distribution", Old::Value(1), "emit normal (up)"),
    row(HCE.0, HCE.1, "glow", "trailing particle distribution", Old::Value(2), "emit randomly"),
    // ce::shaders
    row(HCE.0, HCE.1, "shader_transparent_chicago", "flags", Old::Bit(0x1), "alpha-tested"),
    row(HCE.0, HCE.1, "shader_transparent_chicago", "flags", Old::Bit(0x2), "decal"),
    row(HCE.0, HCE.1, "shader_transparent_chicago", "flags", Old::Bit(0x4), "two-sided"),
    row(HCE.0, HCE.1, "shader_transparent_chicago", "flags", Old::Bit(0x8), "first map is in screenspace"),
    row(HCE.0, HCE.1, "shader_transparent_chicago", "flags", Old::Bit(0x80), "numeric"),
    row(HCE.0, HCE.1, "shader_transparent_chicago", "maps/flags", Old::Bit(0x2), "alpha replicate"),
    row(HCE.0, HCE.1, "shader_transparent_chicago", "maps/flags", Old::Bit(0x4), "u-clamped"),
    row(HCE.0, HCE.1, "shader_transparent_chicago", "maps/flags", Old::Bit(0x8), "v-clamped"),
    row(HCE.0, HCE.1, "shader_transparent_chicago", "extra flags", Old::Bit(0x1), "don't fade active-camouflage"),
    row(HCE.0, HCE.1, "shader_transparent_chicago", "extra flags", Old::Bit(0x2), "numeric countdown timer"),
    row(HCE.0, HCE.1, "shader_transparent_chicago", "extra flags", Old::Bit(0x4), "custom edition blending"),
    row(HCE.0, HCE.1, "shader_transparent_chicago_extended", "flags", Old::Bit(0x1), "alpha-tested"),
    row(HCE.0, HCE.1, "shader_transparent_chicago_extended", "flags", Old::Bit(0x2), "decal"),
    row(HCE.0, HCE.1, "shader_transparent_chicago_extended", "flags", Old::Bit(0x4), "two-sided"),
    row(HCE.0, HCE.1, "shader_transparent_chicago_extended", "flags", Old::Bit(0x8), "first map is in screenspace"),
    row(HCE.0, HCE.1, "shader_transparent_chicago_extended", "flags", Old::Bit(0x80), "numeric"),
    row(HCE.0, HCE.1, "shader_transparent_chicago_extended", "4 stage maps/flags", Old::Bit(0x2), "alpha replicate"),
    row(HCE.0, HCE.1, "shader_transparent_chicago_extended", "4 stage maps/flags", Old::Bit(0x4), "u-clamped"),
    row(HCE.0, HCE.1, "shader_transparent_chicago_extended", "4 stage maps/flags", Old::Bit(0x8), "v-clamped"),
    row(HCE.0, HCE.1, "shader_transparent_chicago_extended", "2 stage maps/flags", Old::Bit(0x2), "alpha replicate"),
    row(HCE.0, HCE.1, "shader_transparent_chicago_extended", "2 stage maps/flags", Old::Bit(0x4), "u-clamped"),
    row(HCE.0, HCE.1, "shader_transparent_chicago_extended", "2 stage maps/flags", Old::Bit(0x8), "v-clamped"),
    row(HCE.0, HCE.1, "shader_transparent_chicago_extended", "extra flags", Old::Bit(0x1), "don't fade active-camouflage"),
    row(HCE.0, HCE.1, "shader_transparent_chicago_extended", "extra flags", Old::Bit(0x2), "numeric countdown timer"),
    row(HCE.0, HCE.1, "shader_transparent_chicago_extended", "extra flags", Old::Bit(0x4), "custom edition blending"),
    row(HCE.0, HCE.1, "shader_transparent_generic", "flags", Old::Bit(0x1), "alpha-tested"),
    row(HCE.0, HCE.1, "shader_transparent_generic", "flags", Old::Bit(0x2), "decal"),
    row(HCE.0, HCE.1, "shader_transparent_generic", "flags", Old::Bit(0x4), "two-sided"),
    row(HCE.0, HCE.1, "shader_transparent_generic", "flags", Old::Bit(0x8), "first map is in screenspace"),
    row(HCE.0, HCE.1, "shader_transparent_generic", "flags", Old::Bit(0x80), "numeric"),
    row(HCE.0, HCE.1, "shader_transparent_generic", "maps/flags", Old::Bit(0x2), "u-clamped"),
    row(HCE.0, HCE.1, "shader_transparent_generic", "maps/flags", Old::Bit(0x4), "v-clamped"),
    row(HCE.0, HCE.1, "shader_transparent_generic", "stages/flags", Old::Bit(0x1), "color mux"),
    row(HCE.0, HCE.1, "shader_transparent_generic", "stages/flags", Old::Bit(0x2), "alpha mux"),
    row(HCE.0, HCE.1, "shader_transparent_generic", "stages/flags", Old::Bit(0x4), "A-out controls color0 animation"),
    row(HCE.0, HCE.1, "shader_transparent_glass", "flags", Old::Bit(0x1), "alpha-tested"),
    row(HCE.0, HCE.1, "shader_transparent_glass", "flags", Old::Bit(0x2), "decal"),
    row(HCE.0, HCE.1, "shader_transparent_glass", "flags", Old::Bit(0x4), "two-sided"),
    row(HCE.0, HCE.1, "shader_transparent_glass", "flags", Old::Bit(0x8), "bump map is specular mask"),
    row(HCE.0, HCE.1, "shader_transparent_meter", "flags", Old::Bit(0x1), "decal"),
    row(HCE.0, HCE.1, "shader_transparent_meter", "flags", Old::Bit(0x2), "two-sided"),
    row(HCE.0, HCE.1, "shader_transparent_meter", "flags", Old::Bit(0x4), "flash color is negative"),
    row(HCE.0, HCE.1, "shader_transparent_meter", "flags", Old::Bit(0x8), "tint mode-2"),
    row(HCE.0, HCE.1, "shader_transparent_water", "flags", Old::Bit(0x1), "base map alpha modulates reflection"),
    row(HCE.0, HCE.1, "shader_transparent_water", "flags", Old::Bit(0x2), "base map color modulates background"),
    row(HCE.0, HCE.1, "shader_model", "flags", Old::Bit(0x1), "detail after reflection"),
    row(HCE.0, HCE.1, "shader_model", "flags", Old::Bit(0x2), "two-sided"),
    row(HCE.0, HCE.1, "shader_model", "flags", Old::Bit(0x4), "not alpha-tested"),
    row(HCE.0, HCE.1, "shader_model", "flags", Old::Bit(0x8), "alpha-blended decal"),
    row(HCE.0, HCE.1, "shader_model", "flags", Old::Bit(0x40), "multipurpose map uses OG Xbox channel order"),
    row(HCE.0, HCE.1, "globals", "rasterizer data/flags", Old::Bit(0x1), "tint edge density"),
    row(HCE.0, HCE.1, "shader_environment", "flags", Old::Bit(0x1), "alpha-tested"),
    // ce::lights
    row(HCE.0, HCE.1, "lens_flare", "reflections/flags", Old::Bit(0x1), "align rotation with screen center"),
    row(HCE.0, HCE.1, "lens_flare", "reflections/flags", Old::Bit(0x2), "radius NOT scaled by distance"),
    row(HCE.0, HCE.1, "lens_flare", "reflections/flags", Old::Bit(0x4), "radius scaled by occlusion factor"),
    row(HCE.0, HCE.1, "lens_flare", "reflections/flags", Old::Bit(0x1), "interpolate color in hsv"),
    row(HCE.0, HCE.1, "lens_flare", "reflections/flags", Old::Bit(0x2), "...more colors"),
    row(HCE.0, HCE.1, "lens_flare", "occlusion offset direction", Old::Value(0), "toward viewer"),
    row(HCE.0, HCE.1, "lens_flare", "occlusion offset direction", Old::Value(1), "marker forward"),
    row(HCE.0, HCE.1, "lens_flare", "occlusion offset direction", Old::Value(2), "none"),
    row(HCE.0, HCE.1, "light", "flags", Old::Bit(0x1), "dynamic"),
    row(HCE.0, HCE.1, "light", "flags", Old::Bit(0x4), "don't light own object"),
    row(HCE.0, HCE.1, "light", "interpolation flags", Old::Bit(0x1), "blend in hsv"),
    row(HCE.0, HCE.1, "light", "interpolation flags", Old::Bit(0x2), "...more colors"),
    // CE function slots (the kit's equipment, garbage and placeholders carry no attachments)
    row(HCE.0, HCE.1, "biped", "attachments/primary scale", Old::Value(0), "none"),
    row(HCE.0, HCE.1, "biped", "attachments/primary scale", Old::Value(1), "A out"),
    row(HCE.0, HCE.1, "biped", "attachments/primary scale", Old::Value(2), "B out"),
    row(HCE.0, HCE.1, "biped", "attachments/primary scale", Old::Value(3), "C out"),
    row(HCE.0, HCE.1, "biped", "attachments/primary scale", Old::Value(4), "D out"),
    row(HCE.0, HCE.1, "biped", "attachments/secondary scale", Old::Value(0), "none"),
    row(HCE.0, HCE.1, "biped", "attachments/secondary scale", Old::Value(1), "A out"),
    row(HCE.0, HCE.1, "biped", "attachments/secondary scale", Old::Value(2), "B out"),
    row(HCE.0, HCE.1, "biped", "attachments/secondary scale", Old::Value(3), "C out"),
    row(HCE.0, HCE.1, "biped", "attachments/secondary scale", Old::Value(4), "D out"),
    row(HCE.0, HCE.1, "biped", "attachments/change color", Old::Value(0), "none"),
    row(HCE.0, HCE.1, "biped", "attachments/change color", Old::Value(1), "A"),
    row(HCE.0, HCE.1, "biped", "attachments/change color", Old::Value(2), "B"),
    row(HCE.0, HCE.1, "biped", "attachments/change color", Old::Value(3), "C"),
    row(HCE.0, HCE.1, "biped", "attachments/change color", Old::Value(4), "D"),
    row(HCE.0, HCE.1, "vehicle", "attachments/primary scale", Old::Value(0), "none"),
    row(HCE.0, HCE.1, "vehicle", "attachments/primary scale", Old::Value(1), "A out"),
    row(HCE.0, HCE.1, "vehicle", "attachments/primary scale", Old::Value(2), "B out"),
    row(HCE.0, HCE.1, "vehicle", "attachments/primary scale", Old::Value(3), "C out"),
    row(HCE.0, HCE.1, "vehicle", "attachments/primary scale", Old::Value(4), "D out"),
    row(HCE.0, HCE.1, "vehicle", "attachments/secondary scale", Old::Value(0), "none"),
    row(HCE.0, HCE.1, "vehicle", "attachments/secondary scale", Old::Value(1), "A out"),
    row(HCE.0, HCE.1, "vehicle", "attachments/secondary scale", Old::Value(2), "B out"),
    row(HCE.0, HCE.1, "vehicle", "attachments/secondary scale", Old::Value(3), "C out"),
    row(HCE.0, HCE.1, "vehicle", "attachments/secondary scale", Old::Value(4), "D out"),
    row(HCE.0, HCE.1, "vehicle", "attachments/change color", Old::Value(0), "none"),
    row(HCE.0, HCE.1, "vehicle", "attachments/change color", Old::Value(1), "A"),
    row(HCE.0, HCE.1, "vehicle", "attachments/change color", Old::Value(2), "B"),
    row(HCE.0, HCE.1, "vehicle", "attachments/change color", Old::Value(3), "C"),
    row(HCE.0, HCE.1, "vehicle", "attachments/change color", Old::Value(4), "D"),
    row(HCE.0, HCE.1, "weapon", "attachments/primary scale", Old::Value(0), "none"),
    row(HCE.0, HCE.1, "weapon", "attachments/primary scale", Old::Value(1), "A out"),
    row(HCE.0, HCE.1, "weapon", "attachments/primary scale", Old::Value(2), "B out"),
    row(HCE.0, HCE.1, "weapon", "attachments/primary scale", Old::Value(3), "C out"),
    row(HCE.0, HCE.1, "weapon", "attachments/primary scale", Old::Value(4), "D out"),
    row(HCE.0, HCE.1, "weapon", "attachments/secondary scale", Old::Value(0), "none"),
    row(HCE.0, HCE.1, "weapon", "attachments/secondary scale", Old::Value(1), "A out"),
    row(HCE.0, HCE.1, "weapon", "attachments/secondary scale", Old::Value(2), "B out"),
    row(HCE.0, HCE.1, "weapon", "attachments/secondary scale", Old::Value(3), "C out"),
    row(HCE.0, HCE.1, "weapon", "attachments/secondary scale", Old::Value(4), "D out"),
    row(HCE.0, HCE.1, "weapon", "attachments/change color", Old::Value(0), "none"),
    row(HCE.0, HCE.1, "weapon", "attachments/change color", Old::Value(1), "A"),
    row(HCE.0, HCE.1, "weapon", "attachments/change color", Old::Value(2), "B"),
    row(HCE.0, HCE.1, "weapon", "attachments/change color", Old::Value(3), "C"),
    row(HCE.0, HCE.1, "weapon", "attachments/change color", Old::Value(4), "D"),
    row(HCE.0, HCE.1, "projectile", "attachments/primary scale", Old::Value(0), "none"),
    row(HCE.0, HCE.1, "projectile", "attachments/primary scale", Old::Value(1), "A out"),
    row(HCE.0, HCE.1, "projectile", "attachments/primary scale", Old::Value(2), "B out"),
    row(HCE.0, HCE.1, "projectile", "attachments/primary scale", Old::Value(3), "C out"),
    row(HCE.0, HCE.1, "projectile", "attachments/primary scale", Old::Value(4), "D out"),
    row(HCE.0, HCE.1, "projectile", "attachments/secondary scale", Old::Value(0), "none"),
    row(HCE.0, HCE.1, "projectile", "attachments/secondary scale", Old::Value(1), "A out"),
    row(HCE.0, HCE.1, "projectile", "attachments/secondary scale", Old::Value(2), "B out"),
    row(HCE.0, HCE.1, "projectile", "attachments/secondary scale", Old::Value(3), "C out"),
    row(HCE.0, HCE.1, "projectile", "attachments/secondary scale", Old::Value(4), "D out"),
    row(HCE.0, HCE.1, "projectile", "attachments/change color", Old::Value(0), "none"),
    row(HCE.0, HCE.1, "projectile", "attachments/change color", Old::Value(1), "A"),
    row(HCE.0, HCE.1, "projectile", "attachments/change color", Old::Value(2), "B"),
    row(HCE.0, HCE.1, "projectile", "attachments/change color", Old::Value(3), "C"),
    row(HCE.0, HCE.1, "projectile", "attachments/change color", Old::Value(4), "D"),
    row(HCE.0, HCE.1, "scenery", "attachments/primary scale", Old::Value(0), "none"),
    row(HCE.0, HCE.1, "scenery", "attachments/primary scale", Old::Value(1), "A out"),
    row(HCE.0, HCE.1, "scenery", "attachments/primary scale", Old::Value(2), "B out"),
    row(HCE.0, HCE.1, "scenery", "attachments/primary scale", Old::Value(3), "C out"),
    row(HCE.0, HCE.1, "scenery", "attachments/primary scale", Old::Value(4), "D out"),
    row(HCE.0, HCE.1, "scenery", "attachments/secondary scale", Old::Value(0), "none"),
    row(HCE.0, HCE.1, "scenery", "attachments/secondary scale", Old::Value(1), "A out"),
    row(HCE.0, HCE.1, "scenery", "attachments/secondary scale", Old::Value(2), "B out"),
    row(HCE.0, HCE.1, "scenery", "attachments/secondary scale", Old::Value(3), "C out"),
    row(HCE.0, HCE.1, "scenery", "attachments/secondary scale", Old::Value(4), "D out"),
    row(HCE.0, HCE.1, "scenery", "attachments/change color", Old::Value(0), "none"),
    row(HCE.0, HCE.1, "scenery", "attachments/change color", Old::Value(1), "A"),
    row(HCE.0, HCE.1, "scenery", "attachments/change color", Old::Value(2), "B"),
    row(HCE.0, HCE.1, "scenery", "attachments/change color", Old::Value(3), "C"),
    row(HCE.0, HCE.1, "scenery", "attachments/change color", Old::Value(4), "D"),
    row(HCE.0, HCE.1, "device_machine", "attachments/primary scale", Old::Value(0), "none"),
    row(HCE.0, HCE.1, "device_machine", "attachments/primary scale", Old::Value(1), "A out"),
    row(HCE.0, HCE.1, "device_machine", "attachments/primary scale", Old::Value(2), "B out"),
    row(HCE.0, HCE.1, "device_machine", "attachments/primary scale", Old::Value(3), "C out"),
    row(HCE.0, HCE.1, "device_machine", "attachments/primary scale", Old::Value(4), "D out"),
    row(HCE.0, HCE.1, "device_machine", "attachments/secondary scale", Old::Value(0), "none"),
    row(HCE.0, HCE.1, "device_machine", "attachments/secondary scale", Old::Value(1), "A out"),
    row(HCE.0, HCE.1, "device_machine", "attachments/secondary scale", Old::Value(2), "B out"),
    row(HCE.0, HCE.1, "device_machine", "attachments/secondary scale", Old::Value(3), "C out"),
    row(HCE.0, HCE.1, "device_machine", "attachments/secondary scale", Old::Value(4), "D out"),
    row(HCE.0, HCE.1, "device_machine", "attachments/change color", Old::Value(0), "none"),
    row(HCE.0, HCE.1, "device_machine", "attachments/change color", Old::Value(1), "A"),
    row(HCE.0, HCE.1, "device_machine", "attachments/change color", Old::Value(2), "B"),
    row(HCE.0, HCE.1, "device_machine", "attachments/change color", Old::Value(3), "C"),
    row(HCE.0, HCE.1, "device_machine", "attachments/change color", Old::Value(4), "D"),
    row(HCE.0, HCE.1, "device_control", "attachments/primary scale", Old::Value(0), "none"),
    row(HCE.0, HCE.1, "device_control", "attachments/primary scale", Old::Value(1), "A out"),
    row(HCE.0, HCE.1, "device_control", "attachments/primary scale", Old::Value(2), "B out"),
    row(HCE.0, HCE.1, "device_control", "attachments/primary scale", Old::Value(3), "C out"),
    row(HCE.0, HCE.1, "device_control", "attachments/primary scale", Old::Value(4), "D out"),
    row(HCE.0, HCE.1, "device_control", "attachments/secondary scale", Old::Value(0), "none"),
    row(HCE.0, HCE.1, "device_control", "attachments/secondary scale", Old::Value(1), "A out"),
    row(HCE.0, HCE.1, "device_control", "attachments/secondary scale", Old::Value(2), "B out"),
    row(HCE.0, HCE.1, "device_control", "attachments/secondary scale", Old::Value(3), "C out"),
    row(HCE.0, HCE.1, "device_control", "attachments/secondary scale", Old::Value(4), "D out"),
    row(HCE.0, HCE.1, "device_control", "attachments/change color", Old::Value(0), "none"),
    row(HCE.0, HCE.1, "device_control", "attachments/change color", Old::Value(1), "A"),
    row(HCE.0, HCE.1, "device_control", "attachments/change color", Old::Value(2), "B"),
    row(HCE.0, HCE.1, "device_control", "attachments/change color", Old::Value(3), "C"),
    row(HCE.0, HCE.1, "device_control", "attachments/change color", Old::Value(4), "D"),
    row(HCE.0, HCE.1, "device_light_fixture", "attachments/primary scale", Old::Value(0), "none"),
    row(HCE.0, HCE.1, "device_light_fixture", "attachments/primary scale", Old::Value(1), "A out"),
    row(HCE.0, HCE.1, "device_light_fixture", "attachments/primary scale", Old::Value(2), "B out"),
    row(HCE.0, HCE.1, "device_light_fixture", "attachments/primary scale", Old::Value(3), "C out"),
    row(HCE.0, HCE.1, "device_light_fixture", "attachments/primary scale", Old::Value(4), "D out"),
    row(HCE.0, HCE.1, "device_light_fixture", "attachments/secondary scale", Old::Value(0), "none"),
    row(HCE.0, HCE.1, "device_light_fixture", "attachments/secondary scale", Old::Value(1), "A out"),
    row(HCE.0, HCE.1, "device_light_fixture", "attachments/secondary scale", Old::Value(2), "B out"),
    row(HCE.0, HCE.1, "device_light_fixture", "attachments/secondary scale", Old::Value(3), "C out"),
    row(HCE.0, HCE.1, "device_light_fixture", "attachments/secondary scale", Old::Value(4), "D out"),
    row(HCE.0, HCE.1, "device_light_fixture", "attachments/change color", Old::Value(0), "none"),
    row(HCE.0, HCE.1, "device_light_fixture", "attachments/change color", Old::Value(1), "A"),
    row(HCE.0, HCE.1, "device_light_fixture", "attachments/change color", Old::Value(2), "B"),
    row(HCE.0, HCE.1, "device_light_fixture", "attachments/change color", Old::Value(3), "C"),
    row(HCE.0, HCE.1, "device_light_fixture", "attachments/change color", Old::Value(4), "D"),
    row(HCE.0, HCE.1, "sound_scenery", "attachments/primary scale", Old::Value(0), "none"),
    row(HCE.0, HCE.1, "sound_scenery", "attachments/primary scale", Old::Value(1), "A out"),
    row(HCE.0, HCE.1, "sound_scenery", "attachments/primary scale", Old::Value(2), "B out"),
    row(HCE.0, HCE.1, "sound_scenery", "attachments/primary scale", Old::Value(3), "C out"),
    row(HCE.0, HCE.1, "sound_scenery", "attachments/primary scale", Old::Value(4), "D out"),
    row(HCE.0, HCE.1, "sound_scenery", "attachments/secondary scale", Old::Value(0), "none"),
    row(HCE.0, HCE.1, "sound_scenery", "attachments/secondary scale", Old::Value(1), "A out"),
    row(HCE.0, HCE.1, "sound_scenery", "attachments/secondary scale", Old::Value(2), "B out"),
    row(HCE.0, HCE.1, "sound_scenery", "attachments/secondary scale", Old::Value(3), "C out"),
    row(HCE.0, HCE.1, "sound_scenery", "attachments/secondary scale", Old::Value(4), "D out"),
    row(HCE.0, HCE.1, "sound_scenery", "attachments/change color", Old::Value(0), "none"),
    row(HCE.0, HCE.1, "sound_scenery", "attachments/change color", Old::Value(1), "A"),
    row(HCE.0, HCE.1, "sound_scenery", "attachments/change color", Old::Value(2), "B"),
    row(HCE.0, HCE.1, "sound_scenery", "attachments/change color", Old::Value(3), "C"),
    row(HCE.0, HCE.1, "sound_scenery", "attachments/change color", Old::Value(4), "D"),
    row(HCE.0, HCE.1, "light_volume", "brightness scale source", Old::Value(0), "none"),
    row(HCE.0, HCE.1, "light_volume", "brightness scale source", Old::Value(1), "A out"),
    row(HCE.0, HCE.1, "light_volume", "brightness scale source", Old::Value(2), "B out"),
    row(HCE.0, HCE.1, "light_volume", "brightness scale source", Old::Value(3), "C out"),
    row(HCE.0, HCE.1, "light_volume", "brightness scale source", Old::Value(4), "D out"),
    row(HCE.0, HCE.1, "lightning", "jitter scale source", Old::Value(0), "none"),
    row(HCE.0, HCE.1, "lightning", "jitter scale source", Old::Value(1), "A out"),
    row(HCE.0, HCE.1, "lightning", "jitter scale source", Old::Value(2), "B out"),
    row(HCE.0, HCE.1, "lightning", "jitter scale source", Old::Value(3), "C out"),
    row(HCE.0, HCE.1, "lightning", "jitter scale source", Old::Value(4), "D out"),
    row(HCE.0, HCE.1, "lightning", "thickness scale source", Old::Value(0), "none"),
    row(HCE.0, HCE.1, "lightning", "thickness scale source", Old::Value(1), "A out"),
    row(HCE.0, HCE.1, "lightning", "thickness scale source", Old::Value(2), "B out"),
    row(HCE.0, HCE.1, "lightning", "thickness scale source", Old::Value(3), "C out"),
    row(HCE.0, HCE.1, "lightning", "thickness scale source", Old::Value(4), "D out"),
    row(HCE.0, HCE.1, "lightning", "tint modulation source", Old::Value(0), "none"),
    row(HCE.0, HCE.1, "lightning", "tint modulation source", Old::Value(1), "A"),
    row(HCE.0, HCE.1, "lightning", "tint modulation source", Old::Value(2), "B"),
    row(HCE.0, HCE.1, "lightning", "tint modulation source", Old::Value(3), "C"),
    row(HCE.0, HCE.1, "lightning", "tint modulation source", Old::Value(4), "D"),
    row(HCE.0, HCE.1, "lightning", "brightness scale source", Old::Value(0), "none"),
    row(HCE.0, HCE.1, "lightning", "brightness scale source", Old::Value(1), "A out"),
    row(HCE.0, HCE.1, "lightning", "brightness scale source", Old::Value(2), "B out"),
    row(HCE.0, HCE.1, "lightning", "brightness scale source", Old::Value(3), "C out"),
    row(HCE.0, HCE.1, "lightning", "brightness scale source", Old::Value(4), "D out"),
    row(HCE.0, HCE.1, "glow", "attachment#0", Old::Value(0), "NONE"),
    row(HCE.0, HCE.1, "glow", "attachment#0", Old::Value(1), "A out"),
    row(HCE.0, HCE.1, "glow", "attachment#0", Old::Value(2), "B out"),
    row(HCE.0, HCE.1, "glow", "attachment#0", Old::Value(3), "C out"),
    row(HCE.0, HCE.1, "glow", "attachment#0", Old::Value(4), "D out"),
    row(HCE.0, HCE.1, "glow", "attachment#1", Old::Value(0), "NONE"),
    row(HCE.0, HCE.1, "glow", "attachment#1", Old::Value(1), "A out"),
    row(HCE.0, HCE.1, "glow", "attachment#1", Old::Value(2), "B out"),
    row(HCE.0, HCE.1, "glow", "attachment#1", Old::Value(3), "C out"),
    row(HCE.0, HCE.1, "glow", "attachment#1", Old::Value(4), "D out"),
    row(HCE.0, HCE.1, "glow", "attachment#2", Old::Value(0), "NONE"),
    row(HCE.0, HCE.1, "glow", "attachment#2", Old::Value(1), "A out"),
    row(HCE.0, HCE.1, "glow", "attachment#2", Old::Value(2), "B out"),
    row(HCE.0, HCE.1, "glow", "attachment#2", Old::Value(3), "C out"),
    row(HCE.0, HCE.1, "glow", "attachment#2", Old::Value(4), "D out"),
    row(HCE.0, HCE.1, "glow", "attachment#3", Old::Value(0), "NONE"),
    row(HCE.0, HCE.1, "glow", "attachment#3", Old::Value(1), "A out"),
    row(HCE.0, HCE.1, "glow", "attachment#3", Old::Value(2), "B out"),
    row(HCE.0, HCE.1, "glow", "attachment#3", Old::Value(3), "C out"),
    row(HCE.0, HCE.1, "glow", "attachment#3", Old::Value(4), "D out"),
    row(HCE.0, HCE.1, "glow", "attachment#4", Old::Value(0), "NONE"),
    row(HCE.0, HCE.1, "glow", "attachment#4", Old::Value(1), "A out"),
    row(HCE.0, HCE.1, "glow", "attachment#4", Old::Value(2), "B out"),
    row(HCE.0, HCE.1, "glow", "attachment#4", Old::Value(3), "C out"),
    row(HCE.0, HCE.1, "glow", "attachment#4", Old::Value(4), "D out"),
    row(HCE.0, HCE.1, "glow", "attachment#5", Old::Value(0), "NONE"),
    row(HCE.0, HCE.1, "glow", "attachment#5", Old::Value(1), "A out"),
    row(HCE.0, HCE.1, "glow", "attachment#5", Old::Value(2), "B out"),
    row(HCE.0, HCE.1, "glow", "attachment#5", Old::Value(3), "C out"),
    row(HCE.0, HCE.1, "glow", "attachment#5", Old::Value(4), "D out"),
    // CE framebuffer blend function
    row(HCE.0, HCE.1, "particle", "framebuffer blend function", Old::Value(0), "alpha blend"),
    row(HCE.0, HCE.1, "particle", "framebuffer blend function", Old::Value(1), "multiply"),
    row(HCE.0, HCE.1, "particle", "framebuffer blend function", Old::Value(2), "double multiply"),
    row(HCE.0, HCE.1, "particle", "framebuffer blend function", Old::Value(3), "add"),
    row(HCE.0, HCE.1, "particle", "framebuffer blend function", Old::Value(4), "subtract"),
    row(HCE.0, HCE.1, "particle", "framebuffer blend function", Old::Value(5), "component min"),
    row(HCE.0, HCE.1, "particle", "framebuffer blend function", Old::Value(6), "component max"),
    row(HCE.0, HCE.1, "particle", "framebuffer blend function", Old::Value(7), "alpha-multiply add"),
    row(HCE.0, HCE.1, "particle_system", "particle types/particle states/framebuffer blend function", Old::Value(0), "alpha blend"),
    row(HCE.0, HCE.1, "particle_system", "particle types/particle states/framebuffer blend function", Old::Value(1), "multiply"),
    row(HCE.0, HCE.1, "particle_system", "particle types/particle states/framebuffer blend function", Old::Value(2), "double multiply"),
    row(HCE.0, HCE.1, "particle_system", "particle types/particle states/framebuffer blend function", Old::Value(3), "add"),
    row(HCE.0, HCE.1, "particle_system", "particle types/particle states/framebuffer blend function", Old::Value(4), "subtract"),
    row(HCE.0, HCE.1, "particle_system", "particle types/particle states/framebuffer blend function", Old::Value(5), "component min"),
    row(HCE.0, HCE.1, "particle_system", "particle types/particle states/framebuffer blend function", Old::Value(6), "component max"),
    row(HCE.0, HCE.1, "particle_system", "particle types/particle states/framebuffer blend function", Old::Value(7), "alpha-multiply add"),
    row(HCE.0, HCE.1, "contrail", "framebuffer blend function", Old::Value(0), "alpha blend"),
    row(HCE.0, HCE.1, "contrail", "framebuffer blend function", Old::Value(1), "multiply"),
    row(HCE.0, HCE.1, "contrail", "framebuffer blend function", Old::Value(2), "double multiply"),
    row(HCE.0, HCE.1, "contrail", "framebuffer blend function", Old::Value(3), "add"),
    row(HCE.0, HCE.1, "contrail", "framebuffer blend function", Old::Value(4), "subtract"),
    row(HCE.0, HCE.1, "contrail", "framebuffer blend function", Old::Value(5), "component min"),
    row(HCE.0, HCE.1, "contrail", "framebuffer blend function", Old::Value(6), "component max"),
    row(HCE.0, HCE.1, "contrail", "framebuffer blend function", Old::Value(7), "alpha-multiply add"),
    row(HCE.0, HCE.1, "lightning", "shader/framebuffer blend function", Old::Value(0), "alpha blend"),
    row(HCE.0, HCE.1, "lightning", "shader/framebuffer blend function", Old::Value(1), "multiply"),
    row(HCE.0, HCE.1, "lightning", "shader/framebuffer blend function", Old::Value(2), "double multiply"),
    row(HCE.0, HCE.1, "lightning", "shader/framebuffer blend function", Old::Value(3), "add"),
    row(HCE.0, HCE.1, "lightning", "shader/framebuffer blend function", Old::Value(4), "subtract"),
    row(HCE.0, HCE.1, "lightning", "shader/framebuffer blend function", Old::Value(5), "component min"),
    row(HCE.0, HCE.1, "lightning", "shader/framebuffer blend function", Old::Value(6), "component max"),
    row(HCE.0, HCE.1, "lightning", "shader/framebuffer blend function", Old::Value(7), "alpha-multiply add"),
    row(HCE.0, HCE.1, "shader_transparent_chicago", "framebuffer blend function", Old::Value(0), "alpha blend"),
    row(HCE.0, HCE.1, "shader_transparent_chicago", "framebuffer blend function", Old::Value(1), "multiply"),
    row(HCE.0, HCE.1, "shader_transparent_chicago", "framebuffer blend function", Old::Value(2), "double multiply"),
    row(HCE.0, HCE.1, "shader_transparent_chicago", "framebuffer blend function", Old::Value(3), "add"),
    row(HCE.0, HCE.1, "shader_transparent_chicago", "framebuffer blend function", Old::Value(4), "subtract"),
    row(HCE.0, HCE.1, "shader_transparent_chicago", "framebuffer blend function", Old::Value(5), "component min"),
    row(HCE.0, HCE.1, "shader_transparent_chicago", "framebuffer blend function", Old::Value(6), "component max"),
    row(HCE.0, HCE.1, "shader_transparent_chicago", "framebuffer blend function", Old::Value(7), "alpha-multiply add"),
    row(HCE.0, HCE.1, "shader_transparent_chicago_extended", "framebuffer blend function", Old::Value(0), "alpha blend"),
    row(HCE.0, HCE.1, "shader_transparent_chicago_extended", "framebuffer blend function", Old::Value(1), "multiply"),
    row(HCE.0, HCE.1, "shader_transparent_chicago_extended", "framebuffer blend function", Old::Value(2), "double multiply"),
    row(HCE.0, HCE.1, "shader_transparent_chicago_extended", "framebuffer blend function", Old::Value(3), "add"),
    row(HCE.0, HCE.1, "shader_transparent_chicago_extended", "framebuffer blend function", Old::Value(4), "subtract"),
    row(HCE.0, HCE.1, "shader_transparent_chicago_extended", "framebuffer blend function", Old::Value(5), "component min"),
    row(HCE.0, HCE.1, "shader_transparent_chicago_extended", "framebuffer blend function", Old::Value(6), "component max"),
    row(HCE.0, HCE.1, "shader_transparent_chicago_extended", "framebuffer blend function", Old::Value(7), "alpha-multiply add"),
    row(HCE.0, HCE.1, "shader_transparent_generic", "framebuffer blend function", Old::Value(0), "alpha blend"),
    row(HCE.0, HCE.1, "shader_transparent_generic", "framebuffer blend function", Old::Value(1), "multiply"),
    row(HCE.0, HCE.1, "shader_transparent_generic", "framebuffer blend function", Old::Value(2), "double multiply"),
    row(HCE.0, HCE.1, "shader_transparent_generic", "framebuffer blend function", Old::Value(3), "add"),
    row(HCE.0, HCE.1, "shader_transparent_generic", "framebuffer blend function", Old::Value(4), "subtract"),
    row(HCE.0, HCE.1, "shader_transparent_generic", "framebuffer blend function", Old::Value(5), "component min"),
    row(HCE.0, HCE.1, "shader_transparent_generic", "framebuffer blend function", Old::Value(6), "component max"),
    row(HCE.0, HCE.1, "shader_transparent_generic", "framebuffer blend function", Old::Value(7), "alpha-multiply add"),
    // h2::lights
    row(H2.0, H2.1, "lens_flare", "flags", Old::Bit(0x2), "no occlusion test"),
    row(H2.0, H2.1, "lens_flare", "flags", Old::Bit(0x4), "only render in first person"),
    row(H2.0, H2.1, "lens_flare", "flags", Old::Bit(0x40), "scale by marker"),
    row(H2.0, H2.1, "lens_flare", "flags#1", Old::Bit(0x1), "synchronized"),
    row(H2.0, H2.1, "lens_flare", "reflections/flags", Old::Bit(0x1), "align rotation with screen center"),
    row(H2.0, H2.1, "lens_flare", "reflections/flags", Old::Bit(0x2), "radius NOT scaled by distance"),
    row(H2.0, H2.1, "lens_flare", "reflections/flags", Old::Bit(0x4), "radius scaled by occlusion factor"),
    row(H2.0, H2.1, "lens_flare", "reflections/flags", Old::Bit(0x8), "occluded by solid objects"),
    row(H2.0, H2.1, "lens_flare", "reflections/flags", Old::Bit(0x10), "ignore light color"),
    row(H2.0, H2.1, "lens_flare", "reflections/flags", Old::Bit(0x20), "not affected by inner occlusion"),
    row(H2.0, H2.1, "lens_flare", "occlusion offset direction", Old::Value(0), "toward viewer"),
    row(H2.0, H2.1, "lens_flare", "occlusion offset direction", Old::Value(1), "marker forward"),
    row(H2.0, H2.1, "lens_flare", "occlusion offset direction", Old::Value(2), "none"),
    row(H2.0, H2.1, "light", "flags", Old::Bit(0x1), "no illumination"),
    row(H2.0, H2.1, "light", "flags", Old::Bit(0x2), "no specular"),
    row(H2.0, H2.1, "light", "flags", Old::Bit(0x20), "only render in first person"),
    row(H2.0, H2.1, "light", "flags", Old::Bit(0x800), "ignore parent object"),
    row(H2.0, H2.1, "light", "flags", Old::Bit(0x2000), "ignore all parents"),
    row(H2.0, H2.1, "light", "type", Old::Value(0), "sphere"),
    row(H2.0, H2.1, "light", "type", Old::Value(1), "orthogonal"),
    row(H2.0, H2.1, "light", "type", Old::Value(2), "projective"),
    row(H2.0, H2.1, "light", "type", Old::Value(3), "pyramid"),
    row(H2.0, H2.1, "light", "falloff geometry", Old::Value(0), "default"),
    row(H2.0, H2.1, "light", "falloff geometry", Old::Value(1), "directional"),
    row(H2.0, H2.1, "light", "falloff geometry", Old::Value(2), "spherical"),
    row(H2.0, H2.1, "light", "default lightmap setting", Old::Value(0), "dynamic only"),
    row(H2.0, H2.1, "light", "default lightmap setting", Old::Value(1), "dynamic with lightmaps"),
    row(H2.0, H2.1, "light", "default lightmap setting", Old::Value(2), "lightmaps only"),
    row(H2.0, H2.1, "light", "diffuse contrast", Old::Value(0), "default (linear)"),
    row(H2.0, H2.1, "light", "diffuse contrast", Old::Value(1), "high"),
    row(H2.0, H2.1, "light", "diffuse contrast", Old::Value(2), "low"),
    row(H2.0, H2.1, "light", "diffuse contrast", Old::Value(3), "very low"),
    row(H2.0, H2.1, "light", "interpolation flags", Old::Bit(0x1), "blend in hsv"),
    row(H2.0, H2.1, "light", "interpolation flags", Old::Bit(0x2), "...more colors"),
    row(H2.0, H2.1, "biped", "attachments/change color", Old::Value(0), "none"),
    row(H2.0, H2.1, "biped", "attachments/change color", Old::Value(1), "primary"),
    row(H2.0, H2.1, "biped", "attachments/change color", Old::Value(2), "secondary"),
    row(H2.0, H2.1, "biped", "attachments/change color", Old::Value(3), "tertiary"),
    row(H2.0, H2.1, "biped", "attachments/change color", Old::Value(4), "quaternary"),
    row(H2.0, H2.1, "vehicle", "attachments/change color", Old::Value(0), "none"),
    row(H2.0, H2.1, "vehicle", "attachments/change color", Old::Value(1), "primary"),
    row(H2.0, H2.1, "vehicle", "attachments/change color", Old::Value(2), "secondary"),
    row(H2.0, H2.1, "vehicle", "attachments/change color", Old::Value(3), "tertiary"),
    row(H2.0, H2.1, "vehicle", "attachments/change color", Old::Value(4), "quaternary"),
    row(H2.0, H2.1, "weapon", "attachments/change color", Old::Value(0), "none"),
    row(H2.0, H2.1, "weapon", "attachments/change color", Old::Value(1), "primary"),
    row(H2.0, H2.1, "weapon", "attachments/change color", Old::Value(2), "secondary"),
    row(H2.0, H2.1, "weapon", "attachments/change color", Old::Value(3), "tertiary"),
    row(H2.0, H2.1, "weapon", "attachments/change color", Old::Value(4), "quaternary"),
    row(H2.0, H2.1, "scenery", "attachments/change color", Old::Value(0), "none"),
    row(H2.0, H2.1, "scenery", "attachments/change color", Old::Value(1), "primary"),
    row(H2.0, H2.1, "scenery", "attachments/change color", Old::Value(2), "secondary"),
    row(H2.0, H2.1, "scenery", "attachments/change color", Old::Value(3), "tertiary"),
    row(H2.0, H2.1, "scenery", "attachments/change color", Old::Value(4), "quaternary"),
    row(H2.0, H2.1, "projectile", "attachments/change color", Old::Value(0), "none"),
    row(H2.0, H2.1, "projectile", "attachments/change color", Old::Value(1), "primary"),
    row(H2.0, H2.1, "projectile", "attachments/change color", Old::Value(2), "secondary"),
    row(H2.0, H2.1, "projectile", "attachments/change color", Old::Value(3), "tertiary"),
    row(H2.0, H2.1, "projectile", "attachments/change color", Old::Value(4), "quaternary"),
    row(H2.0, H2.1, "device_machine", "attachments/change color", Old::Value(0), "none"),
    row(H2.0, H2.1, "device_machine", "attachments/change color", Old::Value(1), "primary"),
    row(H2.0, H2.1, "device_machine", "attachments/change color", Old::Value(2), "secondary"),
    row(H2.0, H2.1, "device_machine", "attachments/change color", Old::Value(3), "tertiary"),
    row(H2.0, H2.1, "device_machine", "attachments/change color", Old::Value(4), "quaternary"),
    row(H2.0, H2.1, "device_control", "attachments/change color", Old::Value(0), "none"),
    row(H2.0, H2.1, "device_control", "attachments/change color", Old::Value(1), "primary"),
    row(H2.0, H2.1, "device_control", "attachments/change color", Old::Value(2), "secondary"),
    row(H2.0, H2.1, "device_control", "attachments/change color", Old::Value(3), "tertiary"),
    row(H2.0, H2.1, "device_control", "attachments/change color", Old::Value(4), "quaternary"),
    row(H2.0, H2.1, "crate", "attachments/change color", Old::Value(0), "none"),
    row(H2.0, H2.1, "crate", "attachments/change color", Old::Value(1), "primary"),
    row(H2.0, H2.1, "crate", "attachments/change color", Old::Value(2), "secondary"),
    row(H2.0, H2.1, "crate", "attachments/change color", Old::Value(3), "tertiary"),
    row(H2.0, H2.1, "crate", "attachments/change color", Old::Value(4), "quaternary"),
    row(H2.0, H2.1, "creature", "attachments/change color", Old::Value(0), "none"),
    row(H2.0, H2.1, "creature", "attachments/change color", Old::Value(1), "primary"),
    row(H2.0, H2.1, "creature", "attachments/change color", Old::Value(2), "secondary"),
    row(H2.0, H2.1, "creature", "attachments/change color", Old::Value(3), "tertiary"),
    row(H2.0, H2.1, "creature", "attachments/change color", Old::Value(4), "quaternary"),
    row(H2.0, H2.1, "sound_scenery", "attachments/change color", Old::Value(0), "none"),
    row(H2.0, H2.1, "sound_scenery", "attachments/change color", Old::Value(1), "primary"),
    row(H2.0, H2.1, "sound_scenery", "attachments/change color", Old::Value(2), "secondary"),
    row(H2.0, H2.1, "sound_scenery", "attachments/change color", Old::Value(3), "tertiary"),
    row(H2.0, H2.1, "sound_scenery", "attachments/change color", Old::Value(4), "quaternary"),
    // h2::weapons: every game's animation graphs
    row(H2.0, H2.1, "model_animation_graph", "skeleton nodes/model flags", Old::Bit(0x20), "left arm member"),
    row(H2.0, H2.1, "model_animation_graph", "animations/playback flags", Old::Bit(0x8), "disable weapon ik"),
    row(H3.0, H3.1, "model_animation_graph", "skeleton nodes/model flags", Old::Bit(0x20), "left arm member"),
    row(H3.0, H3.1, "model_animation_graph", "animations/playback flags", Old::Bit(0x8), "disable weapon ik"),
    row(ODST.0, ODST.1, "model_animation_graph", "skeleton nodes/model flags", Old::Bit(0x20), "left arm member"),
    row(ODST.0, ODST.1, "model_animation_graph", "animations/playback flags", Old::Bit(0x8), "disable weapon ik"),
    row(REACH.0, REACH.1, "model_animation_graph", "skeleton nodes/model flags", Old::Bit(0x20), "left arm member"),
    row(REACH.0, REACH.1, "model_animation_graph", "animations/user flags", Old::Bit(0x8), "disable weapon ik"),
    row(H4.0, H4.1, "model_animation_graph", "skeleton nodes/model flags", Old::Bit(0x20), "left arm member"),
    row(H4.0, H4.1, "model_animation_graph", "animations/user flags", Old::Bit(0x8), "disable weapon ik"),
    // h3::lights: Halo 3, ODST and Reach
    labelled(H3.0, H3.1, "light", "flags", Old::Bit(0x1), "allow shadows and gels", &["allow shadows", "expensive light"]),
    row(H3.0, H3.1, "light", "flags", Old::Bit(0x4), "render first person only"),
    row(H3.0, H3.1, "light", "type", Old::Value(1), "frustum"),
    row(H3.0, H3.1, "lens_flare", "flags", Old::Bit(0x2), "no occlusion test"),
    row(H3.0, H3.1, "lens_flare", "flags", Old::Bit(0x4), "only render in first person"),
    labelled(ODST.0, ODST.1, "light", "flags", Old::Bit(0x1), "allow shadows and gels", &["allow shadows", "expensive light"]),
    row(ODST.0, ODST.1, "light", "flags", Old::Bit(0x4), "render first person only"),
    row(ODST.0, ODST.1, "light", "type", Old::Value(1), "frustum"),
    row(ODST.0, ODST.1, "lens_flare", "flags", Old::Bit(0x2), "no occlusion test"),
    row(ODST.0, ODST.1, "lens_flare", "flags", Old::Bit(0x4), "only render in first person"),
    labelled(REACH.0, REACH.1, "light", "flags", Old::Bit(0x1), "allow shadows and gels", &["allow shadows", "expensive light"]),
    row(REACH.0, REACH.1, "light", "flags", Old::Bit(0x4), "render first person only"),
    row(REACH.0, REACH.1, "light", "type", Old::Value(1), "frustum"),
    row(REACH.0, REACH.1, "lens_flare", "flags", Old::Bit(0x2), "no occlusion test"),
    row(REACH.0, REACH.1, "lens_flare", "flags", Old::Bit(0x4), "only render in first person"),
    // materials: Halo 2 shaders
    row(H2.0, H2.1, "shader", "specular type", Old::Value(0), "none"),
    // gen3::shaders: render method definitions
    row(H3.0, H3.1, "render_method_definition", "flags", Old::Bit(0x1), "use automatic macros"),
    row(H3.0, H3.1, "render_method_definition", "vertex_types/vertex type", Old::Value(0), "world"),
    row(H3.0, H3.1, "render_method_definition", "vertex_types/vertex type", Old::Value(1), "rigid"),
    row(H3.0, H3.1, "render_method_definition", "vertex_types/vertex type", Old::Value(2), "skinned"),
    row(ODST.0, ODST.1, "render_method_definition", "flags", Old::Bit(0x1), "use automatic macros"),
    row(ODST.0, ODST.1, "render_method_definition", "vertex_types/vertex type", Old::Value(0), "world"),
    row(ODST.0, ODST.1, "render_method_definition", "vertex_types/vertex type", Old::Value(1), "rigid"),
    row(ODST.0, ODST.1, "render_method_definition", "vertex_types/vertex type", Old::Value(2), "skinned"),
    row(REACH.0, REACH.1, "render_method_definition", "flags", Old::Bit(0x1), "use automatic macros"),
    row(REACH.0, REACH.1, "render_method_definition", "vertex_types/vertex type", Old::Value(0), "world"),
    row(REACH.0, REACH.1, "render_method_definition", "vertex_types/vertex type", Old::Value(1), "rigid"),
    row(REACH.0, REACH.1, "render_method_definition", "vertex_types/vertex type", Old::Value(2), "skinned"),
    labelled(REACH.0, REACH.1, "render_method_definition", "entry_points/passes/flags", Old::Bit(0x1), "shared pixel shader compilation", &["shared entry point compilation"]),
    row(REACH.0, REACH.1, "render_method_definition", "entry_points/passes/flags", Old::Bit(0x2), "shared VS only care non-default option of depended category"),
    // particles: every game's particle systems
    row(H2.0, H2.1, "effect", "events/particle systems/camera mode", Old::Value(0), "independent of camera mode"),
    row(H3.0, H3.1, "effect", "events/particle systems/camera mode", Old::Value(0), "independent of camera mode"),
    row(ODST.0, ODST.1, "effect", "events/particle systems/camera mode", Old::Value(0), "independent of camera mode"),
    row(REACH.0, REACH.1, "effect", "events/particle systems/camera mode", Old::Value(0), "independent of camera mode"),
    row(H4.0, H4.1, "effect", "events/particle systems/camera mode", Old::Value(0), "independent of camera mode"),
    // particles: names once read by prefix
    row(H3.0, H3.1, "particle", "appearance flags", Old::Prefix(&["random u mirror"]), "random u mirror"),
    row(H3.0, H3.1, "particle", "appearance flags", Old::Prefix(&["random v mirror"]), "random v mirror"),
    row(H3.0, H3.1, "particle", "appearance flags", Old::Prefix(&["random starting rotation"]), "random starting rotation"),
    row(H3.0, H3.1, "particle", "appearance flags", Old::Prefix(&["intensity affects alpha"]), "intensity affects alpha"),
    row(H3.0, H3.1, "particle", "appearance flags", Old::Prefix(&["bitmap authored vertically"]), "bitmap authored vertically"),
    row(H3.0, H3.1, "particle", "appearance flags", Old::Prefix(&["tint from lightmap"]), "tint from lightmap"),
    row(H3.0, H3.1, "particle", "appearance flags", Old::Prefix(&["double-sided"]), "double-sided"),
    row(H3.0, H3.1, "particle", "appearance flags", Old::Prefix(&["fade when viewed edge-on"]), "fade when viewed edge-on"),
    row(H3.0, H3.1, "particle", "appearance flags", Old::Prefix(&["motion blur"]), "motion blur"),
    row(H3.0, H3.1, "particle", "animation flags", Old::Prefix(&["frame animation one shot"]), "frame animation one shot"),
    row(H3.0, H3.1, "particle", "animation flags", Old::Prefix(&["can animate backwards"]), "can animate backwards"),
    row(H3.0, H3.1, "particle", "main flags", Old::Prefix(&["dies on structure collision"]), "dies on structure collision"),
    row(H3.0, H3.1, "particle", "main flags", Old::Prefix(&["dies at rest"]), "dies at rest"),
    row(H3.0, H3.1, "particle", "main flags", Old::Prefix(&["uses cheap shader"]), "uses cheap shader"),
    row(H3.0, H3.1, "particle_physics", "flags", Old::Prefix(&["physics"]), "physics"),
    row(H3.0, H3.1, "effect", "events/particle systems/emitters/particle movement/flags", Old::Prefix(&["physics"]), "physics"),
    row(H3.0, H3.1, "particle_physics", "flags", Old::Prefix(&["swarm"]), "swarm"),
    row(H3.0, H3.1, "effect", "events/particle systems/emitters/particle movement/flags", Old::Prefix(&["swarm"]), "swarm"),
    row(H3.0, H3.1, "particle_physics", "flags", Old::Prefix(&["wind"]), "wind"),
    row(H3.0, H3.1, "effect", "events/particle systems/emitters/particle movement/flags", Old::Prefix(&["wind"]), "wind"),
    row(H3.0, H3.1, "particle_physics", "flags", Old::Prefix(&["turbulence"]), "turbulence"),
    row(H3.0, H3.1, "effect", "events/particle systems/emitters/particle movement/flags", Old::Prefix(&["turbulence"]), "turbulence"),
    row(H3.0, H3.1, "particle_physics", "flags", Old::Prefix(&["collide with structure"]), "collide with structure"),
    row(H3.0, H3.1, "effect", "events/particle systems/emitters/particle movement/flags", Old::Prefix(&["collide with structure"]), "collide with structure"),
    row(H3.0, H3.1, "particle_physics", "flags", Old::Prefix(&["collide with media"]), "collide with media"),
    row(H3.0, H3.1, "effect", "events/particle systems/emitters/particle movement/flags", Old::Prefix(&["collide with media"]), "collide with media"),
    row(H3.0, H3.1, "particle_physics", "flags", Old::Prefix(&["collide with water"]), "collide with water"),
    row(H3.0, H3.1, "effect", "events/particle systems/emitters/particle movement/flags", Old::Prefix(&["collide with water"]), "collide with water"),
    row(H3.0, H3.1, "particle_physics", "flags", Old::Prefix(&["collide with scenery"]), "collide with scenery"),
    row(H3.0, H3.1, "effect", "events/particle systems/emitters/particle movement/flags", Old::Prefix(&["collide with scenery"]), "collide with scenery"),
    row(H3.0, H3.1, "particle_physics", "flags", Old::Prefix(&["collide with vehicles"]), "collide with vehicles"),
    row(H3.0, H3.1, "effect", "events/particle systems/emitters/particle movement/flags", Old::Prefix(&["collide with vehicles"]), "collide with vehicles"),
    row(H3.0, H3.1, "particle_physics", "flags", Old::Prefix(&["collide with bipeds"]), "collide with bipeds"),
    row(H3.0, H3.1, "effect", "events/particle systems/emitters/particle movement/flags", Old::Prefix(&["collide with bipeds"]), "collide with bipeds"),
    labelled(H3.0, H3.1, "effect", "events/particle systems/flags", Old::Prefix(&["lod always 1.0", "ignore lod"]), "lod always 1.0", &["ignore lod (render always)", "lod always 1"]),
    row(H3.0, H3.1, "effect", "events/particle systems/flags", Old::Prefix(&["don't render system"]), "don't render system"),
    row(H3.0, H3.1, "effect", "events/particle systems/flags", Old::Prefix(&["force cpu updating"]), "force cpu updating"),
    row(H3.0, H3.1, "effect", "events/particle systems/flags", Old::Prefix(&["force gpu updating"]), "force gpu updating"),
    row(H3.0, H3.1, "effect", "events/particle systems/flags", Old::Prefix(&["override near fade"]), "override near fade (use with caution)"),
    labelled(H3.0, H3.1, "effect", "events/particle systems/flags", Old::Prefix(&["particles die when effect ends"]), "particles die when effect ends", &["die when orphaned"]),
    row(H3.0, H3.1, "effect", "events/particle systems/flags", Old::Prefix(&["particles live forever"]), "particles live forever"),
    row(H3.0, H3.1, "effect", "events/particle systems/flags", Old::Prefix(&["disable velocity"]), "disable velocity"),
    row(ODST.0, ODST.1, "particle", "appearance flags", Old::Prefix(&["random u mirror"]), "random u mirror"),
    row(ODST.0, ODST.1, "particle", "appearance flags", Old::Prefix(&["random v mirror"]), "random v mirror"),
    row(ODST.0, ODST.1, "particle", "appearance flags", Old::Prefix(&["random starting rotation"]), "random starting rotation"),
    row(ODST.0, ODST.1, "particle", "appearance flags", Old::Prefix(&["intensity affects alpha"]), "intensity affects alpha"),
    row(ODST.0, ODST.1, "particle", "appearance flags", Old::Prefix(&["bitmap authored vertically"]), "bitmap authored vertically"),
    row(ODST.0, ODST.1, "particle", "appearance flags", Old::Prefix(&["tint from lightmap"]), "tint from lightmap"),
    row(ODST.0, ODST.1, "particle", "appearance flags", Old::Prefix(&["double-sided"]), "double-sided"),
    row(ODST.0, ODST.1, "particle", "appearance flags", Old::Prefix(&["fade when viewed edge-on"]), "fade when viewed edge-on"),
    row(ODST.0, ODST.1, "particle", "appearance flags", Old::Prefix(&["motion blur"]), "motion blur"),
    row(ODST.0, ODST.1, "particle", "animation flags", Old::Prefix(&["frame animation one shot"]), "frame animation one shot"),
    row(ODST.0, ODST.1, "particle", "animation flags", Old::Prefix(&["can animate backwards"]), "can animate backwards"),
    row(ODST.0, ODST.1, "particle", "main flags", Old::Prefix(&["dies on structure collision"]), "dies on structure collision"),
    row(ODST.0, ODST.1, "particle", "main flags", Old::Prefix(&["dies at rest"]), "dies at rest"),
    row(ODST.0, ODST.1, "particle", "main flags", Old::Prefix(&["uses cheap shader"]), "uses cheap shader"),
    row(ODST.0, ODST.1, "particle_physics", "flags", Old::Prefix(&["physics"]), "physics"),
    row(ODST.0, ODST.1, "effect", "events/particle systems/emitters/particle movement/flags", Old::Prefix(&["physics"]), "physics"),
    row(ODST.0, ODST.1, "particle_physics", "flags", Old::Prefix(&["swarm"]), "swarm"),
    row(ODST.0, ODST.1, "effect", "events/particle systems/emitters/particle movement/flags", Old::Prefix(&["swarm"]), "swarm"),
    row(ODST.0, ODST.1, "particle_physics", "flags", Old::Prefix(&["wind"]), "wind"),
    row(ODST.0, ODST.1, "effect", "events/particle systems/emitters/particle movement/flags", Old::Prefix(&["wind"]), "wind"),
    row(ODST.0, ODST.1, "particle_physics", "flags", Old::Prefix(&["turbulence"]), "turbulence"),
    row(ODST.0, ODST.1, "effect", "events/particle systems/emitters/particle movement/flags", Old::Prefix(&["turbulence"]), "turbulence"),
    row(ODST.0, ODST.1, "particle_physics", "flags", Old::Prefix(&["collide with structure"]), "collide with structure"),
    row(ODST.0, ODST.1, "effect", "events/particle systems/emitters/particle movement/flags", Old::Prefix(&["collide with structure"]), "collide with structure"),
    row(ODST.0, ODST.1, "particle_physics", "flags", Old::Prefix(&["collide with media"]), "collide with media"),
    row(ODST.0, ODST.1, "effect", "events/particle systems/emitters/particle movement/flags", Old::Prefix(&["collide with media"]), "collide with media"),
    row(ODST.0, ODST.1, "particle_physics", "flags", Old::Prefix(&["collide with water"]), "collide with water"),
    row(ODST.0, ODST.1, "effect", "events/particle systems/emitters/particle movement/flags", Old::Prefix(&["collide with water"]), "collide with water"),
    row(ODST.0, ODST.1, "particle_physics", "flags", Old::Prefix(&["collide with scenery"]), "collide with scenery"),
    row(ODST.0, ODST.1, "effect", "events/particle systems/emitters/particle movement/flags", Old::Prefix(&["collide with scenery"]), "collide with scenery"),
    row(ODST.0, ODST.1, "particle_physics", "flags", Old::Prefix(&["collide with vehicles"]), "collide with vehicles"),
    row(ODST.0, ODST.1, "effect", "events/particle systems/emitters/particle movement/flags", Old::Prefix(&["collide with vehicles"]), "collide with vehicles"),
    row(ODST.0, ODST.1, "particle_physics", "flags", Old::Prefix(&["collide with bipeds"]), "collide with bipeds"),
    row(ODST.0, ODST.1, "effect", "events/particle systems/emitters/particle movement/flags", Old::Prefix(&["collide with bipeds"]), "collide with bipeds"),
    labelled(ODST.0, ODST.1, "effect", "events/particle systems/flags", Old::Prefix(&["lod always 1.0", "ignore lod"]), "lod always 1.0", &["ignore lod (render always)", "lod always 1"]),
    row(ODST.0, ODST.1, "effect", "events/particle systems/flags", Old::Prefix(&["don't render system"]), "don't render system"),
    row(ODST.0, ODST.1, "effect", "events/particle systems/flags", Old::Prefix(&["force cpu updating"]), "force cpu updating"),
    row(ODST.0, ODST.1, "effect", "events/particle systems/flags", Old::Prefix(&["force gpu updating"]), "force gpu updating"),
    row(ODST.0, ODST.1, "effect", "events/particle systems/flags", Old::Prefix(&["override near fade"]), "override near fade (use with caution)"),
    labelled(ODST.0, ODST.1, "effect", "events/particle systems/flags", Old::Prefix(&["particles die when effect ends"]), "particles die when effect ends", &["die when orphaned"]),
    row(ODST.0, ODST.1, "effect", "events/particle systems/flags", Old::Prefix(&["particles live forever"]), "particles live forever"),
    row(ODST.0, ODST.1, "effect", "events/particle systems/flags", Old::Prefix(&["disable velocity"]), "disable velocity"),
    row(REACH.0, REACH.1, "particle", "appearance flags", Old::Prefix(&["random u mirror"]), "random u mirror"),
    row(REACH.0, REACH.1, "particle", "appearance flags", Old::Prefix(&["random v mirror"]), "random v mirror"),
    row(REACH.0, REACH.1, "particle", "appearance flags", Old::Prefix(&["random starting rotation"]), "random starting rotation"),
    row(REACH.0, REACH.1, "particle", "appearance flags", Old::Prefix(&["intensity affects alpha"]), "intensity affects alpha"),
    row(REACH.0, REACH.1, "particle", "appearance flags", Old::Prefix(&["bitmap authored vertically"]), "bitmap authored vertically"),
    row(REACH.0, REACH.1, "particle", "appearance flags", Old::Prefix(&["tint from lightmap"]), "tint from lightmap"),
    row(REACH.0, REACH.1, "particle", "appearance flags", Old::Prefix(&["double-sided"]), "double-sided"),
    row(REACH.0, REACH.1, "particle", "appearance flags", Old::Prefix(&["fade when viewed edge-on"]), "fade when viewed edge-on"),
    row(REACH.0, REACH.1, "particle", "appearance flags", Old::Prefix(&["motion blur"]), "motion blur"),
    row(REACH.0, REACH.1, "particle", "animation flags", Old::Prefix(&["frame animation one shot"]), "frame animation one shot"),
    row(REACH.0, REACH.1, "particle", "animation flags", Old::Prefix(&["can animate backwards"]), "can animate backwards"),
    row(REACH.0, REACH.1, "particle", "main flags", Old::Prefix(&["dies on structure collision"]), "dies on structure collision"),
    row(REACH.0, REACH.1, "particle", "main flags", Old::Prefix(&["dies at rest"]), "dies at rest"),
    row(REACH.0, REACH.1, "particle", "main flags", Old::Prefix(&["uses cheap shader"]), "uses cheap shader"),
    row(REACH.0, REACH.1, "particle_physics", "flags", Old::Prefix(&["physics"]), "physics"),
    row(REACH.0, REACH.1, "effect", "events/particle systems/emitters/particle movement/flags", Old::Prefix(&["physics"]), "physics"),
    row(REACH.0, REACH.1, "particle_physics", "flags", Old::Prefix(&["swarm"]), "swarm"),
    row(REACH.0, REACH.1, "effect", "events/particle systems/emitters/particle movement/flags", Old::Prefix(&["swarm"]), "swarm"),
    row(REACH.0, REACH.1, "particle_physics", "flags", Old::Prefix(&["wind"]), "wind"),
    row(REACH.0, REACH.1, "effect", "events/particle systems/emitters/particle movement/flags", Old::Prefix(&["wind"]), "wind"),
    row(REACH.0, REACH.1, "particle_physics", "flags", Old::Prefix(&["turbulence"]), "turbulence"),
    row(REACH.0, REACH.1, "effect", "events/particle systems/emitters/particle movement/flags", Old::Prefix(&["turbulence"]), "turbulence"),
    row(REACH.0, REACH.1, "particle_physics", "flags", Old::Prefix(&["collide with structure"]), "collide with structure"),
    row(REACH.0, REACH.1, "effect", "events/particle systems/emitters/particle movement/flags", Old::Prefix(&["collide with structure"]), "collide with structure"),
    row(REACH.0, REACH.1, "particle_physics", "flags", Old::Prefix(&["collide with media"]), "collide with media"),
    row(REACH.0, REACH.1, "effect", "events/particle systems/emitters/particle movement/flags", Old::Prefix(&["collide with media"]), "collide with media"),
    row(REACH.0, REACH.1, "particle_physics", "flags", Old::Prefix(&["collide with water"]), "collide with water"),
    row(REACH.0, REACH.1, "effect", "events/particle systems/emitters/particle movement/flags", Old::Prefix(&["collide with water"]), "collide with water"),
    row(REACH.0, REACH.1, "particle_physics", "flags", Old::Prefix(&["collide with scenery"]), "collide with scenery"),
    row(REACH.0, REACH.1, "effect", "events/particle systems/emitters/particle movement/flags", Old::Prefix(&["collide with scenery"]), "collide with scenery"),
    row(REACH.0, REACH.1, "particle_physics", "flags", Old::Prefix(&["collide with vehicles"]), "collide with vehicles"),
    row(REACH.0, REACH.1, "effect", "events/particle systems/emitters/particle movement/flags", Old::Prefix(&["collide with vehicles"]), "collide with vehicles"),
    row(REACH.0, REACH.1, "particle_physics", "flags", Old::Prefix(&["collide with bipeds"]), "collide with bipeds"),
    row(REACH.0, REACH.1, "effect", "events/particle systems/emitters/particle movement/flags", Old::Prefix(&["collide with bipeds"]), "collide with bipeds"),
    row(REACH.0, REACH.1, "effect", "events/particle systems/emitters/emitter flags", Old::Prefix(&["volume emitter particle velocities are random"]), "volume emitter particle velocities are random"),
    labelled(REACH.0, REACH.1, "effect", "events/particle systems/flags", Old::Prefix(&["lod always 1.0", "ignore lod"]), "lod always 1.0", &["ignore lod (render always)", "lod always 1"]),
    row(REACH.0, REACH.1, "effect", "events/particle systems/flags", Old::Prefix(&["don't render system"]), "don't render system"),
    row(REACH.0, REACH.1, "effect", "events/particle systems/flags", Old::Prefix(&["force cpu updating"]), "force cpu updating"),
    row(REACH.0, REACH.1, "effect", "events/particle systems/flags", Old::Prefix(&["force gpu updating"]), "force gpu updating"),
    row(REACH.0, REACH.1, "effect", "events/particle systems/flags", Old::Prefix(&["override near fade"]), "override near fade (use with caution)"),
    labelled(REACH.0, REACH.1, "effect", "events/particle systems/flags", Old::Prefix(&["particles die when effect ends"]), "particles die when effect ends", &["die when orphaned"]),
    row(REACH.0, REACH.1, "effect", "events/particle systems/flags", Old::Prefix(&["particles live forever"]), "particles live forever"),
    row(REACH.0, REACH.1, "effect", "events/particle systems/flags", Old::Prefix(&["disable velocity"]), "disable velocity"),
    row(H4.0, H4.1, "particle", "appearance flags", Old::Prefix(&["random u mirror"]), "random u mirror"),
    row(H4.0, H4.1, "particle", "appearance flags", Old::Prefix(&["random v mirror"]), "random v mirror"),
    row(H4.0, H4.1, "particle", "appearance flags", Old::Prefix(&["random starting rotation"]), "random starting rotation"),
    row(H4.0, H4.1, "particle", "appearance flags", Old::Prefix(&["intensity affects alpha"]), "intensity affects alpha"),
    row(H4.0, H4.1, "particle", "appearance flags", Old::Prefix(&["bitmap authored vertically"]), "bitmap authored vertically"),
    row(H4.0, H4.1, "particle", "appearance flags", Old::Prefix(&["tint from lightmap"]), "tint from lightmap"),
    row(H4.0, H4.1, "particle", "appearance flags", Old::Prefix(&["double-sided"]), "double-sided"),
    row(H4.0, H4.1, "particle", "appearance flags", Old::Prefix(&["fade when viewed edge-on"]), "fade when viewed edge-on"),
    row(H4.0, H4.1, "particle", "appearance flags", Old::Prefix(&["motion blur"]), "motion blur"),
    row(H4.0, H4.1, "particle", "animation flags", Old::Prefix(&["frame animation one shot"]), "frame animation one shot"),
    row(H4.0, H4.1, "particle", "animation flags", Old::Prefix(&["can animate backwards"]), "can animate backwards"),
    row(H4.0, H4.1, "particle", "main flags", Old::Prefix(&["dies on structure collision"]), "dies on structure collision"),
    row(H4.0, H4.1, "particle", "main flags", Old::Prefix(&["dies at rest"]), "dies at rest"),
    row(H4.0, H4.1, "particle", "main flags", Old::Prefix(&["uses cheap shader"]), "uses cheap shader"),
    row(H4.0, H4.1, "particle_physics", "flags", Old::Prefix(&["physics"]), "physics"),
    row(H4.0, H4.1, "effect", "events/particle systems/emitters/particle movement/flags", Old::Prefix(&["physics"]), "physics"),
    row(H4.0, H4.1, "particle_physics", "flags", Old::Prefix(&["swarm"]), "swarm"),
    row(H4.0, H4.1, "effect", "events/particle systems/emitters/particle movement/flags", Old::Prefix(&["swarm"]), "swarm"),
    row(H4.0, H4.1, "particle_physics", "flags", Old::Prefix(&["wind"]), "wind"),
    row(H4.0, H4.1, "effect", "events/particle systems/emitters/particle movement/flags", Old::Prefix(&["wind"]), "wind"),
    row(H4.0, H4.1, "particle_physics", "flags", Old::Prefix(&["turbulence"]), "turbulence"),
    row(H4.0, H4.1, "effect", "events/particle systems/emitters/particle movement/flags", Old::Prefix(&["turbulence"]), "turbulence"),
    row(H4.0, H4.1, "particle_physics", "flags", Old::Prefix(&["collide with structure"]), "collide with structure"),
    row(H4.0, H4.1, "effect", "events/particle systems/emitters/particle movement/flags", Old::Prefix(&["collide with structure"]), "collide with structure"),
    row(H4.0, H4.1, "particle_physics", "flags", Old::Prefix(&["collide with media"]), "collide with media"),
    row(H4.0, H4.1, "effect", "events/particle systems/emitters/particle movement/flags", Old::Prefix(&["collide with media"]), "collide with media"),
    row(H4.0, H4.1, "particle_physics", "flags", Old::Prefix(&["collide with water"]), "collide with water"),
    row(H4.0, H4.1, "effect", "events/particle systems/emitters/particle movement/flags", Old::Prefix(&["collide with water"]), "collide with water"),
    row(H4.0, H4.1, "particle_physics", "flags", Old::Prefix(&["collide with scenery"]), "collide with scenery"),
    row(H4.0, H4.1, "effect", "events/particle systems/emitters/particle movement/flags", Old::Prefix(&["collide with scenery"]), "collide with scenery"),
    row(H4.0, H4.1, "particle_physics", "flags", Old::Prefix(&["collide with vehicles"]), "collide with vehicles"),
    row(H4.0, H4.1, "effect", "events/particle systems/emitters/particle movement/flags", Old::Prefix(&["collide with vehicles"]), "collide with vehicles"),
    row(H4.0, H4.1, "particle_physics", "flags", Old::Prefix(&["collide with bipeds"]), "collide with bipeds"),
    row(H4.0, H4.1, "effect", "events/particle systems/emitters/particle movement/flags", Old::Prefix(&["collide with bipeds"]), "collide with bipeds"),
    row(H4.0, H4.1, "effect", "events/particle systems/emitters/emitter flags", Old::Prefix(&["volume emitter particle velocities are random"]), "volume emitter particle velocities are random"),
    labelled(H4.0, H4.1, "effect", "events/particle systems/flags", Old::Prefix(&["lod always 1.0", "ignore lod"]), "lod always 1.0", &["ignore lod (render always)", "lod always 1"]),
    row(H4.0, H4.1, "effect", "events/particle systems/flags", Old::Prefix(&["don't render system"]), "don't render system"),
    row(H4.0, H4.1, "effect", "events/particle systems/flags", Old::Prefix(&["force cpu updating"]), "force cpu updating"),
    row(H4.0, H4.1, "effect", "events/particle systems/flags", Old::Prefix(&["force gpu updating"]), "force gpu updating"),
    row(H4.0, H4.1, "effect", "events/particle systems/flags", Old::Prefix(&["override near fade"]), "override near fade (use with caution)"),
    labelled(H4.0, H4.1, "effect", "events/particle systems/flags", Old::Prefix(&["particles die when effect ends"]), "particles die when effect ends", &["die when orphaned"]),
    row(H4.0, H4.1, "effect", "events/particle systems/flags", Old::Prefix(&["particles live forever"]), "particles live forever"),
    row(H4.0, H4.1, "effect", "events/particle systems/flags", Old::Prefix(&["disable velocity"]), "disable velocity"),
    row(H2.0, H2.1, "particle", "flags", Old::Prefix(&["disable frame blending"]), "disable frame blending"),
    row(H2.0, H2.1, "particle", "flags", Old::Prefix(&["random u mirror"]), "random u mirror"),
    row(H2.0, H2.1, "particle", "flags", Old::Prefix(&["random v mirror"]), "random v mirror"),
    row(H2.0, H2.1, "particle", "flags", Old::Prefix(&["bitmap authored vertically"]), "bitmap authored vertically"),
    row(H2.0, H2.1, "particle", "flags", Old::Prefix(&["dies on structure collision"]), "dies on structure collision"),
    row(H2.0, H2.1, "particle", "flags", Old::Prefix(&["dies at rest"]), "dies at rest"),
    row(H2.0, H2.1, "particle", "flags", Old::Prefix(&["frame animation one shot"]), "frame animation one shot"),
    row(H2.0, H2.1, "particle", "flags", Old::Prefix(&["can animate backwards"]), "can animate backwards"),
    row(H2.0, H2.1, "particle", "flags", Old::Prefix(&["select random sequence"]), "select random sequence"),
    row(H2.0, H2.1, "effect", "events/particle systems/flags", Old::Prefix(&["looping particle"]), "looping particle"),
    row(H2.0, H2.1, "effect", "events/particle systems/flags", Old::Prefix(&["persistent particle"]), "persistent particle"),
    row(H2.0, H2.1, "effect", "events/particle systems/flags", Old::Prefix(&["spread between ticks"]), "spread between ticks"),
    row(H2.0, H2.1, "effect", "events/particle systems/flags", Old::Prefix(&["don't render system"]), "don't render system"),
    row(H2.0, H2.1, "effect", "events/particle systems/flags", Old::Prefix(&["particles die when effect ends"]), "particles die when effect ends"),
    row(H2.0, H2.1, "effect", "events/particle systems/flags", Old::Prefix(&["lod always 1.0"]), "lod always 1.0"),
    row(H2.0, H2.1, "particle_physics", "flags", Old::Prefix(&["physics"]), "physics"),
    row(H2.0, H2.1, "particle_physics", "flags", Old::Prefix(&["swarm"]), "swarm"),
    row(H2.0, H2.1, "particle_physics", "flags", Old::Prefix(&["wind"]), "wind"),
    row(H2.0, H2.1, "particle_physics", "flags", Old::Prefix(&["collide with structure"]), "collide with structure"),
    row(H2.0, H2.1, "particle_physics", "flags", Old::Prefix(&["collide with media"]), "collide with media"),
    row(H2.0, H2.1, "particle_physics", "flags", Old::Prefix(&["collide with scenery"]), "collide with scenery"),
    row(H2.0, H2.1, "particle_physics", "flags", Old::Prefix(&["collide with vehicles"]), "collide with vehicles"),
    row(H2.0, H2.1, "particle_physics", "flags", Old::Prefix(&["collide with bipeds"]), "collide with bipeds"),
    // Names once read by prefix, before particles
    row(HCE.0, HCE.1, "shader_transparent_chicago", "extra flags", Old::Prefix(&["numeric countdown timer"]), "numeric countdown timer"),
    row(HCE.0, HCE.1, "shader_transparent_chicago_extended", "extra flags", Old::Prefix(&["numeric countdown timer"]), "numeric countdown timer"),
    row(H2.0, H2.1, "contrail", "flags", Old::Prefix(&["no gravity"]), "no gravity"),
    row(H2.0, H2.1, "contrail", "flags", Old::Prefix(&["first point unfaded"]), "first point unfaded"),
    row(H2.0, H2.1, "contrail", "flags", Old::Prefix(&["last point unfaded"]), "last point unfaded"),
    row(H2.0, H2.1, "light_volume", "volumes/flags", Old::Prefix(&["fuzzy"]), "fuzzy"),
    row(H2.0, H2.1, "light_volume", "volumes/flags", Old::Prefix(&["scaled by marker"]), "scaled by marker"),
    row(H2.0, H2.1, "light_volume", "volumes/flags", Old::Prefix(&["not scaled by event duration"]), "not scaled by event duration"),
    row(H2.0, H2.1, "liquid", "arcs/flags", Old::Prefix(&["basis marker-relative"]), "basis marker-relative"),
    row(H2.0, H2.1, "weapon", "flags", Old::Prefix(&["can be dual wielded"]), "can be dual wielded"),
    row(H2.0, H2.1, "weapon", "flags", Old::Prefix(&["can only be dual wielded"]), "can only be dual wielded"),
    row(H2.0, H2.1, "weapon", "flags", Old::Prefix(&["extension of parent"]), "extension of parent"),
    row(H3.0, H3.1, "weapon", "flags", Old::Prefix(&["can be dual wielded"]), "can be dual wielded"),
    row(H3.0, H3.1, "weapon", "flags", Old::Prefix(&["can only be dual wielded"]), "can only be dual wielded"),
    row(H3.0, H3.1, "weapon", "flags", Old::Prefix(&["extension of parent"]), "extension of parent"),
    row(ODST.0, ODST.1, "weapon", "flags", Old::Prefix(&["can be dual wielded"]), "can be dual wielded"),
    row(ODST.0, ODST.1, "weapon", "flags", Old::Prefix(&["can only be dual wielded"]), "can only be dual wielded"),
    row(ODST.0, ODST.1, "weapon", "flags", Old::Prefix(&["extension of parent"]), "extension of parent"),
    row(REACH.0, REACH.1, "weapon", "flags", Old::Prefix(&["can be dual wielded"]), "can be dual wielded"),
    row(REACH.0, REACH.1, "weapon", "flags", Old::Prefix(&["can only be dual wielded"]), "can only be dual wielded"),
    row(REACH.0, REACH.1, "weapon", "flags", Old::Prefix(&["extension of parent"]), "extension of parent"),
    row(H4.0, H4.1, "weapon", "flags", Old::Prefix(&["can be dual wielded"]), "can be dual wielded"),
    row(H4.0, H4.1, "weapon", "flags", Old::Prefix(&["can only be dual wielded"]), "can only be dual wielded"),
    row(H4.0, H4.1, "weapon", "flags", Old::Prefix(&["extension of parent"]), "extension of parent"),
    row(ODST.0, ODST.1, "shield_impact", "flags", Old::Prefix(&["use secondary"]), "use secondary (non-uniform) texture scale"),
    row(ODST.0, ODST.1, "shield_impact", "flags", Old::Prefix(&["use procedural uv"]), "use procedural uv generation"),
    row(H3.0, H3.1, "lens_flare", "reflections/flags", Old::Prefix(&["rotate from center of screen"]), "rotate from center of screen"),
    row(H3.0, H3.1, "lens_flare", "reflections/flags", Old::Prefix(&["radius scaled by distance"]), "radius scaled by distance"),
    row(H3.0, H3.1, "lens_flare", "reflections/flags", Old::Prefix(&["radius scaled by occlusion factor"]), "radius scaled by occlusion factor"),
    row(H3.0, H3.1, "lens_flare", "reflections/flags", Old::Prefix(&["ignore external color"]), "ignore external color"),
    row(ODST.0, ODST.1, "lens_flare", "reflections/flags", Old::Prefix(&["rotate from center of screen"]), "rotate from center of screen"),
    row(ODST.0, ODST.1, "lens_flare", "reflections/flags", Old::Prefix(&["radius scaled by distance"]), "radius scaled by distance"),
    row(ODST.0, ODST.1, "lens_flare", "reflections/flags", Old::Prefix(&["radius scaled by occlusion factor"]), "radius scaled by occlusion factor"),
    row(ODST.0, ODST.1, "lens_flare", "reflections/flags", Old::Prefix(&["ignore external color"]), "ignore external color"),
    row(REACH.0, REACH.1, "lens_flare", "reflections/flags", Old::Prefix(&["rotate from center of screen"]), "rotate from center of screen"),
    row(REACH.0, REACH.1, "lens_flare", "reflections/flags", Old::Prefix(&["radius scaled by distance"]), "radius scaled by distance"),
    row(REACH.0, REACH.1, "lens_flare", "reflections/flags", Old::Prefix(&["radius scaled by occlusion factor"]), "radius scaled by occlusion factor"),
    row(REACH.0, REACH.1, "lens_flare", "reflections/flags", Old::Prefix(&["ignore external color"]), "ignore external color"),
    // common::attached: Reach and Halo 4 object attachments
    row(REACH.0, REACH.1, "biped", "attachments/flags", Old::Prefix(&["force always on"]), "force always on"),
    row(REACH.0, REACH.1, "biped", "attachments/change color", Old::Value(0), "none"),
    row(REACH.0, REACH.1, "biped", "attachments/change color", Old::Value(1), "primary"),
    row(REACH.0, REACH.1, "biped", "attachments/change color", Old::Value(2), "secondary"),
    row(REACH.0, REACH.1, "biped", "attachments/change color", Old::Value(3), "tertiary"),
    row(REACH.0, REACH.1, "biped", "attachments/change color", Old::Value(4), "quaternary"),
    row(REACH.0, REACH.1, "vehicle", "attachments/flags", Old::Prefix(&["force always on"]), "force always on"),
    row(REACH.0, REACH.1, "vehicle", "attachments/change color", Old::Value(0), "none"),
    row(REACH.0, REACH.1, "vehicle", "attachments/change color", Old::Value(1), "primary"),
    row(REACH.0, REACH.1, "vehicle", "attachments/change color", Old::Value(2), "secondary"),
    row(REACH.0, REACH.1, "vehicle", "attachments/change color", Old::Value(3), "tertiary"),
    row(REACH.0, REACH.1, "vehicle", "attachments/change color", Old::Value(4), "quaternary"),
    row(REACH.0, REACH.1, "weapon", "attachments/flags", Old::Prefix(&["force always on"]), "force always on"),
    row(REACH.0, REACH.1, "weapon", "attachments/change color", Old::Value(0), "none"),
    row(REACH.0, REACH.1, "weapon", "attachments/change color", Old::Value(1), "primary"),
    row(REACH.0, REACH.1, "weapon", "attachments/change color", Old::Value(2), "secondary"),
    row(REACH.0, REACH.1, "weapon", "attachments/change color", Old::Value(3), "tertiary"),
    row(REACH.0, REACH.1, "weapon", "attachments/change color", Old::Value(4), "quaternary"),
    row(REACH.0, REACH.1, "scenery", "attachments/flags", Old::Prefix(&["force always on"]), "force always on"),
    row(REACH.0, REACH.1, "scenery", "attachments/change color", Old::Value(0), "none"),
    row(REACH.0, REACH.1, "scenery", "attachments/change color", Old::Value(1), "primary"),
    row(REACH.0, REACH.1, "scenery", "attachments/change color", Old::Value(2), "secondary"),
    row(REACH.0, REACH.1, "scenery", "attachments/change color", Old::Value(3), "tertiary"),
    row(REACH.0, REACH.1, "scenery", "attachments/change color", Old::Value(4), "quaternary"),
    row(REACH.0, REACH.1, "crate", "attachments/flags", Old::Prefix(&["force always on"]), "force always on"),
    row(REACH.0, REACH.1, "crate", "attachments/change color", Old::Value(0), "none"),
    row(REACH.0, REACH.1, "crate", "attachments/change color", Old::Value(1), "primary"),
    row(REACH.0, REACH.1, "crate", "attachments/change color", Old::Value(2), "secondary"),
    row(REACH.0, REACH.1, "crate", "attachments/change color", Old::Value(3), "tertiary"),
    row(REACH.0, REACH.1, "crate", "attachments/change color", Old::Value(4), "quaternary"),
    row(REACH.0, REACH.1, "device_machine", "attachments/flags", Old::Prefix(&["force always on"]), "force always on"),
    row(REACH.0, REACH.1, "device_machine", "attachments/change color", Old::Value(0), "none"),
    row(REACH.0, REACH.1, "device_machine", "attachments/change color", Old::Value(1), "primary"),
    row(REACH.0, REACH.1, "device_machine", "attachments/change color", Old::Value(2), "secondary"),
    row(REACH.0, REACH.1, "device_machine", "attachments/change color", Old::Value(3), "tertiary"),
    row(REACH.0, REACH.1, "device_machine", "attachments/change color", Old::Value(4), "quaternary"),
    row(H4.0, H4.1, "biped", "attachments/flags", Old::Prefix(&["force always on"]), "force always on"),
    row(H4.0, H4.1, "biped", "attachments/change color", Old::Value(0), "none"),
    row(H4.0, H4.1, "biped", "attachments/change color", Old::Value(1), "primary"),
    row(H4.0, H4.1, "biped", "attachments/change color", Old::Value(2), "secondary"),
    row(H4.0, H4.1, "biped", "attachments/change color", Old::Value(3), "tertiary"),
    row(H4.0, H4.1, "biped", "attachments/change color", Old::Value(4), "quaternary"),
    row(H4.0, H4.1, "vehicle", "attachments/flags", Old::Prefix(&["force always on"]), "force always on"),
    row(H4.0, H4.1, "vehicle", "attachments/change color", Old::Value(0), "none"),
    row(H4.0, H4.1, "vehicle", "attachments/change color", Old::Value(1), "primary"),
    row(H4.0, H4.1, "vehicle", "attachments/change color", Old::Value(2), "secondary"),
    row(H4.0, H4.1, "vehicle", "attachments/change color", Old::Value(3), "tertiary"),
    row(H4.0, H4.1, "vehicle", "attachments/change color", Old::Value(4), "quaternary"),
    row(H4.0, H4.1, "weapon", "attachments/flags", Old::Prefix(&["force always on"]), "force always on"),
    row(H4.0, H4.1, "weapon", "attachments/change color", Old::Value(0), "none"),
    row(H4.0, H4.1, "weapon", "attachments/change color", Old::Value(1), "primary"),
    row(H4.0, H4.1, "weapon", "attachments/change color", Old::Value(2), "secondary"),
    row(H4.0, H4.1, "weapon", "attachments/change color", Old::Value(3), "tertiary"),
    row(H4.0, H4.1, "weapon", "attachments/change color", Old::Value(4), "quaternary"),
    row(H4.0, H4.1, "scenery", "attachments/flags", Old::Prefix(&["force always on"]), "force always on"),
    row(H4.0, H4.1, "scenery", "attachments/change color", Old::Value(0), "none"),
    row(H4.0, H4.1, "scenery", "attachments/change color", Old::Value(1), "primary"),
    row(H4.0, H4.1, "scenery", "attachments/change color", Old::Value(2), "secondary"),
    row(H4.0, H4.1, "scenery", "attachments/change color", Old::Value(3), "tertiary"),
    row(H4.0, H4.1, "scenery", "attachments/change color", Old::Value(4), "quaternary"),
    row(H4.0, H4.1, "crate", "attachments/flags", Old::Prefix(&["force always on"]), "force always on"),
    row(H4.0, H4.1, "crate", "attachments/change color", Old::Value(0), "none"),
    row(H4.0, H4.1, "crate", "attachments/change color", Old::Value(1), "primary"),
    row(H4.0, H4.1, "crate", "attachments/change color", Old::Value(2), "secondary"),
    row(H4.0, H4.1, "crate", "attachments/change color", Old::Value(3), "tertiary"),
    row(H4.0, H4.1, "crate", "attachments/change color", Old::Value(4), "quaternary"),
    row(H4.0, H4.1, "device_machine", "attachments/flags", Old::Prefix(&["force always on"]), "force always on"),
    row(H4.0, H4.1, "device_machine", "attachments/change color", Old::Value(0), "none"),
    row(H4.0, H4.1, "device_machine", "attachments/change color", Old::Value(1), "primary"),
    row(H4.0, H4.1, "device_machine", "attachments/change color", Old::Value(2), "secondary"),
    row(H4.0, H4.1, "device_machine", "attachments/change color", Old::Value(3), "tertiary"),
    row(H4.0, H4.1, "device_machine", "attachments/change color", Old::Value(4), "quaternary"),
    // particles::cheap: Reach and Halo 4
    row(REACH.0, REACH.1, "cheap_particle_emitter", "flags", Old::Prefix(&["correlate position and velocity"]), "correlate position and velocity"),
    row(REACH.0, REACH.1, "cheap_particle_emitter", "flags", Old::Prefix(&["position texture in local space"]), "position texture in local space"),
    row(REACH.0, REACH.1, "cheap_particle_emitter", "flags", Old::Prefix(&["velocity texture in local space"]), "velocity texture in local space"),
    row(REACH.0, REACH.1, "cheap_particle_emitter", "flags", Old::Prefix(&["normalize velocity before scaling"]), "normalize velocity before scaling"),
    row(REACH.0, REACH.1, "cheap_particle_emitter", "flags", Old::Prefix(&["randomly rotate emitter about up vector"]), "randomly rotate emitter about up vector"),
    row(REACH.0, REACH.1, "cheap_particle_type_library", "types/orientation", Old::Value(0), "velocity"),
    row(H4.0, H4.1, "cheap_particle_emitter", "flags", Old::Prefix(&["correlate position and velocity"]), "correlate position and velocity"),
    row(H4.0, H4.1, "cheap_particle_emitter", "flags", Old::Prefix(&["position texture in local space"]), "position texture in local space"),
    row(H4.0, H4.1, "cheap_particle_emitter", "flags", Old::Prefix(&["velocity texture in local space"]), "velocity texture in local space"),
    row(H4.0, H4.1, "cheap_particle_emitter", "flags", Old::Prefix(&["normalize velocity before scaling"]), "normalize velocity before scaling"),
    row(H4.0, H4.1, "cheap_particle_emitter", "flags", Old::Prefix(&["randomly rotate emitter about up vector"]), "randomly rotate emitter about up vector"),
    row(H4.0, H4.1, "cheap_particle_type_library", "types/orientation", Old::Value(0), "velocity"),
    // gen3::effects: every game from Halo 2
    row(H2.0, H2.1, "effect", "flags", Old::Prefix(&["run events in parallel"]), "run events in parallel"),
    row(H2.0, H2.1, "effect", "flags", Old::Prefix(&["use parent position but world orientation"]), "use parent position but world orientation"),
    row(H2.0, H2.1, "effect", "events/parts/flags", Old::Prefix(&["disabled for debugging"]), "disabled for debugging"),
    row(H2.0, H2.1, "effect", "events/parts/flags", Old::Prefix(&["never attached to object"]), "never attached to object"),
    row(H2.0, H2.1, "effect", "events/parts/A scales values", Old::Prefix(&["type-specific scale"]), "type-specific scale"),
    row(H2.0, H2.1, "effect", "events/parts/B scales values", Old::Prefix(&["type-specific scale"]), "type-specific scale"),
    row(H3.0, H3.1, "effect", "flags", Old::Prefix(&["run events in parallel"]), "run events in parallel"),
    row(H3.0, H3.1, "effect", "flags", Old::Prefix(&["use parent position but world orientation"]), "use parent position but world orientation"),
    row(H3.0, H3.1, "effect", "events/parts/flags", Old::Prefix(&["disabled for debugging"]), "disabled for debugging"),
    row(H3.0, H3.1, "effect", "events/parts/flags", Old::Prefix(&["never attached to object"]), "never attached to object"),
    row(H3.0, H3.1, "effect", "events/parts/A scales values", Old::Prefix(&["type-specific scale"]), "type-specific scale"),
    row(H3.0, H3.1, "effect", "events/parts/B scales values", Old::Prefix(&["type-specific scale"]), "type-specific scale"),
    row(ODST.0, ODST.1, "effect", "flags", Old::Prefix(&["run events in parallel"]), "run events in parallel"),
    row(ODST.0, ODST.1, "effect", "flags", Old::Prefix(&["use parent position but world orientation"]), "use parent position but world orientation"),
    row(ODST.0, ODST.1, "effect", "events/parts/flags", Old::Prefix(&["disabled for debugging"]), "disabled for debugging"),
    row(ODST.0, ODST.1, "effect", "events/parts/flags", Old::Prefix(&["never attached to object"]), "never attached to object"),
    row(ODST.0, ODST.1, "effect", "events/parts/A scales values", Old::Prefix(&["type-specific scale"]), "type-specific scale"),
    row(ODST.0, ODST.1, "effect", "events/parts/B scales values", Old::Prefix(&["type-specific scale"]), "type-specific scale"),
    row(REACH.0, REACH.1, "effect", "flags", Old::Prefix(&["run events in parallel"]), "run events in parallel"),
    row(REACH.0, REACH.1, "effect", "flags", Old::Prefix(&["use parent position but world orientation"]), "use parent position but world orientation"),
    row(REACH.0, REACH.1, "effect", "events/parts/flags", Old::Prefix(&["disabled for debugging"]), "disabled for debugging"),
    row(REACH.0, REACH.1, "effect", "events/parts/flags", Old::Prefix(&["never attached to object"]), "never attached to object"),
    row(REACH.0, REACH.1, "effect", "events/parts/A scales values", Old::Prefix(&["type-specific scale"]), "type-specific scale"),
    row(REACH.0, REACH.1, "effect", "events/parts/B scales values", Old::Prefix(&["type-specific scale"]), "type-specific scale"),
    row(H4.0, H4.1, "effect", "flags", Old::Prefix(&["run events in parallel"]), "run events in parallel"),
    row(H4.0, H4.1, "effect", "flags", Old::Prefix(&["use parent position but world orientation"]), "use parent position but world orientation"),
    row(H4.0, H4.1, "effect", "events/parts/flags", Old::Prefix(&["disabled for debugging"]), "disabled for debugging"),
    row(H4.0, H4.1, "effect", "events/parts/flags", Old::Prefix(&["never attached to object"]), "never attached to object"),
    row(H4.0, H4.1, "effect", "events/parts/A scales values", Old::Prefix(&["type-specific scale"]), "type-specific scale"),
    row(H4.0, H4.1, "effect", "events/parts/B scales values", Old::Prefix(&["type-specific scale"]), "type-specific scale"),
    // gen3::effects and h3::lights: Halo 3 and ODST object attachments
    row(H3.0, H3.1, "biped", "attachments/change color", Old::Value(0), "none"),
    row(H3.0, H3.1, "biped", "attachments/change color", Old::Value(1), "primary"),
    row(H3.0, H3.1, "biped", "attachments/change color", Old::Value(2), "secondary"),
    row(H3.0, H3.1, "biped", "attachments/change color", Old::Value(3), "tertiary"),
    row(H3.0, H3.1, "biped", "attachments/change color", Old::Value(4), "quaternary"),
    row(H3.0, H3.1, "crate", "attachments/change color", Old::Value(0), "none"),
    row(H3.0, H3.1, "crate", "attachments/change color", Old::Value(1), "primary"),
    row(H3.0, H3.1, "crate", "attachments/change color", Old::Value(2), "secondary"),
    row(H3.0, H3.1, "crate", "attachments/change color", Old::Value(3), "tertiary"),
    row(H3.0, H3.1, "crate", "attachments/change color", Old::Value(4), "quaternary"),
    row(H3.0, H3.1, "device_machine", "attachments/change color", Old::Value(0), "none"),
    row(H3.0, H3.1, "device_machine", "attachments/change color", Old::Value(1), "primary"),
    row(H3.0, H3.1, "device_machine", "attachments/change color", Old::Value(2), "secondary"),
    row(H3.0, H3.1, "device_machine", "attachments/change color", Old::Value(3), "tertiary"),
    row(H3.0, H3.1, "device_machine", "attachments/change color", Old::Value(4), "quaternary"),
    row(H3.0, H3.1, "scenery", "attachments/change color", Old::Value(0), "none"),
    row(H3.0, H3.1, "scenery", "attachments/change color", Old::Value(1), "primary"),
    row(H3.0, H3.1, "scenery", "attachments/change color", Old::Value(2), "secondary"),
    row(H3.0, H3.1, "scenery", "attachments/change color", Old::Value(3), "tertiary"),
    row(H3.0, H3.1, "scenery", "attachments/change color", Old::Value(4), "quaternary"),
    row(H3.0, H3.1, "vehicle", "attachments/change color", Old::Value(0), "none"),
    row(H3.0, H3.1, "vehicle", "attachments/change color", Old::Value(1), "primary"),
    row(H3.0, H3.1, "vehicle", "attachments/change color", Old::Value(2), "secondary"),
    row(H3.0, H3.1, "vehicle", "attachments/change color", Old::Value(3), "tertiary"),
    row(H3.0, H3.1, "vehicle", "attachments/change color", Old::Value(4), "quaternary"),
    row(H3.0, H3.1, "weapon", "attachments/change color", Old::Value(0), "none"),
    row(H3.0, H3.1, "weapon", "attachments/change color", Old::Value(1), "primary"),
    row(H3.0, H3.1, "weapon", "attachments/change color", Old::Value(2), "secondary"),
    row(H3.0, H3.1, "weapon", "attachments/change color", Old::Value(3), "tertiary"),
    row(H3.0, H3.1, "weapon", "attachments/change color", Old::Value(4), "quaternary"),
    row(ODST.0, ODST.1, "biped", "attachments/change color", Old::Value(0), "none"),
    row(ODST.0, ODST.1, "biped", "attachments/change color", Old::Value(1), "primary"),
    row(ODST.0, ODST.1, "biped", "attachments/change color", Old::Value(2), "secondary"),
    row(ODST.0, ODST.1, "biped", "attachments/change color", Old::Value(3), "tertiary"),
    row(ODST.0, ODST.1, "biped", "attachments/change color", Old::Value(4), "quaternary"),
    row(ODST.0, ODST.1, "crate", "attachments/change color", Old::Value(0), "none"),
    row(ODST.0, ODST.1, "crate", "attachments/change color", Old::Value(1), "primary"),
    row(ODST.0, ODST.1, "crate", "attachments/change color", Old::Value(2), "secondary"),
    row(ODST.0, ODST.1, "crate", "attachments/change color", Old::Value(3), "tertiary"),
    row(ODST.0, ODST.1, "crate", "attachments/change color", Old::Value(4), "quaternary"),
    row(ODST.0, ODST.1, "device_machine", "attachments/change color", Old::Value(0), "none"),
    row(ODST.0, ODST.1, "device_machine", "attachments/change color", Old::Value(1), "primary"),
    row(ODST.0, ODST.1, "device_machine", "attachments/change color", Old::Value(2), "secondary"),
    row(ODST.0, ODST.1, "device_machine", "attachments/change color", Old::Value(3), "tertiary"),
    row(ODST.0, ODST.1, "device_machine", "attachments/change color", Old::Value(4), "quaternary"),
    row(ODST.0, ODST.1, "scenery", "attachments/change color", Old::Value(0), "none"),
    row(ODST.0, ODST.1, "scenery", "attachments/change color", Old::Value(1), "primary"),
    row(ODST.0, ODST.1, "scenery", "attachments/change color", Old::Value(2), "secondary"),
    row(ODST.0, ODST.1, "scenery", "attachments/change color", Old::Value(3), "tertiary"),
    row(ODST.0, ODST.1, "scenery", "attachments/change color", Old::Value(4), "quaternary"),
    row(ODST.0, ODST.1, "vehicle", "attachments/change color", Old::Value(0), "none"),
    row(ODST.0, ODST.1, "vehicle", "attachments/change color", Old::Value(1), "primary"),
    row(ODST.0, ODST.1, "vehicle", "attachments/change color", Old::Value(2), "secondary"),
    row(ODST.0, ODST.1, "vehicle", "attachments/change color", Old::Value(3), "tertiary"),
    row(ODST.0, ODST.1, "vehicle", "attachments/change color", Old::Value(4), "quaternary"),
    row(ODST.0, ODST.1, "weapon", "attachments/change color", Old::Value(0), "none"),
    row(ODST.0, ODST.1, "weapon", "attachments/change color", Old::Value(1), "primary"),
    row(ODST.0, ODST.1, "weapon", "attachments/change color", Old::Value(2), "secondary"),
    row(ODST.0, ODST.1, "weapon", "attachments/change color", Old::Value(3), "tertiary"),
    row(ODST.0, ODST.1, "weapon", "attachments/change color", Old::Value(4), "quaternary"),
    // gen3::effects::strips: Halo 3, ODST and Reach. Halo 3's and ODST's tag layouts
    // number their input variables differently from one another, so only
    // Reach's have a by-number row.
    row(H3.0, H3.1, "beam_system", "beams/appearance flags", Old::Prefix(&["double-sided"]), "double-sided"),
    row(H3.0, H3.1, "beam_system", "beams/profile shape", Old::Value(1), "cross"),
    row(H3.0, H3.1, "beam_system", "beams/profile shape", Old::Value(2), "n-gon"),
    row(H3.0, H3.1, "beam_system", "beams/length/Output Modifier", Old::Value(1), "Plus"),
    row(H3.0, H3.1, "beam_system", "beams/length/Output Modifier", Old::Value(2), "Times"),
    row(H3.0, H3.1, "contrail_system", "contrails/appearance flags", Old::Prefix(&["tint from lightmap"]), "tint from lightmap"),
    row(H3.0, H3.1, "contrail_system", "contrails/appearance flags", Old::Prefix(&["double-sided"]), "double-sided"),
    row(H3.0, H3.1, "contrail_system", "contrails/appearance flags", Old::Prefix(&["profile opacity from scale a"]), "profile opacity from scale a"),
    row(H3.0, H3.1, "contrail_system", "contrails/appearance flags", Old::Prefix(&["random u offset"]), "random u offset"),
    row(H3.0, H3.1, "contrail_system", "contrails/appearance flags", Old::Prefix(&["random v offset"]), "random v offset"),
    row(H3.0, H3.1, "contrail_system", "contrails/profile shape", Old::Value(1), "cross"),
    row(H3.0, H3.1, "contrail_system", "contrails/profile shape", Old::Value(2), "n-gon"),
    row(H3.0, H3.1, "contrail_system", "contrails/emission rate/Output Modifier", Old::Value(1), "Plus"),
    row(H3.0, H3.1, "contrail_system", "contrails/emission rate/Output Modifier", Old::Value(2), "Times"),
    row(ODST.0, ODST.1, "beam_system", "beams/appearance flags", Old::Prefix(&["double-sided"]), "double-sided"),
    row(ODST.0, ODST.1, "beam_system", "beams/profile shape", Old::Value(1), "cross"),
    row(ODST.0, ODST.1, "beam_system", "beams/profile shape", Old::Value(2), "n-gon"),
    row(ODST.0, ODST.1, "beam_system", "beams/length/Output Modifier", Old::Value(1), "Plus"),
    row(ODST.0, ODST.1, "beam_system", "beams/length/Output Modifier", Old::Value(2), "Times"),
    row(ODST.0, ODST.1, "contrail_system", "contrails/appearance flags", Old::Prefix(&["tint from lightmap"]), "tint from lightmap"),
    row(ODST.0, ODST.1, "contrail_system", "contrails/appearance flags", Old::Prefix(&["double-sided"]), "double-sided"),
    row(ODST.0, ODST.1, "contrail_system", "contrails/appearance flags", Old::Prefix(&["profile opacity from scale a"]), "profile opacity from scale a"),
    row(ODST.0, ODST.1, "contrail_system", "contrails/appearance flags", Old::Prefix(&["random u offset"]), "random u offset"),
    row(ODST.0, ODST.1, "contrail_system", "contrails/appearance flags", Old::Prefix(&["random v offset"]), "random v offset"),
    row(ODST.0, ODST.1, "contrail_system", "contrails/profile shape", Old::Value(1), "cross"),
    row(ODST.0, ODST.1, "contrail_system", "contrails/profile shape", Old::Value(2), "n-gon"),
    row(ODST.0, ODST.1, "contrail_system", "contrails/emission rate/Output Modifier", Old::Value(1), "Plus"),
    row(ODST.0, ODST.1, "contrail_system", "contrails/emission rate/Output Modifier", Old::Value(2), "Times"),
    row(REACH.0, REACH.1, "beam_system", "beams/appearance flags", Old::Prefix(&["double-sided"]), "double-sided"),
    row(REACH.0, REACH.1, "beam_system", "beams/profile shape", Old::Value(1), "cross"),
    row(REACH.0, REACH.1, "beam_system", "beams/profile shape", Old::Value(2), "n-gon"),
    row(REACH.0, REACH.1, "beam_system", "beams/length/Output Modifier", Old::Value(1), "Plus"),
    row(REACH.0, REACH.1, "beam_system", "beams/length/Output Modifier", Old::Value(2), "Times"),
    row(REACH.0, REACH.1, "beam_system", "beams/length/Input Variable", Old::Value(3), "beam age"),
    row(REACH.0, REACH.1, "contrail_system", "contrails/appearance flags", Old::Prefix(&["tint from lightmap"]), "tint from lightmap"),
    row(REACH.0, REACH.1, "contrail_system", "contrails/appearance flags", Old::Prefix(&["double-sided"]), "double-sided"),
    row(REACH.0, REACH.1, "contrail_system", "contrails/appearance flags", Old::Prefix(&["profile opacity from scale a"]), "profile opacity from scale a"),
    row(REACH.0, REACH.1, "contrail_system", "contrails/appearance flags", Old::Prefix(&["random u offset"]), "random u offset"),
    row(REACH.0, REACH.1, "contrail_system", "contrails/appearance flags", Old::Prefix(&["random v offset"]), "random v offset"),
    row(REACH.0, REACH.1, "contrail_system", "contrails/profile shape", Old::Value(1), "cross"),
    row(REACH.0, REACH.1, "contrail_system", "contrails/profile shape", Old::Value(2), "n-gon"),
    row(REACH.0, REACH.1, "contrail_system", "contrails/emission rate/Output Modifier", Old::Value(1), "Plus"),
    row(REACH.0, REACH.1, "contrail_system", "contrails/emission rate/Output Modifier", Old::Value(2), "Times"),
    row(REACH.0, REACH.1, "contrail_system", "contrails/emission rate/Input Variable", Old::Value(7), "contrail age"),
    // gen3::effects::light_volumes
    row(REACH.0, REACH.1, "light_volume_system", "light_volumes/flags", Old::Prefix(&["lod enabled"]), "lod enabled"),
    row(REACH.0, REACH.1, "light_volume_system", "light_volumes/flags", Old::Prefix(&["disable precompiled profiles"]), "disable precompiled profiles"),
    row(REACH.0, REACH.1, "light_volume_system", "light_volumes/flags", Old::Prefix(&["force precompile profiles"]), "force precompile profiles"),
    row(REACH.0, REACH.1, "light_volume_system", "light_volumes/flags", Old::Prefix(&["lod always 1.0", "ignore lod"]), "lod always 1.0"),
    row(H4.0, H4.1, "light_volume_system", "light_volumes/flags", Old::Prefix(&["lod enabled"]), "lod enabled"),
    row(H4.0, H4.1, "light_volume_system", "light_volumes/flags", Old::Prefix(&["disable precompiled profiles"]), "disable precompiled profiles"),
    row(H4.0, H4.1, "light_volume_system", "light_volumes/flags", Old::Prefix(&["force precompile profiles"]), "force precompile profiles"),
    row(H4.0, H4.1, "light_volume_system", "light_volumes/flags", Old::Prefix(&["lod always 1.0", "ignore lod"]), "lod always 1.0"),
    row(H3.0, H3.1, "light_volume_system", "light_volumes/length/Output Modifier", Old::Value(1), "Plus"),
    row(H3.0, H3.1, "light_volume_system", "light_volumes/length/Output Modifier", Old::Value(2), "Times"),
    row(ODST.0, ODST.1, "light_volume_system", "light_volumes/length/Output Modifier", Old::Value(1), "Plus"),
    row(ODST.0, ODST.1, "light_volume_system", "light_volumes/length/Output Modifier", Old::Value(2), "Times"),
    row(REACH.0, REACH.1, "light_volume_system", "light_volumes/length/Output Modifier", Old::Value(1), "Plus"),
    row(REACH.0, REACH.1, "light_volume_system", "light_volumes/length/Output Modifier", Old::Value(2), "Times"),
    row(H4.0, H4.1, "light_volume_system", "light_volumes/length/Output Modifier", Old::Value(1), "Plus"),
    row(H4.0, H4.1, "light_volume_system", "light_volumes/length/Output Modifier", Old::Value(2), "Times"),
    // gen3::effects::screen
    row(H3.0, H3.1, "area_screen_effect", "screen effects/flags", Old::Prefix(&["debug disable"]), "debug disable"),
    row(H3.0, H3.1, "area_screen_effect", "screen effects/flags", Old::Prefix(&["allow effect outside radius"]), "allow effect outside radius"),
    row(H3.0, H3.1, "area_screen_effect", "screen effects/flags", Old::Prefix(&["unattached"]), "unattached"),
    labelled(H3.0, H3.1, "area_screen_effect", "screen effects/flags", Old::Prefix(&["first person"]), "first person", &["first person only"]),
    labelled(H3.0, H3.1, "area_screen_effect", "screen effects/flags", Old::Prefix(&["third person"]), "third person", &["third person only"]),
    labelled(H3.0, H3.1, "area_screen_effect", "screen effects/flags", Old::Prefix(&["disable camera falloffs"]), "disable camera falloffs", &["cinematic"]),
    row(ODST.0, ODST.1, "area_screen_effect", "screen effects/flags", Old::Prefix(&["debug disable"]), "debug disable"),
    row(ODST.0, ODST.1, "area_screen_effect", "screen effects/flags", Old::Prefix(&["allow effect outside radius"]), "allow effect outside radius"),
    row(ODST.0, ODST.1, "area_screen_effect", "screen effects/flags", Old::Prefix(&["unattached"]), "unattached"),
    labelled(ODST.0, ODST.1, "area_screen_effect", "screen effects/flags", Old::Prefix(&["first person"]), "first person", &["first person only"]),
    labelled(ODST.0, ODST.1, "area_screen_effect", "screen effects/flags", Old::Prefix(&["third person"]), "third person", &["third person only"]),
    labelled(ODST.0, ODST.1, "area_screen_effect", "screen effects/flags", Old::Prefix(&["disable camera falloffs"]), "disable camera falloffs", &["cinematic"]),
    row(REACH.0, REACH.1, "area_screen_effect", "screen effects/flags", Old::Prefix(&["debug disable"]), "debug disable"),
    row(REACH.0, REACH.1, "area_screen_effect", "screen effects/flags", Old::Prefix(&["allow effect outside radius"]), "allow effect outside radius"),
    row(REACH.0, REACH.1, "area_screen_effect", "screen effects/flags", Old::Prefix(&["unattached"]), "unattached"),
    labelled(REACH.0, REACH.1, "area_screen_effect", "screen effects/flags", Old::Prefix(&["first person"]), "first person", &["first person only"]),
    labelled(REACH.0, REACH.1, "area_screen_effect", "screen effects/flags", Old::Prefix(&["third person"]), "third person", &["third person only"]),
    labelled(REACH.0, REACH.1, "area_screen_effect", "screen effects/flags", Old::Prefix(&["disable camera falloffs"]), "disable camera falloffs", &["cinematic"]),
    row(ODST.0, ODST.1, "area_screen_effect", "global flags", Old::Prefix(&["play sequentially"]), "play sequentially - ignore delay settings"),
    row(REACH.0, REACH.1, "area_screen_effect", "global flags", Old::Prefix(&["play sequentially"]), "play sequentially - ignore delay settings"),
    // cloth, h3::vision and variants
    row(H2.0, H2.1, "cloth", "flags", Old::Prefix(&["Uses grid attach top"]), "Uses grid attach top"),
    row(H3.0, H3.1, "cloth", "flags", Old::Prefix(&["Uses grid attach top"]), "Uses grid attach top"),
    row(ODST.0, ODST.1, "cloth", "flags", Old::Prefix(&["Uses grid attach top"]), "Uses grid attach top"),
    row(REACH.0, REACH.1, "cloth", "flags", Old::Prefix(&["Uses grid attach top"]), "Uses grid attach top"),
    row(H4.0, H4.1, "cloth", "flags", Old::Prefix(&["Uses grid attach top"]), "Uses grid attach top"),
    row(H3.0, H3.1, "biped", "unit/default team", Old::Value(1), "player"),
    row(H3.0, H3.1, "creature", "default team", Old::Value(1), "player"),
    row(ODST.0, ODST.1, "biped", "unit/default team", Old::Value(1), "player"),
    row(ODST.0, ODST.1, "creature", "default team", Old::Value(1), "player"),
    row(H3.0, H3.1, "model", "instance groups/choice", Old::Value(1), "choose all members"),
    row(ODST.0, ODST.1, "model", "instance groups/choice", Old::Value(1), "choose all members"),
    row(REACH.0, REACH.1, "model", "instance groups/choice", Old::Value(1), "choose all members"),
    row(H4.0, H4.1, "model", "instance groups/choice", Old::Value(1), "choose all members"),
    // ce::effects: effects
    row(HCE.0, HCE.1, "effect", "flags", Old::Prefix(&["deleted when attachment deactivates"]), "deleted when attachment deactivates"),
    row(HCE.0, HCE.1, "effect", "events/particles/create", Old::Value(1), "only in first person"),
    row(HCE.0, HCE.1, "effect", "events/parts/create in", Old::Value(0), "any environment"),
    row(HCE.0, HCE.1, "effect", "events/parts/create in", Old::Value(1), "air only"),
    row(HCE.0, HCE.1, "effect", "events/parts/create in", Old::Value(2), "water only"),
    row(HCE.0, HCE.1, "effect", "events/parts/create in", Old::Value(3), "space only"),
    row(HCE.0, HCE.1, "effect", "events/parts/violence mode", Old::Value(0), "either mode"),
    row(HCE.0, HCE.1, "effect", "events/parts/violence mode", Old::Value(1), "violent mode only"),
    row(HCE.0, HCE.1, "effect", "events/parts/violence mode", Old::Value(2), "nonviolent mode only"),
    row(HCE.0, HCE.1, "effect", "events/particles/create in", Old::Value(0), "any environment"),
    row(HCE.0, HCE.1, "effect", "events/particles/create in", Old::Value(1), "air only"),
    row(HCE.0, HCE.1, "effect", "events/particles/create in", Old::Value(2), "water only"),
    row(HCE.0, HCE.1, "effect", "events/particles/create in", Old::Value(3), "space only"),
    row(HCE.0, HCE.1, "effect", "events/particles/violence mode", Old::Value(0), "either mode"),
    row(HCE.0, HCE.1, "effect", "events/particles/violence mode", Old::Value(1), "violent mode only"),
    row(HCE.0, HCE.1, "effect", "events/particles/violence mode", Old::Value(2), "nonviolent mode only"),
    // reach::shield, reach::shadow and h4::shadow
    row(REACH.0, REACH.1, "shield_impact", "flags", Old::Prefix(&["use procedural uv generation"]), "use procedural uv generation"),
    row(REACH.0, REACH.1, "shield_impact", "flags", Old::Prefix(&["render always"]), "render always"),
    row(REACH.0, REACH.1, "model", "damage info/damage sections/flags", Old::Prefix(&["starts inactive"]), "starts inactive"),
    row(REACH.0, REACH.1, "biped", "unit/object/flags", Old::Prefix(&["does not cast shadow"]), "does not cast shadow"),
    row(REACH.0, REACH.1, "biped", "unit/object/lightmap shadow mode", Old::Value(0), "default"),
    row(REACH.0, REACH.1, "biped", "unit/object/lightmap shadow mode", Old::Value(1), "never"),
    row(REACH.0, REACH.1, "biped", "unit/object/lightmap shadow mode", Old::Value(2), "always"),
    row(REACH.0, REACH.1, "biped", "unit/object/lightmap shadow mode", Old::Value(3), "blur"),
    row(REACH.0, REACH.1, "vehicle", "unit/object/flags", Old::Prefix(&["does not cast shadow"]), "does not cast shadow"),
    row(REACH.0, REACH.1, "vehicle", "unit/object/lightmap shadow mode", Old::Value(0), "default"),
    row(REACH.0, REACH.1, "vehicle", "unit/object/lightmap shadow mode", Old::Value(1), "never"),
    row(REACH.0, REACH.1, "vehicle", "unit/object/lightmap shadow mode", Old::Value(2), "always"),
    row(REACH.0, REACH.1, "vehicle", "unit/object/lightmap shadow mode", Old::Value(3), "blur"),
    row(REACH.0, REACH.1, "weapon", "item/object/flags", Old::Prefix(&["does not cast shadow"]), "does not cast shadow"),
    row(REACH.0, REACH.1, "weapon", "item/object/lightmap shadow mode", Old::Value(0), "default"),
    row(REACH.0, REACH.1, "weapon", "item/object/lightmap shadow mode", Old::Value(1), "never"),
    row(REACH.0, REACH.1, "weapon", "item/object/lightmap shadow mode", Old::Value(2), "always"),
    row(REACH.0, REACH.1, "weapon", "item/object/lightmap shadow mode", Old::Value(3), "blur"),
    row(REACH.0, REACH.1, "scenery", "object/flags", Old::Prefix(&["does not cast shadow"]), "does not cast shadow"),
    row(REACH.0, REACH.1, "scenery", "object/lightmap shadow mode", Old::Value(0), "default"),
    row(REACH.0, REACH.1, "scenery", "object/lightmap shadow mode", Old::Value(1), "never"),
    row(REACH.0, REACH.1, "scenery", "object/lightmap shadow mode", Old::Value(2), "always"),
    row(REACH.0, REACH.1, "scenery", "object/lightmap shadow mode", Old::Value(3), "blur"),
    row(REACH.0, REACH.1, "crate", "object/flags", Old::Prefix(&["does not cast shadow"]), "does not cast shadow"),
    row(REACH.0, REACH.1, "crate", "object/lightmap shadow mode", Old::Value(0), "default"),
    row(REACH.0, REACH.1, "crate", "object/lightmap shadow mode", Old::Value(1), "never"),
    row(REACH.0, REACH.1, "crate", "object/lightmap shadow mode", Old::Value(2), "always"),
    row(REACH.0, REACH.1, "crate", "object/lightmap shadow mode", Old::Value(3), "blur"),
    row(REACH.0, REACH.1, "device_machine", "device/object/flags", Old::Prefix(&["does not cast shadow"]), "does not cast shadow"),
    row(REACH.0, REACH.1, "device_machine", "device/object/lightmap shadow mode", Old::Value(0), "default"),
    row(REACH.0, REACH.1, "device_machine", "device/object/lightmap shadow mode", Old::Value(1), "never"),
    row(REACH.0, REACH.1, "device_machine", "device/object/lightmap shadow mode", Old::Value(2), "always"),
    row(REACH.0, REACH.1, "device_machine", "device/object/lightmap shadow mode", Old::Value(3), "blur"),
    row(H4.0, H4.1, "biped", "unit/object/flags", Old::Prefix(&["does not cast shadow"]), "does not cast shadow"),
    row(H4.0, H4.1, "biped", "unit/object/lightmap shadow mode", Old::Value(0), "default"),
    row(H4.0, H4.1, "biped", "unit/object/lightmap shadow mode", Old::Value(1), "never"),
    row(H4.0, H4.1, "biped", "unit/object/lightmap shadow mode", Old::Value(2), "always"),
    row(H4.0, H4.1, "vehicle", "unit/object/flags", Old::Prefix(&["does not cast shadow"]), "does not cast shadow"),
    row(H4.0, H4.1, "vehicle", "unit/object/lightmap shadow mode", Old::Value(0), "default"),
    row(H4.0, H4.1, "vehicle", "unit/object/lightmap shadow mode", Old::Value(1), "never"),
    row(H4.0, H4.1, "vehicle", "unit/object/lightmap shadow mode", Old::Value(2), "always"),
    row(H4.0, H4.1, "weapon", "item/object/flags", Old::Prefix(&["does not cast shadow"]), "does not cast shadow"),
    row(H4.0, H4.1, "weapon", "item/object/lightmap shadow mode", Old::Value(0), "default"),
    row(H4.0, H4.1, "weapon", "item/object/lightmap shadow mode", Old::Value(1), "never"),
    row(H4.0, H4.1, "weapon", "item/object/lightmap shadow mode", Old::Value(2), "always"),
    row(H4.0, H4.1, "scenery", "object/flags", Old::Prefix(&["does not cast shadow"]), "does not cast shadow"),
    row(H4.0, H4.1, "scenery", "object/lightmap shadow mode", Old::Value(0), "default"),
    row(H4.0, H4.1, "scenery", "object/lightmap shadow mode", Old::Value(1), "never"),
    row(H4.0, H4.1, "scenery", "object/lightmap shadow mode", Old::Value(2), "always"),
    row(H4.0, H4.1, "crate", "object/flags", Old::Prefix(&["does not cast shadow"]), "does not cast shadow"),
    row(H4.0, H4.1, "crate", "object/lightmap shadow mode", Old::Value(0), "default"),
    row(H4.0, H4.1, "crate", "object/lightmap shadow mode", Old::Value(1), "never"),
    row(H4.0, H4.1, "crate", "object/lightmap shadow mode", Old::Value(2), "always"),
    row(H4.0, H4.1, "device_machine", "device/object/flags", Old::Prefix(&["does not cast shadow"]), "does not cast shadow"),
    row(H4.0, H4.1, "device_machine", "device/object/lightmap shadow mode", Old::Value(0), "default"),
    row(H4.0, H4.1, "device_machine", "device/object/lightmap shadow mode", Old::Value(1), "never"),
    row(H4.0, H4.1, "device_machine", "device/object/lightmap shadow mode", Old::Value(2), "always"),
    // h4::tracers and materials::h4
    row(H4.0, H4.1, "tracer_system", "tracer system flags", Old::Prefix(&["point-to-point"]), "point-to-point"),
    row(H4.0, H4.1, "tracer_system", "tracers/flags", Old::Prefix(&["disabled for debugging"]), "disabled for debugging"),
    row(H4.0, H4.1, "tracer_system", "tracers/profile shape", Old::Value(0), "aligned ribbon"),
    row(H4.0, H4.1, "tracer_system", "tracers/profile shape", Old::Value(1), "cross"),
    row(H4.0, H4.1, "tracer_system", "tracers/profile shape", Old::Value(2), "n-gon"),
    row(H4.0, H4.1, "tracer_system", "tracers/profile shape", Old::Value(3), "horizontal"),
    row(H4.0, H4.1, "tracer_system", "tracers/profile shape", Old::Value(4), "vertical"),
    row(H4.0, H4.1, "tracer_system", "tracers/length/Output Modifier", Old::Value(1), "Plus"),
    row(H4.0, H4.1, "tracer_system", "tracers/length/Output Modifier", Old::Value(2), "Times"),
    row(H4.0, H4.1, "tracer_system", "tracers/length/Input Variable", Old::Value(13), "tracer length"),
    row(H4.0, H4.1, "bitmap", "bitmaps/type", Old::Value(2), "cube map"),
    // reach::lights, h4::lights and h4::flares
    row(REACH.0, REACH.1, "light", "flags", Old::Bit(0x400), "screenspace specular lighting"),
    row(REACH.0, REACH.1, "light", "light method", Old::Value(0), "Screenspace"),
    row(REACH.0, REACH.1, "light", "light method", Old::Value(1), "Inline"),
    row(REACH.0, REACH.1, "light", "light method", Old::Value(2), "Re-render"),
    row(H4.0, H4.1, "light", "Midnight_Light_Parameters/flags", Old::Bit(1 << 2), "render first person only"),
    row(H4.0, H4.1, "light", "Midnight_Light_Parameters/flags", Old::Bit(1 << 11), "always on for weapon"),
    row(H4.0, H4.1, "light", "Midnight_Light_Parameters/Light Type", Old::Value(1), "Spot"),
    row(H4.0, H4.1, "light", "Midnight_Light_Parameters/Light Type", Old::Value(2), "Directional"),
    row(H4.0, H4.1, "light", "Midnight_Light_Parameters/Lighting Mode", Old::Value(0), "Physically Correct"),
    row(H4.0, H4.1, "light", "Midnight_Light_Parameters/Screenspace Light", Old::Value(1), "On"),
    row(H4.0, H4.1, "light", "Midnight_Light_Parameters/Specular Contribution", Old::Value(1), "On"),
    row(H4.0, H4.1, "light", "Midnight_Light_Parameters/Diffuse Contribution", Old::Value(1), "On"),
    row(H4.0, H4.1, "cheap_light", "function input", Old::Value(0), "time/age"),
    row(H4.0, H4.1, "lens_flare", "flags", Old::Bit(0x1), "rotate occlusion testing box with lens flare"),
    row(H4.0, H4.1, "lens_flare", "flags", Old::Bit(0x2), "no occlusion test"),
    row(H4.0, H4.1, "lens_flare", "flags", Old::Bit(0x4), "only render in first person"),
    row(H4.0, H4.1, "lens_flare", "flags", Old::Bit(0x10), "use simple occlusion box test"),
    row(H4.0, H4.1, "lens_flare", "flags", Old::Bit(0x20), "no reflection opacity feedback"),
    row(H4.0, H4.1, "lens_flare", "reflections/flags", Old::Bit(0x1), "rotate from center of screen"),
    row(H4.0, H4.1, "lens_flare", "reflections/flags", Old::Bit(0x2), "radius scaled by distance"),
    row(H4.0, H4.1, "lens_flare", "reflections/flags", Old::Bit(0x4), "radius scaled by occlusion factor"),
    row(H4.0, H4.1, "lens_flare", "reflections/flags", Old::Bit(0x8), "ignore external color"),
    row(H4.0, H4.1, "lens_flare", "reflections/flags", Old::Bit(0x10), "lock to flare X"),
    row(H4.0, H4.1, "lens_flare", "reflections/flags", Old::Bit(0x20), "lock to flare Y"),
    row(H4.0, H4.1, "lens_flare", "reflections/flags", Old::Bit(0x40), "proximity to center as function input"),
    row(H4.0, H4.1, "lens_flare", "reflections/flags", Old::Bit(0x80), "mirror across flare"),
    row(H4.0, H4.1, "lens_flare", "reflections/flags", Old::Bit(0x200), "flip U coordinate"),
    row(H4.0, H4.1, "lens_flare", "reflections/flags", Old::Bit(0x400), "flip V coordinate"),
    row(H4.0, H4.1, "lens_flare", "occlusion offset direction", Old::Value(0), "toward viewer"),
    row(H4.0, H4.1, "lens_flare", "occlusion offset direction", Old::Value(1), "marker forward"),
    row(H4.0, H4.1, "lens_flare", "occlusion offset direction", Old::Value(2), "none"),
    row(H4.0, H4.1, "lens_flare", "rotation function", Old::Value(0), "none"),
    row(H4.0, H4.1, "lens_flare", "rotation function", Old::Value(1), "rotation A"),
    row(H4.0, H4.1, "lens_flare", "rotation function", Old::Value(2), "rotation B"),
    row(H4.0, H4.1, "lens_flare", "rotation function", Old::Value(3), "rotation-translation"),
    row(H4.0, H4.1, "lens_flare", "rotation function", Old::Value(4), "translation"),
    // ce::particle_systems
    row(HCE.0, HCE.1, "particle_system", "particle types/flags", Old::Bit(0x1), "type states loop"),
    after(HCE.0, HCE.1, "particle_system", "particle types/flags", Old::Bit(0x2), "type states loop"),
    row(HCE.0, HCE.1, "particle_system", "particle types/flags", Old::Bit(0x4), "particle states loop"),
    after(HCE.0, HCE.1, "particle_system", "particle types/flags", Old::Bit(0x8), "particle states loop"),
    row(HCE.0, HCE.1, "particle_system", "particle types/flags", Old::Bit(0x20), "particles die in air"),
    row(HCE.0, HCE.1, "particle_system", "particle types/flags", Old::Bit(0x40), "particles die on ground"),
    row(HCE.0, HCE.1, "particle_system", "particle types/flags", Old::Bit(0x80), "rotational sprites animate sideways"),
    row(HCE.0, HCE.1, "particle_system", "particle types/flags", Old::Bit(0x100), "disabled"),
    row(HCE.0, HCE.1, "particle_system", "particle types/flags", Old::Bit(0x200), "tint by effect color"),
    row(HCE.0, HCE.1, "particle_system", "particle types/flags", Old::Bit(0x400), "initial count scales with effect"),
    row(HCE.0, HCE.1, "particle_system", "particle types/flags", Old::Bit(0x800), "minimum count scales with effect"),
    row(HCE.0, HCE.1, "particle_system", "particle types/flags", Old::Bit(0x1000), "creation rate scales with effect"),
    row(HCE.0, HCE.1, "particle_system", "particle types/flags", Old::Bit(0x2000), "scale scales with effect"),
    row(HCE.0, HCE.1, "particle_system", "particle types/flags", Old::Bit(0x4000), "animation rate scales with effect"),
    row(HCE.0, HCE.1, "particle_system", "particle types/flags", Old::Bit(0x8000), "rotation rate scales with effect"),
    row(HCE.0, HCE.1, "particle_system", "particle types/particle states/shader flags", Old::Bit(0x2), "nonlinear tint"),
    row(HCE.0, HCE.1, "particle_system", "particle types/complex sprite render modes", Old::Value(0), "simple"),
    row(HCE.0, HCE.1, "particle_system", "particle types/complex sprite render modes", Old::Value(1), "rotational"),
    row(HCE.0, HCE.1, "particle_system", "particle types/particle creation physics", Old::Value(0), "default"),
    row(HCE.0, HCE.1, "particle_system", "particle types/particle creation physics", Old::Value(1), "explosion"),
    row(HCE.0, HCE.1, "particle_system", "particle types/particle creation physics", Old::Value(2), "jet"),
    row(HCE.0, HCE.1, "particle_system", "particle types/states/particle creation physics", Old::Value(0), "default"),
    row(HCE.0, HCE.1, "particle_system", "particle types/states/particle creation physics", Old::Value(1), "explosion"),
    row(HCE.0, HCE.1, "particle_system", "particle types/states/particle creation physics", Old::Value(2), "jet"),
    row(HCE.0, HCE.1, "effect", "events/particles/flags", Old::Bit(0x1), "stay attached to marker"),
    row(HCE.0, HCE.1, "effect", "events/particles/flags", Old::Bit(0x2), "random initial angle"),
    row(HCE.0, HCE.1, "effect", "events/particles/flags", Old::Bit(0x4), "tint from object color"),
    row(HCE.0, HCE.1, "effect", "events/particles/A scales values", Old::Bit(0x1), "velocity"),
    row(HCE.0, HCE.1, "effect", "events/particles/A scales values", Old::Bit(0x2), "velocity delta"),
    row(HCE.0, HCE.1, "effect", "events/particles/A scales values", Old::Bit(0x4), "velocity cone angle"),
    row(HCE.0, HCE.1, "effect", "events/particles/A scales values", Old::Bit(0x8), "angular velocity"),
    row(HCE.0, HCE.1, "effect", "events/particles/A scales values", Old::Bit(0x10), "angular velocity delta"),
    row(HCE.0, HCE.1, "effect", "events/particles/A scales values", Old::Bit(0x20), "count"),
    row(HCE.0, HCE.1, "effect", "events/particles/A scales values", Old::Bit(0x40), "count delta"),
    row(HCE.0, HCE.1, "effect", "events/particles/A scales values", Old::Bit(0x80), "distribution radius"),
    row(HCE.0, HCE.1, "effect", "events/particles/A scales values", Old::Bit(0x100), "distribution radius delta"),
    row(HCE.0, HCE.1, "effect", "events/particles/A scales values", Old::Bit(0x200), "particle radius"),
    row(HCE.0, HCE.1, "effect", "events/particles/A scales values", Old::Bit(0x400), "particle radius delta"),
    row(HCE.0, HCE.1, "effect", "events/particles/A scales values", Old::Bit(0x800), "tint"),
    row(HCE.0, HCE.1, "effect", "events/parts/A scales values", Old::Bit(0x1), "velocity"),
    row(HCE.0, HCE.1, "effect", "events/parts/A scales values", Old::Bit(0x2), "velocity delta"),
    row(HCE.0, HCE.1, "effect", "events/parts/A scales values", Old::Bit(0x4), "velocity cone angle"),
    row(HCE.0, HCE.1, "effect", "events/parts/A scales values", Old::Bit(0x8), "angular velocity"),
    row(HCE.0, HCE.1, "effect", "events/parts/A scales values", Old::Bit(0x10), "angular velocity delta"),
    row(HCE.0, HCE.1, "effect", "events/parts/A scales values", Old::Bit(0x20), "type-specific scale"),
    row(HCE.0, HCE.1, "effect", "events/particles/B scales values", Old::Bit(0x1), "velocity"),
    row(HCE.0, HCE.1, "effect", "events/particles/B scales values", Old::Bit(0x2), "velocity delta"),
    row(HCE.0, HCE.1, "effect", "events/particles/B scales values", Old::Bit(0x4), "velocity cone angle"),
    row(HCE.0, HCE.1, "effect", "events/particles/B scales values", Old::Bit(0x8), "angular velocity"),
    row(HCE.0, HCE.1, "effect", "events/particles/B scales values", Old::Bit(0x10), "angular velocity delta"),
    row(HCE.0, HCE.1, "effect", "events/particles/B scales values", Old::Bit(0x20), "count"),
    row(HCE.0, HCE.1, "effect", "events/particles/B scales values", Old::Bit(0x40), "count delta"),
    row(HCE.0, HCE.1, "effect", "events/particles/B scales values", Old::Bit(0x80), "distribution radius"),
    row(HCE.0, HCE.1, "effect", "events/particles/B scales values", Old::Bit(0x100), "distribution radius delta"),
    row(HCE.0, HCE.1, "effect", "events/particles/B scales values", Old::Bit(0x200), "particle radius"),
    row(HCE.0, HCE.1, "effect", "events/particles/B scales values", Old::Bit(0x400), "particle radius delta"),
    row(HCE.0, HCE.1, "effect", "events/particles/B scales values", Old::Bit(0x800), "tint"),
    row(HCE.0, HCE.1, "effect", "events/parts/B scales values", Old::Bit(0x1), "velocity"),
    row(HCE.0, HCE.1, "effect", "events/parts/B scales values", Old::Bit(0x2), "velocity delta"),
    row(HCE.0, HCE.1, "effect", "events/parts/B scales values", Old::Bit(0x4), "velocity cone angle"),
    row(HCE.0, HCE.1, "effect", "events/parts/B scales values", Old::Bit(0x8), "angular velocity"),
    row(HCE.0, HCE.1, "effect", "events/parts/B scales values", Old::Bit(0x10), "angular velocity delta"),
    row(HCE.0, HCE.1, "effect", "events/parts/B scales values", Old::Bit(0x20), "type-specific scale"),
];

/// How a row's name reads in one tag's field.
enum Named {
    /// The option the row's number is, and whether it holds.
    Read(bool),
    /// The field's list has no such option.
    Missing,
    /// The name is another option, with this index: two options share it,
    /// or the row has the wrong name.
    Elsewhere(u32),
}

/// Every `(old, by name)` pair `path` reaches under `holder`.
fn read_both(
    holder: blam_tags::TagStruct<'_>,
    path: &str,
    row: &OptionRow,
    out: &mut Vec<(bool, Named)>,
) {
    // A field the struct does not hold is looked for in its first nested
    // struct, as an object's base fields are.
    let mut holder = holder;
    let first = path.split('/').next().unwrap_or(path);
    let first = first.split_once('#').map_or(first, |(name, _)| name);
    while !holder.fields().any(|field| field.clean_name() == first) {
        let Some(inner) = holder.fields_all().find_map(|field| field.as_struct()) else {
            return;
        };
        holder = inner;
    }
    match path.split_once('/') {
        // Each segment but the last is a block, walked element by element,
        // or a struct, walked into.
        Some((segment, rest)) => {
            let Some(field) = holder.field(segment) else {
                return;
            };
            if let Some(block) = field.as_block() {
                for element in block.iter() {
                    read_both(element, rest, row, out);
                }
            } else if let Some(inner) = field.as_struct() {
                read_both(inner, rest, row, out);
            }
        }
        None => {
            // A struct can hold several fields of one name (a shader's own
            // `flags` beside its kind's); the one with the option is read.
            // `name#n` is the nth field of that name.
            // A `#n` that is not a number is a mistake in the table, not a
            // reason to fall back to the name search.
            let (path, nth) = match path.split_once('#') {
                Some((name, n)) => (
                    name,
                    Some(n.parse::<usize>().unwrap_or_else(|_| {
                        panic!("option row path {name}#{n}: `#` takes a field ordinal")
                    })),
                ),
                None => (path, None),
            };
            let named: Vec<_> = holder
                .fields()
                .filter(|field| field.clean_name() == path)
                .collect();
            let field = match nth {
                Some(n) => named.get(n).copied(),
                None => named
                    .iter()
                    .find(|field| row.labels().any(|label| field.option_index(label).is_some()))
                    .or_else(|| named.first())
                    .copied(),
            };
            let Some(field) = field else {
                return;
            };
            let options = match field.options() {
                Some(blam_tags::TagOptions::Flags(options)) => options,
                _ => Vec::new(),
            };
            // The bit as the raw value holds it; a field with no flags value
            // falls back to the option list at the bit's index.
            let raw_bit = |bit: i128| match field.value() {
                Some(blam_tags::TagFieldData::ByteFlags { value, .. }) => {
                    Some(i128::from(value) & bit != 0)
                }
                Some(blam_tags::TagFieldData::WordFlags { value, .. }) => {
                    Some(i128::from(value) & bit != 0)
                }
                Some(blam_tags::TagFieldData::LongFlags { value, .. }) => {
                    Some(i128::from(value) & bit != 0)
                }
                _ => None,
            };
            let old = match row.old {
                Old::Bit(bit) => raw_bit(bit).unwrap_or_else(|| {
                    let index = bit.trailing_zeros() as usize;
                    options.get(index).is_some_and(|option| option.is_set)
                }),
                Old::Prefix(prefixes) => match field.value() {
                    Some(
                        blam_tags::TagFieldData::ByteFlags { names, .. }
                        | blam_tags::TagFieldData::WordFlags { names, .. }
                        | blam_tags::TagFieldData::LongFlags { names, .. },
                    ) => names
                        .iter()
                        .any(|(_, name)| prefixes.iter().any(|prefix| name.starts_with(prefix))),
                    _ => return,
                },
                Old::Value(number) => match field.value().and_then(|value| match value {
                    blam_tags::TagFieldData::CharEnum { value, .. } => Some(i128::from(value)),
                    blam_tags::TagFieldData::ShortEnum { value, .. } => Some(i128::from(value)),
                    blam_tags::TagFieldData::LongEnum { value, .. } => Some(i128::from(value)),
                    _ => None,
                }) {
                    Some(value) => value == number,
                    None => return,
                },
            };
            let held_raw = match row.old {
                Old::Bit(bit) => raw_bit(bit).unwrap_or(true),
                Old::Value(_) => old,
                Old::Prefix(_) => false,
            };
            // `option_index` covers flags and enums alike; `flag` is for flags
            // fields only, and enum rows read a value index, not a bit.
            let named_option = row
                .labels()
                .find_map(|label| field.option_index(label).map(|index| (label, index)));
            let label = named_option.map(|(label, _)| label);
            let found = named_option.map(|(_, index)| index + u32::from(row.after));
            let set = |index: u32| {
                options
                    .get(index as usize)
                    .is_some_and(|option| option.is_set)
            };
            let named = match found {
                None if matches!(row.old, Old::Prefix(_)) => Named::Read(false),
                // A layout with a shorter list stores nothing under the name;
                // only a tag that holds the bit or value has lost it.
                None if !held_raw => Named::Read(false),
                None => Named::Missing,
                Some(index) => {
                    let expected = match row.old {
                        Old::Bit(bit) => bit == 1 << index,
                        Old::Value(number) => number == i128::from(index),
                        Old::Prefix(_) => true,
                    };
                    match (expected, row.old) {
                        (false, _) => Named::Elsewhere(index),
                        (true, Old::Bit(_) | Old::Prefix(_)) => Named::Read(set(index)),
                        (true, Old::Value(_)) => {
                            Named::Read(label.is_some_and(|label| field.enum_is(label)))
                        }
                    }
                }
            };
            out.push((old, named));
        }
    }
}

/// What one row of [`OPTION_ROWS`] found over its group's tags.
#[derive(Clone, Default)]
struct RowTally {
    /// Tags that hold the row's field at all.
    tags: usize,
    /// Elements read, across those tags.
    reads: usize,
    /// Tags where the name and the number read differently.
    disagree: Vec<String>,
    /// Tags that hold the bit or value but whose list lacks the name.
    missing: Vec<String>,
    /// The other options the name resolves to.
    elsewhere: Vec<u32>,
}

/// G-opt: each option in [`OPTION_ROWS`] reads the same by name as by number
/// over every tag of its group in its kit, and its name is in the list of
/// every tag that holds its bit or value. For a bit, "by number" is the raw
/// value; for an enum value, both reads come down to the raw value, so the
/// gate checks the name's index and presence. Each control must fail in the
/// way it names.
#[test]
fn gate_options() {
    use crate::core::source::read_tag_from_bytes;
    let definitions = crate::core::bundled::locate_definitions_root();
    let mut failures = Vec::new();
    let mut groups: Vec<(&str, GameId, &str)> = OPTION_ROWS
        .iter()
        .map(|row| (row.kit, row.game, row.extension))
        .collect();
    groups.sort_by_key(|(kit, _, extension)| (*kit, *extension));
    groups.dedup();
    for (kit, game, extension) in groups {
        let Ok(root) = std::env::var(kit) else {
            eprintln!("skipping {game:?} {extension}: {kit} is not set");
            continue;
        };
        let rows: Vec<&OptionRow> = OPTION_ROWS
            .iter()
            .filter(|row| row.kit == kit && row.extension == extension)
            .collect();
        let mut tallies = vec![RowTally::default(); rows.len()];
        let suffix = format!(".{extension}");
        // Tags that will not read or decode are counted and named, so a
        // layout change that breaks some of a group shows as lost coverage.
        let mut unread: Vec<String> = Vec::new();
        for entry in walkdir::WalkDir::new(&root)
            .into_iter()
            .filter_map(Result::ok)
        {
            let path = entry.path();
            if !path.to_string_lossy().ends_with(&suffix) {
                continue;
            }
            let Ok(bytes) = std::fs::read(path) else {
                unread.push(path.display().to_string());
                continue;
            };
            // A classic tag's layout follows its header's group, which Halo 2
            // stores reversed; MCC tags carry their own.
            let group = blam_tags::classic::ClassicHeader::parse(&bytes)
                .map_or(0, |(header, _)| u32::from_be_bytes(header.group_tag));
            let Ok(tag) = read_tag_from_bytes(&bytes, Some(game), Some(&definitions), group) else {
                unread.push(path.display().to_string());
                continue;
            };
            let name = path
                .strip_prefix(&root)
                .unwrap_or(path)
                .display()
                .to_string();
            for (row, tally) in rows.iter().zip(&mut tallies) {
                let mut read = Vec::new();
                read_both(tag.root(), row.path, row, &mut read);
                if read.is_empty() {
                    continue;
                }
                tally.tags += 1;
                tally.reads += read.len();
                for (old, named) in &read {
                    match named {
                        Named::Missing => tally.missing.push(name.clone()),
                        Named::Elsewhere(index) if !tally.elsewhere.contains(index) => {
                            tally.elsewhere.push(*index);
                        }
                        Named::Read(named) if named != old => tally.disagree.push(name.clone()),
                        _ => {}
                    }
                }
                tally.disagree.dedup();
                tally.missing.dedup();
            }
        }
        if !unread.is_empty() {
            eprintln!(
                "{game:?} {extension}: {} tags would not read or decode, such as {}",
                unread.len(),
                unread.iter().take(3).cloned().collect::<Vec<_>>().join(", ")
            );
        }
        for (row, tally) in rows.iter().zip(&tallies) {
            let RowTally { tags, reads, disagree, missing, elsewhere } = tally;
            eprintln!(
                "{game:?} {extension} {} {:?} {:?}: {tags} tags, {reads} reads, \
                 {} disagree, {} missing, elsewhere {elsewhere:?}",
                row.path,
                row.old,
                row.name,
                disagree.len(),
                missing.len()
            );
            let first =
                |list: &Vec<String>| list.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
            // The same tests decide a row's failure and a control's, so a
            // control shows the gate's own check can fire.
            let fired = |fails: Fails| match fails {
                Fails::Disagree => !disagree.is_empty(),
                Fails::Missing => !missing.is_empty(),
                Fails::Elsewhere => !elsewhere.is_empty(),
                Fails::NoTags => *tags == 0,
            };
            if let Some(expected) = row.control {
                if !fired(expected) {
                    failures.push(format!(
                        "control {} {} {:?}: never failed as {expected:?}",
                        row.path, row.name, row.old
                    ));
                }
            } else if [Fails::Disagree, Fails::Missing, Fails::Elsewhere, Fails::NoTags]
                .into_iter()
                .any(fired)
            {
                failures.push(format!(
                    "{game:?} {extension} {} {:?} {:?}: {tags} tags; disagree {} ({}); \
                     missing {} ({}); resolves to {elsewhere:?}",
                    row.path,
                    row.old,
                    row.name,
                    disagree.len(),
                    first(disagree),
                    missing.len(),
                    first(missing)
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
