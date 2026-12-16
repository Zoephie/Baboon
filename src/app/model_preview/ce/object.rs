//! A classic Halo CE object's load is the engine's
//! (`objects::objects_halo1::load_ce_object`); the preview wraps it for the
//! open document and names the panel's Effects buttons.

use crate::app::TagEntry;
use crate::app::model_preview::data::ModelPreviewData;
use crate::app::model_preview::load::PreviewLoadSettings;
use crate::app::model_preview::load::TagReader;
use blam_sim::objects::objects_halo1::CeObjectLoad;
use blam_tags::TagFile;

/// A Halo CE object's preview: the engine's load of it
/// ([`load_ce_object`](blam_sim::objects::objects_halo1::load_ce_object)) for
/// `entry`, with the names the panel's Play and Fire buttons show.
pub(in crate::app::model_preview) fn load_ce_object(
    model_tag: &TagFile,
    entry: &TagEntry,
    reader: Option<&TagReader>,
    settings: &PreviewLoadSettings,
) -> Result<ModelPreviewData, String> {
    let Some(reader) = reader else {
        return Err("Halo CE object preview requires a loaded source.".to_owned());
    };
    let load = CeObjectLoad {
        detail_level: settings.detail_level,
        weapon: settings.weapon.as_deref(),
        equippable: settings.ce.equippable.as_deref(),
        picks: settings.ce.picks.as_ref(),
    };
    let object = blam_sim::objects::objects_halo1::load_ce_object(reader, model_tag, &load)?;
    let mut data = ModelPreviewData::of(entry.key.clone(), object);
    // A held object's buttons go under its name.
    let held_name = |object: u8| {
        let held = usize::from(object).checked_sub(1)?;
        data.ce.attached.get(held).map(|held| held.name.clone())
    };
    let labels = super::panel::CeEffectLabels::of(
        &data.model.ce.effects,
        &data.model.ce.firing,
        held_name,
    );
    data.ce_effect_labels = labels;
    Ok(data)
}
