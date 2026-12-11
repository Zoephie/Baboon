//! Reading an object's functions: their flags, clocks, switches and inputs.

use crate::app::model_preview::common::fields::{elements, has_flag, object_block};
use crate::app::model_preview::common::named_function::tag_function_at;
use crate::app::model_preview::common::random::{high16_over_65535, lcg_step};
use blam_tags::{TagFile, TagFunction, TagStruct};
use std::collections::HashMap;
use std::sync::Arc;

/// What the panel has set, by object geometry and then input name: a lookup
/// by name borrows it rather than building a key, which every slider, every
/// frame, would otherwise do.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct FunctionInputs(HashMap<u64, HashMap<String, f32>>);

impl FunctionInputs {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// What is set of `name` for the object of `geometry_id`.
    pub(crate) fn get(&self, geometry_id: u64, name: &str) -> Option<f32> {
        self.0.get(&geometry_id)?.get(name).copied()
    }

    pub(crate) fn get_mut(&mut self, geometry_id: u64, name: &str) -> Option<&mut f32> {
        self.0.get_mut(&geometry_id)?.get_mut(name)
    }

    pub(crate) fn contains(&self, geometry_id: u64, name: &str) -> bool {
        self.get(geometry_id, name).is_some()
    }

    pub(crate) fn insert(&mut self, geometry_id: u64, name: impl Into<String>, value: f32) {
        self.0.entry(geometry_id).or_default().insert(name.into(), value);
    }

    pub(crate) fn remove(&mut self, geometry_id: u64, name: &str) {
        if let Some(names) = self.0.get_mut(&geometry_id) {
            names.remove(name);
            if names.is_empty() {
                self.0.remove(&geometry_id);
            }
        }
    }

    /// Every input set, over every object.
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.0.values().map(HashMap::len).sum()
    }

    /// The names set for the object of `geometry_id`.
    pub(crate) fn names_of(&self, geometry_id: u64) -> impl Iterator<Item = &str> {
        self.0.get(&geometry_id).into_iter().flat_map(|names| names.keys().map(String::as_str))
    }

    /// Keeps of the object of `geometry_id`'s inputs those `keep` names.
    pub(crate) fn retain_of(&mut self, geometry_id: u64, mut keep: impl FnMut(&str) -> bool) {
        if let Some(names) = self.0.get_mut(&geometry_id) {
            names.retain(|name, _| keep(name));
            if names.is_empty() {
                self.0.remove(&geometry_id);
            }
        }
    }

    /// Keeps the inputs of the objects whose geometry `live` holds, and
    /// drops every other object's: a load's geometry id is never drawn
    /// again once its page is gone.
    pub(crate) fn retain_objects(&mut self, live: &[u64]) {
        self.0.retain(|geometry_id, _| live.contains(geometry_id));
    }

    /// Sets for the object of `to` what is set for `from`, by name, over
    /// what `to` has of the same names.
    pub(crate) fn carry(&mut self, from: u64, to: u64) {
        if from == to {
            return;
        }
        if let Some(names) = self.0.get(&from).cloned() {
            self.0.entry(to).or_default().extend(names);
        }
    }
}

impl FromIterator<((u64, String), f32)> for FunctionInputs {
    fn from_iter<I: IntoIterator<Item = ((u64, String), f32)>>(iter: I) -> Self {
        let mut inputs = Self::new();
        for ((geometry_id, name), value) in iter {
            inputs.insert(geometry_id, name, value);
        }
        inputs
    }
}

/// Every name an object answers to this frame.
pub(crate) type FunctionValues = HashMap<String, f32>;

// How many function-value maps were copied out of a frame, per thread, under `cfg(test)`
// only. The preview's steps read them by reference now (the audit's WP13a-03), so the answer
// for a frame has to be zero, and this is what a test asserts does not move.
#[cfg(test)]
thread_local! {
    static FUNCTION_VALUE_COPIES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn function_value_copies() -> usize {
    FUNCTION_VALUE_COPIES.with(std::cell::Cell::get)
}

/// `Option::cloned`, counted under `cfg(test)` — the shape a step used to take on every
/// frame: once per particle system, per emitter list, per strip field, keys allocated each
/// time. Nothing on a draw path should call it; a caller that truly has to hold a map past
/// the frame it read it in can, and there is exactly one such caller in production — the
/// screen shader's `alpha` overlay in `gen3::pipeline` — which is why the counting lives
/// here rather than behind `cfg(test)`: the tests that keep the frame paths quiet have to
/// be able to watch the one copy that is allowed.
pub(crate) fn copied_function_values(values: Option<&FunctionValues>) -> Option<FunctionValues> {
    #[cfg(test)]
    FUNCTION_VALUE_COPIES.with(|copies| copies.set(copies.get() + 1));
    values.cloned()
}

/// What an object's type exports to its functions, where its game says
/// (only Halo 2's are known).
pub(in crate::app::model_preview) trait TypeExporter:
    std::fmt::Debug + Send + Sync
{
    /// What an idle object of this type gives `name`, if an exporter claims it.
    fn idle(&self, name: &str) -> Option<f32>;
}

/// `object_get_function_value_simple`: no name reads full, and a name the
/// object does not answer, nothing.
pub(in crate::app::model_preview) fn object_value(
    values: Option<&FunctionValues>,
    name: &str,
) -> f32 {
    if name.is_empty() || name == "one" {
        return 1.0;
    }
    values
        .and_then(|values| values.get(name))
        .copied()
        .unwrap_or(0.0)
}

/// A function's `flags`, by option name.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct FunctionFlags {
    pub(super) invert: bool,
    /// `mapping does not controls active`: an inactive input passes through
    /// unmapped, and the curve's value does not decide whether it is on.
    pub(super) mapping_does_not_control_active: bool,
    pub(super) always_active: bool,
    /// `random time offset`: a periodic function runs ahead by a fraction of
    /// a second that differs per object.
    pub(super) random_time_offset: bool,
    /// `always exports value`: off, it still exports its value.
    pub(super) always_exports_value: bool,
    /// `turn off with uses magnitude`: the `turn off with` function must also
    /// be above 0.
    pub(super) turn_off_with_uses_magnitude: bool,
}

impl FunctionFlags {
    fn read(entry: TagStruct<'_>) -> Self {
        let set = |wanted: &str| has_flag(entry, "flags", wanted);
        Self {
            invert: set("invert"),
            mapping_does_not_control_active: set("mapping does not controls active"),
            always_active: set("always active"),
            random_time_offset: set("random time offset"),
            always_exports_value: set("always exports value"),
            turn_off_with_uses_magnitude: set("turn off with uses magnitude"),
        }
    }
}

/// The time functions run on, and the seconds a `random time offset` one
/// runs ahead for this object: `object_function_evaluate` hashes the object's
/// handle, `((1664525 * object + 1013904223) >> 16) / 65535`. The preview's
/// owner (0 the opened object) stands in for the handle.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Clock {
    pub(super) time: f32,
    pub(super) offset: f32,
}

impl Clock {
    pub(super) fn of(time: f32, owner: u8) -> Self {
        Self {
            time,
            offset: high16_over_65535(lcg_step(u32::from(owner))),
        }
    }

    /// For a level's object `object` (its index standing in for the
    /// handle).
    pub(super) fn of_object(time: f32, object: u32) -> Self {
        Self {
            time,
            offset: high16_over_65535(lcg_step(object)),
        }
    }
}

/// How far `scale by` can chain before it has to be a loop.
pub(super) const DEEPEST_CHAIN: usize = 8;

#[derive(Debug, Clone)]
pub(super) struct ObjectFunction {
    pub(super) flags: FunctionFlags,
    pub(super) import: String,
    pub(super) export: String,
    pub(super) turn_off_with: String,
    /// Reach's `ranged interpolation name`: what feeds the curve's range.
    pub(super) range: String,
    pub(super) min_value: f32,
    pub(super) function: Arc<TagFunction>,
    pub(super) scale_by: String,
}

/// Whose `object_get_function_value` an object answers by. They agree but for
/// which function of a name answers and how `turn off with` is read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(in crate::app::model_preview) enum FunctionRules {
    /// Halo 2's `sub_86F2F0` and `sub_86ECD0`: the last function of a name
    /// stands, and `turn off with` reads what the type exports.
    #[default]
    LastOfNameStands,
    /// Halo 3 (`halo3.dll` `sub_1803463B0`, `sub_180346118`) and Reach (the
    /// 360's `object_get_function_value` 0x82b4b2c0 and
    /// `object_function_get_function_value` 0x82b4b908): the first function
    /// of a name answers, and `turn off with` is looked up in full. ODST's
    /// are not read; it sits between two that agree.
    FirstOfNameAnswers,
}

/// One of Halo 4's `function switches`: an export that answers with whichever
/// of its functions the switch function's value falls between the bounds of.
/// The 360's `ObjectFunctionSwitchDefinition::Evaluate` 0x84af0220.
#[derive(Debug, Clone)]
pub(super) struct FunctionSwitch {
    pub(super) switch: String,
    pub(super) export: String,
    /// `selection bounds`, inclusive at both ends, and the function picked.
    pub(super) cases: Vec<([f32; 2], String)>,
}

impl FunctionSwitch {
    /// The first case whose bounds hold the switch's value answers; with
    /// none, the export is 0 and off.
    pub(super) fn evaluate(
        &self,
        owner: &ObjectFunctions,
        inputs: &FunctionValues,
        scripted: &FunctionValues,
        clock: Clock,
        depth: usize,
    ) -> (f32, bool) {
        let (switch, _) = owner.value(&self.switch, inputs, scripted, clock, depth + 1);
        let picked = self
            .cases
            .iter()
            .find(|([lower, upper], _)| *lower <= switch && switch <= *upper);
        match picked {
            Some((_, function)) => owner.value(function, inputs, scripted, clock, depth + 1),
            None => (0.0, false),
        }
    }
}

/// An object's `functions` block, and what its type exports to it.
#[derive(Debug, Clone, Default)]
pub(crate) struct ObjectFunctions {
    pub(super) functions: Vec<ObjectFunction>,
    /// Halo 4's `function switches`; empty for every earlier game.
    pub(super) switches: Vec<FunctionSwitch>,
    pub(super) rules: FunctionRules,
    /// None for an object whose exporters are not known (Halo 3 and ODST),
    /// which reads [`object_input`] instead.
    pub(super) exports: Option<Arc<dyn TypeExporter>>,
}

impl ObjectFunctions {
    /// Whether it holds nothing: no functions, no switches and no exporter,
    /// as an attached object without Game Shaders is given.
    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        self.functions.is_empty() && self.switches.is_empty() && self.exports.is_none()
    }
}

/// An object's functions, or none on a tag with no such block. An empty block
/// still counts: its shaders can read what the object's type exports. `model`
/// is the object's, whose damage info and variants some exports report.
pub(crate) fn read_object_functions(
    object: &TagFile,
    model: Option<&TagFile>,
) -> Option<ObjectFunctions> {
    let block = object_block(object, "functions")?;
    let name = |entry: TagStruct<'_>, field: &str| entry.read_string_id(field).unwrap_or_default();
    let functions: Vec<_> = elements(block, "functions")
        .iter()
        .filter_map(|entry| {
            let entry = *entry;
            Some(ObjectFunction {
                flags: FunctionFlags::read(entry),
                import: name(entry, "import name"),
                export: name(entry, "export name"),
                turn_off_with: name(entry, "turn off with"),
                range: name(entry, "ranged interpolation name"),
                min_value: entry.read_real("min value").unwrap_or(0.0),
                function: Arc::new(tag_function_at(&entry, "default function")?),
                scale_by: name(entry, "scale by"),
            })
        })
        .collect();
    let rules = crate::app::model_preview::load::function_rules(blam_tags::game::Game::of(object));
    let switches = object_block(object, "function switches")
        .map(|block| read_function_switches(block, &name))
        .unwrap_or_default();
    Some(ObjectFunctions {
        functions,
        switches,
        rules,
        exports: crate::app::model_preview::load::type_exports(object, model),
    })
}

/// Halo 4's `function switches`. A case that picks its own switch's export is
/// a loop the game turns to `zero` as it loads (the 360's
/// `ObjectFunctionSwitchDefinition::Postprocess` 0x84af07a8).
fn read_function_switches(
    block: TagStruct<'_>,
    name: &impl Fn(TagStruct<'_>, &str) -> String,
) -> Vec<FunctionSwitch> {
    elements(block, "function switches")
        .iter()
        .map(|entry| {
            let export = name(*entry, "export name");
            let cases = elements(*entry, "switched functions")
                .iter()
                .map(|case| {
                    let bounds = match case
                        .field("selection bounds")
                        .and_then(|field| field.value())
                    {
                        Some(blam_tags::TagFieldData::RealBounds(bounds)) => {
                            [bounds.lower, bounds.upper]
                        }
                        _ => [0.0; 2],
                    };
                    let function = name(*case, "function name");
                    (
                        bounds,
                        if function == export {
                            "zero".to_owned()
                        } else {
                            function
                        },
                    )
                })
                .collect();
            FunctionSwitch {
                switch: name(*entry, "switch function name"),
                export,
                cases,
            }
        })
        .collect()
}

/// What a whole, idle object reads for an input: full for what measures its
/// condition, and otherwise the zero the game falls back on when nothing
/// exports the name, which leaves boosts, hits and open doors off. A guess,
/// for what has no object to ask: a Halo 2 object's functions answer from its
/// type's exporters (`functions`), which Halo 3 and ODST's are not yet.
pub(in crate::app::model_preview) fn object_input(name: &str) -> f32 {
    match name {
        "alive" | "body_vitality" | "device_power" | "electrical_power" | "health" | "one"
        | "power" | "shield" | "shield_strength" | "shield_vitality" => 1.0,
        _ => 0.0,
    }
}
