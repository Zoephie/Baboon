//! The cards of a decorator patch opened on its own.

use std::cell::RefCell;
use std::sync::Arc;

use blam_render::main::preview_load::LoadError;
use blam_render::render::render_world::WorldId;
use blam_sim::decorators::decorator_placement_reach::{Layout, scatter};
use blam_sim::decorators::decorator_set_model::{PERMUTATION, type_name};
use blam_sim::decorators::decorator_set_patch::{DECORATOR_SET_GROUP, DETAIL_OBJECT_COLLECTION_GROUP, HALO_2_DECORATOR_SET_GROUP};
use blam_sim::decorators::decorator_tag_definitions::DecoratorSetDefinition;
use blam_sim::decorators::decorator_tag_definitions_halo2::Halo2Set;
use blam_sim::decorators::decorators_halo2::{geometry::halo_2_type_name, placement::scatter_halo_2};
use blam_sim::models::render_model_markers::ModelRegionSelection;
use blam_sim::structures::detail_object_definitions_halo1::HaloCeCollection;
use blam_sim::structures::detail_object_tool_handler_halo1::scatter_halo_ce;
use blam_sim::tag_files::{Tags, TagLoadError};
use blam_tags::TagKey;
use eframe::egui::{self, Ui};

use super::cards::{EVERY_GAME, ObjectCard, ObjectCardCx};
use super::rows::{CardRows, name_cell, name_column_width};
use crate::app::model_preview::load::job::{JobKind, LoadJob};
use crate::app::model_preview::next::host::sidebar::{CardDef, CardId, CardReset};
use crate::app::ui_kit::button_icons::ButtonIcon;
use crate::app::ui_kit::checkbox::CheckboxUi as _;
use crate::core::source::store::tag_key;

const SET: u32 = u32::from_be_bytes(DECORATOR_SET_GROUP);
const COLLECTION: u32 = u32::from_be_bytes(DETAIL_OBJECT_COLLECTION_GROUP);
const HALO_2_SET: u32 = u32::from_be_bytes(HALO_2_DECORATOR_SET_GROUP);
const LARGE_PATCH: usize = 100_000;
pub(in crate::app::model_preview) const MOST_PLACEMENTS: usize = 500_000;

pub(super) fn is_decorator_set(cx: &ObjectCardCx<'_, '_>) -> bool {
    matches!(cx.entry.group_tag, SET | COLLECTION | HALO_2_SET)
}

const fn card(id: &'static str, title: &'static str, body: super::cards::ObjectCardFn) -> ObjectCard {
    CardDef {
        id: CardId(id),
        title,
        icon: ButtonIcon::Model,
        games: EVERY_GAME,
        default_open: true,
        needs_level: false,
        header: None,
        body,
        menu: None,
        reset: None,
        shown: Some(is_decorator_set),
    }
}

pub(super) const TYPES: ObjectCard = CardDef {
    reset: Some(CardReset {
        changed: |cx| cx.tab.object.region_selections.values().any(|selection| !selection.enabled),
        reset: |_, cx| cx.tab.object.region_selections.clear(),
    }),
    ..card("decorator_types", "Types", draw_types)
};
pub(super) const LAYOUT: ObjectCard = CardDef {
    reset: Some(CardReset {
        changed: |cx| patch(cx.tab.object.decorator_layout) != patch(Layout::default()),
        reset: |_, cx| {
            let layout = &mut cx.tab.object.decorator_layout;
            (layout.size, layout.count, layout.seed) = patch(Layout::default());
        },
    }),
    ..card("decorator_layout", "Layout", draw_layout)
};
pub(super) const DISTANCE: ObjectCard = CardDef {
    reset: Some(CardReset {
        changed: |cx| {
            let layout = cx.tab.object.decorator_layout;
            (layout.fade, layout.level) != (Layout::default().fade, Layout::default().level)
        },
        reset: |_, cx| {
            let layout = &mut cx.tab.object.decorator_layout;
            (layout.fade, layout.level) = (Layout::default().fade, Layout::default().level);
        },
    }),
    ..card("decorator_distance", "Distance", draw_distance)
};
pub(super) const LIGHTING: ObjectCard = CardDef {
    reset: Some(CardReset {
        changed: |cx| cx.tab.object.decorator_layout.light != Layout::default().light,
        reset: |_, cx| cx.tab.object.decorator_layout.light = Layout::default().light,
    }),
    ..card("decorator_lighting", "Lighting", draw_lighting)
};
pub(super) const WIND: ObjectCard = CardDef {
    shown: Some(|cx| is_decorator_set(cx) && info(cx).is_some_and(|info| info.wind.is_some())),
    reset: Some(CardReset {
        changed: |cx| cx.tab.object.decorator_layout.sway != Layout::default().sway,
        reset: |_, cx| cx.tab.object.decorator_layout.sway = Layout::default().sway,
    }),
    ..card("decorator_wind", "Wind", draw_wind)
};

fn patch(layout: Layout) -> (f32, usize, u32) {
    (layout.size, layout.count, layout.seed)
}

#[derive(Default)]
pub(super) struct DecoratorMemo(RefCell<Memo>);

#[derive(Default)]
struct Memo {
    world: Option<WorldId>,
    job: Option<LoadJob<Info>>,
    info: Option<Arc<Info>>,
    problem: Option<String>,
}

struct Info {
    types: Vec<Kind>,
    levels: Vec<String>,
    distance: String,
    wind: Option<&'static str>,
}

struct Kind {
    name: String,
    draws: bool,
    count: usize,
}

fn info(cx: &ObjectCardCx<'_, '_>) -> Option<Arc<Info>> {
    let world = cx.tab.object.shown()?.world.id;
    let kit = cx.tags?;
    let mut memo = cx.tab.object.permutation_memo.decorators.0.borrow_mut();
    if memo.world != Some(world) {
        let key = tag_key(kit, cx.entry);
        let kit = kit.clone();
        let layout = cx.tab.object.loaded_with.as_ref().map_or_else(Layout::default, |choices| choices.decorators);
        memo.world = Some(world);
        memo.problem = None;
        memo.job = Some(LoadJob::start(&cx.ctx, JobKind::Small, true, move |_| {
            read_info(&kit.tags(), &key, layout).map_err(|error| LoadError::Failed(error.to_string()))
        }));
    }
    if let Some(answer) = memo.job.as_mut().and_then(LoadJob::poll) {
        memo.job = None;
        match answer {
            Ok(info) => memo.info = Some(Arc::new(info)),
            Err(error) => memo.problem = Some(error.to_string()),
        }
    }
    memo.info.clone()
}

fn read_info(tags: &Tags, key: &TagKey, layout: Layout) -> Result<Info, TagLoadError> {
    let kinds = |names: Vec<(String, bool)>| {
        names.into_iter().enumerate().map(|(at, (name, draws))| Kind { name: type_name(at, &name), draws, count: 0 }).collect::<Vec<_>>()
    };
    let mut info = Info { types: Vec::new(), levels: Vec::new(), distance: String::new(), wind: None };
    match key.group {
        SET => {
            let set = tags.runtime::<DecoratorSetDefinition>(key, &())?;
            info.types = kinds(set.types.iter().enumerate().map(|(at, kind)| {
                (kind.mesh_name.clone(), set.levels.iter().enumerate().any(|(level, _)| set.mesh(level, at).is_some()))
            }).collect());
            count(&mut info.types, scatter(&set, layout).into_iter().map(|placement| placement.type_index));
            for (index, level) in set.levels.iter().enumerate() {
                let model = set.level_model(level).map_or("", |model| crate::core::tag_path::name(&model.path));
                info.levels.push(format!("{}: {model}", index + 1));
            }
            info.distance = set.levels.iter().zip(&info.levels).map(|(level, label)| {
                format!("{label}: {}–{} wu", level.lod.start, level.lod.end)
            }).collect::<Vec<_>>().join("\n");
            if set.decimation.is_some() {
                info.distance.push_str("\nLevel 1 thins out with distance.");
            }
            if set.shader.moves() {
                info.wind = Some(if set.shader.moves_in_the_wind() {
                    "Uses the globals’ default wind."
                } else {
                    "Waves follow the set’s wavelength, speed and frequency."
                });
            }
        }
        COLLECTION => {
            let set = tags.runtime::<HaloCeCollection>(key, &())?;
            info.types = kinds(set.types.iter().map(|kind| (kind.name.clone(), kind.frame_count > 0)).collect());
            count(&mut info.types, scatter_halo_ce(&set, layout).into_iter().map(|placement| placement.type_index));
            info.distance = set.types.iter().map(|kind| {
                format!("{}: {}–{} wu", kind.name, kind.near_fade, kind.far_fade)
            }).collect::<Vec<_>>().join("\n");
        }
        HALO_2_SET => {
            let set = tags.runtime::<Halo2Set>(key, &())?;
            info.types = kinds(set.types().enumerate().map(|(at, (class, permutation))| {
                (halo_2_type_name(&set, class, permutation), set.draws(at))
            }).collect());
            let first: Vec<_> = set.classes.iter().scan(0, |first, class| {
                let at = *first;
                *first += class.permutations.len();
                Some(at)
            }).collect();
            count(&mut info.types, scatter_halo_2(&set, layout).into_iter().filter_map(|record| {
                first.get(record.class).map(|first| first + record.permutation)
            }));
            "Permutations shrink away by their fade distance: close by 8 world units, medium by 16, far by 24."
                .clone_into(&mut info.distance);
        }
        _ => {}
    }
    Ok(info)
}

fn count(types: &mut [Kind], placements: impl IntoIterator<Item = usize>) {
    for at in placements {
        if let Some(kind) = types.get_mut(at) {
            kind.count += 1;
        }
    }
}

fn draw_types(ui: &mut Ui, cx: &mut ObjectCardCx<'_, '_>) {
    let Some(info) = info(cx) else {
        let memo = cx.tab.object.permutation_memo.decorators.0.borrow();
        ui.weak(memo.problem.as_deref().unwrap_or("Waiting for decorator types…"));
        return;
    };
    let selections = &mut cx.tab.object.region_selections;
    let width = name_column_width(ui, info.types.iter().map(|kind| kind.name.as_str()), ui.available_width());
    let mut rows = CardRows::default();
    for kind in &info.types {
        let mut enabled = selections.get(&kind.name).is_none_or(|selection| selection.enabled);
        if rows.row(ui, |ui| {
            let changed = ui.add_enabled_ui(kind.draws, |ui| ui.baboon_checkbox(&mut enabled, "").changed()).inner;
            name_cell(ui, &kind.name, width);
            if kind.draws {
                ui.weak(format!("{} placed", kind.count));
            } else {
                ui.weak("no mesh");
            }
            changed
        }) {
            if enabled {
                selections.remove(&kind.name);
            } else {
                selections.insert(kind.name.clone(), ModelRegionSelection { enabled, permutation: PERMUTATION.to_owned() });
            }
        }
    }
}

fn draw_layout(ui: &mut Ui, cx: &mut ObjectCardCx<'_, '_>) {
    let info = info(cx);
    let loaded = cx.tab.object.loaded_with.as_ref().map(|choices| patch(choices.decorators));
    let layout = &mut cx.tab.object.decorator_layout;
    let names = ["Patch size", "Count", "Seed"];
    let width = name_column_width(ui, names, ui.available_width());
    let mut rows = CardRows::default();
    rows.row(ui, |ui| {
        name_cell(ui, names[0], width);
        ui.add(egui::DragValue::new(&mut layout.size).range(0.25..=f32::MAX).speed(0.1).suffix(" wu"));
    });
    rows.row(ui, |ui| {
        name_cell(ui, names[1], width);
        ui.add(egui::DragValue::new(&mut layout.count).range(0..=MOST_PLACEMENTS).speed(5.0))
            .on_hover_text("How many to place. Fewer fit where types keep their distance.");
        if loaded == Some(patch(*layout))
            && let Some(info) = info
        {
            let placed: usize = info.types.iter().map(|kind| kind.count).sum();
            if placed < layout.count {
                ui.weak(format!("{placed} fit"));
            }
        }
    });
    rows.row(ui, |ui| {
        name_cell(ui, names[2], width);
        ui.add(egui::DragValue::new(&mut layout.seed));
    });
    if layout.count > LARGE_PATCH {
        ui.weak("A patch this large is slow to lay out and draw.");
    }
}

fn draw_distance(ui: &mut Ui, cx: &mut ObjectCardCx<'_, '_>) {
    let info = info(cx);
    let layout = &mut cx.tab.object.decorator_layout;
    ui.baboon_checkbox(&mut layout.fade, "Fade with distance");
    let Some(info) = info else { return };
    if info.levels.len() > 1 {
        layout.level = layout.level.min(info.levels.len() - 1);
        ui.add_enabled_ui(!layout.fade, |ui| {
            crate::app::ui_kit::ValueComboBox::from_id_salt("decorator_shown_level")
                .selected_text(&info.levels[layout.level])
                .show_ui(ui, |ui| {
                    for (index, model) in info.levels.iter().enumerate() {
                        ui.selectable_value(&mut layout.level, index, model);
                    }
                });
        }).response.on_hover_text("The level drawn whole while fade with distance is off.");
    }
    ui.weak(&info.distance);
}

fn draw_lighting(ui: &mut Ui, cx: &mut ObjectCardCx<'_, '_>) {
    ui.add(egui::Slider::new(&mut cx.tab.object.decorator_layout.light, 0.0..=2.0).fixed_decimals(2).text("Light"))
        .on_hover_text("The light a level’s lightmap would bake into each decorator, as a share of the preview’s stand-in.");
}

fn draw_wind(ui: &mut Ui, cx: &mut ObjectCardCx<'_, '_>) {
    ui.baboon_checkbox(&mut cx.tab.object.decorator_layout.sway, "Sway");
    if let Some(hint) = info(cx).and_then(|info| info.wind) {
        ui.weak(hint);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forced_level_and_wind_do_not_change_the_scattered_patch() {
        let initial = Layout::default();
        let view_choices = Layout { fade: true, sway: false, level: 3, ..initial };
        assert_eq!(patch(view_choices), patch(initial));
        assert_ne!(patch(Layout { seed: initial.seed + 1, ..initial }), patch(initial));
    }
}
