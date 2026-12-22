//! In-memory checks of the preview load and change queue.

use std::path::Path;
use std::sync::Arc;

use blam_render::main::load_pool::LoadPool;
use blam_render::main::preview_load::{LoadServices, PreviewLoad};
use blam_sim::tag_files::test_kits::{kit, kit_source};
use blam_tags::game::GameId;
use blam_tags::{ChangeCause, ChangedParts, StoreId, TagChange, TagFileName, TagKey, TagReadList, TagVersion};

use super::changes::{DueChanges, TagChanges};
use super::jobs::{reject_adoption, relabel_reports};
use super::settings::{LoadNeed, ObjectChoices};
use crate::app::model_preview::state::{ModelPreviewState, ObjectAdoption, PreviewTab};

fn key(name: &str) -> TagKey {
    let store = StoreId::of(Path::new("preview change tests"), None, None);
    TagKey::of(store, &TagFileName::new(u32::from_be_bytes(*b"mode"), "render_model", name))
}

fn version(revision: u64) -> TagVersion {
    TagVersion::Document { id: 1, revision }
}

fn change(tag: &TagKey, from: u64, to: u64, parts: ChangedParts) -> TagChange {
    TagChange { tag: tag.clone(), from: version(from), to: version(to), parts, cause: ChangeCause::Edit, settled: true }
}

#[test]
fn a_content_free_change_relabels_only_the_version_it_actually_saved() {
    let own = key("body");
    let mut reads = TagReadList::default();
    reads.set(&own, version(1));
    let mut waiting = TagChanges::default();
    waiting.note(&[change(&own, 1, 2, ChangedParts::Nothing)], &own, &mut reads);
    assert!(waiting.take().is_none());
    assert!(reads.get(&own).is_some_and(|read| read.same(&version(2))));

    waiting.note(&[change(&own, 3, 4, ChangedParts::Nothing)], &own, &mut reads);
    let Some(DueChanges::Tags(changes)) = waiting.take() else { panic!("the unseen content changed") };
    assert_eq!(changes[0].parts, ChangedParts::Whole);
}

#[test]
fn the_first_load_follows_a_change_of_its_own_tag() {
    let own = key("body");
    let another = key("other");
    let mut waiting = TagChanges::default();
    waiting.note(
        &[change(&another, 1, 2, ChangedParts::Whole), change(&own, 1, 2, ChangedParts::Whole)],
        &own,
        &mut TagReadList::default(),
    );
    let Some(DueChanges::Tags(changes)) = waiting.take() else { panic!("the page's tag changed") };
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].tag, own);
}

#[test]
fn a_change_during_work_uses_the_dependencies_actually_read() {
    let own = key("body");
    let dependency = key("new dependency");
    let ignored = key("unused");
    let mut waiting = TagChanges::default();
    waiting.begins();
    waiting.note(
        &[
            change(&dependency, 1, 2, ChangedParts::Whole),
            change(&ignored, 1, 2, ChangedParts::Whole),
            change(&dependency, 2, 3, ChangedParts::Nothing),
        ],
        &own,
        &mut TagReadList::default(),
    );
    assert!(waiting.take().is_none());
    let mut loaded = TagReadList::default();
    loaded.set(&dependency, version(1));
    waiting.landed(&own, &mut loaded);
    let Some(DueChanges::Tags(changes)) = waiting.take() else { panic!("the loaded dependency changed") };
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].tag, dependency);
    assert!(changes[0].to.same(&version(3)));
    assert_eq!(changes[0].parts, ChangedParts::Whole);
}

#[test]
fn undo_to_the_version_on_show_needs_no_refresh() {
    let own = key("body");
    let mut waiting = TagChanges::default();
    let mut reads = TagReadList::default();
    reads.set(&own, version(1));
    waiting.note(
        &[change(&own, 1, 2, ChangedParts::Whole), change(&own, 2, 1, ChangedParts::Whole)],
        &own,
        &mut reads,
    );
    assert!(waiting.take().is_none());
}

#[test]
fn an_unseen_content_free_save_invalidates_a_candidate_built_from_the_older_file() {
    let own = key("body");
    let mut waiting = TagChanges::default();
    let mut reads = TagReadList::default();
    reads.set(&own, version(1));
    waiting.begins();
    waiting.note(&[change(&own, 2, 3, ChangedParts::Nothing)], &own, &mut reads);
    assert!(waiting.interrupts(&reads));

    reads.set(&own, version(2));
    assert!(!waiting.interrupts(&reads));
    waiting.landed(&own, &mut reads);
    assert!(waiting.take().is_none());
    assert!(reads.get(&own).is_some_and(|read| read.same(&version(3))));
}

#[test]
fn cancelling_a_load_replays_its_claimed_changes_before_newer_changes() {
    let own = key("body");
    let shader = key("shader");
    let mut reads = TagReadList::default();
    reads.set(&own, version(1));
    reads.set(&shader, version(1));
    let mut waiting = TagChanges::default();
    waiting.note(&[change(&shader, 1, 2, ChangedParts::Whole)], &own, &mut reads);
    let Some(DueChanges::Tags(claimed)) = waiting.take() else { panic!("a changed shader") };
    waiting.begins();
    waiting.note(&[change(&shader, 2, 3, ChangedParts::Nothing)], &own, &mut reads);

    waiting.give_back(claimed);
    waiting.landed(&own, &mut reads);
    let Some(DueChanges::Tags(changes)) = waiting.take() else { panic!("the cancelled load still owes a refresh") };
    assert_eq!(changes.len(), 1);
    assert!(changes[0].from.same(&version(1)));
    assert!(changes[0].to.same(&version(3)));
    assert_eq!(changes[0].parts, ChangedParts::Whole);
}

#[test]
fn renderer_refusal_keeps_the_prior_world_and_its_play_head() {
    let own = key("body");
    let mut tab = PreviewTab::default();
    tab.object = ModelPreviewState::loaded_empty_for_test("body");
    tab.object.animation.time = 2.5;
    let old = tab.object.shown().expect("the accepted preview").world.id;
    tab.object.shown_mut().unwrap().reads.set(&own, version(1));
    let mut replacement = ModelPreviewState::loaded_empty_for_test("body");
    let loaded = replacement.data.take().unwrap().unwrap();
    let claimed = [change(&own, 1, 2, ChangedParts::Whole)];
    tab.changes.begins();
    tab.object.adoption = Some(ObjectAdoption { loaded, claimed: claimed.to_vec() });
    assert!(!tab.rows_ready());

    reject_adoption(&mut tab, &own, Some("out of memory".to_owned()));

    assert_eq!(tab.object.shown().expect("the retained preview").world.id, old);
    assert_eq!(tab.object.animation.time, 2.5);
    assert!(tab.object.adoption.is_none());
    assert_eq!(tab.object.adoption_failure.as_deref(), Some("out of memory"));
    assert_eq!(tab.object.load_changes.len(), 1);
    assert!(tab.reads().and_then(|reads| reads.get(&own)).is_some_and(|read| read.same(&version(1))));
}

#[test]
fn a_report_result_relabels_a_save_but_rejects_a_changed_input() {
    let own = key("report source");
    let unrelated = key("not read by reports");
    let mut reads = TagReadList::default();
    reads.set(&own, version(1));
    assert!(relabel_reports(&mut reads, &[
        change(&unrelated, 1, 2, ChangedParts::Whole),
        change(&own, 1, 2, ChangedParts::Nothing),
    ]));
    assert!(reads.get(&own).is_some_and(|read| read.same(&version(2))));
    assert!(!relabel_reports(&mut reads, &[change(&own, 2, 3, ChangedParts::Whole)]));
    assert!(!relabel_reports(&mut reads, &[change(&own, 3, 4, ChangedParts::Nothing)]));
}

#[test]
fn choices_only_reload_what_their_inputs_require() {
    let initial = ModelPreviewState::default();
    let loaded = ObjectChoices::of(&initial);
    let need = |edit: fn(&mut ModelPreviewState)| {
        let mut state = ModelPreviewState::default();
        edit(&mut state);
        ObjectChoices::of(&state).need_from(&loaded)
    };
    assert_eq!(need(|_| {}), LoadNeed::Nothing);
    assert_eq!(need(|state| state.show_collision = true), LoadNeed::Nothing);
    assert_eq!(need(|state| state.decorator_layout.fade = !state.decorator_layout.fade), LoadNeed::Nothing);
    assert_eq!(need(|state| state.decorator_layout.sway = !state.decorator_layout.sway), LoadNeed::Nothing);
    assert_eq!(need(|state| state.decorator_layout.level += 1), LoadNeed::Nothing);
    assert_eq!(need(|state| state.decorator_layout.size += 1.0), LoadNeed::Again);
    assert_eq!(need(|state| state.decorator_layout.count += 1), LoadNeed::Again);
    assert_eq!(need(|state| state.decorator_layout.seed += 1), LoadNeed::Again);
    assert_eq!(need(|state| state.decorator_layout.light += 0.25), LoadNeed::Again);
    assert_eq!(need(|state| state.detail_level = Some(0)), LoadNeed::Again);
    assert_eq!(need(|state| state.weapon = Some(r"objects\weapons\rifle".into())), LoadNeed::Again);
    assert_eq!(need(|state| state.secondary_weapon = Some(r"objects\weapons\pistol".into())), LoadNeed::Again);
    assert_eq!(need(|state| state.next_picks.variant = Some("damaged".into())), LoadNeed::Again);
    assert_eq!(need(|state| state.game_shaders = true), LoadNeed::All);
    assert_eq!(need(|state| state.campaign_evolved.high_detail = false), LoadNeed::All);
}

#[test]
fn a_render_model_opened_alone_loads_in_plain_mode_and_records_its_tag() {
    let game = GameId::Halo3;
    let (Some(kit), Some(source)) = (kit(game), kit_source(game)) else { return };
    let path = r"objects\weapons\rifle\assault_rifle\assault_rifle";
    let key = kit.tags().key((b"mode", path)).expect("render model key");
    let choices = ObjectChoices::of(&ModelPreviewState::default());
    let services = LoadServices {
        kit,
        shaders: blam_shade::shader_library::ShaderLibrary::new(Default::default()),
        sink: None,
        cancel: Default::default(),
        progress: Arc::default(),
        pool: LoadPool::single(),
    };
    let shown = PreviewLoad::new(services).object(choices.request(&key, &source)).expect("load the shipped render model");
    assert!(shown.object.is_some() && shown.level.is_none());
    assert!(!shown.world.assets.meshes.is_empty());
    assert!(shown.reads.get(&key).is_some());
    assert!(!shown.reads.iter().any(|(tag, _)| tag.group == u32::from_be_bytes(*b"bitm")));
}
