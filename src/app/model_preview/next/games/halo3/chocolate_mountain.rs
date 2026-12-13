//! The scenario's `chocolate_mountain_new` (`chmt`): per object type
//! lighting adjustments the game makes to a placed object's light at draw
//! (todo/scenario-preview/briefs/notes-f15-chmt.md). Objects only: the
//! structure's instances never take it in any of these games.
//!
//! - Halo 3 and ODST (`apply_chocalate_mountain_lighting`, H3 MCC Sapien
//!   `0x1407FFC90`, ODST `0x140889830`; Ares
//!   `render/chocalate_mountain_definitions.cpp`): one `min luminance` per
//!   type; above 0 the light's ravi constants are scaled by
//!   `max(√(min / E) / L, 1)` ([`halo3_lighting_scale`]).
//! - Reach (haloreach.dll `0x1802A2148`, Sapien `0x140B326C0`): five values
//!   per type: a minimum luminance, a contrast clamp, bounce to ambient and
//!   a bounce scale ([`reach_mountain`]).
//!
//! Halo 4 and Halo 2 Anniversary have no chocolate mountain (no `chmt`
//! group, no scenario field, nothing per type in their
//! `setup_object_lighting_for_pass`).

use blam_sim::geometry::geometry_sampling::Sh9Light;
use blam_sim::objects::object_placement::ObjectType;
use blam_sim::scenario::scenario_zone_sets::BspSelection;
use blam_sim::scenario::scenario_zone_state::Level;
use blam_sim::tag_files::TagProvider;
use blam_tags::game::GameId;

/// The `chmt` group by its tags' extension.
pub const CHOCOLATE_MOUNTAIN_GROUP: &str = "chocolate_mountain_new";

/// One `per object type settings` element (`s_per_object_type_mountain_data`,
/// Reach's 20 bytes; Halo 3 and ODST store only `min luminance`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MountainData {
    pub min_luminance: f32,
    pub max_contrast: f32,
    pub max_contrast_distant: f32,
    pub bounce_to_ambient: f32,
    pub bounce_scale: f32,
}

impl MountainData {
    /// Reach's values with no tag or no element for the type
    /// (`0x1802A2148`'s initial values): no minimum, no contrast, bounce
    /// to ambient 2, bounce scale 1.
    pub const REACH_NONE: MountainData = MountainData { min_luminance: -1.0, max_contrast: 0.0, max_contrast_distant: 0.0, bounce_to_ambient: 2.0, bounce_scale: 1.0 };
}

/// A level's chocolate mountain: its elements by the game's object type
/// index ([`object_type_index`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ChocolateMountain {
    pub path: String,
    pub per_type: Vec<MountainData>,
}

impl ChocolateMountain {
    /// The element of `kind` in `game`, if the block holds one.
    pub fn for_type(&self, game: GameId, kind: ObjectType) -> Option<MountainData> {
        object_type_index(game, kind).and_then(|i| self.per_type.get(i).copied())
    }
}

/// `object_type_enum_definition` of Halo 3 and Reach (definitions
/// `halo3_mcc`/`haloreach_mcc` `scenario.json`).
const HALO3_TYPES: [&str; 14] =
    ["biped", "vehicle", "weapon", "equipment", "terminal", "projectile", "scenery", "machine", "control", "sound_scenery", "crate", "creature", "giant", "effect_scenery"];

/// ODST's (`arg_device` at 4).
const ODST_TYPES: [&str; 15] = [
    "biped",
    "vehicle",
    "weapon",
    "equipment",
    "arg_device",
    "terminal",
    "projectile",
    "scenery",
    "machine",
    "control",
    "sound_scenery",
    "crate",
    "creature",
    "giant",
    "effect_scenery",
];

fn type_name(kind: ObjectType) -> &'static str {
    match kind {
        ObjectType::Biped => "biped",
        ObjectType::Vehicle => "vehicle",
        ObjectType::Weapon => "weapon",
        ObjectType::Equipment => "equipment",
        ObjectType::Scenery => "scenery",
        ObjectType::Machine => "machine",
        ObjectType::Control => "control",
        ObjectType::Terminal => "terminal",
        ObjectType::SoundScenery => "sound_scenery",
        ObjectType::Crate => "crate",
        ObjectType::Creature => "creature",
        ObjectType::Giant => "giant",
        ObjectType::EffectScenery => "effect_scenery",
        ObjectType::LightFixture => "light_fixture",
        ObjectType::ArgDevice => "arg_device",
        ObjectType::Dispenser => "dispenser",
        ObjectType::Spawner => "spawner",
    }
}

/// `kind`'s index in `game`'s object type enum, by option name (the index
/// the game reads the block at: the object header's type byte).
pub fn object_type_index(game: GameId, kind: ObjectType) -> Option<usize> {
    let names: &[&str] = match game {
        GameId::Halo3 | GameId::HaloReach => &HALO3_TYPES,
        GameId::Halo3Odst => &ODST_TYPES,
        _ => return None,
    };
    let name = type_name(kind);
    names.iter().position(|n| *n == name)
}

fn mountain_data(e: &blam_tags::TagStruct<'_>) -> MountainData {
    MountainData {
        min_luminance: e.read_real("min luminance").unwrap_or(0.0),
        max_contrast: e.read_real("max contrast").unwrap_or(0.0),
        max_contrast_distant: e.read_real("max contrast distant").unwrap_or(0.0),
        bounce_to_ambient: e.read_real("bounce to ambient").unwrap_or(0.0),
        bounce_scale: e.read_real("bounce scale").unwrap_or(0.0),
    }
}

/// The level's chocolate mountain: Halo 3 and ODST take the current zone
/// set's `chocalate mountain override` (a `chocalate mountains` element
/// naming a tag) over the scenario's `chocalate mountain` (H3 Sapien
/// `0x1407FFC90`: the zone set's +36, the element's reference); Reach reads
/// the scenario's (`scenario+1796`). `None` without one (Reach then takes
/// [`MountainData::REACH_NONE`] for every type).
pub fn chocolate_mountain_load(p: &mut dyn TagProvider, level: &Level, warnings: &mut Vec<String>) -> Option<ChocolateMountain> {
    let scenario = match p.read_tag_shared("scenario", &level.scenario.path) {
        Ok(t) => t,
        Err(e) => {
            warnings.push(format!("chocolate mountain: scenario: {e}"));
            return None;
        }
    };
    let root = scenario.root();
    let path_of = |s: &blam_tags::TagStruct<'_>| s.read_tag_ref_with_group("chocalate mountain").map(|(_, path)| path).filter(|path| !path.is_empty());
    let override_path = match level.selection {
        BspSelection::ZoneSet(z) => root
            .field("zone sets")
            .and_then(|f| f.as_block())
            .and_then(|b| b.iter().nth(usize::from(z)))
            .and_then(|set| set.read_int_any("chocalate mountain override"))
            .and_then(|i| usize::try_from(i).ok())
            .and_then(|i| root.field("chocalate mountains").and_then(|f| f.as_block()).and_then(|b| b.iter().nth(i)))
            .and_then(|element| path_of(&element)),
        BspSelection::SingleBsp(_) => None,
    };
    let path = override_path.or_else(|| path_of(&root))?;
    let path = path.strip_suffix(".chocolate_mountain_new").unwrap_or(&path).to_owned();
    drop(scenario);
    match p.read_tag_shared(CHOCOLATE_MOUNTAIN_GROUP, &path) {
        Ok(t) => {
            let per_type = t.root().field("per object type settings").and_then(|f| f.as_block()).map(|b| b.iter().map(|e| mountain_data(&e)).collect()).unwrap_or_default();
            Some(ChocolateMountain { path, per_type })
        }
        Err(e) => {
            warnings.push(format!("chocolate mountain {path}: {e}"));
            None
        }
    }
}

// ---------------------------------------------------------------------------
// Halo 3 and ODST

/// `m_chocalate_mountain_scale` (H3 Sapien `0x1407FFC90`): `√(min / E)` for
/// `min > 0`, E the view's render exposure (`m_render_exposure`); −1 (off)
/// otherwise.
pub fn halo3_mountain_scale(min_luminance: f32, render_exposure: f32) -> f32 {
    if min_luminance > 0.0 && render_exposure > 0.0 { (min_luminance / render_exposure).sqrt() } else { -1.0 }
}

/// The scale `setup_object_lighting_for_entry_point` hands
/// `calculate_and_set_ravi_constants` (H3 Sapien `0x14082C940`, Ares
/// `render/lighting_interface.cpp:261`): with `mountain > 0`, `max(mountain
/// / max(L, 0.001), 1)`, `L` the first four SH terms' absolute values
/// weighted (0.212656, 0.715158, 0.0721856); else 1.
pub fn halo3_lighting_scale(mountain: f32, light: &Sh9Light) -> f32 {
    if mountain <= 0.0 {
        return 1.0;
    }
    let [r, g, b] = &light.sh.0;
    let l: f32 = (0..4).map(|i| r[i].abs() * 0.212_656 + g[i].abs() * 0.715_158 + b[i].abs() * 0.072_185_6).sum();
    (mountain / l.max(0.001)).max(1.0)
}

// ---------------------------------------------------------------------------
// Reach

/// What Reach's object draw makes of its record under the chocolate
/// mountain: the dual vMF (fill moved), the bounce colour, and the scale
/// the vMF colours and bounce take.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReachMountainLight {
    pub dual_vmf: [[f32; 4]; 4],
    pub bounce: [f32; 3],
    pub scale: f32,
}

fn lum601(c: [f32; 3]) -> f32 {
    c[0] * 0.299 + c[1] * 0.587 + c[2] * 0.114
}

/// Reach's per-type adjustment (haloreach.dll `0x1802A2148`), on the
/// object draw's copy of its record (`dual_vmf` with `[0].w = 1` and
/// `[2].w` the analytical light's share, as the pass reads it), `analytical`
/// the record's analytical light colour, `bounce` its bounce colour,
/// `distance` the object's LOD distance and `render_exposure` the view's:
///
/// 1. `t = clamp(d/22 − 3/22, 0, 1)`, contrast `c = max contrast + t · max
///    contrast distant`; `min /= E` when above 0.
/// 2. bounce to ambient above 1e-4: fill (`[3].rgb`) += it × bounce; then
///    bounce ×= bounce scale.
/// 3. `c` above 1e-4 (`0x18027F58C`): `v = (lum(A)·[2].w + [1].w·D) /
///    max(1e-4, lum([3]) + (1 − [1].w)·D)`, `D = lum([1])` (Rec. 601);
///    above `c`, `k = (1 − c/v)/c` and fill += `k·[1].rgb + k·[2].w·A`.
/// 4. min above 1e-4 (`0x18027F4D0`): `L = ((fill + [1].rgb + [2].w·A) /
///    2π)·(0.3, 0.59, 0.11)`, scale `max(min / max(L, 1e-4), 1)`; else 1.
pub fn reach_mountain(data: MountainData, distance: f32, render_exposure: f32, dual_vmf: [[f32; 4]; 4], analytical: [f32; 3], bounce: [f32; 3]) -> ReachMountainLight {
    let mut v = dual_vmf;
    let t = (distance * 0.045_454_547 - 0.136_363_64).clamp(0.0, 1.0);
    let contrast = t * data.max_contrast_distant + data.max_contrast;
    let mut min = data.min_luminance;
    if min > 0.0 && render_exposure > 0.0 {
        min /= render_exposure;
    }
    if data.bounce_to_ambient > 0.000_1 {
        for c in 0..3 {
            v[3][c] += data.bounce_to_ambient * bounce[c];
        }
    }
    let bounce = bounce.map(|b| b * data.bounce_scale);
    let vis = v[2][3];
    if contrast > 0.000_1 {
        let dominant = [v[1][0], v[1][1], v[1][2]];
        let d = lum601(dominant);
        let ratio = (lum601(analytical) * vis + v[1][3] * d) / (lum601([v[3][0], v[3][1], v[3][2]]) + (1.0 - v[1][3]) * d).max(0.000_1);
        if ratio > contrast {
            let k = (1.0 - contrast / ratio) / contrast;
            for c in 0..3 {
                v[3][c] += k * dominant[c] + k * vis * analytical[c];
            }
        }
    }
    let mut scale = 1.0;
    if min > 0.000_1 {
        let sum: [f32; 3] = std::array::from_fn(|c| (v[3][c] + v[1][c] + vis * analytical[c]) * 0.159_154_94);
        let l = sum[0] * 0.3 + sum[1] * 0.59 + sum[2] * 0.11;
        scale = (min / l.max(0.000_1)).max(1.0);
    }
    ReachMountainLight { dual_vmf: v, bounce, scale }
}

/// The dual vMF a Reach pass reads after the scale (`0x180292274`): the two
/// lobes' colours (`[1].rgb`, `[3].rgb`) × `scale`, directions and w kept.
#[allow(clippy::needless_range_loop, reason = "the index reads parallel arrays")]
pub fn reach_scaled_vmf(v: [[f32; 4]; 4], scale: f32) -> [[f32; 4]; 4] {
    let mut out = v;
    for lobe in [1, 3] {
        for c in 0..3 {
            out[lobe][c] *= scale;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn object_types_resolve_by_each_games_enum() {
        assert_eq!(object_type_index(GameId::Halo3, ObjectType::Scenery), Some(6));
        assert_eq!(object_type_index(GameId::Halo3Odst, ObjectType::Scenery), Some(7), "ODST's arg_device moves it");
        assert_eq!(object_type_index(GameId::HaloReach, ObjectType::Crate), Some(10));
        assert_eq!(object_type_index(GameId::Halo4, ObjectType::Scenery), None, "control: Halo 4 has none");
    }

    /// Halo 3: a dim object under a positive minimum is raised to √(min/E)
    /// over its luminance; a bright one, or a type at 0, is left alone.
    #[test]
    #[allow(clippy::needless_range_loop, reason = "the index reads parallel arrays")]
    fn halo3_raises_a_dim_object_to_the_minimum() {
        let mut dim = Sh9Light::default_sample();
        dim.sh.0 = [[0.0; 9]; 3];
        for c in 0..3 {
            dim.sh.0[c][0] = 0.01;
        }
        let m = halo3_mountain_scale(0.25, 1.0);
        assert_eq!(m, 0.5);
        let l = 0.01 * (0.212_656 + 0.715_158 + 0.072_185_6);
        assert!((halo3_lighting_scale(m, &dim) - 0.5 / l).abs() < 1e-3);
        let mut bright = dim;
        for c in 0..3 {
            bright.sh.0[c][0] = 10.0;
        }
        assert_eq!(halo3_lighting_scale(m, &bright), 1.0, "already above the minimum");
        assert_eq!(halo3_mountain_scale(0.0, 1.0), -1.0, "control: a zero minimum is off");
        assert_eq!(halo3_lighting_scale(-1.0, &dim), 1.0);
    }

    /// Reach: forge_halo's scenery entry (−1, 0, 0, 0.5, 0.1) moves half the
    /// bounce into the fill and keeps a tenth of it, with no scale; the
    /// defaults with no tag (bounce to ambient 2) move twice the bounce.
    #[test]
    fn reach_moves_the_bounce_into_the_fill() {
        let mut v = [[0.0; 4]; 4];
        v[1] = [1.0, 1.0, 1.0, 0.5];
        v[3] = [0.1, 0.1, 0.1, 0.0];
        let scenery = MountainData { min_luminance: -1.0, max_contrast: 0.0, max_contrast_distant: 0.0, bounce_to_ambient: 0.5, bounce_scale: 0.1 };
        let out = reach_mountain(scenery, 10.0, 1.0, v, [0.0; 3], [2.0, 2.0, 2.0]);
        assert_eq!(out.scale, 1.0);
        assert!((out.dual_vmf[3][0] - 1.1).abs() < 1e-6 && (out.bounce[0] - 0.2).abs() < 1e-6, "{out:?}");
        let none = reach_mountain(MountainData::REACH_NONE, 10.0, 1.0, v, [0.0; 3], [2.0, 2.0, 2.0]);
        assert!((none.dual_vmf[3][0] - 4.1).abs() < 1e-6 && none.bounce[0] == 2.0, "{none:?}");
        // The minimum: a dark record raised to min / E over its luminance.
        let dark = [[0.0, 0.0, 1.0, 1.0], [0.01, 0.01, 0.01, 0.5], [0.0, 0.0, 1.0, 0.0], [0.01, 0.01, 0.01, 0.0]];
        let biped = MountainData { min_luminance: 0.4, max_contrast: 0.0, max_contrast_distant: 0.0, bounce_to_ambient: 0.0, bounce_scale: 1.0 };
        let raised = reach_mountain(biped, 0.0, 2.0, dark, [0.0; 3], [0.0; 3]);
        let l = 0.02 / (2.0 * std::f32::consts::PI);
        assert!((raised.scale - 0.2 / l).abs() / raised.scale < 1e-4, "{raised:?}");
        // The contrast clamp: a strong dominant lobe over a weak fill moves
        // light into the fill until the ratio is the contrast.
        let contrasty = [[0.0, 0.0, 1.0, 1.0], [1.0, 1.0, 1.0, 1.0], [0.0, 0.0, 1.0, 0.0], [0.1, 0.1, 0.1, 0.0]];
        let clamp = MountainData { min_luminance: -1.0, max_contrast: 2.0, max_contrast_distant: 1.0, bounce_to_ambient: 0.0, bounce_scale: 1.0 };
        let near = reach_mountain(clamp, 0.0, 1.0, contrasty, [0.0; 3], [0.0; 3]);
        // v = 1 / 0.1 = 10 > 2: k = (1 − 0.2)/2 = 0.4; fill 0.1 + 0.4.
        assert!((near.dual_vmf[3][0] - 0.5).abs() < 1e-5, "{near:?}");
        let far = reach_mountain(clamp, 25.0, 1.0, contrasty, [0.0; 3], [0.0; 3]);
        // At 25 the distant term is whole: c = 3, k = (1 − 0.3)/3.
        assert!((far.dual_vmf[3][0] - (0.1 + 0.7 / 3.0)).abs() < 1e-5, "{far:?}");
        assert_eq!(reach_scaled_vmf(contrasty, 2.0)[1], [2.0, 2.0, 2.0, 1.0]);
        assert_eq!(reach_scaled_vmf(contrasty, 2.0)[0], contrasty[0], "directions are not scaled");
    }
}

/// With the kits: each game's levels read their tag and their objects take
/// their own type's element; a level with none is the control.
#[cfg(test)]
mod level_tests {
    use super::*;
    use crate::app::model_preview::next::games::halo3::objects::{Halo3ObjectInputs, halo3_level_objects};
    use crate::app::model_preview::next::level::provider::SourceProvider;

    fn kit_level(game: GameId, scenario: &str) -> Option<(Level, SourceProvider)> {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_state::level_load;
        let tags = crate::core::test_kits::kit_tags(game);
        let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing(crate::core::test_kits::kit_var(game).unwrap_or("a kit"), &file);
            return None;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut provider = SourceProvider::loose(&tags, game, &definitions);
        let level = level_load(&mut provider, scenario, None, &CreationOptions::default()).unwrap_or_else(|e| panic!("{scenario}: {e:?}"));
        Some((level, provider))
    }

    /// Halo 3 (guardian) and ODST (riverworld): the tag is read and every
    /// object's light carries its own type's minimum (ODST by its own
    /// enum); a light under a positive minimum and a dim sample is scaled
    /// up at draw. Control: bunkerworld names no tag, so no object is.
    #[test]
    #[allow(clippy::needless_range_loop, reason = "the index reads parallel arrays")]
    fn halo3_and_odst_objects_take_their_types_minimum() {
        for (game, scenario) in [(GameId::Halo3, "levels\\multi\\guardian\\guardian"), (GameId::Halo3Odst, "levels\\multi\\riverworld\\riverworld")] {
            let Some((level, mut provider)) = kit_level(game, scenario) else { return };
            let mut warnings = Vec::new();
            let mountain = chocolate_mountain_load(&mut provider, &level, &mut warnings).unwrap_or_else(|| panic!("{scenario}: no chocolate mountain ({warnings:?})"));
            let mins: Vec<f32> = mountain.per_type.iter().map(|d| d.min_luminance).collect();
            println!("{scenario}: {} {mins:?}", mountain.path);
            assert!(!mountain.per_type.is_empty(), "{scenario}");
            let objects = halo3_level_objects(&level, &Halo3ObjectInputs { lighting: &[], cubemaps: &[] }, &mut provider);
            let mut positive = 0;
            for o in &objects.objects {
                let light = &objects.lights[o.light as usize];
                let want = mountain.for_type(game, o.kind).map_or(0.0, |d| d.min_luminance);
                assert_eq!(light.mountain_min_luminance, want, "{scenario}: {:?}", o.kind);
                if want > 0.0 {
                    positive += 1;
                    let mut dim = *light;
                    dim.sample.sh.0 = [[0.0; 9]; 3];
                    for c in 0..3 {
                        dim.sample.sh.0[c][0] = 0.001;
                    }
                    dim.constants = blam_sim::render::render_objects_static_lighting::ravi_constants(&dim.sample, 1.0);
                    assert!(dim.constants_at(1.0)[0][0] > dim.constants[0][0], "{scenario}: a dim {:?} is raised", o.kind);
                } else {
                    assert_eq!(light.constants_at(1.0), light.constants, "{scenario}: {:?} with no minimum is unchanged", o.kind);
                }
            }
            println!("{scenario}: {positive} of {} objects under a positive minimum", objects.objects.len());
        }
        let Some((level, mut provider)) = kit_level(GameId::Halo3, "levels\\dlc\\bunkerworld\\bunkerworld") else { return };
        assert_eq!(chocolate_mountain_load(&mut provider, &level, &mut Vec::new()), None, "control: bunkerworld names none");
        let objects = halo3_level_objects(&level, &Halo3ObjectInputs { lighting: &[], cubemaps: &[] }, &mut provider);
        assert!(objects.lights.iter().all(|l| l.mountain_min_luminance == 0.0 && l.constants_at(1.0) == l.constants));
    }

    /// Reach forge_halo's `levels\shared\post_fx\forge_halo`: types 0–3
    /// (0.4, 1.7, 1, 2, 1), 4–13 (−1, 0, 0, 0.5, 0.1), except 6 (scenery) with min 0, as the tag stores them
    /// (the game tests `min > 0`, so 0 and the no-tag −1 both mean off).
    /// Control: condemned names none.
    #[test]
    fn reach_forge_halo_reads_its_per_type_mountain() {
        let Some((level, mut provider)) = kit_level(GameId::HaloReach, "levels\\multi\\forge_halo\\forge_halo") else { return };
        let mountain = chocolate_mountain_load(&mut provider, &level, &mut Vec::new()).expect("forge_halo's chocolate mountain");
        assert_eq!(mountain.path.to_ascii_lowercase(), "levels\\shared\\post_fx\\forge_halo");
        let near = MountainData { min_luminance: 0.4, max_contrast: 1.7, max_contrast_distant: 1.0, bounce_to_ambient: 2.0, bounce_scale: 1.0 };
        // The tag stores 0 for entry 6 (scenery) and −1 for the other far
        // entries (4, 5, 7–13); the game acts only on `min > 0`, so both are off.
        let scenery = MountainData { min_luminance: 0.0, max_contrast: 0.0, max_contrast_distant: 0.0, bounce_to_ambient: 0.5, bounce_scale: 0.1 };
        let far = MountainData { min_luminance: -1.0, ..scenery };
        assert_eq!(mountain.for_type(GameId::HaloReach, ObjectType::Biped), Some(near));
        assert_eq!(mountain.for_type(GameId::HaloReach, ObjectType::Equipment), Some(near));
        assert_eq!(mountain.for_type(GameId::HaloReach, ObjectType::Scenery), Some(scenery));
        assert_eq!(mountain.for_type(GameId::HaloReach, ObjectType::EffectScenery), Some(far));
        let Some((level, mut provider)) = kit_level(GameId::HaloReach, "levels\\dlc\\condemned\\condemned") else { return };
        assert_eq!(chocolate_mountain_load(&mut provider, &level, &mut Vec::new()), None, "control: condemned names none");
    }

    /// Reach forge_halo: objects lit by a ray onto the lightmapped ground
    /// carry a bounce from below (its direction the ground's −normal, its
    /// colour the hit's albedo under the dominant lobe); objects lit by
    /// anything else carry none (the control).
    #[test]
    fn reach_ray_lit_objects_carry_a_bounce() {
        use blam_sim::render::render_objects_static_lighting_reach::ReachLightingSource;
        let Some((level, mut provider)) = kit_level(GameId::HaloReach, "levels\\multi\\forge_halo\\forge_halo") else { return };
        let assembly = blam_sim::scenario::scenario_level_assembly_reach::reach_level_assembly(&level, &mut provider);
        let (mut rays, mut lit, mut other) = (0, 0, 0);
        for light in &assembly.object_lights {
            match (light.source, light.bounce) {
                (ReachLightingSource::Ray, Some((dir, colour))) => {
                    rays += 1;
                    if colour.iter().any(|&c| c > 0.0) {
                        lit += 1;
                        assert!(dir[2] < 0.0, "a bounce off the ground points down: {dir:?}");
                    }
                }
                (ReachLightingSource::Ray, None) => rays += 1,
                (_, bounce) => {
                    other += 1;
                    assert_eq!(bounce, None, "control: {:?} carries no bounce", light.source);
                }
            }
        }
        println!("forge_halo: {rays} ray-lit objects, {lit} with a lit bounce; {other} others");
        assert!(lit > 0, "some ray-lit object bounces");
    }
}
