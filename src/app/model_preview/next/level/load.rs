//! The level load job, on a worker. Owned by B-4 (stage 2).
//!
//! The load itself is the engine's (`blam_render::main::main_game`); this
//! hands it Baboon's tag store (each tag file the load reads is read and
//! parsed once, TAG-LOAD step 2) with the editor's open copies, and runs it
//! on a worker. The panel polls the job each frame; the worker asks for a
//! repaint when it is done, so nothing polls an idle panel.

use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::{Arc, Mutex};

use blam_render::main::main_game::{LevelLoadResult, LevelRequest, LoadedLevel, load_level_through_refresh};
use blam_sim::objects::object_placement::CreationOptions;
use blam_sim::scenario::scenario_edit_sync::OdstPlacementRefresh;
use blam_sim::scenario::scenario_resources::{RESOURCE_TYPES, resource_references};
use blam_sim::scenario::scenario_zone_sets::BspSelection;
use blam_sim::tag_files::{BackendTags, normalize_tag_path, reference_group_name};
use blam_tags::TagFile;
use blam_tags::game::GameId;
use eframe::egui;

use crate::app::editor::shader::{OpenDocument, OpenTags};
use crate::core::document::{ContentStamp, TagDocument};

/// The groups `game`'s level reads its lighting, sky, fog and weather from,
/// beside the scenario and its resources.
fn lighting_groups(game: GameId) -> &'static [&'static str] {
    match game {
        GameId::HaloCe => &["sky", "fog", "light", "lens_flare", "weather_particle_system", "wind"],
        GameId::Halo2 => &["sky", "patchy_fog", "planar_fog", "light", "lens_flare", "weather_system", "wind"],
        GameId::Halo3 => {
            &["sky_atm_parameters", "camera_fx_settings", "performance_throttles", "chocolate_mountain_new", "light", "lens_flare", "wind"]
        }
        GameId::Halo3Odst => &[
            "sky_atm_parameters", "camera_fx_settings", "performance_throttles", "chocolate_mountain_new", "vision_mode", "light",
            "lens_flare", "wind",
        ],
        GameId::HaloReach => &[
            "atmosphere_globals", "atmosphere_fog", "camera_fx_settings", "performance_throttles", "chocolate_mountain_new",
            "ssao_definition", "rain_definition", "light", "lens_flare", "wind",
        ],
        GameId::Halo4 | GameId::Halo2Amp => &[
            "performance_throttles", "atmosphere_globals", "atmosphere_fog", "camera_fx_settings", "authored_light_probe", "light",
            "lens_flare", "wind",
        ],
        GameId::CampaignEvolved | GameId::Halo5 => &[],
    }
}

pub(in crate::app::model_preview::next) fn uses_scenario_lighting(game: GameId) -> bool {
    !lighting_groups(game).is_empty()
}

pub(in crate::app::model_preview::next) struct LightingDocument {
    pub key: String,
    pub stamp: ContentStamp,
    group: &'static str,
    path: String,
    tag: Arc<TagFile>,
}

/// Offer the worker dirty copies in the game's lighting groups only. The
/// provider consults them by exact reference; this also covers references
/// introduced by a child scenario during a first load or retargeted edit.
/// The tags the worker never asked for do not become preview dependencies.
pub(in crate::app::model_preview::next) fn lighting_documents(
    game: GameId, root: &Path, documents: Option<&HashMap<String, TagDocument>>,
) -> Vec<LightingDocument> {
    let groups = lighting_groups(game);
    documents.into_iter().flatten().filter_map(|(key, document)| {
        if !document.dirty.is_set() {
            return None;
        }
        let file = Path::new(key.strip_prefix("file:")?).strip_prefix(root).ok()?;
        let extension = file.extension()?.to_str()?;
        let group = groups.iter().copied().find(|group| extension.eq_ignore_ascii_case(group))?;
        let path = normalize_tag_path(file.with_extension("").to_str()?);
        let (tag, stamp) = document.share();
        Some(LightingDocument { key: key.clone(), stamp, group, path, tag })
    }).collect()
}

pub(in crate::app::model_preview::next) fn with_lighting_documents(
    provider: BackendTags, documents: Vec<LightingDocument>,
) -> BackendTags {
    documents.into_iter().fold(provider, |provider, doc| provider.with_shared_document(doc.group, &doc.path, doc.tag))
}

/// Only the lighting inputs the engine actually requested, including disk
/// inputs that may later be opened and edited. Compute once at adoption.
pub(in crate::app::model_preview::next) fn lighting_read_keys(loaded: &LoadedLevel) -> Vec<String> {
    let groups = lighting_groups(loaded.level.scenario.game);
    let reads: BTreeSet<_> = loaded.reads.iter().filter_map(|read| {
        let (group, path) = read.split_once(':')?;
        groups.contains(&group).then(|| (group, normalize_tag_path(path)))
    }).collect();
    let root = &loaded.source.tags_root;
    reads.into_iter().map(|(group, path)| {
        let file = blam_tags::paths::resolve_tag_path(root, &path, group);
        let file = crate::core::source::path_spelled_on_disk(root, &file);
        crate::core::tag_key::file_entry_key(&file)
    }).collect()
}

/// Snapshot the open resource tags named by the authored scenario before
/// there is a loaded level (and thus no merge log). Unopened tags still
/// come from disk on the load worker.
pub(in crate::app::model_preview::next) fn initial_resource_documents(
    open: Option<&dyn OpenTags>,
    scenario: &TagFile,
    game: GameId,
) -> Vec<(String, String, TagFile)> {
    referenced_resource_documents(open, scenario, game).into_iter()
        .map(|(group, path, document)| (group, path, document.tag.clone()))
        .collect()
}

/// Resolve only the authored scenario's references, without copying the
/// documents. The initial worker and the in-flight edit recorder use this
/// same list before there is a merge log.
pub(in crate::app::model_preview::next) fn referenced_resource_documents<'a>(
    open: Option<&'a dyn OpenTags>,
    scenario: &TagFile,
    game: GameId,
) -> Vec<(String, String, OpenDocument<'a>)> {
    let Some(open) = open else { return Vec::new() };
    let mut seen = std::collections::HashSet::new();
    resource_references(scenario.root(), game)
        .into_iter()
        .filter_map(|(reference, _)| {
            let group = reference_group_name(&reference);
            if !RESOURCE_TYPES.iter().any(|kind| kind.group == group)
                || !seen.insert((group, normalize_tag_path(&reference.path)))
            {
                return None;
            }
            let document = open.open_document(group, &reference.path)?;
            Some((group.to_owned(), reference.path, document))
        })
        .collect()
}

/// A load in flight. Dropped (its tab closed, or another load replaced
/// it), the load stops at its next step and its result is dropped on the
/// worker: nothing holds the level.
pub struct LevelJob {
    rx: Mutex<Receiver<LevelLoadResult>>,
    pub selection: Option<BspSelection>,
    cancel: Arc<std::sync::atomic::AtomicBool>,
}

impl Drop for LevelJob {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl LevelJob {
    /// The load's result, once it has come.
    pub fn poll(&self) -> Option<LevelLoadResult> {
        let rx = self.rx.lock().ok()?;
        match rx.try_recv() {
            Ok(result) => Some(result),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err("the level load ended without a result".to_owned())),
        }
    }
}


/// Whether a level load's materials bind from their parameters with no
/// translation (LOAD-PERF E3, GL removal P4): on, unless
/// `BABOON_LEVEL_REFLECTION=0` asks for the translated reflection (an A/B
/// of one build).
fn level_reflection_only() -> bool {
    std::env::var("BABOON_LEVEL_REFLECTION").map_or(true, |v| v.trim() != "0")
}

/// Load `request` now, on this thread, through the tag store, with the
/// editor's copies of other tags, `(group, path, tag)` (the scenario's open
/// resource tags, unsaved edits and all), read instead of their files.
/// Stops with `LOAD_CANCELLED` at the next step after `cancel` is set.
#[cfg(test)]
pub fn load_level_cancellable_with(
    request: LevelRequest,
    creation: &CreationOptions,
    cancel: &std::sync::atomic::AtomicBool,
    documents: Vec<(String, String, TagFile)>,
    refresh: Option<&OdstPlacementRefresh>,
) -> LevelLoadResult {
    load_with_documents(request, creation, cancel, documents, Vec::new(), refresh)
}

fn load_with_documents(
    request: LevelRequest,
    creation: &CreationOptions,
    cancel: &std::sync::atomic::AtomicBool,
    documents: Vec<(String, String, TagFile)>,
    lighting: Vec<LightingDocument>,
    refresh: Option<&OdstPlacementRefresh>,
) -> LevelLoadResult {
    crate::core::source::store::scope(|| {
        let mut provider = crate::core::source::store::loose_tags(&request.tags_root, request.game, &request.definitions_root);
        for (group, path, tag) in documents {
            provider = provider.with_document(&group, &path, tag);
        }
        let provider = with_lighting_documents(provider, lighting);
        load_level_through_refresh(request, creation, cancel, provider, level_reflection_only(), refresh)
    })
}

/// A load through the tag store, as the panel's job loads (the engine's
/// test `load_level` reads the kit folder directly).
#[cfg(test)]
pub fn load_level_in_store(request: LevelRequest) -> LevelLoadResult {
    load_level_cancellable_with(request, &CreationOptions::default(), &std::sync::atomic::AtomicBool::new(false), Vec::new(), None)
}

/// Start a load with the editor's copies of other tags.
pub(in crate::app::model_preview::next) fn load_level_job_with_documents(
    ctx: &egui::Context,
    request: LevelRequest,
    creation: CreationOptions,
    documents: Vec<(String, String, TagFile)>,
    lighting: Vec<LightingDocument>,
    refresh: Option<OdstPlacementRefresh>,
) -> LevelJob {
    let (tx, rx) = std::sync::mpsc::channel();
    let selection = request.selection;
    let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop = Arc::clone(&cancel);
    crate::app::shell::spawn_worker(
        &tx,
        ctx,
        move || load_with_documents(request, &creation, &stop, documents, lighting, refresh.as_ref()),
        |panic| Err(format!("the level load panicked: {panic}")),
    );
    LevelJob { rx: Mutex::new(rx), selection, cancel }
}

/// The shader translation cache's switch is process-wide: every test that
/// turns it off holds this for its whole run, so a test measuring the memo
/// never sees it off.
#[cfg(test)]
pub(crate) static TRANSLATION_SWITCH: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use blam_render::main::main_game::{LOAD_CANCELLED, LoadedLevel, load_level, load_level_cancellable, load_level_memoized};
    use blam_tags::game::GameId;
    use std::time::{Duration, Instant};

    use blam_tags::{TagFieldData, TagReferenceData, math::RealPoint3d};
    use crate::app::editor::shader::OpenDocuments;
    use crate::app::loose_fixture::{LooseKit, definition, group_tag};
    use crate::core::document::TagDocument;

    const ODST: &str = "halo3odst_mcc";
    const EFFECT_RESOURCE: &str = "scenario_effect_scenery_resource";
    const EFFECT_POSITION: &str = "effect_scenerys[0]/object data/position";

    fn add_row(tag: &mut TagFile, path: &str) {
        tag.root_mut()
            .field_path_mut(path).unwrap()
            .as_block_mut().unwrap()
            .add_element();
    }

    fn set_reference(tag: &mut TagFile, field: &str, group: &str, path: &str) {
        set_reference_for(ODST, tag, field, group, path);
    }

    fn set_reference_for(game: &str, tag: &mut TagFile, field: &str, group: &str, path: &str) {
        tag.root_mut().field_path_mut(field).unwrap()
            .set(TagFieldData::TagReference(TagReferenceData {
                group_tag_and_name: Some((group_tag(game, group), path.to_owned())),
            }))
            .unwrap();
    }

    #[test]
    fn halo4_and_h2amp_watch_the_lighting_the_scenario_consumed() {
        use blam_sim::render::camera_fx_settings_halo4::H4_FILMIC_CURVE;
        use crate::app::model_preview::next::editor::sync::LiveSync;

        for layout in ["halo4_mcc", "halo2amp_mcc"] {
            let kit = LooseKit::new("scenario-lighting-reads", layout);
            let game = kit.game_id();
            let mut scenario = TagFile::new(definition(layout, "scenario")).unwrap();
            let mut set = |field, group, path| set_reference_for(layout, &mut scenario, field, group, path);
            set("performance throttles", "performance_throttles", r"lighting\level");
            set("atmosphere globals", "atmosphere_globals", r"lighting\level");
            set("camera effects", "camera_fx_settings", r"lighting\level");
            add_row(&mut scenario, "structure bsps");
            set_reference_for(layout, &mut scenario, "structure bsps[0]/authored light probe", "authored_light_probe", r"lighting\level");
            set_reference_for(layout, &mut scenario, "structure bsps[0]/vehicle authored light probe", "authored_light_probe", r"lighting\vehicle");
            add_row(&mut scenario, "child scenarios");
            set_reference_for(layout, &mut scenario, "child scenarios[0]/tag", "scenario", r"layers\lighting");
            kit.write_mcc("layers/lighting", "scenario", |child| {
                add_row(child, "atmosphere");
                set_reference_for(layout, child, "atmosphere[0]/atmosphere", "atmosphere_fog", r"lighting\level");
                add_row(child, "camera fx palette");
                set_reference_for(layout, child, "camera fx palette[0]/cluster camera_fx tag", "camera_fx_settings", r"lighting\cluster");
            });

            let groups = ["performance_throttles", "atmosphere_globals", "atmosphere_fog", "camera_fx_settings", "authored_light_probe"];
            let mut documents: HashMap<_, _> = groups.into_iter().map(|group| {
                let mut tag = TagFile::new(definition(layout, group)).unwrap();
                let file = format!("lighting/level.{group}");
                kit.write_tag(&file, &tag);
                if group == "camera_fx_settings" {
                    tag.root_mut().field_path_mut("filmic_tone_curve/flags").unwrap()
                        .flag_mut("enabled").unwrap().set(true).unwrap();
                    let fields = ["shoulder strength", "linear strength", "linear angle", "toe strength", "toe numerator", "toe denominator", "linear white point"];
                    for (field, value) in fields.into_iter().zip(H4_FILMIC_CURVE) {
                        let path = format!("filmic_tone_curve/{field}");
                        tag.root_mut().field_path_mut(&path).unwrap().set(TagFieldData::Real(value)).unwrap();
                    }
                }
                (kit.key(&file), TagDocument::modified(tag))
            }).collect();
            for (path, group) in [("vehicle", "authored_light_probe"), ("cluster", "camera_fx_settings"), ("unrelated", "atmosphere_fog")] {
                let tag = TagFile::new(definition(layout, group)).unwrap();
                let file = format!("lighting/{path}.{group}");
                kit.write_tag(&file, &tag);
                documents.insert(kit.key(&file), TagDocument::modified(tag));
            }
            let mut live = LiveSync::default();
            let stamp = (1, 0);
            live.load_started(Some(stamp));
            let lighting = lighting_documents(game, &kit.root, Some(&documents));
            live.lighting_load_started(game, &scenario, &lighting);
            let request = LevelRequest {
                host: crate::app::model_preview::load::render_host::render_host(),
                tags_root: kit.root.clone(), kit_root: None, game,
                definitions_root: crate::core::bundled::locate_definitions_root(),
                scenario: "scene".to_owned(), document: Some(scenario.clone()), selection: None,
            };
            let creation = CreationOptions::default();
            let cancel = std::sync::atomic::AtomicBool::new(false);
            let disk = load_with_documents(request.clone(), &creation, &cancel, Vec::new(), Vec::new(), None).unwrap();
            assert!(!disk.scene.halo4.as_ref().unwrap().stats.filmic, "{layout}: the disk camera FX has no filmic curve");
            let loaded = load_with_documents(request, &creation, &cancel, Vec::new(), lighting, None).unwrap();
            assert!(loaded.scene.halo4.as_ref().unwrap().stats.filmic, "{layout}: composition uses the open camera FX");
            let expected: BTreeSet<_> = documents.keys().filter(|key| !key.contains("unrelated")).cloned().collect();
            assert_eq!(lighting_read_keys(&loaded).into_iter().collect::<BTreeSet<_>>(), expected, "{layout}");
            live.adopt_loaded(&loaded);
            assert_eq!(live.lighting_change(&loaded, stamp, &scenario, Some(&documents)), None);
            documents.get_mut(&kit.key("lighting/unrelated.atmosphere_fog")).unwrap().dirty.touch();
            assert_eq!(live.lighting_change(&loaded, stamp, &scenario, Some(&documents)), None);
            documents.get_mut(&kit.key("lighting/level.atmosphere_fog")).unwrap().dirty.touch();
            assert_eq!(live.lighting_change(&loaded, stamp, &scenario, Some(&documents)), Some("open scenario lighting inputs changed"));
            assert_eq!(live.lighting_change(&loaded, stamp, &scenario, Some(&documents)), None);

            set_reference_for(layout, &mut scenario, "structure bsps[0]/vehicle authored light probe", "authored_light_probe", r"lighting\level");
            let (inputs, references) = (Some("open scenario lighting inputs changed"), Some("authored scenario lighting references changed"));
            assert_eq!(live.lighting_change(&loaded, (1, 1), &scenario, Some(&documents)), references);

            // Two zone sets picked instead, the second read with the new
            // probe, then the switch is cancelled: the level still held has
            // neither edit.
            for _ in 0..2 {
                live.load_started(Some((1, 1)));
                live.lighting_load_started(game, &scenario, &[]);
            }
            live.load_failed(Some(loaded.id));
            assert_eq!(live.lighting_change(&loaded, (1, 1), &scenario, Some(&documents)), inputs, "{layout}");
            assert_eq!(live.lighting_change(&loaded, (1, 1), &scenario, Some(&documents)), references, "{layout}");

            // A reload for them that fails is not asked for every frame.
            live.begin_reload(loaded.id, (1, 1), None, Default::default());
            live.lighting_load_started(game, &scenario, &[]);
            live.load_failed(Some(loaded.id));
            assert_eq!(live.lighting_change(&loaded, (1, 1), &scenario, Some(&documents)), None, "{layout}");
        }
    }

    /// Every group a game lists is one of its own, and only unsaved tags of
    /// those groups are handed to its level's load.
    #[test]
    fn a_level_load_is_offered_its_games_unsaved_lighting_tags() {
        for layout in ["haloce_mcc", "halo2_mcc", "halo3_mcc", "halo3odst_mcc", "haloreach_mcc", "halo4_mcc", "halo2amp_mcc"] {
            let kit = LooseKit::new("offered-lighting", layout);
            let game = kit.game_id();
            let key = |file: &str| crate::core::tag_key::file_entry_key(&kit.path(file));
            let tag = |group: &str| TagDocument::modified(TagFile::new(definition(layout, group)).unwrap_or_else(|error| panic!("{layout} {group}: {error}")));
            let groups = lighting_groups(game);
            let mut documents: HashMap<_, _> = groups.iter().map(|group| (key(&format!(r"lighting\level.{group}")), tag(group))).collect();
            documents.insert(key(r"lighting\level.bitmap"), tag("bitmap"));
            let mut saved = tag(groups[0]);
            saved.dirty.clear();
            documents.insert(key(&format!(r"lighting\saved.{}", groups[0])), saved);

            let offered: BTreeSet<_> = lighting_documents(game, &kit.root, Some(&documents)).into_iter()
                .map(|document| { assert_eq!(document.path, r"lighting\level"); document.group })
                .collect();
            assert_eq!(offered, groups.iter().copied().collect::<BTreeSet<_>>(), "{layout}");
        }
        assert!(!uses_scenario_lighting(GameId::Halo5) && !uses_scenario_lighting(GameId::CampaignEvolved));
    }

    /// The games before Halo 4 (the test above has Halo 4 and Halo 2
    /// Anniversary): the level is read with the unsaved copy of the tag its
    /// scenario names, and loads again when that copy is edited, not when
    /// another of the same group is.
    #[test]
    fn an_unsaved_lighting_edit_reloads_the_level_that_read_it() {
        use crate::app::model_preview::next::editor::sync::LiveSync;

        for (layout, field, group) in [
            ("haloce_mcc", "skies[0]/sky", "sky"),
            ("halo2_mcc", "skies[0]/sky", "sky"),
            ("halo2_mcc", "planar fog palette[0]/planar fog", "planar_fog"),
            ("halo3_mcc", "camera effects", "camera_fx_settings"),
            ("halo3odst_mcc", "camera effects", "camera_fx_settings"),
            ("haloreach_mcc", "camera effects", "camera_fx_settings"),
        ] {
            let kit = LooseKit::new("unsaved-lighting", layout);
            let game = kit.game_id();
            let mut scenario = TagFile::new(definition(layout, "scenario")).unwrap();
            if let Some((block, _)) = field.split_once("[0]") {
                add_row(&mut scenario, block);
            }
            set_reference_for(layout, &mut scenario, field, group, r"Lighting\level");
            let key = |name: &str| crate::core::tag_key::file_entry_key(&kit.path(&format!(r"lighting\{name}.{group}")));
            let tag = || TagDocument::modified(TagFile::new(definition(layout, group)).unwrap());
            // Neither has a file: only the open copy can be what was read.
            let mut documents = HashMap::from([(key("level"), tag()), (key("other"), tag())]);

            let stamp = (1, 0);
            let mut live = LiveSync::default();
            live.load_started(Some(stamp));
            let lighting = lighting_documents(game, &kit.root, Some(&documents));
            live.lighting_load_started(game, &scenario, &lighting);
            let request = LevelRequest {
                host: crate::app::model_preview::load::render_host::render_host(),
                tags_root: kit.root.clone(), kit_root: None, game,
                definitions_root: crate::core::bundled::locate_definitions_root(),
                scenario: "scene".to_owned(), document: Some(scenario.clone()), selection: None,
            };
            let loaded = load_with_documents(request, &CreationOptions::default(), &Default::default(), Vec::new(), lighting, None).unwrap();
            let read = lighting_read_keys(&loaded);
            assert!(read.contains(&key("level")) && !read.contains(&key("other")), "{layout} {group}: {read:?}");

            live.adopt_loaded(&loaded);
            assert_eq!(live.lighting_change(&loaded, stamp, &scenario, Some(&documents)), None, "{layout} {group}: adopted");
            documents.get_mut(&key("other")).unwrap().dirty.touch();
            assert_eq!(live.lighting_change(&loaded, stamp, &scenario, Some(&documents)), None, "{layout} {group}: another tag");
            documents.get_mut(&key("level")).unwrap().dirty.touch();
            let changed = Some("open scenario lighting inputs changed");
            assert_eq!(live.lighting_change(&loaded, stamp, &scenario, Some(&documents)), changed, "{layout} {group}");
            // The scenario's own edits are the document's to compare.
            assert_eq!(live.lighting_change(&loaded, (1, 1), &scenario, Some(&documents)), None, "{layout} {group}: a scenario edit");
        }
    }

    #[test]
    fn halo4_and_h2amp_reload_one_open_throttle_revision_at_a_time() {
        use crate::app::model_preview::next::editor::sync::LiveSync;

        for layout in ["halo4_mcc", "halo2amp_mcc"] {
            let kit = LooseKit::new("scenario-open-throttles", layout);
            let game = kit.game_id();
            let mut scenario = TagFile::new(definition(layout, "scenario")).unwrap();
            set_reference_for(layout, &mut scenario, "performance throttles", "performance_throttles", r"lighting\disk");
            kit.write_tag("scene.scenario", &scenario);
            set_reference_for(layout, &mut scenario, "performance throttles", "performance_throttles", r"lighting\linked");
            let set_disabled = |tag: &mut TagFile, disabled| {
                tag.root_mut().field_path_mut("Performance Throttles[0]/flags").unwrap()
                    .flag_mut("disable anti aliasing").unwrap().set(disabled).unwrap();
            };
            let mut throttle = TagFile::new(definition(layout, "performance_throttles")).unwrap();
            add_row(&mut throttle, "Performance Throttles");
            set_disabled(&mut throttle, false);
            kit.write_tag("lighting/disk.performance_throttles", &throttle);
            kit.write_tag("lighting/linked.performance_throttles", &throttle);
            set_disabled(&mut throttle, true);
            let key = kit.key("lighting/linked.performance_throttles");
            let mut documents = HashMap::from([(key.clone(), TagDocument::modified(throttle))]);
            let request = LevelRequest {
                host: crate::app::model_preview::load::render_host::render_host(),
                tags_root: kit.root.clone(), kit_root: None, game,
                definitions_root: crate::core::bundled::locate_definitions_root(),
                scenario: "scene".to_owned(), document: Some(scenario.clone()), selection: None,
            };
            let stamp = (1, 0);
            let load = |live: &mut LiveSync, docs: Option<&HashMap<String, TagDocument>>, fxaa| {
                let lighting = lighting_documents(game, &kit.root, docs);
                live.lighting_load_started(game, &scenario, &lighting);
                let loaded = load_with_documents(request.clone(), &CreationOptions::default(), &Default::default(), Vec::new(), lighting, None).unwrap();
                assert_eq!(lighting_read_keys(&loaded).as_slice(), std::slice::from_ref(&key), "{layout}: the open scenario chose the throttle");
                let frame = &loaded.scene.halo4.as_ref().unwrap().frame;
                assert_eq!(frame.stages.iter().any(|stage| stage.name == "halo4 fxaa"), fxaa, "{layout}");
                live.adopt_loaded(&loaded);
                assert_eq!(live.lighting_change(&loaded, stamp, &scenario, docs), None, "{layout}: adoption settled");
                loaded
            };
            let mut live = LiveSync::default();
            live.load_started(Some(stamp));
            let disk = load(&mut live, None, true);
            let changed = Some("open scenario lighting inputs changed");
            assert_eq!(live.lighting_change(&disk, stamp, &scenario, Some(&documents)), changed);
            live.begin_reload(disk.id, stamp, None, Default::default());
            let dirty = load(&mut live, Some(&documents), false);

            let doc = documents.get_mut(&key).unwrap();
            set_disabled(doc.tag_mut(), false);
            doc.dirty.touch();
            assert_eq!(live.lighting_change(&dirty, stamp, &scenario, Some(&documents)), changed);
            live.begin_reload(dirty.id, stamp, None, Default::default());
            let edited = load(&mut live, Some(&documents), true);

            let doc = documents.get_mut(&key).unwrap();
            set_disabled(doc.tag_mut(), true);
            doc.dirty.touch();
            assert_eq!(live.lighting_change(&edited, stamp, &scenario, Some(&documents)), changed);
            live.begin_reload(edited.id, stamp, None, Default::default());
            let before_close = load(&mut live, Some(&documents), false);

            documents.remove(&key);
            assert_eq!(live.lighting_change(&before_close, stamp, &scenario, Some(&documents)), changed);
            live.begin_reload(before_close.id, stamp, None, Default::default());
            load(&mut live, Some(&documents), true);

            // A first load with Show Unsaved Edits already on draws the
            // same dirty input, with no corrective load after adoption.
            let mut first = LiveSync::default();
            first.load_started(Some(stamp));
            let mut throttle = TagFile::new(definition(layout, "performance_throttles")).unwrap();
            add_row(&mut throttle, "Performance Throttles");
            set_disabled(&mut throttle, true);
            documents.insert(key.clone(), TagDocument::modified(throttle));
            let shown = load(&mut first, Some(&documents), false);

            // Undone to what the file holds, it is not what the level shows.
            let dirty = &mut documents.get_mut(&key).unwrap().dirty;
            dirty.touch();
            dirty.clear();
            assert_eq!(first.lighting_change(&shown, stamp, &scenario, Some(&documents)), changed, "{layout}: undone");
            documents.get_mut(&key).unwrap().dirty.touch();
            first.begin_reload(shown.id, stamp, None, Default::default());
            let shown = load(&mut first, Some(&documents), false);

            // Let go of without saving, it is until the tag closes.
            documents.get_mut(&key).unwrap().dirty.clear();
            assert_eq!(first.lighting_change(&shown, stamp, &scenario, Some(&documents)), None, "{layout}: discarded");
            let doc = documents.remove(&key).unwrap();
            assert_eq!(first.lighting_change(&shown, stamp, &scenario, Some(&documents)), changed, "{layout}: discarded and closed");
            documents.insert(key.clone(), doc);
            documents.get_mut(&key).unwrap().dirty.touch();
            first.begin_reload(shown.id, stamp, None, Default::default());
            let shown = load(&mut first, Some(&documents), false);

            // Saved, the file holds what the level shows, the tag open or not.
            documents.get_mut(&key).unwrap().mark_saved();
            assert_eq!(first.lighting_change(&shown, stamp, &scenario, Some(&documents)), None, "{layout}: saved");
            documents.remove(&key);
            assert_eq!(first.lighting_change(&shown, stamp, &scenario, Some(&documents)), None, "{layout}: saved and closed");
        }
    }

    fn odst_effect_scenario(path: &str) -> TagFile {
        let mut scenario = TagFile::new(definition(ODST, "scenario")).unwrap();
        add_row(&mut scenario, "scenario resources");
        add_row(&mut scenario, "scenario resources[0]/new split resources");
        set_reference(
            &mut scenario,
            "scenario resources[0]/new split resources[0]/effect scenery",
            EFFECT_RESOURCE,
            path,
        );
        scenario
    }

    #[test]
    fn first_odst_load_uses_the_dirty_startup_effect_pose() {
        let kit = LooseKit::new("initial-odst-resource", ODST);
        let scenario = odst_effect_scenario(r"resources\linked");
        let disk_position = RealPoint3d { x: 1.0, y: 2.0, z: 3.0 };
        let dirty_position = RealPoint3d { x: 100_000.0, y: 0.0, z: 0.0 };
        let set_position = |tag: &mut TagFile, position| {
            tag.root_mut().field_path_mut(EFFECT_POSITION).unwrap()
                .set(TagFieldData::RealPoint3d(position)).unwrap();
        };
        kit.write_mcc("resources/linked", EFFECT_RESOURCE, |resource| {
            add_row(resource, "effect_scenery palette");
            set_reference(resource, "effect_scenery palette[0]/name", "effect_scenery", "ambient");
            add_row(resource, "effect_scenerys");
            resource.root_mut().field_path_mut("effect_scenerys[0]/type").unwrap()
                .set(TagFieldData::ShortBlockIndex(0)).unwrap();
            resource.root_mut().field_path_mut("effect_scenerys[0]/object data/placement flags").unwrap()
                .flag_mut("startup").expect("ODST startup placement").set(true).unwrap();
            set_position(resource, disk_position);
        });
        let definitions_root = crate::core::bundled::locate_definitions_root();
        let game = kit.game_id();
        let tags = crate::core::source::store::loose_tags(&kit.root, game, &definitions_root);
        let mut dirty = tags.read_tag(EFFECT_RESOURCE, r"resources\linked").unwrap();
        set_position(&mut dirty, dirty_position);
        let key = kit.key(&format!("resources/linked.{EFFECT_RESOURCE}"));
        let documents = [(key, TagDocument::modified(dirty))].into();
        let open = OpenDocuments { documents: &documents, root: &kit.root };
        let request = LevelRequest {
            host: crate::app::model_preview::load::render_host::render_host(),
            tags_root: kit.root.clone(),
            kit_root: None,
            game,
            definitions_root,
            scenario: "scene".to_owned(),
            document: Some(scenario.clone()),
            selection: None,
        };
        let creation = CreationOptions::default();
        let cancel = std::sync::atomic::AtomicBool::new(false);
        for (open, expected) in [(None, disk_position), (Some(&open as &dyn OpenTags), dirty_position)] {
            let snapshots = initial_resource_documents(open, &scenario, game);
            let loaded = load_level_cancellable_with(request.clone(), &creation, &cancel, snapshots, None).unwrap();
            let [object] = loaded.level.objects.as_slice() else { panic!("expected one startup effect") };
            assert_eq!(loaded.level.scenario.placements[object.placement as usize].position, expected);
        }
    }

    #[test]
    fn initial_resource_snapshots_exclude_unreferenced_open_tags() {
        let kit = LooseKit::new("initial-odst-resource-filter", ODST);
        let scenario = odst_effect_scenario(r"resources\linked");
        let documents = ["resources/linked", "resources/unrelated"].map(|path| {
            let tag = TagFile::new(definition(ODST, EFFECT_RESOURCE)).unwrap();
            let file = format!("{path}.{EFFECT_RESOURCE}");
            kit.write_tag(&file, &tag);
            (kit.key(&file), TagDocument::modified(tag))
        }).into();
        let open = OpenDocuments { documents: &documents, root: &kit.root };

        let snapshots = initial_resource_documents(Some(&open), &scenario, kit.game_id());
        let [(group, path, _)] = snapshots.as_slice() else { panic!("expected exactly the linked resource") };
        assert_eq!(group, EFFECT_RESOURCE);
        assert_eq!(normalize_tag_path(path), r"resources\linked");
    }

    /// A cancelled load stops before reading anything; the control, the
    /// same request not cancelled, goes on to read (and fails on its
    /// missing scenario with another error).
    #[test]
    fn a_cancelled_load_stops_before_it_reads() {
        let request = LevelRequest { host: crate::app::model_preview::load::render_host::render_host(),
            tags_root: PathBuf::from("/nonexistent-kit/tags"),
            kit_root: None,
            game: GameId::Halo3,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: "levels\\multi\\nowhere\\nowhere".to_owned(),
            document: None,
            selection: None,
        };
        let cancelled = std::sync::atomic::AtomicBool::new(true);
        let stopped = load_level_cancellable(request.clone(), &CreationOptions::default(), &cancelled).err();
        assert_eq!(stopped.as_deref(), Some(LOAD_CANCELLED));
        let running = std::sync::atomic::AtomicBool::new(false);
        let failed = load_level_cancellable(request, &CreationOptions::default(), &running).err();
        assert!(failed.is_some_and(|why| why != LOAD_CANCELLED), "not cancelled: it reads, and finds no scenario");
    }

    /// Guardian's level (Halo 3, Sapien's initial selection) loads from the
    /// kit and its scene names every mesh and instance it placed.
    #[test]
    fn guardian_loads_into_a_scene() {
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("levels/multi/guardian/guardian.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let request = LevelRequest { host: crate::app::model_preview::load::render_host::render_host(),
            tags_root: tags,
            kit_root: None,
            game: GameId::Halo3,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: "levels\\multi\\guardian\\guardian".to_owned(),
            document: None,
            selection: None,
        };
        let loaded = load_level(request).expect("guardian loads");
        let scene = &loaded.scene;
        println!(
            "guardian: {} bsps, {} meshes, {} instances, {} tags read, {:?}",
            loaded.level.bsps.len(),
            scene.scene.meshes.len(),
            scene.scene.instances.len(),
            loaded.reads.len(),
            loaded.elapsed
        );
        assert!(!loaded.level.bsps.is_empty());
        // Every mesh and instance is named, the composed layers' too (they
        // were not, once B-10 composed them: 505 of 1,022 meshes named).
        assert_eq!(scene.meshes.len(), scene.scene.meshes.len());
        assert_eq!(scene.origins.len(), scene.scene.instances.len());
        let layer_instances = scene.origins.iter().filter(|o| matches!(o, blam_render::render::render_structure::InstanceOrigin::Layer { .. })).count();
        let layer_meshes = scene.meshes.iter().filter(|m| m.layer.is_some()).count();
        println!("guardian: {layer_instances} layer instances, {layer_meshes} layer meshes");
        assert!(layer_instances > 0 && layer_meshes > 0, "guardian's layers are named");
        for (origin, instance) in scene.origins.iter().zip(&scene.scene.instances) {
            if let blam_render::render::render_structure::InstanceOrigin::Layer { pick, .. } = origin {
                assert_eq!(*pick, instance.pick, "a layer origin carries its instance's pick id");
            }
        }
        assert!(scene.scene.instances.iter().any(|i| i.cluster.is_some()));
        assert!(!scene.scene.bounds.is_empty());
        // A scenario that is not there fails, rather than loading nothing.
        let missing = LevelRequest { host: crate::app::model_preview::load::render_host::render_host(),
            tags_root: crate::core::test_kits::kit_tags(GameId::Halo3),
            kit_root: None,
            game: GameId::Halo3,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: "levels\\multi\\guardian\\no_such_level".to_owned(),
            document: None,
            selection: None,
        };
        assert!(load_level(missing).is_err());
    }

    /// The LDR target of `view` in `resources`, read back unpadded.
    fn read_ldr(gpu: &blam_render::rasterizer::rasterizer::Gpu, resources: &blam_render::render::views::render_view::ViewportResources, view: u64) -> Vec<u8> {
        let targets = resources.targets(view).expect("the view's targets");
        let [width, height] = targets.size;
        let row = width * 4;
        let padded = row.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("level gate read-back"),
            size: u64::from(padded) * u64::from(height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("level gate") });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo { texture: &targets.ldr.texture, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(padded), rows_per_image: Some(height) },
            },
            wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        );
        gpu.queue.submit(std::iter::once(encoder.finish()));
        buffer.slice(..).map_async(wgpu::MapMode::Read, |result| result.expect("the read-back maps"));
        gpu.wait_idle();
        let mapped = buffer.slice(..).get_mapped_range().expect("the read-back's bytes");
        let mut pixels = Vec::with_capacity((row * height) as usize);
        for y in 0..height as usize {
            let start = y * padded as usize;
            pixels.extend_from_slice(&mapped[start..start + row as usize]);
        }
        drop(mapped);
        buffer.unmap();
        pixels
    }

    /// `loaded` drawn from `camera` through the route A callback's own
    /// prepare (the host's targets and B-2's `run_frame`), as LDR.
    fn draw(
        gpu: &blam_render::rasterizer::rasterizer::Gpu,
        resources: &mut blam_render::render::views::render_view::ViewportResources,
        loaded: &Arc<LoadedLevel>,
        camera: blam_sim::camera::flying_camera::FlyingCamera,
        all_clusters: bool,
        frame_nr: u64,
    ) -> (Vec<u8>, blam_render::render::render_visibility::VisibleLevel) {
        use blam_render::render::render_debug_structure::DebugColour;
        draw_as(gpu, resources, loaded, camera, all_clusters, frame_nr, DebugColour::Cluster)
    }

    /// [`draw`] in `colour` (`Game`: the level's game frame).
    fn draw_as(
        gpu: &blam_render::rasterizer::rasterizer::Gpu,
        resources: &mut blam_render::render::views::render_view::ViewportResources,
        loaded: &Arc<LoadedLevel>,
        camera: blam_sim::camera::flying_camera::FlyingCamera,
        all_clusters: bool,
        frame_nr: u64,
        colour: blam_render::render::render_debug_structure::DebugColour,
    ) -> (Vec<u8>, blam_render::render::render_visibility::VisibleLevel) {
        use blam_render::render::render_visibility::visible_level;
        let mut state = blam_sim::visibility::visibility_collection::CameraClusterState::default();
        let visible = visible_level(&loaded.level, &loaded.scene, &camera, GATE_SIZE, all_clusters, &mut state);
        let pixels = draw_visible(gpu, resources, loaded, camera, &visible.visible, frame_nr, colour);
        (pixels, visible)
    }

    /// `loaded` drawn from `camera` in `colour` with `visible` as the culled
    /// set (the caller's, so a control can leave things out), as LDR.
    fn draw_visible(
        gpu: &blam_render::rasterizer::rasterizer::Gpu,
        resources: &mut blam_render::render::views::render_view::ViewportResources,
        loaded: &Arc<LoadedLevel>,
        camera: blam_sim::camera::flying_camera::FlyingCamera,
        visible: &blam_render::render::render_visibility::VisibleSet,
        frame_nr: u64,
        colour: blam_render::render::render_debug_structure::DebugColour,
    ) -> Vec<u8> {
        use blam_render::render::views::render_view::{LevelFrame, ViewCallback};
        use crate::app::model_preview::next::host::viewport::OrbitCamera;
        const SIZE: [u32; 2] = GATE_SIZE;
        let call = ViewCallback {
            view: 1,
            size_px: SIZE,
            uniforms: OrbitCamera::default().uniforms(1.6),
            frame_nr,
            level: Some(LevelFrame {
                instance_queries: false,
                scene: Arc::clone(&loaded.scene),
                frame: loaded.scene.frame(colour),
                visible: visible.clone(),
                camera,
                time: 0.0,
                overlay: Default::default(),
                scene_override: None,
                label_probe: None,
                warm: None,
                gate: None,
                problems: None,
            }),
            owner: None,
        };
        // Pipelines build on workers, and a frame drawn while one builds
        // leaves its draws out: draw until a frame drew everything.
        let started = Instant::now();
        loop {
            let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("level gate") });
            resources.prepare(&call, &mut encoder);
            gpu.queue.submit(std::iter::once(encoder.finish()));
            gpu.wait_idle();
            if resources.level_settled() {
                break;
            }
            assert!(started.elapsed() < Duration::from_secs(120), "pipelines never settled: {:?}", resources.last_stats());
            std::thread::sleep(Duration::from_millis(20));
        }
        let stats = resources.last_stats().cloned().unwrap_or_default();
        println!(
            "  frame: {} survive cull and fade, {} draws, {} instances drawn, {} triangles, {} waiting, {} failed",
            visible.instances.len(),
            stats.draws,
            stats.instances,
            stats.triangles,
            stats.draws_waiting,
            stats.pipelines_failed
        );
        assert!(resources.failure().is_none(), "{:?}", resources.failure());
        assert!(resources.level_failure().is_none(), "{:?}", resources.level_failure());
        read_ldr(gpu, resources, 1)
    }

    /// The gates' view size: a realistic window, as instance fades are in
    /// projected pixels of the real view.
    const GATE_SIZE: [u32; 2] = [1280, 720];

    fn distinct(pixels: &[u8]) -> usize {
        pixels.as_chunks::<4>().0.iter().map(|p| [p[0], p[1], p[2]]).collect::<std::collections::HashSet<_>>().len()
    }

    /// One level per game, drawn headless from its starting point with every
    /// cluster: a picture with many colours, which a moved camera changes;
    /// the portal walk from the same point is printed beside the total.
    fn level_gate(game: GameId, scenario: &str, var: &str, pick_zone_set: Option<&str>, single_bsp: bool) {
        use blam_sim::camera::flying_camera::FlyingCamera;
        use blam_sim::structures::cluster_partitions::engine_point;
        use blam_render::render::render_structure::starting_camera;
        let tags = crate::core::test_kits::kit_tags(game);
        let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing(var, &file);
            return;
        }
        let Ok(gpu) = blam_render::rasterizer::rasterizer::Gpu::windowless() else {
            eprintln!("skip: no wgpu adapter");
            return;
        };
        let request = |selection| LevelRequest { host: crate::app::model_preview::load::render_host::render_host(),
            tags_root: tags.clone(),
            kit_root: None,
            game,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: scenario.to_owned(),
            document: None,
            selection,
        };
        let first = if single_bsp { Some(BspSelection::SingleBsp(0)) } else { None };
        let mut loaded = load_level(request(first)).unwrap_or_else(|error| panic!("{scenario}: {error}"));
        if let Some(wanted) = pick_zone_set
            && let Some(i) = loaded.level.scenario.zone_sets.iter().position(|set| set.name.contains(wanted))
        {
            loaded = load_level(request(Some(BspSelection::ZoneSet(i as u16)))).expect("the zone set loads");
        }
        let mut resources = blam_render::render::views::render_view::ViewportResources::new(&gpu, wgpu::TextureFormat::Rgba8Unorm);
        let camera = starting_camera(&loaded.scene.scene);
        let p = camera.position;
        let at = [p.x, p.y, p.z];
        println!("{scenario}: camera at {at:?}, yaw {}, pitch {}", camera.yaw, camera.pitch);
        let (picture, all) = draw(&gpu, &mut resources, &loaded, camera, true, 1);
        // Nearer and turned a little: the level still fills part of the view.
        let f = camera.forward();
        let step = camera.speed;
        let moved_camera = FlyingCamera {
            yaw: camera.yaw + 0.35,
            position: engine_point([at[0] + f[0] * step, at[1] + f[1] * step, at[2] + f[2] * step]),
            ..camera
        };
        let (moved, _) = draw(&gpu, &mut resources, &loaded, moved_camera, true, 2);
        let (_, walked) = draw(&gpu, &mut resources, &loaded, camera, false, 3);
        let differing = picture.as_chunks::<4>().0.iter().zip(moved.as_chunks::<4>().0).filter(|(a, b)| a != b).count();
        println!(
            "{scenario} ({}): {} bsps, {} meshes, {} instances; walk from {:?}: {}/{} clusters, {} instances{}; {} colours, {} px differ when moved; {:?}",
            gpu.adapter_key(),
            loaded.level.bsps.len(),
            loaded.scene.scene.meshes.len(),
            loaded.scene.scene.instances.len(),
            walked.start,
            walked.clusters.len(),
            all.clusters.len(),
            walked.visible.instances.len(),
            if walked.overflowed { " (overflowed)" } else { "" },
            distinct(&picture),
            differing,
            loaded.elapsed,
        );
        if let Some(dir) = std::env::var_os("BABOON_APP_SHOTS") {
            let name = scenario.rsplit('\\').next().unwrap_or(scenario);
            let dir = std::path::PathBuf::from(dir);
            let _ = std::fs::create_dir_all(&dir);
            let _ = image::RgbaImage::from_raw(GATE_SIZE[0], GATE_SIZE[1], picture.clone()).map(|image| image.save(dir.join(format!("level_{name}.png"))));
        }
        assert!(distinct(&picture) >= 32, "{scenario}: a flat picture ({} colours)", distinct(&picture));
        assert!(differing > picture.len() / 4 / 100, "{scenario}: the moved camera must change the picture");
        assert!(walked.clusters.len() <= all.clusters.len());
    }

    #[test]
    fn guardian_level_gate() {
        level_gate(GameId::Halo3, "levels\\multi\\guardian\\guardian", "BLAM_TEST_H3EK", None, false);
    }

    #[test]
    fn voi_intro_level_gate() {
        level_gate(GameId::Halo3, "levels\\solo\\040_voi\\040_voi", "BLAM_TEST_H3EK", Some("intro"), false);
    }

    #[test]
    fn a10_bsp0_level_gate() {
        level_gate(GameId::HaloCe, "levels\\a10\\a10", "BLAM_TEST_HCEEK", None, true);
    }

    #[test]
    fn high_charity_bsp0_level_gate() {
        level_gate(GameId::Halo2, "scenarios\\solo\\07a_highcharity\\07a_highcharity", "BLAM_TEST_H2EK", None, true);
    }

    /// The user's split (build f15-2129): a30 (the CE kit) and 010_jungle
    /// (the Halo 3 kit) drawn in one renderer on one device, both views
    /// recorded on one encoder before one submit as egui records its paint
    /// callbacks, frame after frame. Each view's picture is its picture
    /// drawn alone, and no submit meets a validation error. The control:
    /// each view drawn alone twice matches itself (the picture is still:
    /// Halo 3's exposure meter, which moves every live frame, is held once
    /// warm, and the held phase must not step it).
    /// Before the fix both views wrote the uniform ring and the instance
    /// records from offset 0 with `Queue::write_buffer` for one submit, so
    /// the first drew with the second's, and the label read-back was mapped
    /// under the second view's copy.
    #[test]
    #[allow(clippy::needless_range_loop, reason = "the index reads parallel arrays")]
    fn two_games_in_one_frame_draw_as_each_alone() {
        use blam_sim::camera::flying_camera::FlyingCamera;
        use blam_render::rasterizer::rasterizer_errors::with_error_scope;
        use blam_render::render::views::render_view::{LevelFrame, ViewCallback, ViewportResources};
        use crate::app::model_preview::next::host::viewport::OrbitCamera;
        use blam_render::render::render_debug_structure::DebugColour;
        use blam_render::render::render_visibility::visible_level;
        use blam_render::render::render_structure::starting_camera;
        use crate::app::model_preview::next::overlay::occlusion;
        use blam_render::render::render_debug_label_occlusion::ProbeRequest;
        const SIZE: [u32; 2] = [640, 360];
        let load = |game: GameId, var: &str, scenario: &str| -> Option<Arc<LoadedLevel>> {
            let tags = crate::core::test_kits::kit_tags(game);
            let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
            if !file.exists() {
                crate::core::test_kits::skip_missing(var, &file);
                return None;
            }
            let request = LevelRequest { host: crate::app::model_preview::load::render_host::render_host(),
                tags_root: tags,
                kit_root: None,
                game,
                definitions_root: crate::core::bundled::locate_definitions_root(),
                scenario: scenario.to_owned(),
                document: None,
                selection: Some(BspSelection::SingleBsp(0)),
            };
            Some(load_level(request).unwrap_or_else(|error| panic!("{scenario}: {error}")))
        };
        let Some(gpu) = blam_render::harness::device::gpu_for("two games in one frame") else { return };
        let Some(a30) = load(GameId::HaloCe, "BLAM_TEST_HCEEK", "levels\\a30\\a30") else { return };
        let Some(jungle) = load(GameId::Halo3, "BLAM_TEST_H3EK", "levels\\solo\\010_jungle\\010_jungle") else { return };
        let levels = [a30, jungle];
        let mut resources = ViewportResources::new(gpu, wgpu::TextureFormat::Rgba8Unorm);
        let ctx = eframe::egui::Context::default();
        // Each view's parts: its level's game frame from its starting
        // camera, with a label (so the label read-back runs, as in the app).
        type Parts = (Arc<LoadedLevel>, FlyingCamera, blam_render::render::render_visibility::VisibleSet, Option<Arc<ProbeRequest>>, blam_render::render::render_stages::FrameDesc);
        let parts: Vec<Parts> = levels
            .iter()
            .enumerate()
            .map(|(i, loaded)| {
                let camera: FlyingCamera = starting_camera(&loaded.scene.scene);
                let mut state = blam_sim::visibility::visibility_collection::CameraClusterState::default();
                let visible = visible_level(&loaded.level, &loaded.scene, &camera, SIZE, true, &mut state).visible;
                let f = camera.forward();
                let p = camera.position;
                let ahead = [p.x + f[0] * 3.0, p.y + f[1] * 3.0, p.z + f[2] * 3.0];
                let frame = blam_render::render::render_debug_commands::FrameOverlay {
                    out: blam_render::render::render_debug_commands::OverlayOut {
                        labels: vec![blam_render::render::render_debug_commands::WorldLabel { at: ahead, text: "probe".to_owned(), colour: [255; 4], role: blam_render::render::render_debug_commands::LabelRole::Name, subject: None }],
                        ..Default::default()
                    },
                    see_through: false,
                    labels: true,
                };
                let id = eframe::egui::Id::unique(("two games view", i));
                let label_probe = occlusion::request(&ctx, id, &camera.view(SIZE), &frame);
                assert!(label_probe.is_some(), "view {i} asks for its label's depth test");
                (Arc::clone(loaded), camera, visible, label_probe, loaded.scene.frame(DebugColour::Game))
            })
            .collect();
        let view_id = |i: usize| 100 + i as u64;
        // Draw a copy at the same moment during comparison, as a live
        // scene patch does. An override can still contain a complete game
        // frame and meter. Fix the camera's exposure explicitly below.
        let held: Vec<Arc<blam_render::render::render_scene::Scene>> =
            parts.iter().map(|(loaded, ..)| Arc::new(blam_render::render::render::scene_at(&loaded.scene.scene, 0.0))).collect();
        let call = |i: usize, frame_nr: u64, metered: bool| {
            let (loaded, camera, visible, label_probe, frame) = &parts[i];
            ViewCallback {
                view: view_id(i),
                size_px: SIZE,
                uniforms: OrbitCamera::default().uniforms(SIZE[0] as f32 / SIZE[1] as f32),
                frame_nr,
                level: Some(LevelFrame {
                    instance_queries: false,
                    scene: Arc::clone(&loaded.scene),
                    frame: frame.clone(),
                    visible: visible.clone(),
                    camera: *camera,
                    time: 0.0,
                    overlay: Default::default(),
                    scene_override: (!metered).then(|| Arc::clone(&held[i])),
                    label_probe: label_probe.clone(),
                    warm: None,
                    gate: None,
                    problems: None,
                }),
                owner: Some(1 + i as u64),
            }
        };
        let mut frame_nr = 0u64;
        // One egui frame: `order`'s views prepared on one encoder, one
        // submit; whether it met a validation error.
        let mut run = |resources: &mut ViewportResources, order: &[usize], metered: bool| {
            frame_nr += 1;
            let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("two games frame") });
            let submitted = with_error_scope(gpu, || {
                for &i in order {
                    resources.prepare(&call(i, frame_nr, metered), &mut encoder);
                }
                gpu.queue.submit([encoder.finish()]);
            });
            gpu.wait_idle();
            assert!(submitted.is_ok(), "frame {frame_nr} ({order:?}): {submitted:?}");
            for &i in order {
                assert!(resources.level_failure_of(view_id(i)).is_none(), "view {i}: {:?}", resources.level_failure_of(view_id(i)));
            }
        };
        // Each metered, alone and interleaved, until its pipelines and
        // textures are in and its exposure has metered a while: the live
        // path (the exposure and label read-backs of two views on one
        // encoder) with every submit clean.
        let metered = |levels: &[Arc<LoadedLevel>]| levels.iter().map(|l| l.scene.halo3.as_ref().and_then(|h| h.state.metered_exposure())).collect::<Vec<_>>();
        for order in [&[0usize][..], &[1], &[0, 1], &[1, 0]] {
            let started = Instant::now();
            for _ in 0..30 {
                run(&mut resources, order, true);
            }
            while !resources.pipelines_idle() {
                assert!(started.elapsed() < Duration::from_secs(300), "{order:?}: pipelines never settled");
                run(&mut resources, order, true);
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        let held_exposure = metered(&levels);
        println!("metered exposure (stops) once warm: {held_exposure:?}");
        let halo3 = levels[1].scene.halo3.as_ref().expect("the Jungle view");
        let mut fx = halo3.state.view().camera_fx;
        assert!(fx.exposure.auto && held_exposure[1].is_some(), "the warm phase must meter the live view");
        let stops = fx.stops();
        fx.exposure.stops = stops;
        fx.exposure.auto = false;
        halo3.state.set_camera_fx(fx);
        assert_eq!(halo3.state.view().camera_fx.stops(), stops);
        // Then the exposure held: each alone until its picture is still,
        // the picture drawn alone.
        let mut alone = Vec::new();
        for i in 0..parts.len() {
            let started = Instant::now();
            let mut last = Vec::new();
            loop {
                run(&mut resources, &[i], false);
                let picture = read_ldr(gpu, &resources, view_id(i));
                if resources.pipelines_idle() && picture == last {
                    break;
                }
                assert!(started.elapsed() < Duration::from_secs(300), "view {i} never settled");
                last = picture;
                std::thread::sleep(Duration::from_millis(10));
            }
            println!("view {i}: {} colours alone", distinct(&last));
            assert!(distinct(&last) >= 32, "view {i}: a flat picture");
            alone.push(last);
        }
        // Control: alone again, each matches itself.
        for i in 0..parts.len() {
            run(&mut resources, &[i], false);
            let again = read_ldr(gpu, &resources, view_id(i));
            let differing = again.as_chunks::<4>().0.iter().zip(alone[i].as_chunks::<4>().0).filter(|(a, b)| a != b).count();
            assert_eq!(differing, 0, "control: view {i} drawn alone again is its picture ({differing} px differ)");
        }
        assert!(alone[0] != alone[1], "control: the two games draw different pictures");
        // Interleaved, both orders, several frames: each view as alone.
        for order in [[0, 1], [1, 0], [0, 1], [1, 0], [0, 1]] {
            run(&mut resources, &order, false);
            for i in 0..parts.len() {
                let picture = read_ldr(gpu, &resources, view_id(i));
                let differing = picture.as_chunks::<4>().0.iter().zip(alone[i].as_chunks::<4>().0).filter(|(a, b)| a != b).count();
                assert_eq!(differing, 0, "order {order:?}: view {i} differs from its picture alone in {differing} px");
            }
        }
        assert_eq!(metered(&levels), held_exposure, "the held phase stepped no meter");
        assert_eq!(halo3.state.view().camera_fx.stops(), stops, "the same exposure was used for both orders");
    }

    /// Guardian's level for the Halo 3 tests, or `None` (the kit is skipped).
    fn guardian() -> Option<Arc<LoadedLevel>> {
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("levels/multi/guardian/guardian.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return None;
        }
        let request = LevelRequest { host: crate::app::model_preview::load::render_host::render_host(),
            tags_root: tags,
            kit_root: None,
            game: GameId::Halo3,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: "levels\\multi\\guardian\\guardian".to_owned(),
            document: None,
            selection: None,
        };
        Some(load_level(request).expect("guardian loads"))
    }

    /// LOAD-PERF C: a level loaded with the parsed-program memo makes the
    /// same frame shaders, text for text, as one loaded without it (each
    /// program parsed by every reader), and the memo answered some asks.
    /// Prints both load times. Halo 3's guardian (its level shaders), Reach's
    /// 30_settlement and Halo 4's z11_valhalla (their frames'); the memo's
    /// load runs the prewarms (LOAD-PERF F) and reflects (E), the plain one
    /// neither.
    #[test]
    fn the_program_memo_changes_no_shader() {
        // It turns the process-wide translation cache off: hold its switch.
        let _translation_switch = super::TRANSLATION_SWITCH.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
        use blam_render::render::render_debug_structure::DebugColour;
        // The memo is what is measured: translations kept on disk would
        // answer first (TAG-LOAD step 3), so the disk cache is off here.
        blam_shade::translate::translation_cache::set_enabled(false);
        struct Restore;
        impl Drop for Restore {
            fn drop(&mut self) {
                blam_shade::translate::translation_cache::set_enabled(true);
            }
        }
        let _restore = Restore;
        for (game, scenario) in [
            (GameId::Halo3, "levels\\multi\\guardian\\guardian"),
            (GameId::HaloReach, "levels\\multi\\30_settlement\\30_settlement"),
            (GameId::Halo4, "levels\\multi\\z11_valhalla\\z11_valhalla"),
        ] {
            let tags = crate::core::test_kits::kit_tags(game);
            let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
            if !file.exists() {
                crate::core::test_kits::skip_missing("the kit", &file);
                continue;
            }
            let request = || LevelRequest { host: crate::app::model_preview::load::render_host::render_host(),
                tags_root: tags.clone(),
                kit_root: None,
                game,
                definitions_root: crate::core::bundled::locate_definitions_root(),
                scenario: scenario.to_owned(),
                document: None,
                selection: None,
            };
            let shaders = |loaded: &LoadedLevel| -> Vec<ShaderStage> {
                match &loaded.scene.halo3 {
                    Some(halo3) => halo3.shaders.clone(),
                    None => loaded.scene.frame(DebugColour::Game).shaders,
                }
            };
            let memoized = load_level(request()).expect("loads with the memo");
            assert!(blam_shade::hlsl::program_memo::current().is_none());
            let plain = {
                let request = request();
                let provider = blam_sim::tag_files::BackendTags::kit_folder(request.game, &request.tags_root, &request.definitions_root);
                load_level_memoized(request, &CreationOptions::default(), &std::sync::atomic::AtomicBool::new(false), provider).expect("loads without it")
            };
            println!("{scenario}: with the memo {:?} ({:?}), without {:?}", memoized.elapsed, memoized.memo, plain.elapsed);
            assert_eq!(plain.memo, Default::default(), "control: no memo outside a load's scope");
            assert!(memoized.memo.hits > 0, "{scenario}: the memo answered nothing");
            let (with, without) = (shaders(&memoized), shaders(&plain));
            assert!(!with.is_empty());
            assert_eq!(with.len(), without.len(), "{scenario}");
            for (a, b) in with.iter().zip(&without) {
                assert_eq!(a, b, "{scenario}: a shader differs");
            }
        }
    }

    /// LOAD-PERF D: guardian's level shaders are each kept once, and the
    /// set-based dedupe keeps exactly what the pairwise compare it replaced
    /// kept, in the same order. Control: the list doubled, deduped either
    /// way, is the list again.
    #[test]
    fn the_level_keeps_each_shader_once() {
        use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
        let Some(loaded) = guardian() else { return };
        let shaders = &loaded.scene.halo3.as_ref().expect("a Halo 3 level has its game frame").shaders;
        assert!(shaders.len() > 10, "{} shaders", shaders.len());
        let ids: std::collections::HashSet<_> = shaders.iter().map(ShaderStage::id).collect();
        assert_eq!(ids.len(), shaders.len(), "a shader kept twice");
        let doubled: Vec<ShaderStage> = shaders.iter().chain(shaders.iter()).cloned().collect();
        let mut pairwise: Vec<ShaderStage> = Vec::new();
        for stage in &doubled {
            if !pairwise.iter().any(|known| known.id() == stage.id()) {
                pairwise.push(stage.clone());
            }
        }
        let mut kept = std::collections::HashSet::new();
        let by_set: Vec<ShaderStage> = doubled.into_iter().filter(|stage| kept.insert(stage.id())).collect();
        assert_eq!(pairwise, by_set);
        assert_eq!(&by_set, shaders);
    }

    /// B-6: guardian's scene carries the Halo 3 frame: its structure
    /// materials resolved from the kit's render methods and their passes
    /// translated, its lightmaps and probes in the state, and nearly every
    /// structure part answering the frame's entries on its own vertices.
    /// Prints the counts and the refusals.
    #[test]
    fn guardian_builds_its_halo3_frame() {
        use blam_render::render::views::render_player_view::{ALBEDO, STATIC_LIGHTING, TRANSPARENT};
        use blam_render::render::render_mesh::PartKind;
use blam_render::render_methods::render_method_submit::VertexKind;
        use blam_render::render::render::vertex_kind;
        let Some(loaded) = guardian() else { return };
        let scene = &loaded.scene;
        let halo3 = scene.halo3.as_ref().expect("a Halo 3 level has its game frame");
        let state = &halo3.state;
        println!(
            "guardian halo3: {} materials, {} passes, {} refusals, {} shaders, {} lightmaps, {} probes, {} skies, atmosphere {}, {} camera fx palette entries, {} warnings; built in {:?}",
            halo3.stats.materials,
            halo3.stats.passes,
            halo3.stats.failures.len(),
            halo3.shaders.len(),
            state.lightmaps.len(),
            state.probes.len(),
            state.skies.len(),
            state.atmosphere.as_ref().map_or(0, |a| a.settings.len()),
            state.camera_fx.palette.len(),
            halo3.warnings.len(),
            loaded.elapsed,
        );
        for failure in halo3.stats.failures.iter().take(20) {
            println!("  REFUSED {failure}");
        }
        for warning in halo3.warnings.iter().take(10) {
            println!("  WARNING {warning}");
        }
        assert!(halo3.stats.materials > 0 && halo3.stats.passes > 0);
        assert_eq!(state.lightmaps.len(), loaded.level.bsps.len(), "guardian's one BSP is lightmapped (1-h3 §3.9)");
        assert!(state.atmosphere.is_some(), "guardian names a sky_atm_parameters");
        assert!(state.camera_fx.scenario.is_some(), "guardian names a camera_fx_settings");
        // Every structure part: a pass for its stage's entry on its vertex
        // type, reading the mesh's own layout. Only the structure's: the
        // composed layers' parts answer their own stages' entries (decals,
        // decorators, water, the rig's), not albedo and static lighting;
        // counting them here (as this gate did once B-10 composed them) read
        // 1,424 of 1,957. They are checked below against the stages that
        // select them.
        use blam_render::render::render_structure::InstanceOrigin;
        let (mut parts, mut answered, mut mismatched) = (0usize, 0usize, 0usize);
        for (instance, origin) in scene.scene.instances.iter().zip(&scene.origins) {
            if matches!(origin, InstanceOrigin::Layer { .. }) {
                continue;
            }
            let mesh = &scene.scene.meshes[instance.mesh.0 as usize].desc;
            let vertex = vertex_kind(instance.tags);
            for part in &mesh.parts {
                parts += 1;
                let material = &scene.scene.materials[part.material.0 as usize].passes;
                let entries = if part.kind == PartKind::Transparent { vec![TRANSPARENT] } else { vec![ALBEDO, STATIC_LIGHTING] };
                let passes: Vec<_> = entries.iter().filter_map(|e| material.pass(*e, vertex)).collect();
                if passes.len() == entries.len() {
                    answered += 1;
                }
                mismatched += passes.iter().filter(|p| p.layout != mesh.layout_id()).count();
            }
        }
        println!("guardian halo3: {answered} of {parts} structure parts answer every entry of their stages");
        assert_eq!(mismatched, 0, "a pass must read its mesh's own layout");
        assert!(answered * 10 >= parts * 9, "{answered} of {parts} parts drawn");
        // Layer parts: answered by some stage of the game frame that
        // selects them (rig parts by the rig's own stages, not here), on
        // their own layout.
        let frame = scene.frame(blam_render::render::render_debug_structure::DebugColour::Game);
        let (mut layer_parts, mut layer_answered, mut layer_mismatched) = (0usize, 0usize, 0usize);
        for (instance, origin) in scene.scene.instances.iter().zip(&scene.origins) {
            if !matches!(origin, InstanceOrigin::Layer { .. }) || instance.tags.intersects(blam_render::render::render_instance::DrawableTags::RIG) {
                continue;
            }
            let mesh = &scene.scene.meshes[instance.mesh.0 as usize].desc;
            for part in &mesh.parts {
                layer_parts += 1;
                let material = &scene.scene.materials[part.material.0 as usize].passes;
                let passes: Vec<_> = frame
                    .stages
                    .iter()
                    .filter(|s| s.select.tags.intersects(instance.tags) && s.select.pass.admits(part.kind))
                    .filter_map(|s| material.pass(s.entry, vertex_kind(instance.tags)))
                    .collect();
                layer_answered += usize::from(!passes.is_empty());
                // The mesh's layout with its bound streams (a vertex colour
                // or PRT stream beside the skinned vertex), the id the
                // executor matches a pass against (`MeshDesc::layout_id`).
                layer_mismatched += passes.iter().filter(|p| p.layout != mesh.layout_id()).count();
            }
        }
        println!("guardian halo3: {layer_answered} of {layer_parts} layer parts answer a stage that selects them");
        assert!(layer_parts > 0, "guardian composes layers");
        assert_eq!(layer_mismatched, 0, "a layer pass must read its mesh's own layout");
        // The debug colourings still answer, on the same vertices.
        let first = &scene.scene.instances[0];
        let material = &scene.scene.materials[scene.scene.meshes[first.mesh.0 as usize].desc.parts[0].material.0 as usize].passes;
        let plain = material.pass(blam_render::render::render_plain::CLUSTER, VertexKind::World).expect("the cluster colouring");
        assert_eq!(plain.layout, scene.scene.meshes[first.mesh.0 as usize].desc.layout.id());
        // A pick names the BSP's material as the plain scene numbered it.
        let picked = scene.pick_material(scene.scene.meshes[first.mesh.0 as usize].desc.parts[0].material);
        assert!(picked.0 < loaded.level.bsps[0].structure.materials.len() as u32 + 1, "{picked:?}");
    }

    /// B-6's frame gate: guardian drawn through the Halo 3 frame from its
    /// starting camera: everything built, no pipeline failed, a lit
    /// picture (not black, many colours), and not the debug picture (the
    /// must-disagree case: the cluster colouring of the same view).
    #[test]
    fn guardian_draws_through_the_halo3_frame() {
        use blam_render::render::render_debug_structure::DebugColour;
        use blam_render::render::render_structure::starting_camera;
        let Some(loaded) = guardian() else { return };
        let Ok(gpu) = blam_render::rasterizer::rasterizer::Gpu::windowless() else {
            eprintln!("skip: no wgpu adapter");
            return;
        };
        let mut resources = blam_render::render::views::render_view::ViewportResources::new(&gpu, wgpu::TextureFormat::Rgba8Unorm);
        let camera = starting_camera(&loaded.scene.scene);
        let (game, _) = draw_as(&gpu, &mut resources, &loaded, camera, true, 1, DebugColour::Game);
        let stats = resources.last_stats().cloned().unwrap_or_default();
        println!(
            "guardian halo3 frame ({}): {} stages, {} draws, {} without pass, {} layout mismatches, {} missing textures, errors {:?}",
            gpu.adapter_key(),
            stats.stages,
            stats.draws,
            stats.parts_without_pass,
            stats.layout_mismatches,
            stats.missing_textures,
            stats.errors
        );
        let (debug, _) = draw_as(&gpu, &mut resources, &loaded, camera, true, 2, DebugColour::Cluster);
        let mean = game.as_chunks::<4>().0.iter().map(|p| f32::from(p[0]) + f32::from(p[1]) + f32::from(p[2])).sum::<f32>()
            / (game.len() / 4) as f32
            / 765.0;
        let differing = game.as_chunks::<4>().0.iter().zip(debug.as_chunks::<4>().0).filter(|(a, b)| a != b).count();
        println!("guardian halo3 frame: {} colours, mean {mean:.3}, {differing} px differ from the cluster colouring", distinct(&game));
        if let Some(dir) = std::env::var_os("BABOON_APP_SHOTS") {
            let dir = std::path::PathBuf::from(dir);
            let _ = std::fs::create_dir_all(&dir);
            let _ = image::RgbaImage::from_raw(GATE_SIZE[0], GATE_SIZE[1], game.clone()).map(|image| image.save(dir.join("level_guardian_halo3.png")));
        }
        assert!(stats.draws > 0, "the game frame drew nothing");
        assert_eq!(stats.pipelines_failed, 0, "{:?}", stats.errors);
        assert_eq!(stats.layout_mismatches, 0);
        assert!(distinct(&game) >= 32, "a flat picture ({} colours)", distinct(&game));
        assert!(mean > 0.02, "a black picture (mean {mean})");
        assert!(differing > game.len() / 4 / 10, "the game frame must not be the debug picture");
    }

    /// What `frame` draws of each layer kind from `camera` over `visible`:
    /// the distinct instances its draw stages plan a draw for (each with a
    /// pass, on its mesh's layout).
    fn drawn_counts(
        loaded: &LoadedLevel,
        frame: &blam_render::render::render_stages::FrameDesc,
        visible: &blam_render::render::render_visibility::VisibleSet,
        camera: blam_sim::camera::flying_camera::FlyingCamera,
    ) -> blam_render::render::views::render_player_view::LayerCounts {
        use blam_render::render::render_stages::TargetFormats;
        use blam_render::render::render::plan_frame;
        let plan = plan_frame(frame, &loaded.scene.scene, visible, &camera.view(GATE_SIZE), &TargetFormats::scene(frame));
        let mut drawn: Vec<u32> = plan
            .stages
            .iter()
            .flat_map(|stage| stage.batches.iter())
            .flat_map(|batch| (batch.first..batch.first + batch.count).map(|k| plan.record_instances[k as usize]))
            .collect();
        drawn.sort_unstable();
        drawn.dedup();
        blam_render::render::views::render_player_view::LayerCounts::of(&loaded.scene.scene, Some(&drawn))
    }

    /// A camera a few units from scene instance `index`, looking at it.
    fn camera_at_instance(loaded: &LoadedLevel, index: usize) -> blam_sim::camera::flying_camera::FlyingCamera {
        use blam_render::render::render_structure::aim_at_bounds;
        use blam_tags::math::real_math::Aabb;
        let scene = &loaded.scene.scene;
        let instance = &scene.instances[index];
        let bounds = scene.meshes[instance.mesh.0 as usize].desc.bounds.transformed(&instance.transform);
        let c = bounds.center();
        let r = bounds.radius().clamp(1.0, 6.0);
        aim_at_bounds(&Aabb { min: [c[0] - r, c[1] - r, c[2] - r], max: [c[0] + r, c[1] + r, c[2] + r] })
    }

    /// B-10's gate: a Halo 3 level with its objects (B-7 placed, B-5
    /// shaded), runtime decals, decorators, water and patchy fog composed
    /// into the frame. For each of objects, decals and decorators, a camera
    /// beside one of them draws through the Halo 3 frame: the frame plans
    /// draws of that kind (printed, must exceed 0), no pipeline fails, no
    /// validation error. The must-differ control: the same object view with
    /// the objects left out of the culled set changes the picture.
    fn composition_gate(scenario: &str, zone_set: Option<&str>) {
        use blam_render::render::render_debug_structure::DebugColour;
use blam_render::render::render_visibility::visible_level;
        use blam_render::render::render_instance::DrawableTags;
use blam_render::render::render_visibility::VisibleSet;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let Ok(gpu) = blam_render::rasterizer::rasterizer::Gpu::windowless() else {
            eprintln!("skip: no wgpu adapter");
            return;
        };
        let request = |selection| LevelRequest { host: crate::app::model_preview::load::render_host::render_host(),
            tags_root: tags.clone(),
            kit_root: None,
            game: GameId::Halo3,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: scenario.to_owned(),
            document: None,
            selection,
        };
        let mut loaded = load_level(request(None)).unwrap_or_else(|error| panic!("{scenario}: {error}"));
        if let Some(wanted) = zone_set {
            let i = loaded.level.scenario.zone_sets.iter().position(|set| set.name.contains(wanted)).expect("the zone set");
            loaded = load_level(request(Some(BspSelection::ZoneSet(i as u16)))).expect("the zone set loads");
        }
        let halo3 = loaded.scene.halo3.as_ref().expect("a Halo 3 level has its game frame");
        let scene = &loaded.scene.scene;
        let total = blam_render::render::views::render_player_view::LayerCounts::of(scene, None);
        println!(
            "{scenario}: layers {:?}; {} layer stages; in the scene {total:?}; objects placed {:?}; {} notes; load {:?}",
            halo3.layers,
            halo3.stages.len(),
            halo3.placed,
            halo3.notes.len(),
            loaded.elapsed
        );
        for note in halo3.notes.iter().take(25) {
            println!("  NOTE {note}");
        }
        for (step, took) in &loaded.steps {
            println!("  STEP {took:>10.3?} {step}");
        }
        let frame = loaded.scene.frame(DebugColour::Game);
        println!("  stages: {:?}", frame.stages.iter().map(|s| s.name).collect::<Vec<_>>());
        let mut resources = blam_render::render::views::render_view::ViewportResources::new(&gpu, wgpu::TextureFormat::Rgba8Unorm);
        let mut frame_nr = 1;
        let kinds: [(&str, DrawableTags); 3] = [
            ("objects", DrawableTags::OBJECT),
            ("decals", DrawableTags::DECAL.union(DrawableTags::DECAL_LIT)),
            ("decorators", DrawableTags::DECORATOR),
        ];
        let mut object_view = None;
        for (name, tag) in kinds {
            let index = scene.instances.iter().position(|i| i.tags.intersects(tag)).unwrap_or_else(|| panic!("{scenario}: no {name} in the scene"));
            let camera = camera_at_instance(&loaded, index);
            let mut cluster_state = blam_sim::visibility::visibility_collection::CameraClusterState::default();
            let visible = visible_level(&loaded.level, &loaded.scene, &camera, GATE_SIZE, true, &mut cluster_state);
            let frame = loaded.scene.frame(DebugColour::Game);
            let counts = drawn_counts(&loaded, &frame, &visible.visible, camera);
            let pixels = draw_visible(&gpu, &mut resources, &loaded, camera, &visible.visible, frame_nr, DebugColour::Game);
            frame_nr += 1;
            let stats = resources.last_stats().cloned().unwrap_or_default();
            println!(
                "  beside {name} (instance {index}): drawn {counts:?}; {} draws, {} without pass, {} missing textures, {} frame textures, {} colours, errors {:?}",
                stats.draws,
                stats.parts_without_pass,
                stats.missing_textures,
                stats.frame_textures,
                distinct(&pixels),
                stats.errors
            );
            assert_eq!(stats.pipelines_failed, 0, "{name}: {:?}", stats.errors);
            assert_eq!(stats.layout_mismatches, 0, "{name}");
            let drawn = match name {
                "objects" => counts.objects,
                "decals" => counts.decals,
                _ => counts.decorators,
            };
            assert!(drawn > 0, "{scenario}: no {name} drawn beside one");
            if name == "objects" {
                object_view = Some((camera, visible.visible, pixels));
            }
        }
        // Control: an object view without its objects must differ. The
        // camera `camera_at_instance` makes stands off the object's bounds
        // from the south-west; in a closed campaign space (040_voi) it can
        // stand behind a wall that hides the object (voi's first object:
        // 8 objects planned, 0 px changed). So objects are tried in turn,
        // each from its own camera, until leaving the objects out changes
        // the picture; at least one must. Leaving them out removes every
        // OBJECT instance from the culled set (asserted).
        let (mut camera, mut visible, mut with_objects) = object_view.expect("the object view");
        let candidates: Vec<usize> = scene.instances.iter().enumerate().filter(|(_, i)| i.tags.intersects(DrawableTags::OBJECT) && !i.tags.intersects(DrawableTags::SKY)).map(|(k, _)| k).collect();
        let mut differing = 0;
        for (tried, &index) in candidates.iter().step_by((candidates.len() / 8).max(1)).take(8).enumerate() {
            if tried > 0 {
                camera = camera_at_instance(&loaded, index);
                let mut cluster_state = blam_sim::visibility::visibility_collection::CameraClusterState::default();
                visible = visible_level(&loaded.level, &loaded.scene, &camera, GATE_SIZE, true, &mut cluster_state).visible;
                with_objects = draw_visible(&gpu, &mut resources, &loaded, camera, &visible, frame_nr, DebugColour::Game);
                frame_nr += 1;
            }
            let objects_out = VisibleSet {
                // The sky is OBJECT-tagged too (it draws as a rigid object); it stays.
                instances: visible.instances.iter().copied().filter(|&(i, _)| { let tags = scene.instances[i as usize].tags; !tags.intersects(DrawableTags::OBJECT) || tags.intersects(DrawableTags::SKY) }).collect(),
                objects: Vec::new(),
            };
            assert!(objects_out.instances.iter().all(|&(i, _)| { let tags = scene.instances[i as usize].tags; !tags.intersects(DrawableTags::OBJECT) || tags.intersects(DrawableTags::SKY) }));
            let removed = visible.instances.len() - objects_out.instances.len();
            let without = draw_visible(&gpu, &mut resources, &loaded, camera, &objects_out, frame_nr, DebugColour::Game);
            frame_nr += 1;
            differing = with_objects.as_chunks::<4>().0.iter().zip(without.as_chunks::<4>().0).filter(|(a, b)| a != b).count();
            println!("  objects left out beside instance {index}: {removed} object instances removed, {differing} px differ");
            if differing > 0 {
                break;
            }
        }
        if let Some(dir) = std::env::var_os("BABOON_APP_SHOTS") {
            let dir = std::path::PathBuf::from(dir);
            let _ = std::fs::create_dir_all(&dir);
            let name = scenario.rsplit('\\').next().unwrap_or(scenario);
            let _ = image::RgbaImage::from_raw(GATE_SIZE[0], GATE_SIZE[1], with_objects).map(|image| image.save(dir.join(format!("level_{name}_objects.png"))));
        }
        assert!(differing > 0, "{scenario}: leaving the objects out must change the picture");
    }

    #[test]
    fn guardian_composes_objects_decals_and_decorators() {
        composition_gate("levels\\multi\\guardian\\guardian", None);
    }

    #[test]
    fn voi_intro_composes_objects_decals_and_decorators() {
        composition_gate("levels\\solo\\040_voi\\040_voi", Some("intro"));
    }

    /// An ODST level for the ODST gates, or `None` (the kit is skipped).
    fn odst_level(scenario: &str) -> Option<Arc<LoadedLevel>> {
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3Odst);
        let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_ODSTEK", &file);
            return None;
        }
        let request = LevelRequest { host: crate::app::model_preview::load::render_host::render_host(),
            tags_root: tags,
            kit_root: None,
            game: GameId::Halo3Odst,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: scenario.to_owned(),
            document: None,
            selection: None,
        };
        Some(load_level(request).unwrap_or_else(|error| panic!("{scenario}: {error}")))
    }

    /// ODST's level view: sc100 loads through O-E's assembly into the ODST
    /// frame, its opaque structure wrapped for the `stipple` fade, VISR
    /// built and off. Drawn from its starting camera: everything built, no
    /// pipeline failed, a lit picture. Must-differ control: VISR shown
    /// changes the picture (and adds its stage); hidden again, the stage
    /// goes.
    #[test]
    fn sc100_draws_through_the_odst_frame() {
        use blam_render::render::render_debug_structure::DebugColour;
        use blam_render::render::render_structure::starting_camera;
        let Some(loaded) = odst_level("levels\\atlas\\sc100\\sc100") else { return };
        let halo3 = loaded.scene.halo3.as_ref().expect("an ODST level has its game frame");
        let odst = halo3.odst.as_ref().expect("an ODST level has its ODST part");
        let extra = loaded.odst.as_ref().expect("the ODST load's own");
        println!(
            "sc100: {} materials, {} wrapped for the fade, VISR {}, vision mode {:?}, {} VISR classes, layers {:?}, load {:?}",
            halo3.stats.materials,
            odst.wrapped,
            odst.visr.is_some(),
            extra.vision_mode.as_ref().map(|v| v.tag.path.clone()),
            extra.visr_classes.len(),
            halo3.layers,
            loaded.elapsed
        );
        for note in odst.notes.iter().take(15) {
            println!("  NOTE {note}");
        }
        for (step, took) in &loaded.steps {
            println!("  STEP {took:>10.3?} {step}");
        }
        assert!(odst.wrapped > 0, "the opaque structure takes ODST's fade");
        assert!(odst.visr.is_some(), "sc100's vision mode reads");
        assert!(!odst.visr_shown(), "VISR is off until asked");
        let Ok(gpu) = blam_render::rasterizer::rasterizer::Gpu::windowless() else {
            eprintln!("skip: no wgpu adapter");
            return;
        };
        let mut resources = blam_render::render::views::render_view::ViewportResources::new(&gpu, wgpu::TextureFormat::Rgba8Unorm);
        let camera = starting_camera(&loaded.scene.scene);
        let (plain, _) = draw_as(&gpu, &mut resources, &loaded, camera, true, 1, DebugColour::Game);
        let stats = resources.last_stats().cloned().unwrap_or_default();
        let stages = |loaded: &LoadedLevel| loaded.scene.frame(DebugColour::Game).stages.iter().map(|s| s.name).collect::<Vec<_>>();
        println!(
            "sc100 odst frame ({}): {} stages, {} draws, {} without pass, {} missing textures, {} colours, errors {:?}",
            gpu.adapter_key(),
            stats.stages,
            stats.draws,
            stats.parts_without_pass,
            stats.missing_textures,
            distinct(&plain),
            stats.errors
        );
        assert!(stats.draws > 0, "the ODST frame drew nothing");
        assert_eq!(stats.pipelines_failed, 0, "{:?}", stats.errors);
        assert_eq!(stats.layout_mismatches, 0);
        assert!(distinct(&plain) >= 32, "a flat picture ({} colours)", distinct(&plain));
        // VISR reaches only its ping radius (default_vision_mode: 30 world
        // units for every camera), and the starting camera frames the whole
        // level from hundreds of units off, where VISR masks everything: the
        // comparison is made beside an object (camera ~12 units from it).
        let near = loaded
            .scene
            .scene
            .instances
            .iter()
            .position(|i| i.tags.intersects(blam_render::render::render_instance::DrawableTags::OBJECT))
            .map_or(camera, |index| camera_at_instance(&loaded, index));
        let (plain, _) = draw_as(&gpu, &mut resources, &loaded, near, true, 2, DebugColour::Game);
        // Per-view stages (shadow casters, lights) follow the camera: the
        // VISR-off stage list is this camera's.
        let without = stages(&loaded);
        odst.set_visr(true);
        let (visr, _) = draw_as(&gpu, &mut resources, &loaded, near, true, 3, DebugColour::Game);
        let with = stages(&loaded);
        let differing = plain.as_chunks::<4>().0.iter().zip(visr.as_chunks::<4>().0).filter(|(a, b)| a != b).count();
        println!("sc100 VISR: {} stages (off {}), {differing} px differ", with.len(), without.len());
        odst.set_visr(false);
        assert!(with.len() > without.len(), "VISR adds its stage: {with:?}");
        // The composite lights depth edges (its Laplacian is ~0 on flat
        // surfaces) and blends ONE / INV_SRC_ALPHA (ODST blend mode 7 around
        // the VISR draw, `c_hud_camera_view::render` 0x14093D7D0), so a still
        // frame changes at the object's silhouettes, not 5% of the picture.
        assert!(differing >= 50, "VISR must change the picture at the silhouettes beside the object ({differing} px)");
        assert_eq!(stages(&loaded), without, "hidden again, VISR's stage goes");
        if let Some(dir) = std::env::var_os("BABOON_APP_SHOTS") {
            let dir = std::path::PathBuf::from(dir);
            let _ = std::fs::create_dir_all(&dir);
            let _ = image::RgbaImage::from_raw(GATE_SIZE[0], GATE_SIZE[1], plain).map(|image| image.save(dir.join("level_sc100_odst.png")));
            let _ = image::RgbaImage::from_raw(GATE_SIZE[0], GATE_SIZE[1], visr).map(|image| image.save(dir.join("level_sc100_visr.png")));
        }
    }


    /// Halo 2 instanced geometry draws through the clusters that list it
    /// (`instanced geometry indices`, Sapien `0x671BE0`): 03a_oldmombasa's
    /// alley door (`door_inseta08`, listed by the corridor cluster behind
    /// the doorway) is drawn looking east down the alley, through the
    /// doorway's portals. Before the clusters' lists were read no H2
    /// instance had a cluster and the doorway showed black. The control:
    /// looking west from the same spot it is not drawn.
    #[test]
    fn halo2_instances_draw_through_the_clusters_that_list_them() {
        use blam_render::render::render_visibility::visible_level;
        use blam_sim::structures::cluster_partitions::engine_point;
        use blam_render::render::render_structure::InstanceOrigin;
        use blam_sim::camera::flying_camera::FlyingCamera;
        use blam_sim::visibility::visibility_collection::CameraClusterState;
        use blam_tags::game::GameId;
        let scenario = "scenarios\\solo\\03a_oldmombasa\\03a_oldmombasa";
        let tags = crate::core::test_kits::kit_tags(GameId::Halo2);
        let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H2EK", &file);
            return;
        }
        let request = LevelRequest { host: crate::app::model_preview::load::render_host::render_host(),
            tags_root: tags,
            kit_root: None,
            game: GameId::Halo2,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: scenario.into(),
            document: None,
            selection: None,
        };
        let loaded = load_level(request).expect("03a loads");
        let bsp = &loaded.level.bsps[0];
        let door = bsp.structure.instances.iter().position(|i| i.name == "door_inseta08").expect("the alley door") as u16;
        let scene = &loaded.scene.scene;
        let original = loaded
            .scene
            .origins
            .iter()
            .position(|o| *o == InstanceOrigin::Instance { bsp: bsp.index, index: door })
            .expect("the door is in the scene");
        let pick = scene.instances[original].pick;
        let drawn = |yaw: f32| {
            let camera = FlyingCamera { position: engine_point([-592.0, -626.3, 2.6]), yaw, pitch: 0.0, ..loaded.start_camera() };
            let mut walk = CameraClusterState::default();
            let visible = visible_level(&loaded.level, &loaded.scene, &camera, [1280, 720], false, &mut walk);
            visible.visible.instances.iter().any(|&(i, _)| scene.instances[i as usize].pick == pick)
        };
        assert!(drawn(0.0), "looking east the door is drawn");
        assert!(!drawn(std::f32::consts::PI), "control: looking west it is not");
    }
}

/// TAG-LOAD step 2: whole level loads through the tag store and without it.
#[cfg(test)]
mod tag_store_tests {
    use super::*;
    use blam_tags::game::GameId;
    use std::time::{Duration, Instant};
    use crate::core::source::store;

    fn scene_print(scene: &blam_render::render::render_scene::Scene) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::hash::DefaultHasher::new();
        for mesh in &scene.meshes {
            mesh.desc.vertices.hash(&mut h);
            mesh.desc.indices.hash(&mut h);
            mesh.desc.parts.len().hash(&mut h);
        }
        for instance in &scene.instances {
            instance.mesh.0.hash(&mut h);
            instance.transform.map(f32::to_bits).hash(&mut h);
        }
        h.finish()
    }

    /// TAG-LOAD step 3: a level loaded with its shader translations read
    /// back from disk (a second load over a fresh cache folder) has the
    /// frame shaders of the load that made them, and of a load with the
    /// cache off (the control). Prints the three times and the hits.
    #[test]
    fn a_level_loads_the_same_from_the_shader_cache() {
        // It turns the process-wide translation cache off: hold its switch.
        let _translation_switch = super::TRANSLATION_SWITCH.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        use blam_shade::translate::translation_cache;
        use blam_render::render::render_debug_structure::DebugColour;
        let folder = crate::core::test_kits::unique_temp_dir("level-shader-cache");
        translation_cache::set_folder(folder.clone());
        for (game, scenario) in [
            (GameId::Halo3, "levels\\multi\\riverworld\\riverworld"),
            (GameId::HaloReach, "levels\\multi\\30_settlement\\30_settlement"),
            (GameId::Halo4, "levels\\multi\\z11_valhalla\\z11_valhalla"),
        ] {
            let tags = crate::core::test_kits::kit_tags(game);
            let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
            if !file.exists() {
                crate::core::test_kits::skip_missing("the kit", &file);
                continue;
            }
            let run = |cache: bool| {
                translation_cache::set_enabled(cache);
                let (hits, misses) = translation_cache::stats();
                let started = Instant::now();
                let loaded = load_level_in_store(LevelRequest { host: crate::app::model_preview::load::render_host::render_host(),
                    tags_root: tags.clone(),
                    kit_root: None,
                    game,
                    definitions_root: crate::core::bundled::locate_definitions_root(),
                    scenario: scenario.to_owned(),
                    document: None,
                    selection: None,
                })
                .expect("loads");
                let took = started.elapsed();
                let (hits_now, misses_now) = translation_cache::stats();
                let shaders = match &loaded.scene.halo3 {
                    Some(halo3) => halo3.shaders.clone(),
                    None => loaded.scene.frame(DebugColour::Game).shaders,
                };
                (shaders, took, hits_now - hits, misses_now - misses)
            };
            // Cold first (the cache empty for this kit), then the cache off
            // and warm alternating twice, the best of each compared (one
            // run's time is mostly the machine's).
            let (cold, cold_took, _, cold_made) = run(true);
            translation_cache::flush();
            let mut off_best = Duration::MAX;
            let mut warm_best = Duration::MAX;
            let mut shaders = Vec::new();
            let (mut read_back, mut made_warm) = (0, 0);
            for on in [false, true, false, true] {
                let (stages, took, hits, made) = run(on);
                if on {
                    warm_best = warm_best.min(took);
                    (read_back, made_warm) = (hits, made);
                } else {
                    off_best = off_best.min(took);
                }
                shaders.push((on, stages));
            }
            translation_cache::set_enabled(true);
            println!("{scenario}: cold {cold_took:?} ({cold_made} made); best off {off_best:?}; best warm {warm_best:?} ({read_back} read back, {made_warm} made)");
            for (on, stages) in &shaders {
                assert!(*stages == cold, "{scenario}: the shaders differ (cache {on})");
            }
            assert!(read_back > 0, "{scenario}: nothing was read back");
        }
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// The same scene and frame shaders with the store and without (the
    /// control); prints each load's time and what the store parsed and
    /// shared.
    #[test]
    fn a_level_loads_the_same_through_the_tag_store() {
        // It turns the process-wide tag store off and on: hold its switch.
        let _store_switch = crate::core::source::store::TEST_SWITCH.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        use blam_render::render::render_debug_structure::DebugColour;
        for (game, scenario) in [
            (GameId::Halo2, "scenarios\\solo\\03a_oldmombasa\\03a_oldmombasa"),
            (GameId::Halo3, "levels\\multi\\riverworld\\riverworld"),
            (GameId::HaloReach, "levels\\multi\\30_settlement\\30_settlement"),
            (GameId::Halo4, "levels\\multi\\z11_valhalla\\z11_valhalla"),
        ] {
            let tags = crate::core::test_kits::kit_tags(game);
            let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
            if !file.exists() {
                crate::core::test_kits::skip_missing("the kit", &file);
                continue;
            }
            let run = |on: bool| {
                store::set_enabled(on);
                // The load reads in a scope of its own, whose counts no
                // other test reading the table at the same time can move
                // (the table-wide `store::stats` could).
                let pins = store::instances().load_scope();
                let started = Instant::now();
                let loaded = store::within(&pins, || load_level_in_store(LevelRequest { host: crate::app::model_preview::load::render_host::render_host(),
                    tags_root: tags.clone(),
                    kit_root: None,
                    game,
                    definitions_root: crate::core::bundled::locate_definitions_root(),
                    scenario: scenario.to_owned(),
                    document: None,
                    selection: None,
                })
                .expect("loads"));
                let took = started.elapsed();
                let (parsed, shared) = pins.stats();
                let shaders = match &loaded.scene.halo3 {
                    Some(halo3) => halo3.shaders.clone(),
                    None => loaded.scene.frame(DebugColour::Game).shaders,
                };
                (scene_print(&loaded.scene.scene), shaders, took, parsed, shared)
            };
            // A first load warms the machine for both (discarded); then the
            // store off and on twice each, alternating, the best of each
            // compared. `BABOON_STORE_AB=off,off` (or `on,on`): one setting
            // against itself.
            let order = std::env::var("BABOON_STORE_AB").unwrap_or_else(|_| "off,on".to_owned());
            let (a, b) = order.split_once(',').map(|(a, b)| (a.trim() == "on", b.trim() == "on")).unwrap_or((false, true));
            let _ = run(true);
            let mut runs = Vec::new();
            for on in [a, b, a, b] {
                runs.push((on, run(on)));
            }
            store::set_enabled(true);
            let best = |on: bool| runs.iter().filter(|(o, _)| *o == on).map(|(_, r)| r.2).min();
            let parses = |on: bool| runs.iter().find(|(o, _)| *o == on).map(|(_, r)| (r.3, r.4));
            println!("{scenario} ({order}): best off {:?} {:?}; best on {:?} {:?} (parses, shared)", best(false), parses(false), best(true), parses(true));
            let (first_print, first_shaders) = (&runs[0].1.0, &runs[0].1.1);
            for (on, (print, shaders, ..)) in &runs[1..] {
                assert_eq!(print, first_print, "{scenario}: the same scene (store {on})");
                if shaders != first_shaders {
                    let differing: Vec<usize> = (0..shaders.len().min(first_shaders.len())).filter(|&i| shaders[i] != first_shaders[i]).collect();
                    let show = |stage: &blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage| format!("{stage:?}").chars().take(400).collect::<String>();
                    println!("{scenario}: {} vs {} shaders, {} differ at {:?}", first_shaders.len(), shaders.len(), differing.len(), &differing[..differing.len().min(10)]);
                    if let Some(&at) = differing.first() {
                        println!("first: {}\nthis: {}", show(&first_shaders[at]), show(&shaders[at]));
                    }
                    panic!("{scenario}: the shaders differ (store {on})");
                }
            }
            if let (Some((off_parsed, _)), Some((on_parsed, _))) = (parses(false), parses(true)) {
                assert!(on_parsed < off_parsed, "{scenario}: the store parsed no less");
            }
        }
    }
}
