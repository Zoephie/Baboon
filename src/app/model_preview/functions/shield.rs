//! An object's shield through a play of its shield effects (OBJ-FX): the
//! Effects card's collapse and recharge effects run the shield the way the
//! game's damage does, so what reads the shield's state (`shield_vitality`,
//! `shield_depleted`, `current_shield_damage`: the shield shell, its sounds
//! and effects) sees the collapse and the recharge, and the recharge (and
//! Reach's pre-recharge) plays its own effect when the game would.
//!
//! **Halo 3 and ODST** (MCC `halo3_dllcache_play.dll`, PDB-named, Ares'
//! source), the model's `new damage info[0]/shield`:
//! - **The collapse** (`object_damage_shield`, `object_compute_damage_aftermath`):
//!   the shield at 0, `current_shield_damage` at least 1 (`applied_shield_damage
//!   = MAX(.., 1)` on a depletion), the stun at the model's `stun time` in
//!   ticks (`game_seconds_to_ticks_round`), the shield marked depleted.
//! - **Each tick** (`object_damage_update` 0x18080AD10, 30 a second): below
//!   the most (1 outside multiplayer, `k_default_maximum_shield_vitality`)
//!   the stun counts down; at 0 the shield gains `runtime shield recharge
//!   velocity / 30`, its first gain undepleting it and making the `shield
//!   recharging effect` when it is empty or the model does not say `shield
//!   recharge plays only when empty`. Then `object_damage_update_decay`
//!   (0x180814950): the shield damage loses `1 / (30 · 2)` a tick (the
//!   default decay time 2 s, delay 0), and is 0 while the shield is depleted.
//! - **`shield_depleted`** (`object_compute_function_value` 0x1807DB310): 1
//!   while the shield is at 0.
//! - **The recharge speed** is baked by the tool: `1 / recharge time`, the
//!   MCC H3 tool's own description of `recharge time` being "the length of
//!   time it would take for the shields to fully recharge after being
//!   completely depleted" over a shield whose most is 1.
//!
//! **Reach** (MCC `tool.exe`, PDB-named, the engine's damage code; the same
//! functions as `reach_tag_test.exe`), the model's live `damage info` (its
//! `new damage info` is an orphaned autogen the game does not run): the
//! shield is a damage section, the first with a `shield material name`
//! (`object_get_primary_shield_damage_section_index`).
//! - **The collapse**: the section at 0 and marked depleted, `current shield
//!   damage` `min(1, current + damage)` (`object_apply_damage_aftermath`: 1
//!   from a whole shield), the section's stun its `stun time` in ticks
//!   (`stun_damage_section` → `sub_1416E2580`). The collapse's effect is the
//!   section's instant response's `transition effect (generic)`.
//! - **Each tick** (`object_damage_update_recharging`): the decay first
//!   (`sub_1417AC1C0`: the depleted shield's damage held at 0), then the
//!   section (`sub_1417ADB00`, in assembly): it recharges only toward the
//!   highest of its `recharge fractions` at or above where it is, or while it
//!   is charging. While stunned the stun counts down, and on the tick it
//!   reaches the `pre recharge effect warn time` in ticks with the section
//!   empty the `pre recharge effect` is made. Unstunned, it gains `game_tick_length
//!   · runtime recharge velocity · recharge speed curve(vitality)`; the first
//!   gain undepletes it (`sub_1417AFF70`) and makes the `recharging effect`
//!   when it is empty or the section does not `play recharge effect only when
//!   empty`; full, it stops charging.
//! - **The recharge speed** (`sub_1417A1B10`, the postprocess): `1 / recharge
//!   time` where `recharge time` is over 0.0001, else 0.
//! - **The functions** (the object part's compute, `sub_1416BBC90`):
//!   `shield_vitality` the section's vitality (`sub_1416E2770`), clamped to 0..1;
//!   `active_shield_vitality` the last shielded section above 0 (here the
//!   same); `shield_depleted` 1 at 0; `current_shield_damage` the object's.
//!
//! **Halo 4** (MCC `sapien.exe`, unnamed: read by structure against Reach's)
//! runs the same damage section: its postprocess (0x141307CB0) sets the
//! section's `runtime recharge velocity` (+0xA8) to `1 / recharge time` over
//! 0.0001; its section update (0x1413148A0) has Reach's fractions, stun
//! countdown, pre-recharge on the warn tick with the section empty, curve,
//! recharging effect only from empty and charging flag; its function switch
//! (0x141208C40) reads `shield_vitality` from the primary shield section
//! (0x141280280) and `shield_depleted` as that section at 0, and
//! `current_shield_damage` from the object (+0x150), which the aftermath
//! (0x14130E270) sets to `min(1, current + damage)` and the decay
//! (0x141313880, from 0x141313530 with the depleted flag) holds at 0 while
//! the shield is depleted.
//!
//! **Halo 2** (MCC `halo2_tag_test.exe`, unnamed): Halo 3's run, from the
//! same fields of `new damage info[0]` (beside the body's): the shield
//! update (0x898AB0) counts the stun (set from `stun time` in ticks,
//! 0x898670) down, then gains `velocity · tick length` to 1, the first gain
//! clearing the depleted flag and making the `shield recharging effect`
//! whenever charging starts; the decay (0x899370, default 2 s, no delay)
//! holds the depleted shield's damage at 0; the aftermath sets it to
//! `min(1, current + damage)`. `recharge time` is "the length of time it
//! would take for the shields to fully recharge" (its field's own words).
//!
//! A play of the recharge effect starts the shield empty with its stun run
//! out: the recharge begins at once (the effect is the press's).
//!
//! Not modelled: difficulty's enemy recharge scale and multiplayer traits (a
//! preview has neither: 1), the overcharge. Reach recharges a unit's sections
//! only with a player or an actor (or the model's flag 0x8000): the preview's
//! object is taken as the player's.

use std::sync::Arc;

use super::FunctionInputs;
use blam_tags::TagFunction;

/// The game's ticks a second (Halo 3, ODST and Reach).
const TICK_RATE: f32 = 30.0;
/// `k_current_damage_decay_time_default` (MCC H3 0x180F0E784).
const CURRENT_DAMAGE_DECAY_TIME: f32 = 2.0;
/// The most a play is run for, in ticks: past it the shield is long whole.
const MOST_TICKS: u32 = 30 * 600;

/// The function names the game's shield state goes by.
pub(in crate::app::model_preview) const SHIELD_VITALITY: &str = "shield_vitality";
pub(in crate::app::model_preview) const ACTIVE_SHIELD_VITALITY: &str = "active_shield_vitality";
pub(in crate::app::model_preview) const SHIELD_DEPLETED: &str = "shield_depleted";
pub(in crate::app::model_preview) const CURRENT_SHIELD_DAMAGE: &str = "current_shield_damage";

/// Halo 3's event fields whose plays run the shield.
const H3_DEPLETED_FIELD: &str = "shield depleted effect";
const H3_RECHARGING_FIELD: &str = "shield recharging effect";

/// How a game runs its shield.
#[derive(Debug, Clone)]
pub(in crate::app) enum ShieldModel {
    /// Halo 3's and ODST's.
    Halo3,
    /// Reach's damage section.
    Reach {
        /// `pre recharge effect warn time`, seconds.
        warn: f32,
        /// `recharge speed curve`, over the section's vitality.
        curve: Option<Arc<TagFunction>>,
        /// `recharge fractions`.
        fractions: Vec<f32>,
    },
}

/// What an object's model says of its shield.
#[derive(Debug, Clone)]
pub(in crate::app) struct ShieldRules {
    pub(in crate::app) model: ShieldModel,
    /// The stun, seconds.
    pub(in crate::app) stun: f32,
    /// Seconds to recharge from empty.
    pub(in crate::app) recharge: f32,
    /// The recharge effect plays only from empty.
    pub(in crate::app) only_when_empty: bool,
    /// The name the collapse's effect plays under (`event_function_name`).
    pub(in crate::app) depleted_effect: Option<String>,
    /// The name the recharge's effect plays under, which a collapse starts
    /// when the shield begins to recharge.
    pub(in crate::app) recharging_effect: Option<String>,
    /// Reach: the name the pre-recharge effect plays under.
    pub(in crate::app) precharge_effect: Option<String>,
    /// The tag paths of the collapse's, the recharge's and the
    /// pre-recharge's effects, by which [`Self::adopt_names`] finds the
    /// names the object's effects list them under.
    pub(in crate::app) paths: [Option<String>; 3],
}

impl ShieldRules {
    /// The play an event function `name` makes at `at`, if it is one of
    /// the shield's effects.
    pub(in crate::app::model_preview) fn play_of(&self, name: &str, at: f32) -> Option<ShieldPlay> {
        let kind = if self.depleted_effect.as_deref() == Some(name) {
            ShieldPlayKind::Depleted
        } else if self.recharging_effect.as_deref() == Some(name) {
            ShieldPlayKind::Recharging
        } else {
            return None;
        };
        Some(ShieldPlay { kind, at })
    }

    /// Each effect's name as the object's effects list it (`object_effects`:
    /// `name_of(path)`), where one is listed: an effect two fields name at
    /// one marker is listed once, under the first field's name (Reach's
    /// orphaned `new damage info` comes before its live `damage info`, so
    /// the section's `recharging effect` plays as `shield recharging
    /// effect: ..`).
    /// A name the list already holds (`listed`) is kept: Reach's collapse
    /// is listed under its own section's field, at its own marker, beside
    /// the orphan's.
    pub(in crate::app::model_preview) fn adopt_names(&mut self, listed: &[String], name_of: impl Fn(&str) -> Option<String>) {
        let [depleted, recharging, precharge] = self.paths.clone();
        for (name, path) in [(&mut self.depleted_effect, depleted), (&mut self.recharging_effect, recharging), (&mut self.precharge_effect, precharge)] {
            if name.as_ref().is_some_and(|name| listed.contains(name)) {
                continue;
            }
            if let Some(found) = path.as_deref().and_then(&name_of) {
                *name = Some(found);
            }
        }
    }

    /// How long a play runs before the shield is whole again, seconds.
    pub(in crate::app::model_preview) fn settles_after(&self) -> f32 {
        self.stun + self.recharge + 1.0
    }
}

/// Which of the shield's effects was played.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::app) enum ShieldPlayKind {
    Depleted,
    Recharging,
}

/// A play of a shield effect: which, and at what time of the preview's clock.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::app) struct ShieldPlay {
    pub(in crate::app) kind: ShieldPlayKind,
    pub(in crate::app) at: f32,
}

/// The shield `time` into a play.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::app::model_preview) struct ShieldState {
    pub(in crate::app::model_preview) vitality: f32,
    pub(in crate::app::model_preview) damage: f32,
    /// The time the recharge made its effect, once it has.
    pub(in crate::app::model_preview) recharge_began: Option<f32>,
    /// Reach: the time the pre-recharge effect was made, once it has.
    pub(in crate::app::model_preview) precharge_began: Option<f32>,
}

impl ShieldState {
    /// `shield_depleted`: the shield at 0.
    pub(in crate::app::model_preview) fn depleted(&self) -> f32 {
        if self.vitality == 0.0 { 1.0 } else { 0.0 }
    }
}

fn ticks_of(seconds: f32) -> u32 {
    (seconds * TICK_RATE).round().max(0.0) as u32
}

/// The shield `time` into `play` under `rules`, ticked as the game ticks it
/// (module doc).
pub(in crate::app::model_preview) fn shield_state(rules: &ShieldRules, play: &ShieldPlay, time: f32) -> ShieldState {
    let velocity = if rules.recharge > 0.0001 { 1.0 / rules.recharge } else { 0.0 };
    let (mut vitality, mut damage, mut stun, mut depleted) = match play.kind {
        ShieldPlayKind::Depleted => (0.0f32, 1.0f32, ticks_of(rules.stun), true),
        ShieldPlayKind::Recharging => (0.0, 0.0, 0, true),
    };
    let mut charging = false;
    let (mut recharge_began, mut precharge_began) = (None, None);
    let ticks = (((time - play.at) * TICK_RATE).floor().max(0.0) as u32).min(MOST_TICKS);
    for tick in 1..=ticks {
        let now = play.at + tick as f32 / TICK_RATE;
        match &rules.model {
            ShieldModel::Halo3 => {
                if charging || vitality < 1.0 {
                    if stun == 0 {
                        let amount = velocity / TICK_RATE;
                        if amount > 0.0 {
                            depleted = false;
                            if !charging && (vitality == 0.0 || !rules.only_when_empty) && recharge_began.is_none() {
                                recharge_began = Some(now);
                            }
                        }
                        (vitality, charging) = gain(vitality, amount);
                    } else {
                        stun -= 1;
                        charging = false;
                    }
                }
                if damage > 0.0 {
                    damage = (damage - 1.0 / (TICK_RATE * CURRENT_DAMAGE_DECAY_TIME)).max(0.0);
                }
                if depleted {
                    damage = 0.0;
                }
            }
            ShieldModel::Reach { warn, curve, fractions } => {
                if depleted {
                    damage = 0.0;
                }
                let target = fractions.iter().copied().filter(|fraction| *fraction >= vitality).last().unwrap_or(0.0);
                if !charging && target <= vitality {
                    continue;
                }
                if stun != 0 {
                    stun -= 1;
                    if vitality == 0.0 && stun == ticks_of(*warn) && precharge_began.is_none() {
                        precharge_began = Some(now);
                    }
                    charging = false;
                    continue;
                }
                let scale = curve.as_ref().map_or(1.0, |curve| curve.evaluate(vitality, 0.0));
                let amount = velocity * scale / TICK_RATE;
                if amount > 0.0 {
                    depleted = false;
                    if !charging && (vitality == 0.0 || !rules.only_when_empty) && recharge_began.is_none() {
                        recharge_began = Some(now);
                    }
                }
                (vitality, charging) = gain(vitality, amount);
            }
        }
    }
    ShieldState { vitality, damage, recharge_began, precharge_began }
}

/// `vitality` after a gain of `amount` toward 1: where it is and whether it
/// is still charging.
fn gain(vitality: f32, amount: f32) -> (f32, bool) {
    let next = vitality + amount;
    if next >= 1.0 {
        (1.0, false)
    } else if amount <= 0.0 {
        (next.max(0.0), false)
    } else {
        (next, true)
    }
}

/// `set` with the shield's state `time` into `play` (on the object of
/// `geometry_id`) written over it: what the frame's functions read. A
/// collapse's recharge starts the recharge's effect (off until it begins,
/// then on), and Reach's stun its pre-recharge effect, as the game makes
/// them.
pub(in crate::app::model_preview) fn with_shield(set: &FunctionInputs, geometry_id: u64, rules: &ShieldRules, play: &ShieldPlay, time: f32) -> FunctionInputs {
    let state = shield_state(rules, play, time);
    let mut set = set.clone();
    set.insert(geometry_id, SHIELD_VITALITY, state.vitality);
    set.insert(geometry_id, SHIELD_DEPLETED, state.depleted());
    set.insert(geometry_id, CURRENT_SHIELD_DAMAGE, state.damage);
    if matches!(rules.model, ShieldModel::Reach { .. }) {
        set.insert(geometry_id, ACTIVE_SHIELD_VITALITY, state.vitality);
        if let Some(name) = &rules.precharge_effect {
            set.insert(geometry_id, name.as_str(), if state.precharge_began.is_some() { 1.0 } else { 0.0 });
        }
    }
    if play.kind == ShieldPlayKind::Depleted
        && let Some(name) = &rules.recharging_effect
    {
        set.insert(geometry_id, name.as_str(), if state.recharge_began.is_some() { 1.0 } else { 0.0 });
    }
    set
}

/// The name an effect reference `field` of `holder` plays under, if it names one.
fn effect_name(holder: blam_tags::TagStruct<'_>, field: &str) -> Option<String> {
    effect_path(holder, field).map(|path| crate::app::model_preview::effects::event_function_name(field, &path))
}

/// The tag path an effect reference `field` of `holder` names.
fn effect_path(holder: blam_tags::TagStruct<'_>, field: &str) -> Option<String> {
    holder.read_tag_ref_with_group(field).filter(|(_, path)| !path.is_empty()).map(|(_, path)| path)
}

/// Halo 3's and ODST's shield rules of an object's `model` (`new damage
/// info[0]/shield`), where it has a shield.
pub(in crate::app::model_preview) fn read_halo3_shield_rules(model: &blam_tags::TagFile) -> Option<ShieldRules> {
    use crate::app::model_preview::common::fields::{elements, has_flag};
    let info = elements(model.root(), "new damage info").into_iter().next()?;
    let shield = info.field("shield")?.as_struct()?;
    if shield.read_real("maximum shield vitality").unwrap_or(0.0) <= 0.0 {
        return None;
    }
    Some(ShieldRules {
        model: ShieldModel::Halo3,
        stun: shield.read_real("stun time").unwrap_or(0.0),
        recharge: shield.read_real("recharge time").unwrap_or(0.0),
        only_when_empty: has_flag(info, "flags", "shield recharge plays only when empty"),
        depleted_effect: effect_name(shield, H3_DEPLETED_FIELD),
        recharging_effect: effect_name(shield, H3_RECHARGING_FIELD),
        precharge_effect: None,
        paths: [effect_path(shield, H3_DEPLETED_FIELD), effect_path(shield, H3_RECHARGING_FIELD), None],
    })
}

/// Halo 2's shield rules of an object's `model` (`new damage info[0]`): its
/// shield fields sit beside the body's in one struct, so the shield's `stun
/// time` and `recharge time` are the second of each name (after `maximum
/// shield vitality`). Halo 2 makes the recharging effect whenever its shield
/// starts to charge (no `only when empty`).
pub(in crate::app::model_preview) fn read_halo2_shield_rules(model: &blam_tags::TagFile) -> Option<ShieldRules> {
    use crate::app::model_preview::common::fields::{elements, nth_field};
    let info = elements(model.root(), "new damage info").into_iter().next()?;
    if info.read_real("maximum shield vitality").unwrap_or(0.0) <= 0.0 {
        return None;
    }
    let second = |name: &str| match nth_field(info, name, 1).and_then(|field| field.value()) {
        Some(blam_tags::TagFieldData::Real(value)) => value,
        _ => 0.0,
    };
    Some(ShieldRules {
        model: ShieldModel::Halo3,
        stun: second("stun time"),
        recharge: second("recharge time"),
        only_when_empty: false,
        depleted_effect: effect_name(info, H3_DEPLETED_FIELD),
        recharging_effect: effect_name(info, H3_RECHARGING_FIELD),
        precharge_effect: None,
        paths: [effect_path(info, H3_DEPLETED_FIELD), effect_path(info, H3_RECHARGING_FIELD), None],
    })
}

/// Reach's shield rules of an object's `model` (`damage info`): its primary
/// shield section, the first with a `shield material name`.
pub(in crate::app::model_preview) fn read_reach_shield_rules(model: &blam_tags::TagFile) -> Option<ShieldRules> {
    use crate::app::model_preview::common::fields::{elements, has_flag};
    use crate::app::model_preview::common::named_function::tag_function_at;
    let info = model.root().field("damage info")?.as_struct()?;
    if info.read_real("maximum vitality").unwrap_or(0.0) <= 0.0 {
        return None;
    }
    let section = elements(info, "damage sections")
        .into_iter()
        .find(|section| section.read_string_id("shield material name").is_some_and(|name| !name.is_empty()))?;
    let curve = elements(section, "recharge speed curve").into_iter().next().and_then(|first| tag_function_at(&first, "Mapping")).map(Arc::new);
    let fractions = elements(section, "recharge fractions").into_iter().filter_map(|element| element.read_real("vitality percentage")).collect();
    let depleted_path = elements(section, "instant responses").into_iter().find_map(|response| effect_path(response, "transition effect (generic)"));
    let depleted_effect = depleted_path.as_deref().map(|path| crate::app::model_preview::effects::event_function_name("transition effect (generic)", path));
    Some(ShieldRules {
        model: ShieldModel::Reach { warn: section.read_real("pre recharge effect warn time").unwrap_or(0.0), curve, fractions },
        stun: section.read_real("stun time").unwrap_or(0.0),
        recharge: section.read_real("recharge time").unwrap_or(0.0),
        only_when_empty: has_flag(section, "flags", "play recharge effect only when empty"),
        depleted_effect,
        recharging_effect: effect_name(section, "recharging effect"),
        precharge_effect: effect_name(section, "pre recharge effect"),
        paths: [depleted_path, effect_path(section, "recharging effect"), effect_path(section, "pre recharge effect")],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The H3 chief's (`masterchief.model`: stun 5 s, recharge 2 s).
    fn chief() -> ShieldRules {
        ShieldRules {
            model: ShieldModel::Halo3,
            stun: 5.0,
            recharge: 2.0,
            only_when_empty: false,
            depleted_effect: Some("shield depleted effect: shield_collapse".to_owned()),
            recharging_effect: Some("shield recharging effect: shield_recharge".to_owned()),
            precharge_effect: None,
            paths: [None, None, None],
        }
    }

    /// Reach's spartan's shield section (`spartans.model` `damage info`
    /// section 2: stun 6 s, recharge 3 s, fractions [1], warn 0.065 s).
    fn spartan() -> ShieldRules {
        ShieldRules {
            model: ShieldModel::Reach { warn: 0.065, curve: None, fractions: vec![1.0] },
            stun: 6.0,
            recharge: 3.0,
            only_when_empty: true,
            depleted_effect: Some("transition effect (generic): shield_collapse".to_owned()),
            recharging_effect: Some("recharging effect: shield_recharge".to_owned()),
            precharge_effect: Some("pre recharge effect: shield_precharge".to_owned()),
            paths: [None, None, None],
        }
    }

    /// A collapse: the shield empty and depleted through the stun (150
    /// ticks), the damage 1 at the hit and 0 from the first tick (a
    /// depleted shield's damage is cleared each decay); the recharge then
    /// begins on tick 151, making the recharging effect, and fills in 2 s.
    /// The control: before the stun ends nothing recharges.
    #[test]
    fn a_collapse_stuns_then_recharges_as_the_game_ticks() {
        let play = ShieldPlay { kind: ShieldPlayKind::Depleted, at: 10.0 };
        let at = |seconds: f32| shield_state(&chief(), &play, 10.0 + seconds);
        let hit = at(0.0);
        assert_eq!((hit.vitality, hit.damage, hit.depleted(), hit.recharge_began), (0.0, 1.0, 1.0, None));
        let stunned = at(4.9);
        assert_eq!((stunned.vitality, stunned.damage, stunned.depleted(), stunned.recharge_began), (0.0, 0.0, 1.0, None), "control: stunned");
        let began = at(5.5);
        let start = began.recharge_began.expect("the recharge began");
        assert!((start - (10.0 + 151.0 / 30.0)).abs() < 1e-4, "on tick 151: {start}");
        assert!(began.vitality > 0.0 && began.depleted() == 0.0);
        let full = at(5.0 + 2.0 + 0.2);
        assert_eq!(full.vitality, 1.0, "full in the recharge time");
        let half = at(151.0 / 30.0 + 1.0);
        assert!((half.vitality - 0.5).abs() < 0.02, "half in half the time: {}", half.vitality);
    }

    /// A played recharge starts at once, with the effect the press's: no
    /// function of its own is written; the collapse writes the recharging
    /// effect's, off until the recharge begins. The control: a name that is
    /// not a shield effect's makes no play.
    #[test]
    fn the_shields_functions_follow_the_play() {
        let rules = chief();
        let recharge = rules.play_of("shield recharging effect: shield_recharge", 0.0).expect("a recharge play");
        let set = with_shield(&FunctionInputs::new(), 7, &rules, &recharge, 0.5);
        assert!(set.get(7, SHIELD_VITALITY).unwrap() > 0.2);
        assert_eq!(set.get(7, "shield recharging effect: shield_recharge"), None);
        let collapse = rules.play_of("shield depleted effect: shield_collapse", 0.0).expect("a collapse play");
        let before = with_shield(&FunctionInputs::new(), 7, &rules, &collapse, 1.0);
        assert_eq!(before.get(7, "shield recharging effect: shield_recharge"), Some(0.0));
        assert_eq!(before.get(7, SHIELD_DEPLETED), Some(1.0));
        let after = with_shield(&FunctionInputs::new(), 7, &rules, &collapse, 5.5);
        assert_eq!(after.get(7, "shield recharging effect: shield_recharge"), Some(1.0));
        assert_eq!(rules.play_of("area damage effect: blood_aoe_human_masterchief", 2.0), None, "control");
    }

    /// `shield recharge plays only when empty`: a collapse always recharges
    /// from empty, so the effect plays with the flag as without it.
    #[test]
    fn only_when_empty_holds_the_effect_for_an_empty_shield() {
        let collapse = ShieldPlay { kind: ShieldPlayKind::Depleted, at: 0.0 };
        let flagged = ShieldRules { only_when_empty: true, ..chief() };
        assert!(shield_state(&flagged, &collapse, 6.0).recharge_began.is_some(), "from empty it plays");
        assert!(shield_state(&chief(), &collapse, 6.0).recharge_began.is_some(), "control");
    }

    /// Reach's section: the stun (180 ticks) counts down with the section
    /// empty, the pre-recharge effect made on the tick the stun reaches the
    /// warn time's 2 ticks (tick 178), the recharge on tick 181 at 1/3 a
    /// second, making the recharging effect, full 3 s later; the depleted
    /// shield's damage cleared from the first tick. The controls: a section
    /// whose fractions all sit below it does not start recharging, and a
    /// recharge curve of 0.5 halves the speed.
    #[test]
    fn a_reach_shield_section_stuns_warns_and_recharges() {
        let rules = spartan();
        let play = rules.play_of("transition effect (generic): shield_collapse", 0.0).expect("the collapse");
        let at = |seconds: f32| shield_state(&rules, &play, seconds);
        let hit = at(0.0);
        assert_eq!((hit.vitality, hit.damage, hit.depleted()), (0.0, 1.0, 1.0));
        let stunned = at(5.0);
        assert_eq!((stunned.vitality, stunned.damage, stunned.precharge_began, stunned.recharge_began), (0.0, 0.0, None, None));
        let warned = at(6.0);
        let warn = warned.precharge_began.expect("the pre-recharge effect");
        assert!((warn - 178.0 / 30.0).abs() < 1e-4, "on tick 178: {warn}");
        assert_eq!(warned.recharge_began, None, "not yet recharging");
        let began = at(6.2);
        let start = began.recharge_began.expect("the recharge");
        assert!((start - 181.0 / 30.0).abs() < 1e-4, "on tick 181: {start}");
        assert_eq!(at(181.0 / 30.0 + 3.05).vitality, 1.0, "full in 3 s");
        let half = at(180.0 / 30.0 + 1.5);
        assert!((half.vitality - 0.5).abs() < 0.02, "half in 1.5 s: {}", half.vitality);
        let low = ShieldRules { model: ShieldModel::Reach { warn: 0.065, curve: None, fractions: vec![] }, ..spartan() };
        assert_eq!(shield_state(&low, &play, 8.0).vitality, 0.0, "control: no fraction to recharge toward");
        let set = with_shield(&FunctionInputs::new(), 3, &rules, &play, 6.0);
        assert_eq!(set.get(3, "pre recharge effect: shield_precharge"), Some(1.0));
        assert_eq!(set.get(3, ACTIVE_SHIELD_VITALITY), Some(0.0));
    }
}
