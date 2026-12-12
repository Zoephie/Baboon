//! Reading a tag's fields as the preview does for every game: a block's
//! elements, an object's inherited block, the struct holding a field, colors,
//! fields matched by name, and flag and function-slot options by name.

use blam_tags::{TagFieldData, TagFile, TagStruct};

use crate::app::editor::clean_field_name;

/// Every element of `holder`'s block `name`, none where it has no such block.
pub(in crate::app::model_preview) fn elements<'a>(
    holder: TagStruct<'a>,
    name: &str,
) -> Vec<TagStruct<'a>> {
    let block = holder.field(name).and_then(|field| field.as_block());
    (0..block.as_ref().map_or(0, |block| block.len()))
        .filter_map(|index| block.as_ref()?.element(index))
        .collect()
}

/// Every element of the block at field path `path` below `holder`, none
/// where it has no such block.
pub(in crate::app::model_preview) fn elements_at<'a>(
    holder: TagStruct<'a>,
    path: &str,
) -> Vec<TagStruct<'a>> {
    let block = holder.field_path(path).and_then(|field| field.as_block());
    (0..block.as_ref().map_or(0, |block| block.len()))
        .filter_map(|index| block.as_ref()?.element(index))
        .collect()
}

/// Under test, a record of every option the preview read by name from a
/// field that exists, and whether the name was in the field's list. A
/// misspelt or stale name reads unset forever without any error, so a test
/// loads real objects and asserts every name it read resolved somewhere.
#[cfg(test)]
pub(in crate::app::model_preview) mod name_reads {
    use std::cell::RefCell;

    /// One read: the field, the option (labels joined by `|`), and whether
    /// the field's list held it.
    pub(in crate::app::model_preview) type NameRead = (String, String, bool);

    thread_local! {
        static READS: RefCell<Option<Vec<NameRead>>> = const { RefCell::new(None) };
    }

    /// Notes one read, when a recording is under way on this thread.
    pub(super) fn note(field: &str, option: &str, resolved: bool) {
        READS.with(|reads| {
            if let Some(reads) = reads.borrow_mut().as_mut() {
                reads.push((field.to_owned(), option.to_owned(), resolved));
            }
        });
    }

    /// Runs `body` and returns what it read by name on this thread.
    pub(in crate::app::model_preview) fn recording<R>(body: impl FnOnce() -> R) -> (R, Vec<NameRead>) {
        let outer = READS.with(|reads| reads.replace(Some(Vec::new())));
        let result = body();
        let read = READS
            .with(|reads| reads.replace(outer))
            .unwrap_or_default();
        (result, read)
    }
}

/// Notes a by-name read for the test recorder; nothing outside tests.
#[inline]
fn note_read(_field: &str, _option: &str, _resolved: bool) {
    #[cfg(test)]
    name_reads::note(_field, _option, _resolved);
}

/// Whether the flags field `name` has its option `option` set, the option
/// named as the editors show it (its `#help` left out).
pub(in crate::app::model_preview) fn has_flag(
    holder: TagStruct<'_>,
    name: &str,
    option: &str,
) -> bool {
    let Some(field) = holder.field(name) else {
        return false;
    };
    let flag = field.flag(option);
    note_read(name, option, flag.is_some());
    flag.is_some_and(|flag| flag.is_set())
}

/// [`has_flag`] for an option older layouts label otherwise: the first of
/// `labels` the field's layout names.
pub(in crate::app::model_preview) fn has_flag_labelled(
    holder: TagStruct<'_>,
    name: &str,
    labels: &[&str],
) -> bool {
    let Some(field) = holder.field(name) else {
        return false;
    };
    let flag = labels.iter().find_map(|label| field.flag(label));
    note_read(name, &labels.join("|"), flag.is_some());
    flag.is_some_and(|flag| flag.is_set())
}

/// The function slot an `A out` to `D out` option names (a Halo CE change
/// color's `A` to `D`, a Halo 2 one's `primary` to `quaternary`), 0 to 3:
/// none for `none`, for a number its list does not name, and for no field.
pub(in crate::app::model_preview) fn function_slot(
    field: Option<blam_tags::TagField<'_>>,
) -> Option<usize> {
    let Some(blam_tags::TagOptions::Enum { names, current }) = field?.options() else {
        return None;
    };
    let held = names.get(usize::try_from(current?).ok()?)?;
    match blam_tags::option_display_name(held).as_ref() {
        "A out" | "A" | "primary" => Some(0),
        "B out" | "B" | "secondary" => Some(1),
        "C out" | "C" | "tertiary" => Some(2),
        "D out" | "D" | "quaternary" => Some(3),
        _ => None,
    }
}

/// [`function_slot`] of `holder`'s field `name`.
pub(in crate::app::model_preview) fn function_slot_of(
    holder: TagStruct<'_>,
    name: &str,
) -> Option<usize> {
    function_slot(holder.field(name))
}

/// Whether `option` is set in any of `holder`'s fields named `name`: a
/// struct can hold more than one (a shader's own `flags` beside its
/// kind's), whose options don't repeat.
pub(in crate::app::model_preview) fn has_flag_in_any(
    holder: TagStruct<'_>,
    name: &str,
    option: &str,
) -> bool {
    let mut seen = false;
    let mut resolved = false;
    let mut set = false;
    for field in holder.fields().filter(|field| field.clean_name() == name) {
        seen = true;
        if let Some(flag) = field.flag(option) {
            resolved = true;
            set |= flag.is_set();
        }
    }
    if seen {
        note_read(name, option, resolved);
    }
    set
}

/// Whether the option after `option` in `holder`'s `name` flags is set: for
/// an option whose own name another shares, found by the one before it.
pub(in crate::app::model_preview) fn has_flag_after(
    holder: TagStruct<'_>,
    name: &str,
    option: &str,
) -> bool {
    let Some(field) = holder.field(name) else {
        return false;
    };
    let flag = field.flag(option);
    note_read(name, option, flag.is_some());
    let Some(bit) = flag.map(|flag| flag.bit() as usize + 1) else {
        return false;
    };
    match field.options() {
        Some(blam_tags::TagOptions::Flags(options)) => {
            options.get(bit).is_some_and(|flag| flag.is_set)
        }
        _ => false,
    }
}

/// The struct of an object tag holding a block, down its inherited structs.
pub(in crate::app::model_preview) fn object_block<'a>(
    object: &'a TagFile,
    block: &str,
) -> Option<TagStruct<'a>> {
    let mut holder = object.root();
    loop {
        if holder.field(block).is_some() {
            return Some(holder);
        }
        holder = holder.fields_all().find_map(|field| field.as_struct())?;
    }
}

/// A real field's value, or `default` where there is none.
pub(in crate::app::model_preview) fn real_or(root: TagStruct<'_>, name: &str, default: f32) -> f32 {
    root.read_real(name).unwrap_or(default)
}

/// A tag reference field's path, `None` where it is empty.
pub(in crate::app::model_preview) fn ref_path(root: TagStruct<'_>, name: &str) -> Option<String> {
    root.read_tag_ref_path(name).filter(|path| !path.is_empty())
}

/// A scale field that stores 0 for "unset": a 0 (or a value that is not
/// finite) can only mean 1, as at runtime it would collapse every texel to one.
pub(in crate::app::model_preview) fn scale_or_one(value: Option<f32>) -> f32 {
    value.filter(|v| v.is_finite() && *v != 0.0).unwrap_or(1.0)
}

/// A `real_argb_color` field as red, green, blue and alpha; the tag stores
/// alpha first. An `argb_color` (Halo 3's HUD colours) reads the same, its
/// bytes as 0 to 1.
pub(in crate::app::model_preview) fn argb(root: TagStruct<'_>, name: &str) -> [f32; 4] {
    root.field(name).and_then(|field| field.value()).as_ref().and_then(color_of).unwrap_or([0.0; 4])
}

/// A colour field's value as red, green, blue and alpha, 0 to 1.
pub(in crate::app::model_preview) fn color_of(value: &TagFieldData) -> Option<[f32; 4]> {
    match value {
        TagFieldData::RealArgbColor(color) => Some([color.red, color.green, color.blue, color.alpha]),
        TagFieldData::ArgbColor(color) => {
            let byte = |shift: u32| ((color.0 >> shift) & 0xff) as f32 / 255.0;
            Some([byte(16), byte(8), byte(0), byte(24)])
        }
        _ => None,
    }
}

/// A `real_argb_color` field alpha first, as the tag stores it.
pub(in crate::app::model_preview) fn argb_alpha_first(root: TagStruct<'_>, name: &str) -> [f32; 4] {
    let [red, green, blue, alpha] = argb(root, name);
    [alpha, red, green, blue]
}

/// A bounds field (real, angle, fraction or short integer) as its lower and
/// upper values; zeros where there is no such field.
pub(in crate::app::model_preview) fn bounds(holder: TagStruct<'_>, name: &str) -> [f32; 2] {
    match holder.field(name).and_then(|field| field.value()) {
        Some(
            TagFieldData::RealBounds(bounds)
            | TagFieldData::AngleBounds(bounds)
            | TagFieldData::FractionBounds(bounds),
        ) => [bounds.lower, bounds.upper],
        Some(TagFieldData::ShortIntegerBounds(bounds)) => {
            [f32::from(bounds.lower), f32::from(bounds.upper)]
        }
        _ => [0.0; 2],
    }
}

/// The struct holding a field, wherever in the tag it sits.
pub(in crate::app::model_preview) fn holder_of<'a>(
    from: TagStruct<'a>,
    field: &str,
) -> Option<TagStruct<'a>> {
    if from.field(field).is_some() {
        return Some(from);
    }
    from.fields_all()
        .filter_map(|field| field.as_struct())
        .find_map(|inner| holder_of(inner, field))
}

pub(in crate::app::model_preview) fn read_named_string_exact(
    tag_struct: &TagStruct<'_>,
    expected: &str,
) -> Option<String> {
    for field in tag_struct.fields() {
        let name = field.name();
        if field_name_matches(name, expected) {
            match field.value()? {
                TagFieldData::StringId(id) | TagFieldData::OldStringId(id)
                    if !id.string.is_empty() =>
                {
                    return Some(id.string);
                }
                TagFieldData::String(value) | TagFieldData::LongString(value)
                    if !value.is_empty() =>
                {
                    return Some(value);
                }
                _ => {}
            }
        }
    }
    None
}

/// The `n`th field of `holder` named `name`, matched as every lookup here
/// is, by clean name, so markup in the definitions doesn't hide it.
pub(in crate::app::model_preview) fn nth_field<'a>(
    holder: TagStruct<'a>,
    name: &str,
    n: usize,
) -> Option<blam_tags::TagField<'a>> {
    holder
        .fields()
        .filter(|field| field_name_matches(field.name(), name))
        .nth(n)
}

pub(in crate::app::model_preview) fn field_name_matches(actual: &str, expected: &str) -> bool {
    actual.eq_ignore_ascii_case(expected)
        || clean_field_name(actual).eq_ignore_ascii_case(expected)
}

/// The elements of the block at the field path `name` under `holder`.
pub(in crate::app::model_preview) fn path_elements<'a>(
    holder: TagStruct<'a>,
    name: &str,
) -> impl Iterator<Item = TagStruct<'a>> {
    let block = holder.field_path(name).and_then(|field| field.as_block());
    (0..block.as_ref().map_or(0, |block| block.len()))
        .filter_map(move |index| block.as_ref()?.element(index))
}

/// An `rgb` field's three channels.
pub(in crate::app::model_preview) fn rgb(parameter: TagStruct<'_>, name: &str) -> [f32; 3] {
    let color = parameter.read_rgb(name);
    [color.red, color.green, color.blue]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_misspelt_flag_name_is_recorded_as_resolving_to_no_option() {
        let definition = crate::app::loose_fixture::definition("halo3_mcc", "particle");
        let tag = blam_tags::TagFile::new(&definition).expect("the particle definition loads");
        let holder = holder_of(tag.root(), "appearance flags").expect("a particle has appearance flags");
        let ((), read) = name_reads::recording(|| {
            has_flag(holder, "appearance flags", "random u mirror");
            has_flag(holder, "appearance flags", "random u mirorr");
            // A field the struct lacks is no name read at all.
            has_flag(holder, "no field has this name", "random u mirror");
        });
        assert_eq!(
            read,
            [
                ("appearance flags".to_owned(), "random u mirror".to_owned(), true),
                ("appearance flags".to_owned(), "random u mirorr".to_owned(), false),
            ]
        );
    }

    #[test]
    fn a_field_name_matches_by_its_clean_name_not_its_markup_text() {
        assert!(field_name_matches("Diffuse Map", "diffuse map"));
        assert!(field_name_matches("diffuse map*", "diffuse map"));
        assert!(field_name_matches("diffuse map#the base colour", "diffuse map"));
        // The description after `#` is markup, not part of the name.
        assert!(!field_name_matches("diffuse map#the base colour", "diffuse map the base colour"));
    }
}
