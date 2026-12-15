//! ODST's 15 object types, as its engine numbers them, and what VISR makes
//! of each.
//!
//! ODST inserts `arg_device` at index 4 of `object_type_enum_definition`
//! (1-odst-level.md section 2.2: every type from 4 on is one higher than
//! Halo 3's). The placements themselves come through blam-sim's
//! [`ObjectType`] (its ODST creation order is `0x1419A3D60`, arg device at
//! 4), so the Halo 3 object path draws them; this table is what a renderer
//! needs when it holds an ODST type *index*: the VISR class table
//! (`0x141965398`) and the per-type blocks (`chocolate_mountain_new`'s 15).

#[cfg(test)]
use blam_sim::objects::object_placement::ObjectType;

/// ODST's `object_type_enum_definition`, by index (projectile has no
/// placement block).
#[cfg(test)]
pub const ODST_OBJECT_TYPES: [(&str, Option<ObjectType>); 15] = [
    ("biped", Some(ObjectType::Biped)),
    ("vehicle", Some(ObjectType::Vehicle)),
    ("weapon", Some(ObjectType::Weapon)),
    ("equipment", Some(ObjectType::Equipment)),
    ("arg_device", Some(ObjectType::ArgDevice)),
    ("terminal", Some(ObjectType::Terminal)),
    ("projectile", None),
    ("scenery", Some(ObjectType::Scenery)),
    ("machine", Some(ObjectType::Machine)),
    ("control", Some(ObjectType::Control)),
    ("sound_scenery", Some(ObjectType::SoundScenery)),
    ("crate", Some(ObjectType::Crate)),
    ("creature", Some(ObjectType::Creature)),
    ("giant", Some(ObjectType::Giant)),
    ("effect_scenery", Some(ObjectType::EffectScenery)),
];

/// The ODST index of `kind` (`None` for a type ODST lacks).
#[cfg(test)]
pub fn odst_type_index(kind: ObjectType) -> Option<usize> {
    ODST_OBJECT_TYPES.iter().position(|(_, k)| *k == Some(kind))
}

/// The type ODST's enum names `name`: an ODST type is resolved by its
/// option name, never through Halo 3's numbering.
#[cfg(test)]
pub fn odst_type_named(name: &str) -> Option<ObjectType> {
    ODST_OBJECT_TYPES.iter().find(|(n, _)| *n == name).and_then(|(_, k)| *k)
}

/// `c_hud_camera_view::render`'s class table (`0x141965398`, read as 15
/// dwords): 1 = by team, 0 = class 0, 3 = class 3, `None` = not drawn.
#[cfg(test)]
const VISR_TYPE_CLASS: [Option<u8>; 15] = [
    Some(1), // biped
    Some(1), // vehicle
    Some(1), // weapon
    Some(0), // equipment
    Some(3), // arg device
    Some(3), // terminal
    None,    // projectile
    None,    // scenery
    Some(0), // machine
    Some(0), // control
    None,    // sound scenery
    None,    // crate
    Some(1), // creature
    Some(1), // giant
    None,    // effect scenery
];

/// An object's team as VISR reads it (`object_get_team`, then
/// `game_team_is_friend(1, team)` / `game_team_is_enemy(1, team)`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg(test)]
pub enum VisrTeam {
    /// No team, or one neither friend nor enemy of the player's.
    None,
    Friend,
    Enemy,
}

/// The VISR class of an object of `kind` on `team` (`c_hud_camera_view::render`,
/// `0x14093D7D0`): 0 weapons/equipment/devices and units of no side, 1
/// friends, 2 enemies, 3 terminals and arg devices; `None` is not redrawn
/// and keeps the world's 4. Two cases the decompile does not settle are
/// left as the table says: a weapon is skipped when `0x140B13A70` is false,
/// and scenery or a crate takes a class when `0x140B3E550` is not NONE
/// (the value assigned was lost).
#[cfg(test)]
pub fn visr_class(kind: ObjectType, team: VisrTeam) -> Option<u8> {
    let class = VISR_TYPE_CLASS[odst_type_index(kind)?]?;
    Some(match (class, team) {
        (1, VisrTeam::Friend) => 1,
        (1, VisrTeam::Enemy) => 2,
        (1, VisrTeam::None) => 0,
        (other, _) => other,
    })
}

/// The stencil value an object of class `class` writes in mode 17:
/// `(int)(class × 255 × 0.25)`.
#[cfg(test)]
pub fn visr_stencil(class: u8) -> u8 {
    (f32::from(class) * 255.0 * 0.25) as u8
}

/// The value the VISR view clears stencil to: the world's class.
#[cfg(test)]
pub const VISR_WORLD_STENCIL: u8 = 254;

/// The colour index the composite reads from a stencil value
/// (`hud_camera_nightvision.hlsl`, DX11: `(stencil + 32) >> 6`).
#[cfg(test)]
pub fn visr_index(stencil: u8) -> usize {
    (usize::from(stencil) + 32) >> 6
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ODST's enum has 15 entries with arg device at 4; every type from
    /// there is one past Halo 3's index (the control: Halo 3's terminal is
    /// 4, ODST's is 5).
    #[test]
    fn arg_device_shifts_every_later_type() {
        assert_eq!(odst_type_index(ObjectType::ArgDevice), Some(4));
        assert_eq!(odst_type_index(ObjectType::Terminal), Some(5));
        assert_eq!(odst_type_index(ObjectType::EffectScenery), Some(14));
        let halo3 = ObjectType::creation_order(blam_sim::scenario::scenario_constants::LevelFamily::Reach);
        assert_eq!(halo3.iter().position(|k| *k == ObjectType::Terminal), Some(4), "Halo 3's numbering (Reach's order is the same list), without arg device");
        assert_eq!(odst_type_named("arg_device"), Some(ObjectType::ArgDevice));
        assert_eq!(odst_type_named("projectile"), None);
        assert_eq!(odst_type_index(ObjectType::LightFixture), None);
    }

    /// The class table and the composite's index meet: each class's stencil
    /// reads back as its own colour, and the cleared 254 as the world's 4.
    #[test]
    fn visr_classes_round_trip_through_the_stencil() {
        assert_eq!(visr_class(ObjectType::Biped, VisrTeam::Enemy), Some(2));
        assert_eq!(visr_class(ObjectType::Biped, VisrTeam::Friend), Some(1));
        assert_eq!(visr_class(ObjectType::Vehicle, VisrTeam::None), Some(0));
        assert_eq!(visr_class(ObjectType::ArgDevice, VisrTeam::Enemy), Some(3), "devices ignore teams");
        assert_eq!(visr_class(ObjectType::Scenery, VisrTeam::Friend), None);
        assert_eq!(visr_class(ObjectType::Machine, VisrTeam::None), Some(0));
        for class in 0..4u8 {
            assert_eq!(visr_index(visr_stencil(class)), usize::from(class));
        }
        assert_eq!(visr_stencil(1), 63);
        assert_eq!(visr_index(VISR_WORLD_STENCIL), 4);
        // The control: reading the stencil as `value / 64` would put class
        // 1's 63 at index 0.
        assert_ne!(usize::from(visr_stencil(1)) / 64, 1);
    }
}
