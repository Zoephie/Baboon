//! The rows of an object's functions: what each takes from outside and what
//! it makes, for every object of a load.

use std::collections::{BTreeSet, HashMap};

use blam_sim::models::models::LoadedObject;
use blam_sim::objects::damage_reach::{OVERSHIELD, SHIELD_DAMAGE};
use blam_sim::objects::object_functions::{FunctionName, NamedObjectFunctions, ObjectFunctions};
use blam_sim::objects::object_placement::{LevelObjects, ObjectIndex, ObjectOrigin};
use blam_sim::objects::object_states::ObjectStates;
use blam_sim::tag_files::{LoadedTag, Tags};
use blam_tags::tag_files::tag_fields::TagFieldType;
use blam_tags::{TagKey, TagStruct};
use eframe::egui;
use eframe::egui::{RichText, Ui};

use crate::app::model_preview::ce;
use crate::app::model_preview::panel::{CardRows, name_cell, name_column_width, value_slider};
use crate::app::model_preview::state::ObjectInputsOfLoad;
use crate::app::ui_kit::ThemedCheckbox;
use crate::core::tag_path;

/// A function's name as an object's rows have it.
pub(in crate::app::model_preview) struct FunctionRow {
    pub(in crate::app::model_preview) name: FunctionName,
    label: String,
    /// Something of the object reads it, itself or through another function.
    read: bool,
}

/// One object's rows.
pub(in crate::app::model_preview) struct FunctionRows {
    pub(in crate::app::model_preview) object: ObjectIndex,
    /// `None`: the opened object, whose rows go under the card's own title.
    heading: Option<String>,
    /// What its functions and what it carries take from outside.
    inputs: Vec<FunctionRow>,
    /// What its functions make.
    made: Vec<FunctionRow>,
    /// A script can set what a function makes, which the games read before the
    /// function. Halo CE's scripts cannot.
    scripts: bool,
}

impl FunctionRows {
    fn has(&self, name: FunctionName) -> bool {
        self.inputs.iter().chain(&self.made).any(|row| row.name == name)
    }
}

/// The rows of every object of a load that has functions, or that carries
/// something that reads one by name. `shaders` are the names that the objects'
/// shaders read; `None` while they are not known, when every name may be read.
pub(in crate::app::model_preview) fn function_rows(
    object: &LoadedObject,
    shaders: Option<&[(ObjectIndex, FunctionName)]>,
    tags: Option<&Tags>,
) -> Vec<FunctionRows> {
    let objects = &*object.objects;
    let mut read: Vec<Vec<FunctionName>> = vec![Vec::new(); objects.objects.len()];
    let mut add = |of: ObjectIndex, name: FunctionName| {
        let names = read.get_mut(answering(objects, of).at());
        if let Some(names) = names.filter(|names| !is_constant(name) && !names.contains(&name)) {
            names.push(name);
        }
    };
    for (index, _) in objects.iter() {
        let carried = objects.definition_of(index).map(|definition| definition.carried_function_names());
        carried.into_iter().flatten().for_each(|name| add(index, *name));
        // An object with a shield offers its damage and its overshield, which
        // its shield's draw reads, though no tag of it names them: else the
        // shield cannot be held visible. Every type of object keeps both, not
        // only units: the object part's own exporter answers them from the
        // object's fields (Sapien: Halo 2 0x9C7E20, Halo 3 0x140947560, ODST
        // 0x1409E27E0, Reach 0x1410797D0, Halo 4 0x141208C40, H2A
        // 0x1411C5130).
        if objects.definition_of(index).is_some_and(|definition| definition.shield.is_some()) {
            shield_names().into_iter().for_each(|name| add(index, name));
        }
    }
    object.carried.function_names().for_each(|(index, name)| add(index, name));
    shaders.into_iter().flatten().for_each(|(index, name)| add(*index, *name));
    let rows = objects.iter().zip(read).filter_map(|((index, _), read)| {
        let definition = objects.definition_of(index)?;
        let functions = definition.functions.as_deref();
        let rows = rows_of(index, functions, &read, shaders.is_some());
        let heading = (index != ObjectIndex(0)).then(|| format!("{} Functions", tag_path::name(&definition.tag.path)));
        let labels = match functions {
            Some(ObjectFunctions::Ce(_)) => ce::panel::output_labels(tags.and_then(|tags| tags.noted(tags.tag(&definition.tag))).as_ref()),
            Some(ObjectFunctions::Named(_)) | None => HashMap::new(),
        };
        let mut rows = FunctionRows { heading, ..rows };
        for row in &mut rows.made {
            if let Some(label) = labels.get(&row.name) {
                row.label.clone_from(label);
            }
        }
        Some(rows)
    });
    rows.filter(|rows| !rows.inputs.is_empty() || !rows.made.is_empty()).collect()
}

/// What a shield's draw reads of its object: the shield's damage and the
/// overshield (Halo 2 on; Halo CE has no shield rules).
fn shield_names() -> [FunctionName; 2] {
    [FunctionName::of(SHIELD_DAMAGE), FunctionName::of(OVERSHIELD)]
}

/// The object whose functions answer what `object` reads: a variant's child
/// without functions of its own asks its parent.
fn answering(objects: &LevelObjects, mut object: ObjectIndex) -> ObjectIndex {
    while let Some(row) = objects.get(object)
        && matches!(row.origin, ObjectOrigin::VariantChild { .. })
        && objects.definition_of(object).is_none_or(|definition| definition.functions.is_none())
        && let Some(parent) = row.parent
    {
        object = parent;
    }
    object
}

/// Every object answers these alike.
fn is_constant(name: FunctionName) -> bool {
    matches!(name.as_str(), "" | "one" | "zero")
}

/// The rows of one object: the inputs its functions name first, then what
/// something reads that no function makes, then what they make. Unless
/// `known`, `read` may lack names.
fn rows_of(object: ObjectIndex, functions: Option<&ObjectFunctions>, read: &[FunctionName], known: bool) -> FunctionRows {
    let (imports, made) = functions.map_or((&[][..], &[][..]), |functions| (functions.imports(), functions.made()));
    let reached = match functions {
        Some(ObjectFunctions::Named(functions)) => reaching(functions, read),
        // Its imports are those that change an output.
        Some(ObjectFunctions::Ce(_)) => imports.iter().chain(read).copied().collect(),
        None => read.to_vec(),
    };
    let is_ce = matches!(functions, Some(ObjectFunctions::Ce(_)));
    let row = |name: FunctionName| FunctionRow {
        name,
        // Halo CE writes its exports with spaces.
        label: if is_ce { name.as_str().replace('_', " ") } else { name.as_str().to_owned() },
        read: !known || reached.contains(&name),
    };
    let mut inputs: Vec<FunctionRow> = Vec::new();
    for name in imports.iter().chain(read).copied() {
        if !made.contains(&name) && !is_constant(name) && !inputs.iter().any(|input| input.name == name) {
            inputs.push(row(name));
        }
    }
    FunctionRows { object, heading: None, inputs, made: made.iter().copied().map(row).collect(), scripts: !is_ce }
}

/// `read`, and every name that a function making one of them reads in turn.
fn reaching(functions: &NamedObjectFunctions, read: &[FunctionName]) -> Vec<FunctionName> {
    let mut reached = read.to_vec();
    let mut at = 0;
    while let Some(name) = reached.get(at).copied() {
        at += 1;
        let makers = functions.functions.iter().filter(|function| function.export == name);
        let sources = makers.flat_map(|function| [function.import, function.range, function.scale_by, function.turn_off_with]);
        let switches = functions.switches.iter().filter(|switch| switch.export == name);
        let cases = switches.flat_map(|switch| std::iter::once(switch.switch).chain(switch.cases.iter().map(|(_, case)| *case)));
        for source in sources.chain(cases) {
            if !reached.contains(&source) {
                reached.push(source);
            }
        }
    }
    reached
}

// ------------------------------------------------ what shaders read

/// The functions that each object's shaders name, in the shaders' order. For a
/// worker: it reads the tags.
pub(in crate::app::model_preview) fn names_shaders_read(
    shaders: &[(ObjectIndex, TagKey)], tags: &Tags, cancel: &blam_render::main::preview_load::Cancel,
) -> Vec<(ObjectIndex, FunctionName)> {
    let mut by_shader: HashMap<&TagKey, Vec<FunctionName>> = HashMap::new();
    let mut found = Vec::new();
    for (object, shader) in shaders {
        if cancel.is_set() || tags.is_cancelled() {
            break;
        }
        let names = by_shader.entry(shader).or_insert_with(|| {
            let mut names = BTreeSet::new();
            let mut in_order = Vec::new();
            if let Some(tag) = tags.noted(tags.tag(shader)) {
                collect_names(&tag, &mut |name| {
                    if names.insert(name.as_str()) {
                        in_order.push(name);
                    }
                });
            }
            in_order
        });
        found.extend(names.iter().map(|name| (*object, *name)));
    }
    found
}

fn collect_names(shader: &LoadedTag, found: &mut impl FnMut(FunctionName)) {
    names_in(shader.root(), found);
}

/// Every animated parameter names its functions `input name` and `range name`
/// from Halo 2 on, and Halo 4's materials an `Output Modifier Input` too. Halo
/// CE's animations choose one of the object's outputs, `A out` to `D out`.
fn names_in(holder: TagStruct<'_>, found: &mut impl FnMut(FunctionName)) {
    for field in holder.fields() {
        if let Some(child) = field.as_struct() {
            names_in(child, found);
        } else if let Some(block) = field.as_block() {
            block.iter().for_each(|element| names_in(element, found));
        } else if let Some(array) = field.as_array() {
            array.iter().for_each(|element| names_in(element, found));
        } else if let Some(option) = field.enum_option() {
            if ce::panel::is_output(option) {
                found(FunctionName::of(option));
            }
        } else if matches!(field.field_type(), TagFieldType::StringId | TagFieldType::OldStringId) {
            let name = field.clean_name();
            let names_function = ["input name", "range name", "output modifier input"].iter().any(|known| name.eq_ignore_ascii_case(known));
            if names_function {
                found(FunctionName::of(holder.string_id(&name)));
            }
        }
    }
}

// ------------------------------------------------ the rows

/// Whether one of `rows` is set by the panel, away from what the object makes
/// of it. A name that only an earlier load read has no row and does not count,
/// so a Reset is never lit for nothing the card shows.
pub(in crate::app::model_preview) fn functions_set(inputs: &ObjectInputsOfLoad, rows: &[FunctionRows]) -> bool {
    let set = |rows: &FunctionRows| inputs.functions.get(&rows.object).is_some_and(|set| set.iter().any(|(name, _)| rows.has(name)));
    rows.iter().any(set)
}

/// Lets go of what [`functions_set`] finds.
pub(in crate::app::model_preview) fn release_functions(inputs: &mut ObjectInputsOfLoad, rows: &[FunctionRows]) {
    for rows in rows {
        for row in rows.inputs.iter().chain(&rows.made) {
            set_input(inputs, rows.object, row.name, None);
        }
    }
}

/// Set the function `name` of an object; `None` lets go of it.
pub(in crate::app::model_preview) fn set_input(inputs: &mut ObjectInputsOfLoad, object: ObjectIndex, name: FunctionName, value: Option<f32>) {
    if value.is_none() && !inputs.functions.contains_key(&object) {
        return;
    }
    let set = inputs.functions.entry(object).or_default();
    set.set(name, value);
    if set.iter().next().is_none() {
        inputs.functions.remove(&object);
    }
}

/// What the panel has set the function `name` of an object to.
pub(in crate::app::model_preview) fn input(inputs: &ObjectInputsOfLoad, object: ObjectIndex, name: FunctionName) -> Option<f32> {
    inputs.functions.get(&object)?.get(name)
}

/// Sliders for what each object takes from outside, and what its functions
/// come to. What is not set shows the drawn value.
pub(in crate::app::model_preview) fn draw_function_rows(ui: &mut Ui, states: &ObjectStates, inputs: &mut ObjectInputsOfLoad, objects: &[FunctionRows]) {
    for rows in objects {
        ui.push_id(rows.object.0, |ui| draw_object_rows(ui, states, inputs, rows));
    }
}

fn draw_object_rows(ui: &mut Ui, states: &ObjectStates, inputs: &mut ObjectInputsOfLoad, rows: &FunctionRows) {
    const SCRIPTED: &str = "Set it as a script would, with object_set_function_variable: \
                            the game reads that before what the function makes.";
    const UNREAD: &str = "Nothing this preview draws reads this. It may drive something \
                          the preview does not have, such as an effect's particles.";
    let object = rows.object;
    let mut card = CardRows::default();
    if let Some(heading) = &rows.heading {
        card.row(ui, |ui| ui.label(RichText::new(heading).strong()));
    }
    let lead = if rows.scripts && !rows.made.is_empty() { LEAD_WIDTH } else { 0.0 };
    let row_width = ui.available_width().max(1.0);
    // Names are long here: up to the column's widest, leaving the slider
    // some room rather than a share of the row.
    let labels = rows.inputs.iter().chain(&rows.made).map(|row| row.label.as_str());
    let name_width = name_column_width(ui, labels, f32::MAX).min((row_width - lead - 130.0).max(40.0));
    for row in &rows.inputs {
        let mut value = input(inputs, object, row.name).unwrap_or_else(|| states.function(object, row.name).value);
        let drawn = card.row(ui, |ui| {
            ui.add_enabled_ui(row.read, |ui| {
                lead_cell(ui, lead, |_| ());
                name_cell(ui, &row.label, name_width);
                value_slider(ui, &mut value, true).changed()
            })
        });
        drawn.response.on_disabled_hover_text(UNREAD);
        if drawn.inner {
            set_input(inputs, object, row.name, Some(value));
            ui.ctx().request_repaint();
        }
    }
    for row in &rows.made {
        let drawn = card.row(ui, |ui| {
            ui.add_enabled_ui(row.read, |ui| {
                let set = rows.scripts.then(|| input(inputs, object, row.name)).flatten();
                let mut value = set.unwrap_or_else(|| states.function(object, row.name).value);
                let mut scripted = set.is_some();
                if rows.scripts {
                    // Set as a script would, its slider moves; otherwise it
                    // shows what the function makes.
                    let toggle = lead_cell(ui, lead, |ui| ui.add(ThemedCheckbox::without_text(&mut scripted)).on_hover_text(SCRIPTED));
                    if toggle.changed() {
                        set_input(inputs, object, row.name, scripted.then_some(value));
                        ui.ctx().request_repaint();
                    }
                }
                name_cell(ui, &row.label, name_width);
                if value_slider(ui, &mut value, scripted).changed() && scripted {
                    set_input(inputs, object, row.name, Some(value));
                    ui.ctx().request_repaint();
                }
            })
        });
        drawn.response.on_disabled_hover_text(UNREAD);
    }
}

/// The room before a function's name in a card that has scripted rows: the
/// checkbox, or space for one, so every name starts in one column.
const LEAD_WIDTH: f32 = 24.0;

/// A row's lead, `width` wide whatever `add` puts in it.
fn lead_cell<R>(ui: &mut Ui, width: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    if width <= 0.0 {
        return add(ui);
    }
    let size = egui::vec2(width, ui.spacing().interact_size.y);
    ui.allocate_ui_with_layout(size, egui::Layout::left_to_right(egui::Align::Center), |ui| {
        ui.set_min_size(size);
        add(ui)
    })
    .inner
}

#[cfg(test)]
mod tests {
    use blam_sim::objects::object_functions::{FunctionSwitch, halo3_test_functions};
    use blam_tags::game::GameId;

    use super::*;

    fn named(functions: ObjectFunctions) -> NamedObjectFunctions {
        let ObjectFunctions::Named(functions) = functions else { panic!("Halo 3's functions have names") };
        functions
    }

    /// What is read counts, and every name a function making it reads in turn: its import, what scales it, what feeds its range,
    /// and a switch's own function and cases. What only feeds a function nothing reads, also what turns that one off, is left out,
    /// and its row is greyed.
    #[test]
    fn only_what_reaches_something_drawn_counts() {
        let made = [("current_shield_damage", "shield_hit", 1.0), ("shield_depleted", "shield_down", 1.0), ("shield_hit", "glow", 1.0), ("tint_source", "tint_out", 1.0)];
        let functions = halo3_test_functions(*b"scen", 0, &made);
        let rows = rows_of(ObjectIndex(0), Some(&functions), &[FunctionName::of("glow")], true);
        let read = |rows: &[FunctionRow], name: &str| rows.iter().find(|row| row.name.as_str() == name).map(|row| row.read);
        assert_eq!(read(&rows.inputs, "current_shield_damage"), Some(true));
        assert_eq!(read(&rows.inputs, "shield_depleted"), Some(false), "greyed: it only feeds what is not drawn");
        assert_eq!(read(&rows.made, "shield_hit"), Some(true));
        assert_eq!(read(&rows.made, "shield_down"), Some(false));

        let mut functions = named(functions);
        functions.functions[0].scale_by = FunctionName::of("scale");
        functions.functions[1].turn_off_with = FunctionName::of("body_vitality");
        functions.functions[2].range = FunctionName::of("glow_range");
        functions.switches.push(FunctionSwitch {
            switch: FunctionName::of("dial"),
            export: FunctionName::of("tint"),
            cases: vec![([0.0, 1.0], FunctionName::of("tint_out"))],
        });
        let reached = reaching(&functions, &[FunctionName::of("glow"), FunctionName::of("tint")]);
        let reached: Vec<&str> = reached.iter().map(|name| name.as_str()).collect();
        for name in ["glow", "shield_hit", "current_shield_damage", "scale", "glow_range", "tint", "dial", "tint_out", "tint_source"] {
            assert!(reached.contains(&name), "{name} in {reached:?}");
        }
        for name in ["shield_down", "shield_depleted", "body_vitality"] {
            assert!(!reached.contains(&name), "{name} in {reached:?}");
        }
    }

    /// Halo 4's switch exports get a row each beside the functions' exports, once, so they can be seen and set as a script would.
    /// Cortana's hologram colors come from switches. `BLAM_TEST_H4EK` names the kit.
    #[test]
    fn the_panel_lists_a_switch_export_beside_the_function_exports() {
        let Some(kit) = blam_sim::tag_files::test_kits::kit(GameId::Halo4) else { return };
        let tags = kit.tags();
        let tag = tags.tag((b"bipd", r"objects\characters\storm_cortana\storm_cortana")).expect("Cortana reads");
        let functions = ObjectFunctions::read(&tag.root(), None, GameId::Halo4).expect("Cortana has functions");
        let ObjectFunctions::Named(named) = &functions else { panic!("Halo 4's functions have names") };
        assert!(!named.switches.is_empty(), "Cortana has function switches");

        let rows = rows_of(ObjectIndex(0), Some(&functions), &[], false);
        let rows_named = |name: FunctionName| rows.made.iter().filter(|row| row.name == name).count();
        for switch in &named.switches {
            assert_eq!(rows_named(switch.export), 1, "{}", switch.export);
            assert!(rows.inputs.iter().all(|row| row.name != switch.export), "{} is made, not taken", switch.export);
        }
        for function in named.functions.iter().filter(|function| functions.makes(function.export)) {
            assert_eq!(rows_named(function.export), 1, "{}", function.export);
        }
    }

    /// The Halo 3 chief has a shield, and no tag of his names the overshield:
    /// he still offers it, and the shield's damage, as sliders.
    #[test]
    fn an_object_with_a_shield_offers_its_damage_and_overshield() {
        use blam_sim::tag_files::object_load::{ObjectLoadSettings, load_object};
        use blam_tags_definitions::runtime::TagReference;
        let Some(kit) = blam_sim::tag_files::test_kits::kit(GameId::Halo3) else { return };
        let tag = TagReference { group: Some(u32::from_be_bytes(*b"bipd")), path: "objects\\characters\\masterchief\\masterchief".to_owned() };
        let object = load_object(&tag, &ObjectLoadSettings::default(), &kit.tags()).expect("the chief");
        let root = object.objects.definition_of(ObjectIndex(0)).expect("the chief's definition");
        assert!(root.shield.is_some(), "the chief has a shield");
        let rows = function_rows(&object, Some(&[][..]), None);
        let own = rows.iter().find(|rows| rows.object == ObjectIndex(0)).expect("the chief's rows");
        for name in shield_names() {
            assert!(own.has(name), "{} is offered", name.as_str());
        }
    }
}
