//! The material-effects summary.

use super::*;

/// The `material_effects` (`foot`) tag group.
pub(in crate::app) fn is_material_effects_group(group_tag: u32) -> bool {
    &group_tag.to_be_bytes() == b"foot"
}

/// All block fields of a struct, paired with their cleaned display label.
pub(in crate::app::editor) fn block_fields<'a>(element: &TagStruct<'a>) -> Vec<(String, TagBlock<'a>)> {
    element
        .field_names()
        .filter_map(|name| {
            element
                .field(name)
                .and_then(|field| field.as_block())
                .map(|block| (clean_field_name(name), block))
        })
        .collect()
}

/// Whether a material-effects block is a deprecated one, such as `old
/// materials (DO NOT USE)`: its clean label begins with the word "old". A
/// label merely holding those letters (`threshold`) is not.
pub(super) fn is_deprecated_old_block(label: &str) -> bool {
    label.get(..4).is_some_and(|head| head.eq_ignore_ascii_case("old "))
}

/// Every set tag reference (group, path) on a struct (skips empty references).
/// Value-based so it doesn't depend on the field's name (which varies: `effect`/
/// `sound` in CE vs `tag (effect or sound)`/`secondary tag` in modern games).
pub(super) fn struct_tag_refs(element: &TagStruct) -> Vec<(u32, String)> {
    element
        .field_names()
        .filter_map(|name| element.read_tag_ref_with_group(name))
        .filter(|(_, path)| !path.is_empty())
        .collect()
}

/// Every set tag reference on a struct paired with its cleaned field-name label
/// (`(label, group, path)`) — used to name a sound_looping track's in/loop/out
/// components.
pub(super) fn struct_tag_refs_labeled(element: &TagStruct) -> Vec<(String, u32, String)> {
    element
        .field_names()
        .filter_map(|name| {
            element
                .read_tag_ref_with_group(name)
                .filter(|(_, path)| !path.is_empty())
                .map(|(group, path)| (clean_field_name(name), group, path))
        })
        .collect()
}

pub(super) struct MaterialEffectRow {
    effect: usize,
    block: String,
    name: String,
    tags: Vec<(u32, String)>,
}

/// How many rows the overview lists.
const MAX_ROWS: usize = 600;

/// What the overview shows of a tag.
struct MaterialEffectsModel {
    effects: usize,
    rows: Vec<MaterialEffectRow>,
    /// References on the rows listed.
    total_refs: usize,
    /// Set only when a row is left out: a tag of exactly [`MAX_ROWS`] rows
    /// shows them all and says nothing of more.
    truncated: bool,
}

/// The tag's [`MaterialEffectsModel`], `None` without an `effects` block.
/// Kept per document revision, as walking hundreds of materials every frame
/// costs more than drawing them; a context without a revision reads it every
/// time.
fn material_effects_model(ui: &Ui, tag: &TagFile, edit: &FieldEditContext<'_>) -> Option<Arc<MaterialEffectsModel>> {
    type Cached = ((u64, u64), Option<Arc<MaterialEffectsModel>>);
    let id = egui::Id::unique(("material_effects_model", edit.kit, edit.tag_key));
    let cacheable = edit.document_revision != (0, 0);
    if cacheable
        && let Some((revision, model)) = ui.data(|data| data.get_temp::<Cached>(id))
        && revision == edit.document_revision
    {
        return model;
    }
    let model = build_material_effects_model(tag).map(Arc::new);
    if cacheable {
        ui.data_mut(|data| data.insert_temp::<Cached>(id, (edit.document_revision, model.clone())));
    }
    model
}

/// [`material_effects_model`], read from the tag.
fn build_material_effects_model(tag: &TagFile) -> Option<MaterialEffectsModel> {
    let effects = tag.root().block_containing("effect")?;
    let mut model = MaterialEffectsModel { effects: effects.len(), rows: Vec::new(), total_refs: 0, truncated: false };
    for effect_index in 0..effects.len() {
        let Some(effect) = effects.element(effect_index) else {
            continue;
        };
        for (block_label, materials) in block_fields(&effect) {
            if is_deprecated_old_block(&block_label) {
                continue;
            }
            for material_index in 0..materials.len() {
                let Some(material) = materials.element(material_index) else {
                    continue;
                };
                if model.rows.len() >= MAX_ROWS {
                    model.truncated = true;
                    return Some(model);
                }
                let name = material.field_containing("material name").map(|f| f.name())
                    .and_then(|full| read_name_text(&material, full))
                    .filter(|name| !name.is_empty())
                    .unwrap_or_else(|| format!("#{material_index}"));

                let tags = struct_tag_refs(&material);
                model.total_refs += tags.len();
                model.rows.push(MaterialEffectRow {
                    effect: effect_index,
                    block: block_label.clone(),
                    name,
                    tags,
                });
            }
        }
    }
    Some(model)
}

/// Cross-game-normalized overview of a `material_effects` (`foot`) tag. Flattens
/// the `effects` block and each effect's per-material sub-blocks into rows of
/// (effect #, block, material name, referenced tag(s)). Deprecated `old
/// materials` sub-blocks are skipped; references are read by value so the
/// CE (`effect`/`sound`) and modern (`tag`/`secondary tag`) field names both
/// work. Each referenced tag is clickable to open it.
pub(in crate::app) fn draw_material_effects_summary(
    ui: &mut Ui,
    tag: &TagFile,
    edit: &mut FieldEditContext<'_>,
) {
    let Some(model) = material_effects_model(ui, tag, edit) else {
        return;
    };

    let mut to_open: Option<OpenTagRequest> = None;
    egui::CollapsingHeader::new(
        RichText::new(format!(
            "Material Effects Overview ({} effects, {})",
            model.effects,
            partial_count(model.total_refs, "references", model.truncated.then_some((MAX_ROWS, "rows")))
        ))
        .strong()
        .color(text_dark()),
    )
    .id_salt("material_effects_overview")
    .default_open(model.rows.len() <= 40)
    .show(ui, |ui| {
        if model.rows.is_empty() {
            ui.label(RichText::new("(no material entries)").color(subtle_dark()));
            return;
        }
        crate::app::ScrollArea::vertical()
            .id_salt("material_effects_overview_scroll")
            .max_height(280.0)
            .show(ui, |ui| {
                egui::Grid::new("material_effects_overview_grid")
                    .striped(true)
                    .num_columns(4)
                    .show(ui, |ui| {
                        for header in ["effect", "block", "material", "tag(s)"] {
                            ui.label(RichText::new(header).strong().color(subtle_dark()));
                        }
                        ui.end_row();
                        for row in &model.rows {
                            ui.label(
                                RichText::new(format!("#{}", row.effect)).color(subtle_dark()),
                            );
                            ui.label(RichText::new(&row.block).color(subtle_dark()));
                            ui.label(RichText::new(&row.name).color(text_dark()));
                            if let Some(request) = draw_ref_cell(ui, &row.tags) {
                                to_open = Some(request);
                            }
                            ui.end_row();
                        }
                    });
                if model.truncated {
                    ui.label(RichText::new("… more rows not shown").color(subtle_dark()));
                }
            });
    });
    if to_open.is_some() {
        edit.out.open_request = to_open;
    }
    ui.add_space(6.0);
}
