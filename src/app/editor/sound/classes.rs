//! Sound classes: the `sncl` summary and shared field helpers.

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
pub(in crate::app) fn draw_sound_classes_summary(ui: &mut Ui, tag: &TagFile, edit: &FieldEditContext<'_>) {
    let Some(classes) = sound_classes_model(ui, tag, edit) else {
        return;
    };
    let count = classes.count;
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
                for (index, row) in &classes.rows {
                    ui.label(RichText::new(format!("{index}")).color(subtle_dark()));
                    ui.label(RichText::new(&row.near).color(text_dark()));
                    ui.label(RichText::new(&row.far).color(text_dark()));
                    ui.label(RichText::new(&row.detail).color(subtle_dark()));
                    ui.end_row();
                }
            });
    });
    ui.add_space(6.0);
}

struct SoundClassesModel {
    count: usize,
    rows: Vec<(usize, SoundClassDistanceRow)>,
}

fn sound_classes_model(ui: &Ui, tag: &TagFile, edit: &FieldEditContext<'_>) -> Option<Arc<SoundClassesModel>> {
    type Cached = ((u64, u64), Option<Arc<SoundClassesModel>>);
    let id = egui::Id::unique(("sound_classes_model", edit.kit, edit.tag_key));
    let revision = edit.document_revision;
    let cacheable = revision != (0, 0);
    if cacheable
        && let Some((cached_revision, model)) = ui.data(|data| data.get_temp::<Cached>(id))
        && cached_revision == revision
    {
        return model;
    }
    let model = tag.root().field("sound classes").and_then(|field| field.as_block()).map(|classes| {
        Arc::new(SoundClassesModel {
            count: classes.len(),
            rows: classes.iter().enumerate().map(|(index, element)| (index, sound_class_distance_row(&element))).collect(),
        })
    });
    if cacheable {
        ui.data_mut(|data| data.insert_temp::<Cached>(id, (revision, model.clone())));
    }
    model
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

pub(super) fn read_real_clean(element: &TagStruct, clean: &str) -> Option<f32> {
    element.read_real(element.field_ci(clean).map(|f| f.name())?)
}

pub(super) fn fmt_real_opt(value: Option<f32>) -> String {
    match value {
        Some(value) => format!("{value:.1}"),
        None => "—".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::editor::state::EditSinks;

    #[test]
    fn the_sound_classes_model_is_reused_until_the_document_changes() {
        let mut tag = TagFile::new(crate::core::test_kits::definitions().join("halo3_mcc/sound_classes.json"))
            .expect("Halo 3 sound classes definition");
        let ctx = egui::Context::default();
        let model_at = |tag: &TagFile, revision| {
            let mut model = None;
            let _ = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
                let mut sinks = EditSinks::default();
                let mut edit = FieldEditContext::read_only(&mut sinks, "test", "classes");
                edit.document_revision = revision;
                model = sound_classes_model(ui, tag, &edit);
            });
            model.expect("a sound classes model")
        };
        let before = model_at(&tag, (1, 0));
        assert!(Arc::ptr_eq(&before, &model_at(&tag, (1, 0))));
        crate::core::document::apply::add_block_element(&mut tag, "sound classes").unwrap();
        let after = model_at(&tag, (1, 1));
        assert_eq!(after.count, before.count + 1);
        assert_eq!(after.rows.len(), before.rows.len() + 1);
    }
}
