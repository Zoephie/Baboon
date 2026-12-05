//! How a field's name and type read in the editor: units, help text and
//! enum labels.

use super::*;

/// Presentation preserves literal bracket annotations as well as `/`.
pub(in crate::app) fn display_field_name(name: &str) -> String {
    blam_tags::parse_field_name(name).display().into_owned()
}

/// How many names [`field_display_meta`] keeps before it starts over: more
/// than a kit's schemas name, so a session's rows are each parsed once.
const FIELD_META_CACHE_LIMIT: usize = 1 << 16;

/// The display meta for a field named `name`, parsed once per name: it
/// depends on the name alone, and every visible row asks for it every frame.
/// A copy is a handful of `Arc` clones.
pub(in crate::app) fn field_display_meta(name: &str) -> FieldDisplayMeta {
    thread_local! {
        static PARSED: std::cell::RefCell<HashMap<Box<str>, FieldDisplayMeta>> =
            std::cell::RefCell::new(HashMap::new());
    }
    PARSED.with(|parsed| {
        let mut parsed = parsed.borrow_mut();
        if let Some(meta) = parsed.get(name) {
            return meta.clone();
        }
        if parsed.len() >= FIELD_META_CACHE_LIMIT {
            parsed.clear();
        }
        let meta = parse_field_display_meta(name);
        parsed.insert(name.into(), meta.clone());
        meta
    })
}

fn parse_field_display_meta(name: &str) -> FieldDisplayMeta {
    // The engine owns the canonical field-name markup grammar (Foundation's
    // `TagFieldNameInfo`). We map its decomposition onto Baboon's display meta.
    // Note the Foundation marker semantics adopted here: `*` = read-only,
    // `!` = hidden/expert-only (Baboon's `advanced` gate). See
    // `blam_tags::field_name`.
    let info = blam_tags::parse_field_name(name);
    FieldDisplayMeta {
        // The label is derived from the field's own name, so it is the one string
        // a row has to build; the rest are shared with the definition when an
        // entry covers the field (see `field_meta_for_entry`).
        label: std::sync::Arc::from(info.display().as_ref()),
        unit: info.units.map(std::sync::Arc::from),
        range: info.range_text().map(|range| std::sync::Arc::from(range.as_ref())),
        help: info.description.map(std::sync::Arc::from),
        tag_reference_allowed: std::sync::Arc::from(Vec::new()),
        read_only: info.read_only,
        advanced: info.hidden,
        slider: None,
    }
}

/// Metadata shown after a field's value: the unit (preferred over the type
/// name), then the `[range]` hint if present.
pub(in crate::app) fn field_suffix(meta: &FieldDisplayMeta, type_name: &str) -> String {
    let base = meta
        .unit
        .as_deref()
        .map(str::to_owned)
        .unwrap_or_else(|| clean_type_name(type_name));
    match &meta.range {
        Some(range) => {
            if base.is_empty() {
                range.to_string()
            } else {
                format!("{base} {range}")
            }
        }
        None => base,
    }
}

/// An enum or flags option name is marked up as a field name is (`#` help,
/// `&` display name, `!` hidden): Foundation reads both with
/// `TagFieldNameInfo`, so the label is the parsed one.
pub(in crate::app) fn enum_option_label(options: &[&str], selected: i64) -> String {
    if selected < 0 {
        return "NONE".to_owned();
    }
    options
        .get(selected as usize)
        .map(|name| format!("{selected}. {}", field_display_meta(name).label))
        .unwrap_or_else(|| selected.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn halo2_hud_state_flags_have_distinct_visible_labels() {
        let path = locate_definitions_root().join("halo2_mcc/new_hud_definition.json");
        let definition: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(path).unwrap(),
        ).unwrap();
        let fields = definition["structs"]["hud_widget_state_definition_struct_2"]["fields"]
            .as_array().unwrap();
        let mut labels = std::collections::HashSet::new();
        for field in fields.iter().filter(|field| field["type"] == "word_flags") {
            let name = field["name"].as_str().unwrap();
            let meta = field_display_meta(name);
            assert_eq!(&*meta.label, name, "literal YES/NO prefix must remain visible");
            assert!(!meta.label.is_empty(), "missing HUD state flag label: {name}");
            assert!(labels.insert(meta.label.clone()), "duplicate HUD state flag label: {name}");
            assert!(meta.range.is_none(), "HUD flag name interpreted as a numeric range: {name}");
            assert!(!meta.advanced && !meta.read_only, "HUD state flags need ordinary editing: {name}");
            let options = definition["enums_flags"][field["definition"].as_str().unwrap()]["options"]
                .as_array().expect("HUD state flags have named options");
            assert!(!options.is_empty());
        }
        assert_eq!(labels.len(), 8);
    }

    /// A name is parsed once: asking again shares the first answer's text.
    #[test]
    fn a_fields_display_meta_is_parsed_once_per_name() {
        let first = field_display_meta("spread angle:degrees#how far apart");
        let again = field_display_meta("spread angle:degrees#how far apart");
        assert!(std::sync::Arc::ptr_eq(&first.label, &again.label));
        assert!(std::sync::Arc::ptr_eq(&first.tag_reference_allowed, &again.tag_reference_allowed));
        assert_eq!(&*again.label, &*parse_field_display_meta("spread angle:degrees#how far apart").label);
    }

    // Editor unit and fixture tests.

    #[test]
    fn field_meta_uses_foundation_marker_semantics() {
        // Foundation semantics (adopted from `TagFieldNameInfo`): `*` = read-only,
        // `!` = hidden/expert-only (Baboon's `advanced` gate). Presence-tested, so
        // order and combination don't matter — the old `ends_with` parser dropped
        // `*` on `angle*!`.
        let ro = field_display_meta("a position*");
        assert!(ro.read_only && !ro.advanced, "'*' => read-only");

        let hidden = field_display_meta("activity!");
        assert!(
            hidden.advanced && !hidden.read_only,
            "'!' => hidden/advanced"
        );

        let both = field_display_meta("angle*!");
        assert!(both.read_only, "combined: '*' still read-only");
        assert!(both.advanced, "combined: '!' still hidden");
        assert_eq!(&*both.label, "angle");

        let both_rev = field_display_meta("aabb center!*");
        assert!(both_rev.read_only && both_rev.advanced, "order-independent");
        assert_eq!(&*both_rev.label, "aabb center");
    }

    #[test]
    fn enum_option_label_shows_the_parsed_name() {
        let options = [
            "none",
            "strict deviation angle#deviation angle is allowed",
            "best score&medium compression",
        ];
        assert_eq!(enum_option_label(&options, 1), "1. strict deviation angle");
        assert_eq!(enum_option_label(&options, 2), "2. medium compression");
        assert_eq!(enum_option_label(&options, -1), "NONE");
    }

    #[test]
    fn field_meta_separates_range_from_unit_and_suffix_shows_both() {
        // Range in the unit slot: unit is empty, range captured; suffix shows
        // the type (no unit) followed by the range.
        let m = field_display_meta("acceleration scale:[0,+inf]#marine 1.0, grunt 1.4");
        assert_eq!(&*m.label, "acceleration scale");
        assert_eq!(m.unit, None);
        assert_eq!(m.range.as_deref(), Some("[0,+inf]"));
        assert_eq!(m.help.as_deref(), Some("marine 1.0, grunt 1.4"));
        assert_eq!(field_suffix(&m, "real"), "real [0,+inf]");

        // Range bare in the name (no colon): pulled out of the label.
        let m = field_display_meta("max sounds per tag [1,16]#max sounds");

        assert_eq!(&*m.label, "max sounds per tag");
        assert_eq!(m.range.as_deref(), Some("[1,16]"));
        assert_eq!(field_suffix(&m, "long_integer"), "long integer [1,16]");

        // Real unit, no range: unit wins over the type, no range appended.
        let m = field_display_meta("preemption time:ms#replaces after this many ms");
        assert_eq!(m.unit.as_deref(), Some("ms"));
        assert_eq!(m.range, None);
        assert_eq!(field_suffix(&m, "short_integer"), "ms");

        // Unit AND range together: unit first, then range.
        let m = field_display_meta("auto-exposure delay:[0.1-1]seconds#how long");
        assert_eq!(m.unit.as_deref(), Some("seconds"));
        assert_eq!(m.range.as_deref(), Some("[0.1-1]"));
        assert_eq!(field_suffix(&m, "real"), "seconds [0.1-1]");
    }
}
