//! Chimp property editor: drawing and editing an export's reflected and hand-written values.
//! It owns the per-value widgets; the document pane around them belongs in `document_ui`.

use super::*;

/// What the editor resolves property types against: the mapping file, and the
/// package's own resolver for the user-defined structs it declares. Without the
/// resolver, adding or defaulting a value of such a struct had no layout to size
/// it from, so the editor refused what a save would have accepted.
#[derive(Clone, Copy)]
pub(super) struct ChimpTypes<'a> {
    pub(super) usmap: &'a Usmap,
    pub(super) resolver: Option<&'a dyn blam_tags::iostore::object::archive::PackageResolver>,
}

/// Draw the selected export's editor. It edits the pane's draft, and returns
/// the draft as the edit to send whenever a value in it changed.
pub(super) fn draw_chimp_export_editor(
    ui: &mut Ui,
    document: &ChimpDocument,
    pane: &mut ChimpDocumentUi,
    types: ChimpTypes<'_>,
) -> Option<ChimpEdit> {
    let Some(export) = document.exports.get(pane.selected_export) else {
        ui.label("This package has no exports.");
        return None;
    };
    ui.heading(&export.object);
    ui.label(
        RichText::new(export.class.as_deref().unwrap_or("Unknown class")).color(subtle_dark()),
    );
    ui.add_space(6.0);
    let class = export.class.clone().unwrap_or_default();
    match &export.decoded {
        Ok(decoded) => match &decoded.block {
            ExportBlock::Reflected(_) => {
                ui.label(
                    RichText::new(
                        "Filled circle = editable scalar; outlined values are preserved read-only.",
                    )
                    .small()
                    .color(subtle_dark()),
                );
                ui.separator();
                let draft = chimp_property_draft(document, pane, decoded);
                let changed = crate::app::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let ExportBlock::Reflected(block) = &mut draft.decoded.block else {
                            return false;
                        };
                        draw_chimp_property_block(
                            ui,
                            block,
                            &class,
                            &mut draft.name_map,
                            types,
                            0,
                        )
                    })
                    .inner;
                changed.then(|| ChimpEdit::Properties {
                    export: draft.export,
                    decoded: draft.decoded.clone(),
                    name_map: draft.name_map.clone(),
                })
            }
            ExportBlock::NotSerialized => {
                ui.label("This class has no reflected property block.");
                ui.label("Its native payload is preserved byte-for-byte.");
                None
            }
            ExportBlock::Unreflected(block) => {
                ui.label("Reflection data for this class is not available.");
                ui.label(format!(
                    "{} untyped bytes are preserved byte-for-byte.",
                    block.rest.len()
                ));
                None
            }
        },
        Err(error) => {
            ui.colored_label(chimp_error_text(), error);
            ui.label("The raw export remains available for extraction and is never rewritten.");
            None
        }
    }
}

/// The pane's draft of the selected export, `decoded`, retaken if the
/// document has moved on since it was last taken.
fn chimp_property_draft<'a>(
    document: &ChimpDocument,
    pane: &'a mut ChimpDocumentUi,
    decoded: &Export,
) -> &'a mut ChimpPropertyDraft {
    let current = pane
        .property_draft
        .as_ref()
        .is_some_and(|draft| draft.export == pane.selected_export && draft.edits == document.edits);
    if !current {
        pane.property_draft = Some(ChimpPropertyDraft {
            export: pane.selected_export,
            edits: document.edits,
            decoded: decoded.clone(),
            name_map: document.header.name_map.clone(),
        });
    }
    pane.property_draft.as_mut().expect("just taken")
}

fn draw_chimp_property_block(
    ui: &mut Ui,
    block: &mut PropertyBlock,
    class: &str,
    names: &mut blam_tags::iostore::package::name_map::FNameMap,
    types: ChimpTypes<'_>,
    depth: usize,
) -> bool {
    let usmap = types.usmap;
    let mut changed = false;
    let existing: std::collections::BTreeSet<u32> = block
        .entries
        .iter()
        .filter_map(|entry| entry.slot.map(|slot| slot.index))
        .collect();
    // Flattened once for the block. Every row used to flatten the class's
    // whole schema chain again to find its own type, each frame.
    let schema = (!class.is_empty())
        .then(|| blam_tags::iostore::object::block::flattened_schema(class, usmap).ok())
        .flatten();
    if let Some(schema) = &schema {
        // Only the set difference each frame. Whether each slot has a default
        // to add is worked out when the menu is open: building every omitted
        // slot's default value, every frame, for every block drawn, was most
        // of what this cost.
        let omitted: Vec<(&str, u8, &PropertyType)> = schema
            .iter()
            .enumerate()
            .filter(|(index, _)| !existing.contains(&(*index as u32)))
            .map(|(_, (property, array_index, _))| {
                (&*property.name, *array_index, &property.ty)
            })
            .collect();
        if !omitted.is_empty() {
            let added = right_opening_menu_button(
                ui,
                format!("Add omitted property… ({})", omitted.len()),
                300.0,
                |ui| {
                    style_list_menu(ui);
                    ui.set_max_height(360.0);
                    let mut added = false;
                    crate::app::ScrollArea::vertical().show(ui, |ui| {
                        for &(name, array_index, ty) in &omitted {
                            let label = if array_index == 0 {
                                name.to_owned()
                            } else {
                                format!("{name}[{array_index}]")
                            };
                            let default = default_value_for_type_in_with(ty, usmap, false, types.resolver, names);
                            let hover = match &default {
                                Ok(_) => format!("{ty:?}"),
                                Err(error) => format!("{ty:?}\nNo default value to add: {error}"),
                            };
                            if ui.add_enabled(default.is_ok(), egui::Button::new(label)).on_hover_text(&hover).on_disabled_hover_text(&hover).clicked()
                                && let Ok(value) = default
                                && set_property_slot_with(block, class, name, array_index, value, usmap, types.resolver)
                                    .is_ok()
                            {
                                changed = true;
                                added = true;
                            }
                        }
                    });
                    added
                },
            )
            .inner
            .unwrap_or(false);
            if added {
                close_menu(ui);
            }
            ui.separator();
        }
    }
    for (index, entry) in block.entries.iter_mut().enumerate() {
        let id = ui.make_persistent_id((depth, index, entry.name.as_ref()));
        let declared = entry
            .slot
            .and_then(|slot| declared_slot_type(schema.as_deref()?, slot));
        let label = match entry.slot.map(|slot| slot.array_index) {
            Some(array_index) if array_index > 0 => {
                format!("{}[{array_index}]", entry.name)
            }
            _ => entry.name.to_string(),
        };
        ui.horizontal_top(|ui| {
            ui.set_min_height(24.0);
            ui.label(RichText::new(label).strong()).on_hover_text(
                declared
                    .map(|ty| format!("{ty:?}"))
                    .unwrap_or_else(|| "Native field without a USMAP slot".to_owned()),
            );
            changed |= chimp_property_value_cell(ui, |ui| {
                draw_chimp_value(ui, id, &mut entry.value, declared, names, types, depth)
            })
            .inner;
        });
        ui.separator();
    }
    changed
}

/// A slot's declared type in an already-flattened schema: the rule
/// `property_type_for_slot` applies, without flattening per call.
fn declared_slot_type<'u>(
    schema: &[(
        &'u blam_tags::iostore::object::usmap::UsmapProperty,
        u8,
        &'u str,
    )],
    slot: blam_tags::iostore::object::value::SchemaSlot,
) -> Option<&'u PropertyType> {
    let (property, array_index, _) = schema.get(slot.index as usize)?;
    (*array_index == slot.array_index).then_some(&property.ty)
}

/// Look an enum up by name. `Usmap` keeps enums in a list, and the property
/// editor did a linear search per enum-valued row, per frame. Hits are
/// checked against the list, so a stale position only costs the search.
fn usmap_enum<'u>(
    usmap: &'u Usmap,
    name: &str,
) -> Option<&'u blam_tags::iostore::object::usmap::UsmapEnum> {
    thread_local! {
        static POSITIONS: std::cell::RefCell<HashMap<String, usize>> =
            std::cell::RefCell::new(HashMap::new());
    }
    let cached = POSITIONS.with(|positions| positions.borrow().get(name).copied());
    if let Some(position) = cached
        && let Some(definition) = usmap.enums.get(position)
        && definition.name == name
    {
        return Some(definition);
    }
    let position = usmap.enums.iter().position(|item| item.name == name)?;
    POSITIONS.with(|positions| {
        positions.borrow_mut().insert(name.to_owned(), position);
    });
    usmap.enums.get(position)
}

fn chimp_property_value_cell<R>(
    ui: &mut Ui,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<R> {
    // `Ui::with_layout` inherits the parent's full remaining cross-axis size.
    // In a vertical ScrollArea that made one compact scalar editor consume the
    // entire viewport and then centered the widget inside it. Start each value
    // cell at one normal row instead; `allocate_ui_with_layout` still expands
    // when a nested struct or container genuinely needs additional height.
    let row_height = ui.spacing().interact_size.y.max(24.0);
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), row_height),
        egui::Layout::right_to_left(egui::Align::Min),
        add_contents,
    )
}

fn draw_chimp_value(
    ui: &mut Ui,
    id: egui::Id,
    value: &mut PropValue,
    declared: Option<&PropertyType>,
    names: &mut blam_tags::iostore::package::name_map::FNameMap,
    types: ChimpTypes<'_>,
    depth: usize,
) -> bool {
    let usmap = types.usmap;
    if let Some(PropertyType::Optional(inner)) = declared
        && !matches!(value, PropValue::Unset)
    {
        let mut changed = false;
        ui.horizontal(|ui| {
            if ui.small_button("Unset").clicked() {
                *value = PropValue::Unset;
                changed = true;
            } else {
                changed |= draw_chimp_value(
                    ui,
                    id.with("optional"),
                    value,
                    Some(inner),
                    names,
                    types,
                    depth,
                );
            }
        });
        return changed;
    }
    match value {
        PropValue::Bool(value) => ui.baboon_checkbox(value, "").changed(),
        PropValue::Int(value) => draw_chimp_integer(ui, id, value, declared, types),
        PropValue::Float(value) => drag_chimp_float(ui, value, ""),
        PropValue::Str(value) => {
            let mut text = value.to_string();
            let changed = ui
                .add(crate::app::ui_kit::singleline_text_edit(&mut text).id(id))
                .changed();
            if changed {
                value.set_text(text);
            }
            changed
        }
        PropValue::Name(value) => edit_chimp_fname(ui, id, value, names),
        PropValue::Object(value) => ui
            .add(egui::DragValue::new(value).prefix("Object "))
            .on_hover_text("FPackageIndex: negative = import, positive = export, zero = None")
            .changed(),
        PropValue::SoftObject(value) => {
            let mut changed = false;
            egui::CollapsingHeader::new("Soft object path")
                .id_salt(id)
                .show(ui, |ui| {
                    changed |= draw_chimp_fname(ui, id, "Package", &mut value.package, names);
                    changed |= draw_chimp_fname(ui, id, "Asset", &mut value.asset, names);
                    let mut sub_path = value.sub_path.to_string();
                    ui.horizontal(|ui| {
                        ui.label("Sub-path");
                        if ui.add(crate::app::ui_kit::singleline_text_edit(&mut sub_path)).changed() {
                            value.sub_path.set_text(sub_path);
                            changed = true;
                        }
                    });
                });
            changed
        }
        PropValue::Struct(block) => {
            let nested_class = match declared {
                Some(PropertyType::Struct(name)) => name.as_str(),
                _ => "",
            };
            egui::CollapsingHeader::new(format!("Struct ({} properties)", block.len()))
                .id_salt(id)
                .show(ui, |ui| {
                    draw_chimp_property_block(ui, block, nested_class, names, types, depth + 1)
                })
                .body_returned
                .unwrap_or(false)
        }
        PropValue::Array(values) => draw_chimp_sequence(
            ui,
            id,
            values,
            ChimpSequence {
                label: "Array",
                inner_type: declared.and_then(|ty| match ty {
                    PropertyType::Array(inner) => Some(inner.as_ref()),
                    _ => None,
                }),
                allow_duplicates: true,
            },
            names,
            types,
            depth,
        ),
        PropValue::Set(values) => draw_chimp_sequence(
            ui,
            id,
            values,
            ChimpSequence {
                label: "Set",
                inner_type: declared.and_then(|ty| match ty {
                    PropertyType::Set(inner) => Some(inner.as_ref()),
                    _ => None,
                }),
                allow_duplicates: false,
            },
            names,
            types,
            depth,
        ),
        PropValue::Map(values) => draw_chimp_map(ui, id, values, declared, names, types, depth),
        PropValue::WithRemovals { removals, inner } => {
            let removal_type = match declared {
                Some(PropertyType::Map(key, _)) | Some(PropertyType::Set(key)) => {
                    Some(key.as_ref())
                }
                _ => None,
            };
            let mut changed = false;
            egui::CollapsingHeader::new("Delta-serialized container")
                .id_salt(id)
                .show(ui, |ui| {
                    let mut replace_whole = matches!(removals, blam_tags::iostore::object::value::Removals::All);
                    if ui
                        .baboon_checkbox(&mut replace_whole, "Replace whole container")
                        .changed()
                    {
                        *removals = if replace_whole {
                            blam_tags::iostore::object::value::Removals::All
                        } else {
                            blam_tags::iostore::object::value::Removals::Keys(Vec::new())
                        };
                        changed = true;
                    }
                    if let blam_tags::iostore::object::value::Removals::Keys(removals) = removals {
                        changed |= draw_chimp_sequence(
                            ui,
                            id.with("removals"),
                            removals,
                            ChimpSequence {
                                label: "Removed values",
                                inner_type: removal_type,
                                allow_duplicates: true,
                            },
                            names,
                            types,
                            depth + 1,
                        );
                    }
                    changed |= draw_chimp_value(
                        ui,
                        id.with("inner"),
                        inner,
                        declared,
                        names,
                        types,
                        depth + 1,
                    );
                });
            changed
        }
        PropValue::Native(value) => draw_chimp_native(ui, id, value),
        PropValue::HandWritten(value) => {
            draw_chimp_hand_written(ui, id, value, names, types, depth)
        }
        PropValue::Delegate { object, function } => {
            let mut changed = false;
            egui::CollapsingHeader::new("Delegate")
                .id_salt(id)
                .show(ui, |ui| {
                    changed |= ui
                        .add(egui::DragValue::new(object).prefix("Object "))
                        .changed();
                    changed |= draw_chimp_fname(ui, id, "Function", function, names);
                });
            changed
        }
        PropValue::MulticastDelegate(values) => {
            draw_chimp_multicast_delegate(ui, id, values, names)
        }
        PropValue::FieldPath { path, owner } => {
            let mut changed = ui
                .add(egui::DragValue::new(owner).prefix("Owner "))
                .changed();
            egui::CollapsingHeader::new(format!("Field path ({} segments)", path.len()))
                .id_salt(id)
                .show(ui, |ui| {
                    let mut remove = None;
                    for (index, segment) in path.iter_mut().enumerate() {
                        ui.horizontal(|ui| {
                            changed |= draw_chimp_fname(ui, id, &format!("[{index}]"), segment, names);
                            if ui.small_button("−").clicked() {
                                remove = Some(index);
                            }
                        });
                    }
                    if let Some(index) = remove {
                        path.remove(index);
                        changed = true;
                    }
                    if ui.small_button("+ segment").clicked() {
                        path.push(blam_tags::iostore::object::edit::none_name(names));
                        changed = true;
                    }
                });
            changed
        }
        PropValue::Unset => {
            if let Some(PropertyType::Optional(inner)) = declared {
                // Asked before the click, as the omitted-property menu asks,
                // so a type with no default greys the button with the reason
                // rather than flashing it for the one frame of the click. The
                // names the trial interned go with it.
                let names_before = names.len();
                let unavailable = default_value_for_type_in_with(inner, usmap, false, types.resolver, names)
                    .err()
                    .map(|error| format!("No default value to set: {error}"));
                names.truncate(names_before);
                let response = ui.add_enabled(unavailable.is_none(), egui::Button::new("Set value"));
                if let Some(reason) = &unavailable {
                    let _ = response.on_disabled_hover_text(reason);
                } else if response.clicked()
                    && let Ok(default) = default_value_for_type_in_with(inner, usmap, false, types.resolver, names)
                {
                    *value = default;
                    return true;
                }
            } else {
                ui.label("Unset");
            }
            false
        }
        PropValue::Raw(bytes) => {
            ui.colored_label(
                chimp_raw_value_text(),
                format!("{} untyped bytes · preserved read-only", bytes.len()),
            );
            false
        }
    }
}

fn draw_chimp_fname(
    ui: &mut Ui,
    id: egui::Id,
    label: &str,
    value: &mut blam_tags::iostore::object::value::FName,
    names: &mut blam_tags::iostore::package::name_map::FNameMap,
) -> bool {
    ui.horizontal(|ui| {
        ui.label(label);
        // Keyed by the row, not by egui's widget counter: a counter id shifts
        // when an earlier row adds or removes a widget, and the box would
        // lose the draft held under it.
        edit_chimp_fname(ui, id.with(("chimp_fname", label)), value, names)
    })
    .inner
}

/// An FName text box that interns its name once, when the edit is committed.
///
/// Interning adds any name the package does not have yet to its name map, and
/// the map is written into the saved package. Interning per keystroke, as
/// this used to, left every prefix typed on the way ("R", "Ro", "Roc", …) in
/// the package for good. The text lives in egui memory while the box has
/// focus; leaving it commits, and Escape discards.
fn edit_chimp_fname(
    ui: &mut Ui,
    id: egui::Id,
    value: &mut blam_tags::iostore::object::value::FName,
    names: &mut blam_tags::iostore::package::name_map::FNameMap,
) -> bool {
    let draft_id = id.with("fname_draft");
    // One copy of the name per frame, for the box to edit; the draft, when
    // there is one, already is that copy.
    let draft = ui.data(|data| data.get_temp::<String>(draft_id));
    let had_draft = draft.is_some();
    let mut text = draft.unwrap_or_else(|| value.to_string());
    let response = ui.add(crate::app::ui_kit::singleline_text_edit(&mut text).id(id));
    if response.has_focus() {
        ui.data_mut(|data| data.insert_temp(draft_id, text));
        return false;
    }
    if had_draft {
        ui.data_mut(|data| data.remove::<String>(draft_id));
    }
    let cancelled = ui.input(|input| input.key_pressed(egui::Key::Escape));
    // Compared with the name only when the box has just been left, not on
    // every frame it is drawn.
    if !lost_focus_once(&response) || cancelled || text == value.to_string() {
        return false;
    }
    *value = blam_tags::iostore::object::edit::intern_name(names, &text);
    true
}

fn draw_chimp_fstr(
    ui: &mut Ui,
    label: &str,
    value: &mut blam_tags::iostore::object::value::FStr,
) -> bool {
    let mut text = value.to_string();
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.label(label);
        if ui.add(crate::app::ui_kit::singleline_text_edit(&mut text)).changed() {
            value.set_text(text);
            changed = true;
        }
    });
    changed
}

fn draw_chimp_integer(
    ui: &mut Ui,
    id: egui::Id,
    value: &mut i64,
    declared: Option<&PropertyType>,
    types: ChimpTypes<'_>,
) -> bool {
    let usmap = types.usmap;
    let ty = match declared {
        Some(PropertyType::Enum { inner, enum_name }) => {
            if let Some(definition) = usmap_enum(usmap, enum_name) {
                let selected = definition
                    .values
                    .iter()
                    .find(|(candidate, _)| *candidate == *value as u64)
                    .map(|(_, name)| name.as_str())
                    .unwrap_or("Unknown");
                let mut changed = false;
                crate::app::ui_kit::ValueComboBox::from_id_salt(id.with("enum"))
                    .selected_text(format!("{selected} ({})", *value as u64))
                    .show_ui(ui, |ui| {
                        for (candidate, name) in &definition.values {
                            if ui
                                .selectable_label(*value as u64 == *candidate, name)
                                .clicked()
                            {
                                *value = *candidate as i64;
                                changed = true;
                            }
                        }
                    });
                return changed;
            }
            Some(inner.as_ref())
        }
        Some(PropertyType::Byte {
            enum_name: Some(enum_name),
        }) => {
            if let Some(definition) = usmap_enum(usmap, enum_name) {
                let mut changed = false;
                crate::app::ui_kit::ValueComboBox::from_id_salt(id.with("enum"))
                    .selected_text(
                        definition
                            .values
                            .iter()
                            .find(|(candidate, _)| *candidate == *value as u64)
                            .map(|(_, name)| name.clone())
                            .unwrap_or_else(|| value.to_string()),
                    )
                    .show_ui(ui, |ui| {
                        for (candidate, name) in &definition.values {
                            if ui
                                .selectable_label(*value as u64 == *candidate, name)
                                .clicked()
                            {
                                *value = *candidate as i64;
                                changed = true;
                            }
                        }
                    });
                return changed;
            }
            declared
        }
        other => other,
    };
    match ty {
        // `u64` does not fit the `i64` the value is held in, so it is edited through
        // its bit pattern and left unclamped.
        Some(PropertyType::UInt64) => {
            let mut unsigned = *value as u64;
            let changed = ui.add(egui::DragValue::new(&mut unsigned)).changed();
            if changed {
                *value = unsigned as i64;
            }
            changed
        }
        declared => {
            let Some(bounds) = integer_bounds(declared) else {
                return ui.add(egui::DragValue::new(value)).changed();
            };
            let mut dragged = *value;
            let changed = ui.add(egui::DragValue::new(&mut dragged)).changed();
            if !changed {
                return false;
            }
            // Clamp what the user moved, and only that. The row used to pass
            // `.range(...)` to egui, which clamps the value it is *shown* with and
            // reports the clamp as an edit — so a stored -1 that the engine had read
            // back as 255 (the unsigned Int8 read, E03d-01) was rewritten to 127 and
            // marked the package dirty by drawing the row. A value outside its
            // declared width that nobody touches now round-trips as the file holds it.
            *value = dragged.clamp(bounds.0, bounds.1);
            true
        }
    }
}

/// The value range a declared integer type fits, `None` for anything that should
/// be edited free-hand.
///
/// `Byte` is unsigned — UE's `FByteProperty` really is a byte — while `Int8` and
/// `Int16` are signed at the same widths. That distinction is exactly what the
/// engine's reader had wrong, and the row's clamp turned the wrong read into a
/// wrong *write*.
fn integer_bounds(ty: Option<&PropertyType>) -> Option<(i64, i64)> {
    Some(match ty? {
        PropertyType::Int8 => (i8::MIN as i64, i8::MAX as i64),
        PropertyType::Int16 => (i16::MIN as i64, i16::MAX as i64),
        PropertyType::Int => (i32::MIN as i64, i32::MAX as i64),
        PropertyType::UInt16 => (0, u16::MAX as i64),
        PropertyType::UInt32 => (0, u32::MAX as i64),
        PropertyType::Byte { .. } => (0, u8::MAX as i64),
        _ => return None,
    })
}

#[derive(Clone, Copy)]
enum ChimpListAction {
    Remove(usize),
    Duplicate(usize),
    MoveUp(usize),
    MoveDown(usize),
}

fn draw_chimp_list<T: Clone>(
    ui: &mut Ui,
    id: egui::Id,
    label: &str,
    values: &mut Vec<T>,
    default: Option<T>,
    mut draw: impl FnMut(&mut Ui, usize, &mut T) -> bool,
) -> bool {
    let mut changed = false;
    egui::CollapsingHeader::new(format!("{label} ({})", values.len()))
        .id_salt(id)
        .show(ui, |ui| {
            let mut action = None;
            for (index, value) in values.iter_mut().enumerate() {
                ui.push_id(index, |ui| {
                    ui.horizontal_top(|ui| {
                        ui.label(format!("[{index}]"));
                        if ui.small_button("↑").clicked() {
                            action = Some(ChimpListAction::MoveUp(index));
                        }
                        if ui.small_button("↓").clicked() {
                            action = Some(ChimpListAction::MoveDown(index));
                        }
                        if ui.small_button("Duplicate").clicked() {
                            action = Some(ChimpListAction::Duplicate(index));
                        }
                        if ui.small_button("Remove").clicked() {
                            action = Some(ChimpListAction::Remove(index));
                        }
                    });
                    changed |= draw(ui, index, value);
                    ui.separator();
                });
            }
            if let Some(default) = default
                && ui.small_button("+ Add").clicked()
            {
                values.push(default);
                changed = true;
            }
            match action {
                Some(ChimpListAction::Remove(index)) => {
                    values.remove(index);
                    changed = true;
                }
                Some(ChimpListAction::Duplicate(index)) => {
                    values.insert(index + 1, values[index].clone());
                    changed = true;
                }
                Some(ChimpListAction::MoveUp(index)) if index > 0 => {
                    values.swap(index, index - 1);
                    changed = true;
                }
                Some(ChimpListAction::MoveDown(index)) if index + 1 < values.len() => {
                    values.swap(index, index + 1);
                    changed = true;
                }
                _ => {}
            }
        });
    changed
}

/// What kind of list [`draw_chimp_sequence`] edits: an array, a set, or a
/// delta container's removals.
#[derive(Clone, Copy)]
struct ChimpSequence<'a> {
    label: &'a str,
    /// The declared element type, which a new element is defaulted from.
    inner_type: Option<&'a PropertyType>,
    /// False for a set: an edit that makes two elements equal is refused.
    allow_duplicates: bool,
}

fn draw_chimp_sequence(
    ui: &mut Ui,
    id: egui::Id,
    values: &mut Vec<PropValue>,
    sequence: ChimpSequence<'_>,
    names: &mut blam_tags::iostore::package::name_map::FNameMap,
    types: ChimpTypes<'_>,
    depth: usize,
) -> bool {
    let ChimpSequence { label, inner_type, allow_duplicates } = sequence;
    let usmap = types.usmap;
    // An element is inside a container: an enum there is an FName, not the raw
    // integer it is at the top of a block, and a default built for the top was
    // one the writer refuses.
    let default = inner_type.and_then(|ty| default_value_for_type_in_with(ty, usmap, true, types.resolver, names).ok());
    // Kept only for a set, which may have to put an edit back. An array
    // allows duplicates, and copying it every frame was copying for nothing.
    let before = (!allow_duplicates).then(|| values.clone());
    // A refused edit may already have interned an FName it typed; those names
    // go with it, or the next accepted edit writes them into the package.
    let names_before = names.len();
    let mut changed = draw_chimp_list(ui, id, label, values, default, |ui, index, value| {
        draw_chimp_value(
            ui,
            id.with(index),
            value,
            inner_type,
            names,
            types,
            depth + 1,
        )
    });
    // Only an edit can introduce a duplicate, so the quadratic scan runs on
    // the frame something changed rather than every frame.
    let mut refused = None;
    if changed && let Some(before) = before {
        let mut duplicate = false;
        for left in 0..values.len() {
            duplicate |= values[left + 1..]
                .iter()
                .any(|right| values[left].semantic_eq(right));
        }
        if duplicate {
            *values = before;
            names.truncate(names_before);
            changed = false;
            refused = Some("Sets cannot contain duplicate values.");
        }
    }
    chimp_row_refusal(ui, id, refused, changed);
    changed
}

/// Show why the row's last edit was refused until the next accepted one.
/// Drawn on the refusing frame only, the message was gone before anyone
/// could read it, and "+ Add" seemed to do nothing.
fn chimp_row_refusal(ui: &mut Ui, id: egui::Id, refused: Option<&'static str>, changed: bool) {
    let key = id.with("chimp_row_refusal");
    if let Some(message) = refused {
        ui.data_mut(|data| data.insert_temp(key, message));
    } else if changed {
        ui.data_mut(|data| data.remove::<&'static str>(key));
    }
    if let Some(message) = ui.data(|data| data.get_temp::<&'static str>(key)) {
        ui.colored_label(chimp_error_text(), message);
    }
}

fn draw_chimp_map(
    ui: &mut Ui,
    id: egui::Id,
    values: &mut Vec<(PropValue, PropValue)>,
    declared: Option<&PropertyType>,
    names: &mut blam_tags::iostore::package::name_map::FNameMap,
    types: ChimpTypes<'_>,
    depth: usize,
) -> bool {
    let usmap = types.usmap;
    let (key_type, value_type) = match declared {
        Some(PropertyType::Map(key, value)) => (Some(key.as_ref()), Some(value.as_ref())),
        _ => (None, None),
    };
    let default = key_type
        .and_then(|key| default_value_for_type_in_with(key, usmap, true, types.resolver, names).ok())
        .zip(value_type.and_then(|value| default_value_for_type_in_with(value, usmap, true, types.resolver, names).ok()));
    let before = values.clone();
    // As for sets: names a refused edit interned are dropped with it.
    let names_before = names.len();
    let mut changed = draw_chimp_list(ui, id, "Map", values, default, |ui, index, pair| {
        let mut changed = false;
        ui.label(RichText::new("Key").strong());
        changed |= draw_chimp_value(
            ui,
            id.with((index, "key")),
            &mut pair.0,
            key_type,
            names,
            types,
            depth + 1,
        );
        ui.label(RichText::new("Value").strong());
        changed |= draw_chimp_value(
            ui,
            id.with((index, "value")),
            &mut pair.1,
            value_type,
            names,
            types,
            depth + 1,
        );
        changed
    });
    // As for sets: only an edit can introduce a duplicate key.
    let mut duplicate = false;
    if changed {
        for left in 0..values.len() {
            duplicate |= values[left + 1..]
                .iter()
                .any(|right| values[left].0.semantic_eq(&right.0));
        }
    }
    if duplicate {
        *values = before;
        names.truncate(names_before);
        changed = false;
    }
    chimp_row_refusal(ui, id, duplicate.then_some("Maps cannot contain duplicate keys."), changed);
    changed
}

fn draw_chimp_multicast_delegate(
    ui: &mut Ui,
    id: egui::Id,
    values: &mut Vec<(i32, blam_tags::iostore::object::value::FName)>,
    names: &mut blam_tags::iostore::package::name_map::FNameMap,
) -> bool {
    draw_chimp_list(
        ui,
        id,
        "Multicast delegate",
        values,
        Some((0, blam_tags::iostore::object::edit::none_name(names))),
        |ui, index, (object, function)| {
            let mut changed = ui
                .add(egui::DragValue::new(object).prefix("Object "))
                .changed();
            changed |= draw_chimp_fname(ui, id.with(("delegate", index)), "Function", function, names);
            changed
        },
    )
}

/// A float's drag box, or for a NaN or an infinity, its value as text and a
/// button to set it. A `DragValue` clamps a NaN to an infinity every time it
/// is drawn and reports that as an edit, so just viewing such a value used to
/// rewrite it and mark the package modified.
fn drag_chimp_float<T: egui::emath::Numeric>(ui: &mut Ui, value: &mut T, prefix: &str) -> bool {
    if !value.to_f64().is_finite() {
        let mut changed = false;
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("{prefix}{}", value.to_f64())).monospace());
            if ui.small_button("Set to 0").clicked() {
                *value = T::from_f64(0.0);
                changed = true;
            }
        });
        return changed;
    }
    ui.add(egui::DragValue::new(value).speed(0.01).prefix(prefix)).changed()
}

fn draw_chimp_f64_values(ui: &mut Ui, values: &mut [f64]) -> bool {
    let mut changed = false;
    ui.horizontal_wrapped(|ui| {
        for (index, value) in values.iter_mut().enumerate() {
            changed |= drag_chimp_float(ui, value, &format!("{index}: "));
        }
    });
    changed
}

fn draw_chimp_f32_values(ui: &mut Ui, values: &mut [f32]) -> bool {
    let mut changed = false;
    ui.horizontal_wrapped(|ui| {
        for (index, value) in values.iter_mut().enumerate() {
            changed |= drag_chimp_float(ui, value, &format!("{index}: "));
        }
    });
    changed
}

fn draw_chimp_i64_values(ui: &mut Ui, values: &mut [i64]) -> bool {
    let mut changed = false;
    ui.horizontal_wrapped(|ui| {
        for (index, value) in values.iter_mut().enumerate() {
            changed |= ui
                .add(egui::DragValue::new(value).prefix(format!("{index}: ")))
                .changed();
        }
    });
    changed
}


fn draw_chimp_native(ui: &mut Ui, id: egui::Id, value: &mut NativeStruct) -> bool {
    let mut changed = false;
    egui::CollapsingHeader::new("Native struct")
        .id_salt(id)
        .show(ui, |ui| {
            changed |= match value {
                NativeStruct::Vec3d(values) => draw_chimp_f64_values(ui, values),
                NativeStruct::Vec4d(values) => draw_chimp_f64_values(ui, values),
                NativeStruct::Vec2d(values) => draw_chimp_f64_values(ui, values),
                NativeStruct::TwoVec3d(values) => draw_chimp_f64_values(ui, values),
                NativeStruct::Vec3f(values) => draw_chimp_f32_values(ui, values),
                NativeStruct::Vec2f(values) => draw_chimp_f32_values(ui, values),
                NativeStruct::Mat4f(values) => draw_chimp_f32_values(ui, values),
                NativeStruct::LinearColor(values) => draw_chimp_f32_values(ui, values),
                NativeStruct::Mat4d(values) => draw_chimp_f64_values(ui, values.as_mut()),
                NativeStruct::Ints(values) => draw_chimp_i64_values(ui, values),
                NativeStruct::Guid(values) => {
                    let mut changed = false;
                    ui.horizontal_wrapped(|ui| {
                        for (index, value) in values.iter_mut().enumerate() {
                            changed |= ui
                                .add(egui::DragValue::new(value).prefix(format!("{index}: ")))
                                .changed();
                        }
                    });
                    changed
                }
                NativeStruct::Color(values) => {
                    let mut changed = false;
                    for (label, value) in ["B", "G", "R", "A"].into_iter().zip(values) {
                        changed |= ui
                            .add(egui::DragValue::new(value).prefix(format!("{label}: ")))
                            .changed();
                    }
                    changed
                }
                NativeStruct::Box3d { min, max, is_valid } => {
                    ui.label("Minimum");
                    let mut changed = draw_chimp_f64_values(ui, min);
                    ui.label("Maximum");
                    changed |= draw_chimp_f64_values(ui, max);
                    changed |= ui
                        .add(egui::DragValue::new(is_valid).prefix("Valid: "))
                        .changed();
                    changed
                }
                NativeStruct::RichCurveKey {
                    interp_mode,
                    tangent_mode,
                    tangent_weight_mode,
                    values,
                } => {
                    let mut changed = ui
                        .add(egui::DragValue::new(interp_mode).prefix("Interpolation: "))
                        .changed();
                    changed |= ui
                        .add(egui::DragValue::new(tangent_mode).prefix("Tangent: "))
                        .changed();
                    changed |= ui
                        .add(egui::DragValue::new(tangent_weight_mode).prefix("Weight: "))
                        .changed();
                    changed |= draw_chimp_f32_values(ui, values);
                    changed
                }
                NativeStruct::FontCharacter {
                    start_u,
                    start_v,
                    size_u,
                    size_v,
                    texture_index,
                    vertical_offset,
                } => {
                    let mut changed = false;
                    for (label, value) in [
                        ("Start U", start_u),
                        ("Start V", start_v),
                        ("Size U", size_u),
                        ("Size V", size_v),
                        ("Vertical offset", vertical_offset),
                    ] {
                        changed |= ui
                            .add(egui::DragValue::new(value).prefix(format!("{label}: ")))
                            .changed();
                    }
                    changed |= ui
                        .add(egui::DragValue::new(texture_index).prefix("Texture: "))
                        .changed();
                    changed
                }
                NativeStruct::PackedBits(value) => ui
                    .add(egui::DragValue::new(value).prefix("Bits: "))
                    .changed(),
                NativeStruct::I32(value) => ui.add(egui::DragValue::new(value)).changed(),
                NativeStruct::I64(value) => ui.add(egui::DragValue::new(value)).changed(),
                NativeStruct::FrameRange {
                    lower_kind,
                    lower,
                    upper_kind,
                    upper,
                } => {
                    let mut changed = ui
                        .add(egui::DragValue::new(lower_kind).prefix("Lower kind: "))
                        .changed();
                    changed |= ui
                        .add(egui::DragValue::new(lower).prefix("Lower: "))
                        .changed();
                    changed |= ui
                        .add(egui::DragValue::new(upper_kind).prefix("Upper kind: "))
                        .changed();
                    changed |= ui
                        .add(egui::DragValue::new(upper).prefix("Upper: "))
                        .changed();
                    changed
                }
                NativeStruct::EvaluationKey(values) => {
                    let mut changed = false;
                    for (label, value) in ["Sequence", "Track", "Section"].into_iter().zip(values) {
                        changed |= ui
                            .add(egui::DragValue::new(value).prefix(format!("{label}: ")))
                            .changed();
                    }
                    changed
                }
                NativeStruct::PerPlatform { cooked, value } => {
                    let mut changed = ui.baboon_checkbox(cooked, "Cooked").changed();
                    changed |= match value {
                        PerPlatformValue::Int(value) => {
                            ui.add(egui::DragValue::new(value)).changed()
                        }
                        PerPlatformValue::Float(value) => {
                            drag_chimp_float(ui, value, "")
                        }
                        PerPlatformValue::Bool(value) => ui.baboon_checkbox(value, "Value").changed(),
                        PerPlatformValue::FrameRate(numerator, denominator) => {
                            let mut inner = ui
                                .add(egui::DragValue::new(numerator).prefix("Numerator: "))
                                .changed();
                            inner |= ui
                                .add(egui::DragValue::new(denominator).prefix("Denominator: "))
                                .changed();
                            inner
                        }
                    };
                    changed
                }
                NativeStruct::EmptySerializer => {
                    ui.label("No serialized fields");
                    false
                }
            };
        });
    changed
}

fn draw_chimp_optional_f32(ui: &mut Ui, label: &str, value: &mut Option<f32>) -> bool {
    let mut present = value.is_some();
    let mut changed = ui.baboon_checkbox(&mut present, label).changed();
    if present && value.is_none() {
        *value = Some(0.0);
    } else if !present {
        *value = None;
    }
    if let Some(value) = value {
        changed |= drag_chimp_float(ui, value, "");
    }
    changed
}

fn draw_chimp_optional_i32(ui: &mut Ui, label: &str, value: &mut Option<i32>) -> bool {
    let mut present = value.is_some();
    let mut changed = ui.baboon_checkbox(&mut present, label).changed();
    if present && value.is_none() {
        *value = Some(0);
    } else if !present {
        *value = None;
    }
    if let Some(value) = value {
        changed |= ui.add(egui::DragValue::new(value)).changed();
    }
    changed
}

fn draw_chimp_optional_u64(ui: &mut Ui, label: &str, value: &mut Option<u64>) -> bool {
    let mut present = value.is_some();
    let mut changed = ui.baboon_checkbox(&mut present, label).changed();
    if present && value.is_none() {
        *value = Some(0);
    } else if !present {
        *value = None;
    }
    if let Some(value) = value {
        changed |= ui.add(egui::DragValue::new(value)).changed();
    }
    changed
}

fn draw_chimp_tree_entry(ui: &mut Ui, value: &mut chimp_hw::TreeEntry) -> bool {
    let mut changed = ui
        .add(egui::DragValue::new(&mut value.start).prefix("Start: "))
        .changed();
    changed |= ui
        .add(egui::DragValue::new(&mut value.size).prefix("Size: "))
        .changed();
    changed |= ui
        .add(egui::DragValue::new(&mut value.capacity).prefix("Capacity: "))
        .changed();
    changed
}

fn draw_chimp_tree_node(ui: &mut Ui, value: &mut chimp_hw::TreeNode) -> bool {
    let mut changed = false;
    changed |= ui
        .add(egui::DragValue::new(&mut value.range_lower_kind).prefix("Lower kind: "))
        .changed();
    changed |= ui
        .add(egui::DragValue::new(&mut value.range_lower).prefix("Lower: "))
        .changed();
    changed |= ui
        .add(egui::DragValue::new(&mut value.range_upper_kind).prefix("Upper kind: "))
        .changed();
    changed |= ui
        .add(egui::DragValue::new(&mut value.range_upper).prefix("Upper: "))
        .changed();
    for (label, item) in [
        ("Parent children", &mut value.parent_children_handle),
        ("Parent index", &mut value.parent_index),
        ("Children id", &mut value.children_id),
        ("Data id", &mut value.data_id),
    ] {
        changed |= ui
            .add(egui::DragValue::new(item).prefix(format!("{label}: ")))
            .changed();
    }
    changed
}

/// A value that decides how the fields after it are read, shown rather than
/// edited. The writer writes such a byte as given and the fields as they
/// are, so changing it alone wrote a package that reads back as something
/// else, or not at all.
fn draw_chimp_discriminant(ui: &mut Ui, label: &str, value: impl std::fmt::Display) {
    ui.label(format!("{label}: {value}"))
        .on_hover_text("Decides the shape of the fields below, so it is kept as it was read.");
}

/// How many counts a shader value of `dimension` carries: Scalar 0,
/// Vector 1, Matrix 2, as the reader reads them.
fn shader_dimension_counts(dimension: u8) -> usize {
    match dimension {
        1 => 1,
        2 => 2,
        _ => 0,
    }
}

/// Set a font's face asset, keeping the inline face the reader expects:
/// one exactly when the asset is 0.
fn set_chimp_font_face_asset(font: &mut chimp_hw::FontData, asset: i32) {
    font.font_face_asset = asset;
    if asset != 0 {
        font.inline_face = None;
    } else if font.inline_face.is_none() {
        font.inline_face = Some(chimp_hw::InlineFontFace {
            filename: Default::default(),
            hinting: 0,
            loading_policy: 0,
        });
    }
}

/// The custom date pattern an `AsDateTime` text reads: one exactly when its
/// kind is 9 (date and time) and its date style is 5 (custom).
fn settle_chimp_date_pattern(
    kind: i8,
    date_style: i8,
    pattern: &mut Option<blam_tags::iostore::object::value::FStr>,
) {
    let wanted = kind == 9 && date_style == 5;
    if wanted && pattern.is_none() {
        *pattern = Some(Default::default());
    } else if !wanted {
        *pattern = None;
    }
}

/// The struct kind of a shader value type: the one whose body is a struct.
const SHADER_STRUCT_KIND: u8 = 4;

fn draw_chimp_shader_value(
    ui: &mut Ui,
    id: egui::Id,
    value: &mut chimp_hw::ShaderValueType,
    names: &mut blam_tags::iostore::package::name_map::FNameMap,
) -> bool {
    // The struct kind picks a struct body and every other kind a dimension
    // body, so a struct stays a struct and nothing else may become one.
    let mut changed = match value.body {
        chimp_hw::ShaderValueTypeBody::Struct { .. } => {
            draw_chimp_discriminant(ui, "Kind", value.kind);
            false
        }
        chimp_hw::ShaderValueTypeBody::Dimension { .. } => {
            let before = value.kind;
            let edited = ui.add(egui::DragValue::new(&mut value.kind).prefix("Kind: ")).changed();
            if value.kind == SHADER_STRUCT_KIND {
                value.kind = before;
            }
            edited && value.kind != before
        }
    };
    changed |= ui
        .baboon_checkbox(&mut value.is_dynamic_array, "Dynamic array")
        .changed();
    match &mut value.body {
        chimp_hw::ShaderValueTypeBody::Struct { name, elements } => {
            changed |= draw_chimp_fname(ui, id, "Struct", name, names);
            changed |= draw_chimp_list(
                ui,
                id.with("elements"),
                "Elements",
                elements,
                None,
                |ui, index, (name, value)| {
                    let mut item_changed = draw_chimp_fname(ui, id.with(("element", index)), "Name", name, names);
                    item_changed |=
                        draw_chimp_shader_value(ui, id.with(("element", index)), value, names);
                    item_changed
                },
            );
        }
        chimp_hw::ShaderValueTypeBody::Dimension { dimension, counts } => {
            // The dimension says how many counts are read back, so changing
            // it resizes them, and they are not added or removed on their own.
            // Kept to Scalar, Vector and Matrix once edited; not clamped by
            // the widget, which would rewrite an unusual read value on view.
            if ui.add(egui::DragValue::new(dimension).prefix("Dimension: ")).changed() {
                *dimension = (*dimension).min(2);
                counts.resize(shader_dimension_counts(*dimension), 0);
                changed = true;
            }
            ui.horizontal_wrapped(|ui| {
                for (index, count) in counts.iter_mut().enumerate() {
                    changed |= ui.add(egui::DragValue::new(count).prefix(format!("{index}: "))).changed();
                }
            });
        }
    }
    changed
}

fn draw_chimp_text_argument(
    ui: &mut Ui,
    id: egui::Id,
    value: &mut chimp_hw::TextFormatArgument,
    names: &mut blam_tags::iostore::package::name_map::FNameMap,
) -> bool {
    match value {
        chimp_hw::TextFormatArgument::Int(value) => ui.add(egui::DragValue::new(value)).changed(),
        chimp_hw::TextFormatArgument::UInt(value) | chimp_hw::TextFormatArgument::Gender(value) => {
            ui.add(egui::DragValue::new(value)).changed()
        }
        chimp_hw::TextFormatArgument::Float(value) => {
            drag_chimp_float(ui, value, "")
        }
        chimp_hw::TextFormatArgument::Double(value) => {
            drag_chimp_float(ui, value, "")
        }
        chimp_hw::TextFormatArgument::Text(value) => {
            draw_chimp_text(ui, id.with("text"), value, names)
        }
    }
}

fn draw_chimp_text(
    ui: &mut Ui,
    id: egui::Id,
    value: &mut chimp_hw::TextValue,
    names: &mut blam_tags::iostore::package::name_map::FNameMap,
) -> bool {
    let mut changed = ui
        .add(egui::DragValue::new(&mut value.flags).prefix("Flags: "))
        .changed();
    match &mut value.history {
        chimp_hw::TextHistory::None { culture_invariant } => {
            let mut present = culture_invariant.is_some();
            if ui
                .baboon_checkbox(&mut present, "Culture-invariant string")
                .changed()
            {
                *culture_invariant = present.then(Default::default);
                changed = true;
            }
            if let Some(text) = culture_invariant {
                changed |= draw_chimp_fstr(ui, "Value", text);
            }
        }
        chimp_hw::TextHistory::Base {
            namespace,
            key,
            source,
        } => {
            changed |= draw_chimp_fstr(ui, "Namespace", namespace);
            changed |= draw_chimp_fstr(ui, "Key", key);
            changed |= draw_chimp_fstr(ui, "Source", source);
        }
        chimp_hw::TextHistory::StringTableEntry { table_id, key } => {
            changed |= draw_chimp_fname(ui, id, "Table", table_id, names);
            changed |= draw_chimp_fstr(ui, "Key", key);
        }
        chimp_hw::TextHistory::OrderedFormat {
            source_fmt,
            arguments,
        } => {
            changed |= draw_chimp_text(ui, id.with("source"), source_fmt, names);
            changed |= draw_chimp_list(
                ui,
                id.with("args"),
                "Arguments",
                arguments,
                None,
                |ui, index, argument| draw_chimp_text_argument(ui, id.with(index), argument, names),
            );
        }
        chimp_hw::TextHistory::NamedFormat {
            kind,
            source_fmt,
            arguments,
        } => {
            draw_chimp_discriminant(ui, "Kind", *kind);
            changed |= draw_chimp_text(ui, id.with("source"), source_fmt, names);
            changed |= draw_chimp_list(
                ui,
                id.with("args"),
                "Arguments",
                arguments,
                None,
                |ui, index, (name, argument)| {
                    let mut item_changed = draw_chimp_fstr(ui, "Name", name);
                    item_changed |= draw_chimp_text_argument(ui, id.with(index), argument, names);
                    item_changed
                },
            );
        }
        chimp_hw::TextHistory::AsNumber {
            kind,
            currency_code,
            source_value,
            options,
            target_culture,
        } => {
            draw_chimp_discriminant(ui, "Kind", *kind);
            if let Some(currency) = currency_code {
                changed |= draw_chimp_fstr(ui, "Currency", currency);
            }
            changed |= draw_chimp_text_argument(ui, id.with("value"), source_value, names);
            if let Some(options) = options {
                changed |= ui
                    .baboon_checkbox(&mut options.always_sign, "Always sign")
                    .changed();
                changed |= ui
                    .baboon_checkbox(&mut options.use_grouping, "Use grouping")
                    .changed();
                changed |= ui
                    .add(egui::DragValue::new(&mut options.rounding_mode).prefix("Rounding: "))
                    .changed();
                for (label, field) in [
                    ("Minimum integral", &mut options.minimum_integral_digits),
                    ("Maximum integral", &mut options.maximum_integral_digits),
                    ("Minimum fractional", &mut options.minimum_fractional_digits),
                    ("Maximum fractional", &mut options.maximum_fractional_digits),
                ] {
                    changed |= ui
                        .add(egui::DragValue::new(field).prefix(format!("{label}: ")))
                        .changed();
                }
            }
            changed |= draw_chimp_fstr(ui, "Culture", target_culture);
        }
        chimp_hw::TextHistory::AsDateTime {
            kind,
            source_date_time,
            date_style,
            time_style,
            custom_pattern,
            time_zone,
            target_culture,
        } => {
            draw_chimp_discriminant(ui, "Kind", *kind);
            changed |= ui
                .add(egui::DragValue::new(source_date_time).prefix("Ticks: "))
                .changed();
            // The kind decides which styles are read (a date style unless it
            // is a time, a time style unless it is a date), so they are not
            // added or removed here; only their values change.
            if let Some(style) = date_style
                && ui.add(egui::DragValue::new(style).prefix("Date style: ")).changed() {
                    settle_chimp_date_pattern(*kind, *style, custom_pattern);
                    changed = true;
                }
            if let Some(style) = time_style {
                changed |= ui.add(egui::DragValue::new(style).prefix("Time style: ")).changed();
            }
            if let Some(pattern) = custom_pattern {
                changed |= draw_chimp_fstr(ui, "Pattern", pattern);
            }
            changed |= draw_chimp_fstr(ui, "Time zone", time_zone);
            changed |= draw_chimp_fstr(ui, "Culture", target_culture);
        }
        chimp_hw::TextHistory::Transform {
            source_text,
            transform_type,
        } => {
            changed |= draw_chimp_text(ui, id.with("source"), source_text, names);
            changed |= ui
                .add(egui::DragValue::new(transform_type).prefix("Transform: "))
                .changed();
        }
        chimp_hw::TextHistory::TextGenerator {
            generator_type_id,
            contents,
        } => {
            changed |= draw_chimp_fname(ui, id, "Generator", generator_type_id, names);
            ui.label(match contents {
                Some(bytes) => format!("{} generator bytes · preserved read-only", bytes.len()),
                None => "No generator payload".to_owned(),
            });
        }
    }
    changed
}

fn draw_chimp_sampler(
    ui: &mut Ui,
    id: egui::Id,
    value: &mut chimp_hw::WeightedRandomSampler,
) -> bool {
    let mut changed = draw_chimp_list(
        ui,
        id.with("prob"),
        "Probabilities",
        &mut value.prob,
        Some(0.0),
        |ui, _, value| drag_chimp_float(ui, value, ""),
    );
    changed |= draw_chimp_list(
        ui,
        id.with("alias"),
        "Aliases",
        &mut value.alias,
        Some(0),
        |ui, _, value| ui.add(egui::DragValue::new(value)).changed(),
    );
    changed |= ui
        .add(egui::DragValue::new(&mut value.total_weight).prefix("Total weight: "))
        .changed();
    changed
}

fn draw_chimp_hand_written(
    ui: &mut Ui,
    id: egui::Id,
    value: &mut chimp_hw::HandWritten,
    names: &mut blam_tags::iostore::package::name_map::FNameMap,
    types: ChimpTypes<'_>,
    depth: usize,
) -> bool {
    let mut changed = false;
    egui::CollapsingHeader::new("Typed Unreal structure")
        .id_salt(id)
        .show(ui, |ui| {
            changed |= match value {
                chimp_hw::HandWritten::MaterialLayersTree(value) => {
                    let mut inner = draw_chimp_list(
                        ui,
                        id.with("nodes"),
                        "Nodes",
                        &mut value.nodes,
                        Some([0; 4]),
                        |ui, _, values| {
                            let mut changed = false;
                            for value in values {
                                changed |= ui.add(egui::DragValue::new(value)).changed();
                            }
                            changed
                        },
                    );
                    inner |= draw_chimp_list(
                        ui,
                        id.with("payloads"),
                        "Payloads",
                        &mut value.payloads,
                        Some([0; 2]),
                        |ui, _, values| {
                            // Every box is drawn: no short-circuit.
                            let mut changed = false;
                            for value in values.iter_mut() {
                                changed |= ui.add(egui::DragValue::new(value)).changed();
                            }
                            changed
                        },
                    );
                    inner |= ui
                        .add(egui::DragValue::new(&mut value.root).prefix("Root: "))
                        .changed();
                    inner
                }
                chimp_hw::HandWritten::MovieSceneInlineValue(value) => {
                    let mut inner = draw_chimp_fstr(ui, "Type", &mut value.type_name);
                    // The struct the engine decoded the payload as (the type's
                    // leaf), which is what its schema is looked up by.
                    let class = value.payload_struct().unwrap_or_default().to_owned();
                    if let Some(payload) = &mut value.payload {
                        inner |=
                            draw_chimp_property_block(ui, payload, &class, names, types, depth + 1);
                    }
                    inner
                }
                chimp_hw::HandWritten::EvaluationTree(value) => {
                    let mut inner = draw_chimp_tree_node(ui, &mut value.root);
                    inner |= draw_chimp_list(
                        ui,
                        id.with("child_entries"),
                        "Child entries",
                        &mut value.child_entries,
                        Some(chimp_hw::TreeEntry {
                            start: 0,
                            size: 0,
                            capacity: 0,
                        }),
                        |ui, _, value| draw_chimp_tree_entry(ui, value),
                    );
                    inner |= draw_chimp_list(
                        ui,
                        id.with("child_nodes"),
                        "Child nodes",
                        &mut value.child_nodes,
                        None,
                        |ui, _, value| draw_chimp_tree_node(ui, value),
                    );
                    inner |= draw_chimp_list(
                        ui,
                        id.with("data_entries"),
                        "Data entries",
                        &mut value.data_entries,
                        Some(chimp_hw::TreeEntry {
                            start: 0,
                            size: 0,
                            capacity: 0,
                        }),
                        |ui, _, value| draw_chimp_tree_entry(ui, value),
                    );
                    inner |= draw_chimp_list(
                        ui,
                        id.with("items"),
                        "Items",
                        &mut value.items,
                        None,
                        |ui, _, value| match value {
                            chimp_hw::TreeItem::EntityAndMetaDataIndex { entity, meta_data } => {
                                ui.add(egui::DragValue::new(entity).prefix("Entity: "))
                                    .changed()
                                    | ui.add(egui::DragValue::new(meta_data).prefix("Metadata: "))
                                        .changed()
                            }
                            chimp_hw::TreeItem::SubSequence { sequence_id, flags } => {
                                ui.add(egui::DragValue::new(sequence_id).prefix("Sequence: "))
                                    .changed()
                                    | ui.add(egui::DragValue::new(flags).prefix("Flags: "))
                                        .changed()
                            }
                        },
                    );
                    inner
                }
                chimp_hw::HandWritten::ShaderValueType(value) => {
                    draw_chimp_shader_value(ui, id, value, names)
                }
                chimp_hw::HandWritten::PerQualityLevel(value) => {
                    let mut inner = ui.baboon_checkbox(&mut value.cooked, "Cooked").changed();
                    inner |= ui
                        .add(egui::DragValue::new(&mut value.default_bits).prefix("Default bits: "))
                        .changed();
                    inner |= draw_chimp_list(
                        ui,
                        id.with("overrides"),
                        "Overrides",
                        &mut value.overrides,
                        Some((0, 0)),
                        |ui, _, (quality, bits)| {
                            ui.add(egui::DragValue::new(quality).prefix("Quality: "))
                                .changed()
                                | ui.add(egui::DragValue::new(bits).prefix("Bits: "))
                                    .changed()
                        },
                    );
                    inner
                }
                chimp_hw::HandWritten::FontData(value) => {
                    // A face asset of 0 is what says an inline face follows,
                    // so the face comes and goes with it.
                    let mut asset = value.font_face_asset;
                    let mut inner = ui
                        .add(egui::DragValue::new(&mut asset).prefix("Face asset: "))
                        .changed();
                    if inner {
                        set_chimp_font_face_asset(value, asset);
                    }
                    if let Some(face) = &mut value.inline_face {
                        ui.label("Inline face");
                        inner |= draw_chimp_fstr(ui, "Filename", &mut face.filename);
                        inner |= ui
                            .add(egui::DragValue::new(&mut face.hinting).prefix("Hinting: "))
                            .changed();
                        inner |= ui
                            .add(egui::DragValue::new(&mut face.loading_policy).prefix("Loading: "))
                            .changed();
                    }
                    inner |= ui
                        .add(egui::DragValue::new(&mut value.sub_face_index).prefix("Sub-face: "))
                        .changed();
                    inner
                }
                chimp_hw::HandWritten::MaterialOverrideNanite(value) => {
                    // Only a cooked value carries an override material, so the
                    // one follows the other.
                    let mut inner = draw_chimp_optional_i32(
                        ui,
                        "Override material (cooked)",
                        &mut value.override_material,
                    );
                    value.cooked = value.override_material.is_some();
                    inner |= draw_chimp_property_block(
                        ui,
                        &mut value.properties,
                        "MaterialOverrideNanite",
                        names,
                        types,
                        depth + 1,
                    );
                    inner
                }
                chimp_hw::HandWritten::TimeWarpVariant(value) => {
                    // The struct the kind's payload was decoded as.
                    let class = value.payload_struct().unwrap_or_default();
                    match value {
                        chimp_hw::TimeWarpVariant::Literal(value) => {
                            drag_chimp_float(ui, value, "")
                        }
                        chimp_hw::TimeWarpVariant::Typed {
                            kind,
                            object,
                            payload,
                        } => {
                            // The kind picks what follows: an object for kind 1, a
                            // payload struct chosen by kind from 2 up. So it is
                            // shown, and the object is offered only where it is
                            // read, and only to be set, never taken away.
                            draw_chimp_discriminant(ui, "Kind", kind.to_u8());
                            let mut inner = false;
                            if *kind == chimp_hw::TimeWarpType::Custom {
                                match object {
                                    Some(object) => {
                                        inner |= ui.add(egui::DragValue::new(object).prefix("Object ")).changed();
                                    }
                                    None => {
                                        let mut present = false;
                                        if ui.baboon_checkbox(&mut present, "Object").changed() && present {
                                            *object = Some(0);
                                            inner = true;
                                        }
                                    }
                                }
                            }
                            if let Some(payload) = payload {
                                inner |=
                                    draw_chimp_property_block(ui, payload, class, names, types, depth + 1);
                            }
                            inner
                        }
                    }
                }
                chimp_hw::HandWritten::LocatorFragment(value) => {
                    let mut inner =
                        draw_chimp_fname(ui, id, "Fragment type", &mut value.fragment_type, names);
                    // The struct the fragment type maps to (`subobj` is
                    // `SubObjectLocator`), as the engine decoded it.
                    let class = value.payload_struct().unwrap_or_default();
                    if let Some(payload) = &mut value.payload {
                        inner |=
                            draw_chimp_property_block(ui, payload, class, names, types, depth + 1);
                    }
                    inner
                }
                chimp_hw::HandWritten::Text(value) => draw_chimp_text(ui, id, value, names),
                chimp_hw::HandWritten::MovieSceneChannel(value) => {
                    let mut inner = ui
                        .add(
                            egui::DragValue::new(&mut value.pre_infinity_extrap)
                                .prefix("Pre extrapolation: "),
                        )
                        .changed();
                    inner |= ui
                        .add(
                            egui::DragValue::new(&mut value.post_infinity_extrap)
                                .prefix("Post extrapolation: "),
                        )
                        .changed();
                    ui.label(format!("{} time bytes · preserved", value.times.data.len()));
                    ui.label(format!(
                        "{} value bytes · preserved",
                        value.values.data.len()
                    ));
                    inner |= drag_chimp_float(ui, &mut value.default_value, "Default: ");
                    inner |= ui
                        .baboon_checkbox(&mut value.has_default_value, "Has default")
                        .changed();
                    inner |= ui
                        .add(
                            egui::DragValue::new(&mut value.tick_resolution_numerator)
                                .prefix("Tick numerator: "),
                        )
                        .changed();
                    inner |= ui
                        .add(
                            egui::DragValue::new(&mut value.tick_resolution_denominator)
                                .prefix("Tick denominator: "),
                        )
                        .changed();
                    inner |= ui.baboon_checkbox(&mut value.show_curve, "Show curve").changed();
                    inner
                }
                chimp_hw::HandWritten::PcgPoint(value) => {
                    let mut inner = draw_chimp_f64_values(ui, &mut value.transform);
                    inner |= draw_chimp_optional_f32(ui, "Density", &mut value.density);
                    for (label, point) in [
                        ("Bounds minimum", &mut value.bounds_min),
                        ("Bounds maximum", &mut value.bounds_max),
                    ] {
                        let mut present = point.is_some();
                        if ui.baboon_checkbox(&mut present, label).changed() {
                            *point = present.then_some([0.0; 3]);
                            inner = true;
                        }
                        if let Some(point) = point {
                            inner |= draw_chimp_f64_values(ui, point);
                        }
                    }
                    let mut color = value.color.is_some();
                    if ui.baboon_checkbox(&mut color, "Color").changed() {
                        value.color = color.then_some([0.0; 4]);
                        inner = true;
                    }
                    if let Some(color) = &mut value.color {
                        inner |= draw_chimp_f64_values(ui, color);
                    }
                    inner |= draw_chimp_optional_f32(ui, "Steepness", &mut value.steepness);
                    inner |= draw_chimp_optional_i32(ui, "Seed", &mut value.seed);
                    inner |=
                        draw_chimp_optional_u64(ui, "Metadata entry", &mut value.metadata_entry);
                    inner
                }
                chimp_hw::HandWritten::SkeletalMeshSamplingLod(value) => {
                    draw_chimp_sampler(ui, id, value)
                }
                chimp_hw::HandWritten::SkeletalMeshSamplingRegion(value) => {
                    let mut inner = draw_chimp_list(
                        ui,
                        id.with("triangles"),
                        "Triangle indices",
                        &mut value.triangle_indices,
                        Some(0),
                        |ui, _, value| ui.add(egui::DragValue::new(value)).changed(),
                    );
                    inner |= draw_chimp_list(
                        ui,
                        id.with("bones"),
                        "Bone indices",
                        &mut value.bone_indices,
                        Some(0),
                        |ui, _, value| ui.add(egui::DragValue::new(value)).changed(),
                    );
                    inner |= draw_chimp_sampler(ui, id.with("sampler"), &mut value.sampler);
                    inner |= draw_chimp_list(
                        ui,
                        id.with("vertices"),
                        "Vertices",
                        &mut value.vertices,
                        Some(0),
                        |ui, _, value| ui.add(egui::DragValue::new(value)).changed(),
                    );
                    inner
                }
                chimp_hw::HandWritten::NiagaraVariable(value) => {
                    let mut inner = draw_chimp_fname(ui, id, "Name", &mut value.name, names);
                    inner |= draw_chimp_property_block(
                        ui,
                        &mut value.type_def,
                        "NiagaraTypeDefinition",
                        names,
                        types,
                        depth + 1,
                    );
                    match &mut value.payload {
                        chimp_hw::NiagaraPayload::None => {}
                        chimp_hw::NiagaraPayload::Offset(value) => {
                            inner |= ui
                                .add(egui::DragValue::new(value).prefix("Offset: "))
                                .changed()
                        }
                        chimp_hw::NiagaraPayload::VarData(bytes) => {
                            ui.label(format!(
                                "{} variable-data bytes · preserved read-only",
                                bytes.len()
                            ));
                        }
                    }
                    inner
                }
                chimp_hw::HandWritten::NiagaraGpuParamInfo(value) => {
                    let mut inner = draw_chimp_fstr(ui, "HLSL symbol", &mut value.hlsl_symbol);
                    inner |= draw_chimp_fstr(ui, "DI class", &mut value.di_class_name);
                    inner |= draw_chimp_list(
                        ui,
                        id.with("functions"),
                        "Generated functions",
                        &mut value.generated_functions,
                        None,
                        |ui, index, function| {
                            let mut item = draw_chimp_fname(
                                ui,
                                id.with((index, "definition")),
                                "Definition",
                                &mut function.definition_name,
                                names,
                            );
                            item |= draw_chimp_fstr(ui, "Instance", &mut function.instance_name);
                            item |= draw_chimp_list(
                                ui,
                                id.with((index, "specifiers")),
                                "Specifiers",
                                &mut function.specifiers,
                                Some((
                                    blam_tags::iostore::object::edit::none_name(names),
                                    blam_tags::iostore::object::edit::none_name(names),
                                )),
                                |ui, specifier, (name, value)| {
                                    let row = id.with((index, "specifiers", specifier));
                                    draw_chimp_fname(ui, row, "Name", name, names)
                                        | draw_chimp_fname(ui, row, "Value", value, names)
                                },
                            );
                            let default_reference = chimp_hw::NiagaraVariableCommonReference {
                                name: blam_tags::iostore::object::edit::none_name(names),
                                underlying_type: 0,
                            };
                            item |= draw_chimp_list(
                                ui,
                                id.with((index, "inputs")),
                                "Variadic inputs",
                                &mut function.variadic_inputs,
                                Some(default_reference.clone()),
                                |ui, input, value| {
                                    draw_chimp_fname(ui, id.with((index, "inputs", input)), "Name", &mut value.name, names)
                                        | ui.add(
                                            egui::DragValue::new(&mut value.underlying_type)
                                                .prefix("Type: "),
                                        )
                                        .changed()
                                },
                            );
                            item |= draw_chimp_list(
                                ui,
                                id.with((index, "outputs")),
                                "Variadic outputs",
                                &mut function.variadic_outputs,
                                Some(default_reference),
                                |ui, output, value| {
                                    draw_chimp_fname(ui, id.with((index, "outputs", output)), "Name", &mut value.name, names)
                                        | ui.add(
                                            egui::DragValue::new(&mut value.underlying_type)
                                                .prefix("Type: "),
                                        )
                                        .changed()
                                },
                            );
                            item
                        },
                    );
                    inner
                }
                chimp_hw::HandWritten::InstancedPropertyBag(value) => {
                    // Shown, not edited: the writer derives it from the values
                    // below, which is the only size the reader accepts.
                    ui.label(
                        RichText::new(format!("Serial size: {} (as read; written from the values)", value.serial_size))
                            .color(subtle_dark()),
                    );
                    // The descriptors are the schema the values below are
                    // read with, so they are shown as read, not edited: a
                    // changed type or a descriptor added or removed would
                    // write values the reader then parses another way.
                    if let Some(descriptors) = &value.descriptors {
                        ui.label(format!("Descriptors ({})", descriptors.len()))
                            .on_hover_text("Decide the shape of the values below, so they are kept as they were read.");
                        for descriptor in descriptors {
                            ui.label(
                                RichText::new(format!(
                                    "{}: {:?}{}",
                                    descriptor.name,
                                    descriptor.value_type,
                                    if descriptor.container_types.is_empty() {
                                        String::new()
                                    } else {
                                        format!(" in {:?}", descriptor.container_types)
                                    }
                                ))
                                .color(subtle_dark()),
                            );
                        }
                    }
                    let mut inner = false;
                    if let Some(values) = &mut value.values {
                        inner |= draw_chimp_property_block(ui, values, "", names, types, depth + 1);
                    }
                    inner
                }
            };
        });
    changed
}

#[cfg(test)]
mod tests {
    use super::*;


    /// The row's bounds, and the fact that an out-of-range value nobody touched is
    /// left alone.
    ///
    /// `Int8` and `Int16` are signed at the same widths as their unsigned twins, so
    /// a stored -1 arrives as -1 (the engine's reader had it as 255/65535). The old
    /// row handed egui a `.range()` and so *clamped on draw*: it rewrote that value
    /// to the boundary, reported the clamp as an edit, and marked the package dirty
    /// with a number the file never held — the user-visible half of WP12b-01.
    #[test]
    fn an_untouched_integer_row_does_not_reach_for_the_declared_bounds() {
        assert_eq!(
            integer_bounds(Some(&PropertyType::Int8)),
            Some((i8::MIN as i64, i8::MAX as i64))
        );
        assert_eq!(
            integer_bounds(Some(&PropertyType::Int16)),
            Some((i16::MIN as i64, i16::MAX as i64))
        );
        assert_eq!(
            integer_bounds(Some(&PropertyType::Byte { enum_name: None })),
            Some((0, u8::MAX as i64)),
            "a byte really is unsigned"
        );
        assert_eq!(integer_bounds(Some(&PropertyType::UInt64)), None);
        assert_eq!(integer_bounds(Some(&PropertyType::Float)), None);
        assert_eq!(integer_bounds(None), None);

        let signed = integer_bounds(Some(&PropertyType::Int8)).expect("Int8 has bounds");
        assert_eq!(
            (-1i64).clamp(signed.0, signed.1),
            -1,
            "a signed -1 is inside an Int8: it must not be moved to the boundary",
        );
        // A user edit past the width is still clamped to what the format can hold.
        assert_eq!(300i64.clamp(signed.0, signed.1), i8::MAX as i64);
    }
    use blam_tags::iostore::object::value::FName;
    use blam_tags::iostore::package::name_map::{EMappedNameType, FNameMap};

    /// The property editor reads each row's type out of one flattened schema
    /// instead of asking the engine per row. Same answer, for every slot of
    /// every class in the bundled schema, including a slot whose static-array
    /// index does not match.
    #[test]
    fn declared_slot_types_match_the_engine_for_every_slot() {
        use blam_tags::iostore::object::value::SchemaSlot;
        let usmap = Usmap::meteorite().unwrap();
        let mut compared = 0usize;
        for class in &usmap.structs {
            let Ok(schema) =
                blam_tags::iostore::object::block::flattened_schema(&class.name, &usmap)
            else {
                continue;
            };
            for (index, (_, array_index, _)) in schema.iter().enumerate() {
                for array_index in [*array_index, array_index.wrapping_add(1)] {
                    let slot = SchemaSlot {
                        index: index as u32,
                        array_index,
                        zero_masked: false,
                    };
                    assert_eq!(
                        declared_slot_type(&schema, slot),
                        blam_tags::iostore::object::edit::property_type_for_slot(
                            &class.name, slot, &usmap,
                        )
                            .ok()
                            .as_ref(),
                        "{}[{index}]",
                        class.name
                    );
                    compared += 1;
                }
            }
            // The omitted-property menu lists the same slots the engine's
            // catalog does.
            let catalog =
                blam_tags::iostore::object::edit::editable_schema_slots(&class.name, &usmap)
                    .unwrap();
            assert_eq!(catalog.len(), schema.len());
            for ((name, slot, ty), (property, array_index, _)) in catalog.iter().zip(&schema) {
                assert_eq!(
                    (name.as_str(), slot.array_index, ty),
                    (&*property.name, *array_index, &property.ty)
                );
            }
        }
        assert!(compared > 10_000, "compared only {compared} slots");
    }

    /// A position remembered for one enum list is checked before it is used.
    #[test]
    fn a_stale_enum_position_still_finds_the_enum() {
        let mut usmap = Usmap::meteorite().unwrap();
        let name = usmap.enums[0].name.clone();
        assert_eq!(usmap_enum(&usmap, &name).unwrap().name, name);
        let last = usmap.enums.len() - 1;
        usmap.enums.swap(0, last);
        assert_eq!(usmap_enum(&usmap, &name).unwrap().name, name);
        assert!(usmap_enum(&usmap, "NoSuchEnumAnywhere").is_none());
    }

    #[test]
    fn chimp_scalar_property_row_does_not_consume_the_scroll_viewport() {
        let context = egui::Context::default();
        let mut value = 0_i64;
        let mut row_height = None;
        let _ = crate::app::run_ui_test(
            &context,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1_200.0, 800.0),
                )),
                ..Default::default()
            },
            |context| {
                egui::CentralPanel::default().show(context, |ui| {
                    crate::app::ScrollArea::vertical().show(ui, |ui| {
                        let row = ui.horizontal_top(|ui| {
                            ui.set_min_height(24.0);
                            ui.label("NumReplicatedProperties");
                            chimp_property_value_cell(ui, |ui| {
                                ui.add(egui::DragValue::new(&mut value));
                            });
                        });
                        row_height = Some(row.response.rect.height());
                    });
                });
            },
        );

        let row_height = row_height.expect("the property row was rendered");
        assert!(
            row_height <= 40.0,
            "a scalar property row expanded to {row_height}px"
        );
    }

    /// Draw one FName box for a frame of `events`.
    fn frame(
        ctx: &egui::Context,
        events: Vec<egui::Event>,
        value: &mut FName,
        names: &mut FNameMap,
    ) -> bool {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::Vec2::new(400.0, 100.0),
            )),
            events,
            ..Default::default()
        };
        let mut changed = false;
        let _ = crate::app::run_ui_test(ctx, input, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                changed |= draw_chimp_fname(ui, egui::Id::unique("chimp_fname_test"), "Name", value, names);
            });
        });
        changed
    }

    /// Typing a new name must add one name to the package, not one per
    /// keystroke: every name interned is written into the saved package.
    #[test]
    fn typing_an_fname_interns_one_name_on_commit() {
        let ctx = egui::Context::default();
        let mut names =
            FNameMap::create_from_names(EMappedNameType::Package, vec!["None".to_owned()]);
        let mut value = FName::new(0, 0, "None");
        let before = names.len();

        // Click across the row until the text box has focus.
        for step in 0..40 {
            let pointer = egui::Pos2::new(step as f32 * 10.0, 12.0);
            let click = |pressed| egui::Event::PointerButton {
                pos: pointer,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            frame(
                &ctx,
                vec![
                    egui::Event::PointerMoved(pointer),
                    click(true),
                    click(false),
                ],
                &mut value,
                &mut names,
            );
            if ctx.memory(|memory| memory.focused()).is_some() {
                break;
            }
        }
        assert!(
            ctx.memory(|memory| memory.focused()).is_some(),
            "the box never took focus"
        );

        let key = |key, modifiers| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        let select_all = egui::Modifiers {
            command: true,
            ..Default::default()
        };
        frame(
            &ctx,
            vec![key(egui::Key::A, select_all)],
            &mut value,
            &mut names,
        );
        let mut changes = 0;
        for letter in "Rocket".chars() {
            if frame(
                &ctx,
                vec![egui::Event::Text(letter.to_string())],
                &mut value,
                &mut names,
            ) {
                changes += 1;
            }
        }
        assert_eq!(names.len(), before, "nothing is interned while typing");
        if frame(
            &ctx,
            vec![key(egui::Key::Enter, Default::default())],
            &mut value,
            &mut names,
        ) {
            changes += 1;
        }

        assert_eq!(changes, 1, "one committed change");
        assert_eq!(value.to_string(), "Rocket");
        assert_eq!(
            names.len(),
            before + 1,
            "exactly one new name: {:?}",
            names.names()
        );
    }

    /// The synthetic `Thing`, its schema, and whether the editor has
    /// reported a change on any frame since.
    struct Editor {
        install: SyntheticInstall,
        document: ChimpDocument,
        pane: ChimpDocumentUi,
        usmap: Usmap,
        changed: bool,
        frames: Frames,
    }

    impl Editor {
        fn new() -> Self {
            let install = SyntheticInstall::new();
            let document = install.document(THING);
            let pane = install.pane(&document);
            Self {
                install,
                document,
                pane,
                usmap: synthetic_usmap(),
                changed: false,
                frames: Frames::new(),
            }
        }

        /// Run `act` against the editor's frames, then report and clear
        /// whether any frame reported a change.
        fn act(&mut self, act: impl FnOnce(&mut Frames, &mut dyn FnMut(&mut egui::Ui))) -> bool {
            let Self {
                install,
                document,
                pane,
                usmap,
                changed,
                frames,
            } = self;
            let world = install.world.clone();
            let mut draw = |ui: &mut egui::Ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let types = ChimpTypes { usmap, resolver: None };
                    if let Some(edit) = draw_chimp_export_editor(ui, document, pane, types) {
                        *changed |= apply_chimp_edit(&world, document, pane, edit, 0.0);
                    }
                });
            };
            act(frames, &mut draw);
            std::mem::take(changed)
        }

        fn value(&self, property: &str) -> PropValue {
            first_value(&self.document, property).clone()
        }

        fn shows(&self, text: &str) -> bool {
            self.frames.shows(text)
        }
    }

    fn ints(value: &PropValue) -> Vec<i64> {
        value
            .as_sequence()
            .unwrap_or_else(|| panic!("{value:?} is a sequence"))
            .iter()
            .map(|item| match item {
                PropValue::Int(value) => *value,
                other => panic!("{other:?}"),
            })
            .collect()
    }

    /// Every row of the synthetic class draws, labelled by name, with the
    /// one omitted property offered and nothing reported changed.
    #[test]
    fn every_property_row_draws_with_its_value() {
        let mut editor = Editor::new();
        let changed = editor.act(|frames, draw| {
            frames.frame(Vec::new(), draw);
            frames.frame(Vec::new(), draw);
        });
        assert!(!changed, "drawing is not editing");
        assert!(editor.shows("Thing"));
        assert!(editor.shows(&synthetic_class_key()));
        for name in SYNTHETIC_PROPERTIES {
            assert_eq!(
                editor.frames.labels.iter().any(|(label, _)| label == name),
                name != "Spare",
                "{name}"
            );
        }
        for text in [
            "Add omitted property… (1)",
            "Warthog",
            "Rocket",
            "Array (3)",
            "Map (1)",
            "Set (2)",
            "Struct (2 properties)",
            "Object -1",
            "Set value",
        ] {
            assert!(editor.shows(text), "{text}");
        }
        let (_, values) = synthetic_enum(&editor.usmap);
        assert!(editor.shows(&format!("{} ({})", values[1].1, values[1].0)));
    }

    /// Drawing a row is not editing it, whatever the value holds.
    ///
    /// `Bytes` is an `Int8` holding -1, which is what a shipped `0xFF` byte decodes
    /// to now that the width is read signed (E03d-01). It used to decode as 255,
    /// and the row passed egui a `.range(i8::MIN..=i8::MAX)` — a `DragValue` clamps
    /// the value it is *shown* with, so drawing the row rewrote 255 to 127, counted
    /// that clamp as an edit, and marked the package dirty with a number the file
    /// never held. That is the user-visible half of WP12b-01: an unsigned read
    /// upstream, and a draw that edited downstream.
    #[test]
    fn drawing_a_narrow_integer_row_shows_the_value_without_rewriting_it() {
        let mut editor = Editor::new();

        let changed = editor.act(|frames, draw| {
            frames.frame(Vec::new(), draw);
            frames.frame(Vec::new(), draw);
        });

        assert!(!changed, "drawing the row reported an edit");
        assert!(
            matches!(editor.value("Bytes"), PropValue::Int(-1)),
            "the row moved a signed byte to its declared boundary: {:?}",
            editor.value("Bytes"),
        );
    }

    /// Scalars edit in place: bool, int (clamped to its declared width),
    /// float, string, object index.
    #[test]
    fn scalar_rows_edit_their_values() {
        let mut editor = Editor::new();
        assert!(editor.act(|frames, draw| frames.click_value_of("Enabled", draw)));
        assert!(matches!(editor.value("Enabled"), PropValue::Bool(false)));

        assert!(editor.act(|frames, draw| frames.enter_value_of("Count", "42", draw)));
        assert!(matches!(editor.value("Count"), PropValue::Int(42)));
        assert!(editor.act(|frames, draw| frames.enter_value_of("Count", "99999999999", draw)));
        assert!(
            matches!(editor.value("Count"), PropValue::Int(value) if value == i32::MAX as i64),
            "an Int is clamped to 32 bits: {:?}",
            editor.value("Count")
        );

        assert!(editor.act(|frames, draw| frames.enter_value_of("Scale", "2.25", draw)));
        assert!(matches!(editor.value("Scale"), PropValue::Float(value) if value == 2.25));

        assert!(editor.act(|frames, draw| frames.enter_value_of("Label", "Scorpion", draw)));
        assert!(
            matches!(editor.value("Label"), PropValue::Str(value) if value.as_str() == "Scorpion")
        );

        assert!(editor.act(|frames, draw| frames.enter_value_of("Target", "-2", draw)));
        assert!(matches!(editor.value("Target"), PropValue::Object(-2)));
    }

    /// A name commits once, on Enter, interning the new text into the
    /// package's name map.
    #[test]
    fn a_name_row_interns_its_text_on_commit() {
        let mut editor = Editor::new();
        let before = editor.document.header.name_map.len();
        assert!(editor.act(|frames, draw| frames.enter_value_of("Tag", "Comet", draw)));
        let PropValue::Name(name) = editor.value("Tag") else {
            panic!("Tag is a name");
        };
        assert_eq!(name.as_str(), "Comet");
        assert_eq!(editor.document.header.name_map.len(), before + 1);
        assert_eq!(
            editor.document.header.name_map.names()[name.index as usize],
            "Comet"
        );
    }

    /// An enum row is a list of the enum's names, and choosing one stores
    /// its value.
    #[test]
    fn an_enum_row_chooses_by_name() {
        let mut editor = Editor::new();
        let (_, values) = synthetic_enum(&editor.usmap);
        let selected = format!("{} ({})", values[1].1, values[1].0);
        let pick = values[2].1.clone();
        assert!(editor.act(|frames, draw| {
            frames.click(&selected, draw);
            frames.click_exact(&pick, 0, draw);
        }));
        assert!(
            matches!(editor.value("Mode"), PropValue::Int(value) if value == values[2].0 as i64)
        );
    }

    /// An array's rows move, duplicate, remove and append.
    #[test]
    fn an_array_row_reorders_duplicates_removes_and_appends() {
        let mut editor = Editor::new();
        assert!(!editor.act(|frames, draw| frames.click("Array (3)", draw)));
        assert!(editor.act(|frames, draw| frames.click_nth("Remove", 1, draw)));
        assert_eq!(ints(&editor.value("Values")), [10, 30]);
        assert!(editor.act(|frames, draw| frames.click_nth("↑", 1, draw)));
        assert_eq!(ints(&editor.value("Values")), [30, 10]);
        assert!(editor.act(|frames, draw| frames.click_nth("↓", 0, draw)));
        assert_eq!(ints(&editor.value("Values")), [10, 30]);
        assert!(editor.act(|frames, draw| frames.click_nth("Duplicate", 0, draw)));
        assert_eq!(ints(&editor.value("Values")), [10, 10, 30]);
        assert!(editor.act(|frames, draw| frames.click("+ Add", draw)));
        assert_eq!(ints(&editor.value("Values")), [10, 10, 30, 0]);
        // Moving the first up is not a change.
        assert!(!editor.act(|frames, draw| frames.click_nth("↑", 0, draw)));
        assert_eq!(ints(&editor.value("Values")), [10, 10, 30, 0]);
    }

    /// A set refuses an edit that would duplicate an element.
    #[test]
    fn a_set_row_refuses_duplicates() {
        let mut editor = Editor::new();
        editor.act(|frames, draw| frames.click("Set (2)", draw));
        assert!(!editor.act(|frames, draw| frames.click_nth("Duplicate", 0, draw)));
        assert_eq!(ints(&editor.value("Unique")), [4, 5]);
        assert!(editor.act(|frames, draw| frames.click("+ Add", draw)));
        assert_eq!(ints(&editor.value("Unique")), [4, 5, 0]);
        assert!(!editor.act(|frames, draw| frames.click("+ Add", draw)));
        assert_eq!(ints(&editor.value("Unique")), [4, 5, 0]);
    }

    /// A map appends a default pair, and refuses a second: the keys would
    /// collide.
    #[test]
    fn a_map_row_appends_and_refuses_a_duplicate_key() {
        let mut editor = Editor::new();
        editor.act(|frames, draw| frames.click("Map (1)", draw));
        assert!(editor.shows("Key"));
        assert!(editor.act(|frames, draw| frames.click("+ Add", draw)));
        let PropValue::Map(pairs) = editor.value("Lookup") else {
            panic!("Lookup is a map");
        };
        assert!(matches!(
            pairs.as_slice(),
            [
                (PropValue::Int(1), PropValue::Int(100)),
                (PropValue::Int(0), PropValue::Int(0))
            ]
        ));
        assert!(!editor.act(|frames, draw| frames.click("+ Add", draw)));
        let PropValue::Map(pairs) = editor.value("Lookup") else {
            panic!("Lookup is a map");
        };
        assert_eq!(pairs.len(), 2, "a second zero key is refused");
        // And says so until the next accepted edit, not for the one frame of
        // the click.
        editor.act(|frames, draw| {
            frames.frame(Vec::new(), draw);
            frames.frame(Vec::new(), draw);
        });
        assert!(editor.shows("Maps cannot contain duplicate keys."));
    }

    /// An optional unsets to nothing, and an unset one takes its type's
    /// default when set.
    #[test]
    fn an_optional_row_sets_and_unsets() {
        let mut editor = Editor::new();
        assert!(editor.act(|frames, draw| frames.click_exact("Unset", 0, draw)));
        assert!(matches!(editor.value("Maybe"), PropValue::Unset));
        // Both optionals are unset now; `Later` is the second.
        assert!(editor.act(|frames, draw| frames.click_nth("Set value", 1, draw)));
        assert!(matches!(editor.value("Later"), PropValue::Int(0)));
        assert!(matches!(editor.value("Maybe"), PropValue::Unset));
    }

    /// A property the package omits can be added from the schema, at its
    /// slot, with its type's default.
    #[test]
    fn an_omitted_property_is_added_at_its_slot() {
        let mut editor = Editor::new();
        assert!(editor.act(|frames, draw| {
            frames.click("Add omitted property… (1)", draw);
            frames.click_exact("Spare", 0, draw);
        }));
        let block = first_block(&editor.document);
        let spare = block
            .entries
            .iter()
            .find(|entry| &*entry.name == "Spare")
            .unwrap();
        assert!(matches!(spare.value, PropValue::Int(0)));
        assert_eq!(spare.slot.map(|slot| slot.index), Some(12));
        editor.act(|frames, draw| {
            frames.frame(Vec::new(), draw);
        });
        assert!(!editor.shows("Add omitted property"), "nothing left to add");
    }

    /// A nested struct draws its own rows under a header.
    #[test]
    fn a_struct_row_opens_onto_its_own_rows() {
        let mut editor = Editor::new();
        editor.act(|frames, draw| {
            frames.frame(Vec::new(), draw);
        });
        assert!(!editor.shows("Depth"));
        editor.act(|frames, draw| frames.click("Struct (2 properties)", draw));
        assert!(editor.shows("Depth"));
        assert!(editor.shows("Weight"));
    }

    /// Edits made through the editor leave a package that rebuilds and
    /// reads back as edited.
    #[test]
    fn an_edited_document_rebuilds_as_edited() {
        let mut editor = Editor::new();
        editor.act(|frames, draw| {
            frames.enter_value_of("Count", "42", draw);
            frames.click_exact("Unset", 0, draw);
            frames.click("Add omitted property… (1)", draw);
            frames.click_exact("Spare", 0, draw);
        });
        let world = &editor.install.world;
        let (bytes, _) = rebuild_chimp_document(world, &editor.document).unwrap();
        let reread =
            decode_chimp_document(world, editor.document.provider.clone(), bytes).unwrap();
        assert!(first_block(&reread).semantic_eq(first_block(&editor.document)));
        assert!(matches!(first_value(&reread, "Count"), PropValue::Int(42)));
        assert!(matches!(first_value(&reread, "Maybe"), PropValue::Unset));
        assert!(matches!(first_value(&reread, "Spare"), PropValue::Int(0)));
    }

    /// The editor's states for an export it cannot edit.
    #[test]
    fn unreadable_exports_say_why_and_edit_nothing() {
        let mut editor = Editor::new();
        editor.document.exports[0].decoded = Err("class could not be resolved".to_owned());
        assert!(!editor.act(|frames, draw| {
            frames.frame(Vec::new(), draw);
        }));
        assert!(editor.shows("class could not be resolved"));
        assert!(editor.shows("The raw export remains available"));

        editor.document.exports[0].decoded = Ok(Export::default());
        editor.act(|frames, draw| {
            frames.frame(Vec::new(), draw);
        });
        assert!(editor.shows("This class has no reflected property block."));

        editor.document.exports.clear();
        editor.act(|frames, draw| {
            frames.frame(Vec::new(), draw);
        });
        assert!(editor.shows("This package has no exports."));
    }

    /// An element added to an array of a user-defined struct gets its layout from
    /// the package that declares it: the editor now hands the package's resolver to
    /// the default, as the save path does. Without it there is no layout to size
    /// the element from, and nothing is added.
    #[test]
    fn an_element_added_to_an_array_of_a_user_defined_struct_takes_its_layout_from_the_package() {
        let usmap = synthetic_usmap();
        let element = PropertyType::Struct("ChimpTestVector2D".to_owned());
        let added = |resolver: Option<&dyn blam_tags::iostore::object::archive::PackageResolver>| {
            let mut values: Vec<PropValue> = Vec::new();
            let mut names = FNameMap::create_from_names(EMappedNameType::Package, vec!["None".to_owned()]);
            let mut frames = Frames::new();
            let mut draw = |ui: &mut egui::Ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let types = ChimpTypes { usmap: &usmap, resolver };
                    draw_chimp_sequence(ui, egui::Id::unique("structs"), &mut values, ChimpSequence { label: "Array", inner_type: Some(&element), allow_duplicates: true }, &mut names, types, 0);
                });
            };
            frames.frame(Vec::new(), &mut draw);
            frames.click("Array (0)", &mut draw);
            let offered = frames.labels.iter().any(|(text, _)| text == "+ Add");
            if offered {
                frames.click("+ Add", &mut draw);
            }
            drop(draw);
            values.len()
        };
        assert_eq!(added(Some(&super::super::test_support::UdsPackage)), 1, "with the package's resolver the element was not added");
        assert_eq!(added(None), 0, "without a resolver an element was added anyway, so the check above proves nothing");
    }

    /// An element added to an array of enums is an FName, as the reader reads one
    /// inside a container and the writer wants one there. The editor defaulted
    /// every element as if it sat at the top of a block -- a raw integer -- so the
    /// add went through and the save then refused it.
    #[test]
    fn an_element_added_to_an_array_of_enums_is_a_name() {
        let usmap = synthetic_usmap();
        let (enum_name, _) = synthetic_enum(&usmap);
        let element = PropertyType::Enum { inner: Box::new(PropertyType::Byte { enum_name: None }), enum_name };
        let mut values: Vec<PropValue> = Vec::new();
        let mut names = FNameMap::create_from_names(EMappedNameType::Package, vec!["None".to_owned()]);
        let mut frames = Frames::new();
        let mut draw = |ui: &mut egui::Ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                let types = ChimpTypes { usmap: &usmap, resolver: None };
                draw_chimp_sequence(ui, egui::Id::unique("enums"), &mut values, ChimpSequence { label: "Array", inner_type: Some(&element), allow_duplicates: true }, &mut names, types, 0);
            });
        };
        frames.frame(Vec::new(), &mut draw);
        frames.click("Array (0)", &mut draw);
        frames.click("+ Add", &mut draw);
        drop(draw);
        assert_eq!(values.len(), 1, "nothing was added");
        assert!(matches!(values[0], PropValue::Name(_)), "the added enum element is {:?}, not a name", values[0]);
    }

    /// One value drawn alone, as its row would draw it with no declared type.
    struct Lone {
        value: PropValue,
        names: FNameMap,
        usmap: Usmap,
        frames: Frames,
    }

    impl Lone {
        fn new(value: PropValue) -> Self {
            let mut lone = Self {
                value,
                names: FNameMap::create_from_names(
                    EMappedNameType::Package,
                    vec!["None".to_owned()],
                ),
                usmap: synthetic_usmap(),
                frames: Frames::new(),
            };
            assert!(!lone.act(|frames, draw| {
                frames.frame(Vec::new(), draw);
            }));
            lone
        }

        fn act(&mut self, act: impl FnOnce(&mut Frames, &mut dyn FnMut(&mut egui::Ui))) -> bool {
            let Self {
                value,
                names,
                usmap,
                frames,
            } = self;
            let mut changed = false;
            let mut draw = |ui: &mut egui::Ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    changed |=
                        draw_chimp_value(ui, egui::Id::unique("lone"), value, None, names, ChimpTypes { usmap, resolver: None }, 0);
                });
            };
            act(frames, &mut draw);
            changed
        }

        fn click(&mut self, text: &str) -> bool {
            self.act(|frames, draw| frames.click(text, draw))
        }

        fn shows(&self, text: &str) -> bool {
            self.frames.shows(text)
        }
    }

    /// The hand-written shapes each open under one header and edit their
    /// own fields.
    #[test]
    fn hand_written_values_edit_their_fields() {
        use chimp_hw::HandWritten as H;
        let open = |value: H| {
            let mut lone = Lone::new(PropValue::HandWritten(value));
            assert!(lone.shows("Typed Unreal structure"));
            assert!(!lone.click("Typed Unreal structure"));
            lone
        };

        let mut lone = open(H::PerQualityLevel(chimp_hw::PerQualityLevel {
            cooked: false,
            default_bits: 5,
            overrides: Vec::new(),
        }));
        assert!(lone.shows("Default bits: 5"));
        assert!(lone.click("Cooked"));
        lone.click("Overrides (0)");
        assert!(lone.click("+ Add"));
        let PropValue::HandWritten(H::PerQualityLevel(level)) = &lone.value else {
            unreachable!()
        };
        assert!(level.cooked);
        assert_eq!(level.overrides, [(0, 0)]);

        // A face asset of 0 carries an inline face, which edits in place but
        // is not added or removed apart from the asset that decides it.
        let mut lone = open(H::FontData(chimp_hw::FontData {
            font_face_asset: 0,
            inline_face: Some(chimp_hw::InlineFontFace {
                filename: Default::default(),
                hinting: 0,
                loading_policy: 0,
            }),
            sub_face_index: 0,
        }));
        assert!(lone.shows("Filename"));
        assert!(!lone.click("Inline face"), "a label, not a toggle");
        let mut font = chimp_hw::FontData {
            font_face_asset: 0,
            inline_face: None,
            sub_face_index: 0,
        };
        set_chimp_font_face_asset(&mut font, 7);
        assert!(font.inline_face.is_none(), "an asset reads no inline face");
        set_chimp_font_face_asset(&mut font, 0);
        assert!(font.inline_face.is_some(), "asset 0 reads one");

        // Only a cooked Nanite override carries a material: the two move
        // together, so the writer never meets one without the other.
        let mut lone = open(H::MaterialOverrideNanite(chimp_hw::MaterialOverrideNanite {
            cooked: false,
            override_material: None,
            properties: Default::default(),
        }));
        assert!(!lone.shows("Cooked"));
        assert!(lone.click("Override material (cooked)"));
        let PropValue::HandWritten(H::MaterialOverrideNanite(nanite)) = &lone.value else {
            unreachable!()
        };
        assert!(nanite.cooked);
        assert_eq!(nanite.override_material, Some(0));

        // A custom date style (5) on a date-and-time text (9) reads a
        // pattern, and any other style or kind reads none.
        let mut pattern = None;
        settle_chimp_date_pattern(9, 5, &mut pattern);
        assert!(pattern.is_some());
        settle_chimp_date_pattern(9, 2, &mut pattern);
        assert!(pattern.is_none());
        settle_chimp_date_pattern(7, 5, &mut pattern);
        assert!(pattern.is_none());

        let mut lone = open(H::MaterialLayersTree(chimp_hw::MaterialLayersTree {
            nodes: vec![[1, 2, 3, 4]],
            payloads: Vec::new(),
            root: 0,
        }));
        lone.click("Nodes (1)");
        assert!(lone.click("Remove"));
        let PropValue::HandWritten(H::MaterialLayersTree(tree)) = &lone.value else {
            unreachable!()
        };
        assert!(tree.nodes.is_empty());

        // A matrix carries two counts, which edit in place but are not added
        // or removed apart from the dimension that decides how many are read.
        let mut lone = open(H::ShaderValueType(chimp_hw::ShaderValueType {
            kind: 1,
            is_dynamic_array: false,
            body: chimp_hw::ShaderValueTypeBody::Dimension {
                dimension: 2,
                counts: vec![3, 4],
            },
        }));
        assert!(lone.click("Dynamic array"));
        assert!(lone.shows("1: 4"));
        assert!(!lone.shows("Counts ("));
        let PropValue::HandWritten(H::ShaderValueType(shader)) = &lone.value else {
            unreachable!()
        };
        assert!(shader.is_dynamic_array);
        assert_eq!(
            shader.body,
            chimp_hw::ShaderValueTypeBody::Dimension {
                dimension: 2,
                counts: vec![3, 4]
            }
        );
        assert_eq!(
            [0, 1, 2, 3].map(shader_dimension_counts),
            [0, 1, 2, 0],
            "as many counts as the reader reads for each dimension"
        );

        let mut lone = open(H::TimeWarpVariant(chimp_hw::TimeWarpVariant::Typed {
            kind: chimp_hw::TimeWarpType::Custom,
            object: None,
            payload: None,
        }));
        assert!(lone.click("Object"));
        let PropValue::HandWritten(H::TimeWarpVariant(chimp_hw::TimeWarpVariant::Typed {
            object,
            ..
        })) = &lone.value
        else {
            unreachable!()
        };
        assert_eq!(*object, Some(0));

        // Any other kind reads no object, so none is offered.
        let lone = open(H::TimeWarpVariant(chimp_hw::TimeWarpVariant::Typed {
            kind: chimp_hw::TimeWarpType::FixedTime,
            object: None,
            payload: None,
        }));
        assert!(!lone.shows("Object"));
        assert!(lone.shows("Kind: 2"));

        let node = chimp_hw::TreeNode {
            range_lower_kind: 0,
            range_lower: 0,
            range_upper_kind: 0,
            range_upper: 0,
            parent_children_handle: 0,
            parent_index: 0,
            children_id: 0,
            data_id: 0,
        };
        let mut lone = open(H::EvaluationTree(chimp_hw::EvaluationTree {
            root: node,
            child_entries: Vec::new(),
            child_nodes: Vec::new(),
            data_entries: Vec::new(),
            items: Vec::new(),
        }));
        lone.click("Child entries (0)");
        assert!(lone.click("+ Add"));
        let PropValue::HandWritten(H::EvaluationTree(tree)) = &lone.value else {
            unreachable!()
        };
        assert_eq!(
            tree.child_entries,
            [chimp_hw::TreeEntry {
                start: 0,
                size: 0,
                capacity: 0
            }]
        );
    }

    /// Drawing a NaN float is not editing it: the value stays NaN, nothing
    /// reports a change, and only the explicit button replaces it.
    #[test]
    fn drawing_a_nan_float_does_not_edit_it() {
        let mut lone = Lone::new(PropValue::Float(f64::NAN));
        for _ in 0..3 {
            assert!(!lone.act(|frames, draw| {
                frames.frame(Vec::new(), draw);
            }));
        }
        assert!(matches!(lone.value, PropValue::Float(value) if value.is_nan()));
        assert!(lone.shows("NaN"));
        assert!(lone.click("Set to 0"));
        assert!(matches!(lone.value, PropValue::Float(value) if value == 0.0));
    }

    /// Native structs open under one header and edit their components.
    #[test]
    fn native_values_edit_their_components() {
        let mut lone = Lone::new(PropValue::Native(NativeStruct::PerPlatform {
            cooked: false,
            value: PerPlatformValue::Bool(false),
        }));
        assert!(!lone.click("Native struct"));
        assert!(lone.click("Cooked"));
        assert!(lone.click("Value"));
        assert!(matches!(
            lone.value,
            PropValue::Native(NativeStruct::PerPlatform {
                cooked: true,
                value: PerPlatformValue::Bool(true)
            })
        ));

        let mut lone = Lone::new(PropValue::Native(NativeStruct::Box3d {
            min: [0.0; 3],
            max: [1.0; 3],
            is_valid: 1,
        }));
        lone.click("Native struct");
        for label in ["Minimum", "Maximum", "Valid: 1", "0: 0", "2: 1"] {
            assert!(lone.shows(label), "{label}");
        }

        let mut lone = Lone::new(PropValue::Native(NativeStruct::Color([1, 2, 3, 4])));
        lone.click("Native struct");
        for label in ["B: 1", "G: 2", "R: 3", "A: 4"] {
            assert!(lone.shows(label), "{label}");
        }
    }

    /// Delegates and field paths edit as lists of their parts; raw bytes are
    /// shown and left alone.
    #[test]
    fn delegate_field_path_and_raw_values() {
        let mut lone = Lone::new(PropValue::MulticastDelegate(Vec::new()));
        lone.click("Multicast delegate (0)");
        assert!(lone.click("+ Add"));
        assert!(matches!(&lone.value, PropValue::MulticastDelegate(list) if list.len() == 1));

        let mut lone = Lone::new(PropValue::FieldPath {
            path: Vec::new(),
            owner: 3,
        });
        assert!(lone.shows("Owner 3"));
        lone.click("Field path (0 segments)");
        assert!(lone.click("+ segment"));
        assert!(matches!(&lone.value, PropValue::FieldPath { path, .. } if path.len() == 1));
        assert!(lone.click("−"));
        assert!(matches!(&lone.value, PropValue::FieldPath { path, owner: 3 } if path.is_empty()));

        let lone = Lone::new(PropValue::Raw(vec![0; 7]));
        assert!(lone.shows("7 untyped bytes · preserved read-only"));
    }

    /// After an undo the editor shows the document as it now is: its draft is
    /// retaken rather than left holding the value that was undone.
    #[test]
    fn the_editor_shows_an_undone_value() {
        let mut editor = Editor::new();
        assert!(editor.act(|frames, draw| frames.enter_value_of("Count", "42", draw)));
        end_chimp_edit_run(&mut editor.document);
        let world = editor.install.world.clone();
        step_chimp_journal(&world, &mut editor.document, &mut editor.pane, false, 0.0).unwrap();
        assert!(matches!(editor.value("Count"), PropValue::Int(7)));
        editor.act(|frames, draw| {
            frames.frame(Vec::new(), draw);
        });
        let draft = editor.pane.property_draft.as_ref().expect("drawn");
        assert!(matches!(
            draft.decoded.properties().and_then(|block| block.get("Count")),
            Some(PropValue::Int(7))
        ));
    }
}
