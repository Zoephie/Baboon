//! Sound classes: the `sncl` summary and the field-name helpers it reads with.

use super::*;

/// The `sound_classes` (`sncl`) tag group.
pub(in crate::app) fn is_sound_classes_group(group_tag: u32) -> bool {
    &group_tag.to_be_bytes() == b"sncl"
}

/// Cross-game-normalized overview of a `sound_classes` tag: one row per sound
/// class with its near/far distance and a detail column, reading whichever
/// distance layout the game uses (classic H2/H3/ODST keep `distance bounds`
/// directly on the entry; Reach/H4/H2A nest them under `distance parameters`).
/// Read-only — the full editable field tree still renders below.
pub(in crate::app) fn draw_sound_classes_summary(ui: &mut Ui, tag: &TagFile) {
    let Some(classes) = tag
        .root()
        .field("sound classes")
        .and_then(|field| field.as_block())
    else {
        return;
    };
    let count = classes.len();
    egui::CollapsingHeader::new(
        RichText::new(format!("Sound Classes Overview ({count})"))
            .strong()
            .color(text_dark()),
    )
    .id_salt("sound_classes_overview")
    .default_open(true)
    .show(ui, |ui| {
        if count == 0 {
            ui.label(RichText::new("(no sound classes)").color(subtle_dark()));
            return;
        }
        egui::Grid::new("sound_classes_overview_grid")
            .striped(true)
            .num_columns(4)
            .show(ui, |ui| {
                for header in ["#", "near", "far", "detail"] {
                    ui.label(RichText::new(header).strong().color(subtle_dark()));
                }
                ui.end_row();
                for index in 0..count {
                    let Some(element) = classes.element(index) else {
                        continue;
                    };
                    let row = sound_class_distance_row(&element);
                    ui.label(RichText::new(format!("{index}")).color(subtle_dark()));
                    ui.label(RichText::new(row.near).color(text_dark()));
                    ui.label(RichText::new(row.far).color(text_dark()));
                    ui.label(RichText::new(row.detail).color(subtle_dark()));
                    ui.end_row();
                }
            });
    });
    ui.add_space(6.0);
}

pub(in crate::app::editor) struct SoundClassDistanceRow {
    pub(in crate::app::editor) near: String,
    pub(in crate::app::editor) far: String,
    pub(in crate::app::editor) detail: String,
}

pub(in crate::app::editor) fn sound_class_distance_row(element: &TagStruct) -> SoundClassDistanceRow {
    // Modern (Reach/H4/H2A): scalar distances nested under `distance parameters`.
    if let Some(params) = element.descend("distance parameters") {
        let near = read_real_clean(&params, "minimum distance");
        let far = read_real_clean(&params, "maximum distance");
        let mut detail = Vec::new();
        if let Some(attack) = read_real_clean(&params, "attack distance") {
            detail.push(format!("attack {attack:.1}"));
        }
        if let Some(sustain) = read_real_clean(&params, "sustain db") {
            detail.push(format!("sustain {sustain:.1}dB"));
        }
        return SoundClassDistanceRow {
            near: fmt_real_opt(near),
            far: fmt_real_opt(far),
            detail: detail.join(", "),
        };
    }
    // Classic (H2/H3/ODST): `distance bounds` real_bounds directly on the entry.
    if let Some(bounds_name) = element.field_ci("distance bounds").map(|f| f.name()) {
        let bounds = element.read_real_bounds(bounds_name);
        let detail = if let Some(attack_name) = element.field_ci("attack bounds").map(|f| f.name()) {
            let attack = element.read_real_bounds(attack_name);
            format!("attack {:.1}..{:.1}", attack.lower, attack.upper)
        } else if let Some(silence) = element
            .field_names()
            .find(|name| name.to_ascii_lowercase().contains("silence"))
            .and_then(|name| element.read_real(name))
        {
            format!("inner silence {silence:.1}")
        } else {
            String::new()
        };
        return SoundClassDistanceRow {
            near: format!("{:.1}", bounds.lower),
            far: format!("{:.1}", bounds.upper),
            detail,
        };
    }

    SoundClassDistanceRow {
        near: "—".to_owned(),
        far: "—".to_owned(),
        detail: String::new(),
    }
}

/// A name field's text, whichever way the game stores it: a string id in
/// Halo 2 onward, a fixed 32-character `string` in Halo CE (permutation and
/// pitch-range names), or a long string. Reading only string ids named every
/// Halo CE row by its index (`#0`, `pitch range 0`), and extraction wrote
/// `#0.wav`, losing the names the tag holds.
pub(in crate::app) fn read_name_text(element: &TagStruct<'_>, full: &str) -> Option<String> {
    element
        .read_string_id(full)
        .or_else(|| element.read_string(full))
        .or_else(|| element.read_long_string(full))
        .filter(|name| !name.is_empty())
}

/// Resolve a field by its cleaned (display) name, ignoring letter case, and
/// return the full stored name to pass to typed readers. A thin wrapper over
/// the engine's `TagStruct::field_ci` kept for the source listings in
/// `search/`; the sound views call `field_ci` directly.
pub(in crate::app) fn find_full_field_name<'a>(
    element: &TagStruct<'a>,
    clean: &str,
) -> Option<&'a str> {
    element.field_ci(clean).map(|field| field.name())
}

pub(super) fn read_real_clean(element: &TagStruct, clean: &str) -> Option<f32> {
    element.read_real(element.field_ci(clean).map(|f| f.name())?)
}

pub(super) fn fmt_real_opt(value: Option<f32>) -> String {
    match value {
        Some(value) => format!("{value:.1}"),
        None => "—".to_owned(),
    }
}
