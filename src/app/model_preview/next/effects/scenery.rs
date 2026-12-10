//! Effect scenery's particles in a level.
//!
//! An effect scenery object (`efsc`) draws through its `attachments[]`: an
//! effect started looping at its marker while its `primary scale` is unset
//! or on (`effect_new_looping`; Ares `effects/effect_scenery.cpp`,
//! `effects/effects.cpp:5444`; B-8's `games::halo3::effects`). Each created
//! object's definition is loaded once as the object preview loads it
//! (`load_model_preview`, as the GL preview's shot of that object does), so
//! its systems are the GL preview's own, at its own markers; each placement
//! gets its own [`ParticleSet`] placed by `placement_transform` (B-7: the
//! placement's yaw, pitch, roll and scale).
//!
//! Not done (named): objects attached to a parent's marker are placed at
//! their own placement, not the parent's marker; an attachment's `primary
//! scale` reads no function value (B-8 found none in the Halo 3 kit); the
//! systems' ground is the GL preview's (the model's lowest point or its
//! origin), not the structure's collision.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use blam_sim::objects::object_placement::ObjectType;
use blam_sim::scenario::scenario_zone_state::Level;

use super::systems::ParticleSet;
use crate::app::model_preview::next::games::halo3::objects::placement_transform;
use crate::app::model_preview::particles::ParticleSystem;
use crate::app::model_preview::renderer::particle_ground;
use crate::core::game::GameId;
use crate::core::source::TagSource;

/// An effect scenery definition's systems, in its own space, and where its
/// particles land.
struct LoadedScenery {
    systems: Vec<Arc<ParticleSystem>>,
    ground: f32,
}

/// Loads effect scenery definitions once each, and places them.
pub struct EffectSceneryLoader<'a> {
    source: &'a TagSource,
    game: GameId,
    names: Option<Rc<crate::core::format::TagNameIndex>>,
    loaded: HashMap<String, Option<Rc<LoadedScenery>>>,
    /// What did not load, and why.
    pub notes: Vec<String>,
}

impl<'a> EffectSceneryLoader<'a> {
    /// A loader reading `source` (a loose kit) of `game`.
    pub(in crate::app::model_preview) fn new(source: &'a TagSource, game: GameId) -> Self {
        Self { source, game, names: None, loaded: HashMap::new(), notes: Vec::new() }
    }

    /// `path` (an effect scenery tag) as the object preview loads it, once.
    fn definition(&mut self, path: &str) -> Option<Rc<LoadedScenery>> {
        let key = path.to_ascii_lowercase();
        if let Some(known) = self.loaded.get(&key) {
            return known.clone();
        }
        let loaded = match self.load(path) {
            Ok(loaded) => Some(Rc::new(loaded)),
            Err(why) => {
                self.notes.push(format!("effect scenery {path}: {why}"));
                None
            }
        };
        self.loaded.insert(key, loaded.clone());
        loaded
    }

    fn load(&mut self, path: &str) -> Result<LoadedScenery, String> {
        use crate::core::format::TagNameIndexExt as _;
        let root = self.source.loose_root().ok_or("only a loose kit's objects are read")?;
        if self.names.is_none() {
            let definitions = self.source.definitions_root().ok_or("the source names no definitions")?;
            let names = crate::core::format::TagNameIndex::load_game(definitions, self.game).map_err(|error| error.to_string())?;
            self.names = Some(Rc::new(names));
        }
        let names = self.names.clone().ok_or("no tag names")?;
        let tag = crate::app::export::load_referenced_tag_from_source(self.source, path, "effect_scenery", *b"efsc").map_err(|error| error.to_string())?;
        let key = format!("{path}.effect_scenery");
        let entry = crate::core::source::TagEntry {
            display_path: key.clone(),
            group_tag: u32::from_be_bytes(*b"efsc"),
            group_name: Some(crate::core::source::intern_group_name("effect_scenery")),
            location: crate::core::source::TagEntryLocation::LooseFile(root.join(key.replace('\\', "/"))),
            key,
        };
        let settings = crate::app::model_preview::load::PreviewLoadSettings { game_shaders: true, ..Default::default() };
        let data = crate::app::model_preview::load::load_model_preview(&tag, &entry, &names, Some(self.source), &settings)?;
        Ok(LoadedScenery { systems: data.preview.particles.clone(), ground: particle_ground(&data.preview) })
    }

    /// A set for every created effect scenery object of `level` whose
    /// definition has particle systems, each run to `time` as seen from
    /// `eye` (the eye picks each system's level of detail; `None` sees each
    /// from [`STILL_EYE_OFFSET`](super::systems::STILL_EYE_OFFSET) off its
    /// place, whole for unset LODs).
    pub fn sets(&mut self, level: &Level, time: f32, eye: Option<[f32; 3]>) -> Vec<ParticleSet> {
        let mut sets = Vec::new();
        for (index, object) in level.objects.iter().enumerate() {
            let Some(placement) = level.scenario.placements.get(object.placement as usize) else { continue };
            if placement.kind != ObjectType::EffectScenery {
                continue;
            }
            let Some(definition) = &placement.definition else { continue };
            let Some(loaded) = self.definition(&definition.path) else { continue };
            if loaded.systems.is_empty() {
                continue;
            }
            let mut set = ParticleSet::new(format!("{} (object {index})", definition.path), loaded.systems.clone(), placement_transform(placement));
            set.object = Some(index as u32);
            set.ground = loaded.ground;
            set.load = index as u64;
            match eye {
                Some(eye) => set.advance_to(time, eye),
                None => set.advance_still(time),
            }
            sets.push(set);
        }
        sets
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::next::camera::FreeCamera;
    use crate::app::model_preview::next::effects::systems::{STILL_TIME, view_frame_of};
    use crate::app::model_preview::next::level::load::{LevelRequest, load_level};
    use blam_tags::math::RealPoint3d;

    /// Spacecamp's effect scenery (pit steam, vent lights, mist; guardian
    /// places none) loads as the object preview loads it, each
    /// placement a set of systems; a still holds one moment: two fresh loads
    /// run to the same time give the same quads, and another time other
    /// quads. The counts print.
    #[test]
    fn spacecamp_effect_scenery_runs_to_one_moment() {
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("levels/dlc/spacecamp/spacecamp.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let request = LevelRequest {
            tags_root: tags.clone(),
            game: GameId::Halo3,
            definitions_root: definitions.clone(),
            scenario: "levels\\dlc\\spacecamp\\spacecamp".to_owned(),
            document: None,
            selection: None,
        };
        let loaded = load_level(request).expect("spacecamp loads");
        let source = crate::app::model_preview::harness::kit::kit_source_at(&tags, GameId::Halo3);
        // Each set seen from six units behind it along x, looking at it.
        let frame_at = |origin: [f32; 3]| {
            let eye = [origin[0] - 6.0, origin[1], origin[2] + 1.0];
            view_frame_of(&FreeCamera { position: RealPoint3d { x: eye[0], y: eye[1], z: eye[2] }, yaw: 0.0, pitch: -0.15, fov_y: 1.2, speed: 1.0 }.view([640, 360]))
        };
        let quads = |time: f32| {
            let mut loader = EffectSceneryLoader::new(&source, GameId::Halo3);
            let mut sets = loader.sets(&loaded.level, time, None);
            let systems: usize = sets.iter().map(ParticleSet::len).sum();
            let corners: Vec<Vec<[f32; 3]>> = sets
                .iter_mut()
                .flat_map(|set| {
                    let frame = frame_at(set.origin());
                    set.quads(&frame)
                })
                .map(|q| q.corners.iter().map(|c| c.place).collect())
                .collect();
            (sets.len(), systems, corners, loader.notes)
        };
        let (count, systems, first, notes) = quads(STILL_TIME);
        let total: usize = first.iter().map(Vec::len).sum();
        println!("spacecamp: {count} effect scenery sets, {systems} systems, {total} corners at {STILL_TIME} s, notes {notes:?}");
        assert!(count > 0, "spacecamp places effect scenery with particles");
        assert!(total > 0, "something is in flight at the still's moment");
        let (_, _, again, _) = quads(STILL_TIME);
        assert_eq!(first, again, "the same moment twice is the same particles");
        let (_, _, later, _) = quads(STILL_TIME + 0.5);
        assert_ne!(first, later, "another moment is other particles");
    }
}
