//! The kit's weapons a unit can hold, listed for the panel's picker (what a
//! unit's animations let it hold is the engine's: `blam_sim::units`).

use crate::app::tag_path;
use crate::app::model_preview::load::TagReader;
use blam_sim::tag_files::tag_fields::{has_flag, holder_of};
use blam_sim::units::unit_animation::{CAN_BE_DUAL, Equippable, ONLY_DUAL, accepts, graph_entries, string_id_in, unit_graph};
use blam_sim::units::units::WeaponOption;
use crate::app::model_preview::load::loose_weapon_paths;
use blam_tags::TagFile;

/// The loose folder's weapons `unit`'s animations let it hold, by class then
/// name: every `.weapon` in the kit is read, so this runs on a worker, when
/// the picker first opens.
pub(in crate::app::model_preview) fn list_unit_weapons(
    reader: &TagReader,
    unit: &TagFile,
) -> Vec<Equippable> {
    let Some(root) = reader.source().loose_root() else {
        return Vec::new();
    };
    let Some(tag) = unit_graph(reader, unit) else {
        return Vec::new();
    };
    let graph = graph_entries(&tag);
    let mut found: Vec<_> = loose_weapon_paths(root)
        .into_iter()
        .filter_map(|path| {
            let weapon = reader.load(&path, "weapon", *b"weap").ok()?;
            let class = string_id_in(&weapon, "weapon class");
            let kind = string_id_in(&weapon, "weapon name");
            accepts(&graph, &class, &kind).then(|| {
                // The weapon's own `flags` sit beside its `magazines`.
                let holder = holder_of(weapon.root(), "magazines");
                let has =
                    |flag: &str| holder.is_some_and(|holder| has_flag(holder, "flags", flag));
                Equippable {
                    option: WeaponOption {
                        name: tag_path::name(&path).to_owned(),
                        path,
                        class,
                    },
                    kind,
                    dual: has(CAN_BE_DUAL) || has(ONLY_DUAL),
                    only_dual: has(ONLY_DUAL),
                }
            })
        })
        .collect();
    found.sort_by(|a, b| (&a.option.class, &a.option.name).cmp(&(&b.option.class, &b.option.name)));
    found
}
