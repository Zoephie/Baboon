//! Halo 3's sky for a view: which sky the frame draws, and the two things
//! the rest of the frame takes from it: the default lighting of parts
//! without a lightmap, and the sun. Owned by B-6.
//!
//! Sources (1-h3-level.md §3.6, §3.7, §4):
//! - A sky is a scenery object; during the visibility pass sky objects found
//!   in visible clusters go to the frame's sky list, and only `skies[0]` is
//!   drawn (`c_visibility_collection::expand_sky_object`, Ares
//!   `visibility_collection_objects.cpp:156-169, 240`). The cluster's sky is
//!   the zone set's visible sky index, or its own `scenario sky index` where
//!   no PVS is stored (E-D's `PortalGraph::visible_sky`).
//! - Default lighting (`c_lighting_interface::setup_default_lighting`, MCC
//!   `0x1802992EC`): the visible sky's render model `default lightprobe
//!   r/g/b` with the dominant light derived from it
//!   (`calculate_dominant_light_from_lightprobe`); with no sky, the engine's
//!   default probe with a white light straight down.
//! - Sun (`get_sun_constants_from_sky`, Ares `atmosphere.cpp:353`): the
//!   render model's last `sky lights` element, `intensity × solid angle ×
//!   0.2` (`g_render_light_intensity` = 1), else white straight down.
//!
//! The sky objects (F8-SKY), as the game makes and draws them:
//! - Made: every scenario sky whose reference is a scenery becomes an
//!   object at load (`c_scenerio_sky_objects_helper::create_sky_objects` /
//!   `create_sky_object`, Ares `scenario/scenario_sky.cpp:93-142`): a plain
//!   `object_placement_data_new`, so at the origin, default axes, scale 1,
//!   its definition's default variant; named by the sky's object name.
//!   [`append_sky_objects`].
//! - Where it is listed: only in the clusters whose zone set attached sky
//!   index is its own (`calculate_sky_object_cluster_visibility`, `:144`);
//!   the camera's collection keeps the first one met as `skies[0]`
//!   ([`visible_sky`]). It does not follow the camera:
//!   `render_sky_modify_node_matrices` is empty and `render_sky_get_scale`
//!   is 1 (Ares `render/render_sky.cpp:92-116`).
//! - When it draws: `submit_and_render_sky` (Ares
//!   `render/render_objects.cpp:331`) right after the objects and the
//!   structure in the albedo pass and in the static lighting pass, depth
//!   tested and written like any object (`render_player_view.cpp:1166,
//!   1290`), and its transparents in their own sort at the start of the
//!   transparents (`:746`), each sorted with offset `+100000`
//!   (`add_transparent_mesh_part`, `render_objects.cpp:695`). Never faded
//!   (`expand_sky_object`'s alpha 255, radius 999999), never culled.
//!   [`place_sky_objects`] tags its instances [`SKY_TAGS`] without a
//!   cluster, so the frame's albedo, static lighting and sorted transparent
//!   stages draw them and the object partition skips them. Its transparent
//!   parts join the frame's one sort with the `+100000` offset
//!   (`ObjectEntries::sort_bias`), so within a sort layer they draw before
//!   every other part, as the game's separate first sort does; across
//!   layers they do not (a sky part in a later layer than another part draws
//!   after it here, before it in the game).
//! - Its light: the render model's `default lightprobe r/g/b` with the
//!   dominant light derived from it (`object_refresh_lighting`'s sky branch,
//!   Ares `render_objects_static_lighting.cpp:1335-1360`).

use blam_sim::geometry::geometry_sampling::{DEFAULT_LIGHTPROBE, Sh9Light, render_model_default_lightprobe, render_model_of};
use blam_sim::geometry::lightprobe_definitions::Sh9Rgb;
use blam_sim::scenario::scenario_zone_state::Level;
use blam_sim::structures::structure_bsp_constants::ClusterReference;
use blam_sim::tag_files::TagProvider;

use blam_sim::objects::object_placement::ObjectType;

use super::lightmaps::ProbeLighting;
use super::objects::{Halo3LevelObject, Halo3LevelObjects, Halo3ObjectLight, ObjectMeshes, compose, halo3_object_definition};
use crate::app::model_preview::next::scene::Scene;
use crate::app::model_preview::next::scene::bounds::{BoundingSphere, IDENTITY_TRANSFORM, transform_point};
use crate::app::model_preview::next::scene::instance::{DrawableTags, FadeRange, Instance, InstanceLighting, PickId};
use crate::app::model_preview::next::scene::object::{FunctionSlot, ModelId, ObjectInstance, ObjectLighting};

/// The sky of the first visible cluster that has one: the frame's
/// `skies[0]`, as a `ScenarioModel::skies` index.
pub fn visible_sky(level: &Level, clusters: &[ClusterReference]) -> Option<u16> {
    let count = level.scenario.skies.len();
    clusters
        .iter()
        .find_map(|c| level.portals.visible_sky(*c).and_then(|s| u16::try_from(s).ok()))
        .filter(|s| usize::from(*s) < count)
        .or_else(|| {
            // No cluster names one (riverworld's spawn): the sky object lives
            // in the clusters attached to it (Ares `scenario_sky.cpp:144`),
            // and the walk finds it there like any object of a visible
            // cluster; the first visible cluster holding one gives skies[0].
            clusters.iter().find_map(|c| {
                (0..count).find(|&k| i16::try_from(k).is_ok_and(|k| level.portals.clusters_attached_to_sky(k).contains(c))).and_then(|k| u16::try_from(k).ok())
            })
        })
}

/// What a scenario sky lights the level with.
#[derive(Debug, Clone, Default)]
pub struct SkyLight {
    /// The render model's default lightprobe.
    pub probe: Option<Sh9Rgb>,
    /// `(intensity, direction toward the sun)` from the last `sky lights`
    /// element.
    pub sun: Option<([f32; 3], [f32; 3])>,
}

impl SkyLight {
    /// The parts' default lighting under this sky
    /// (`setup_default_lighting`).
    pub fn default_lighting(&self) -> ProbeLighting {
        match self.probe {
            Some(probe) => ProbeLighting::from_light(&Sh9Light::from_sh(probe)),
            None => ProbeLighting::engine_default(),
        }
    }
}

/// Every scenario sky's light, read through `provider` (the sky scenery,
/// its model, its render model); a sky that will not read lights nothing
/// and leaves a warning.
pub fn sky_lights(level: &Level, provider: &mut dyn TagProvider, warnings: &mut Vec<String>) -> Vec<SkyLight> {
    level
        .scenario
        .skies
        .iter()
        .map(|sky| {
            let Some(render_model) = sky.sky.as_ref().and_then(|s| render_model_of(provider, s, warnings)) else {
                return SkyLight::default();
            };
            let root = render_model.root();
            let sun = root.field("sky lights").and_then(|f| f.as_block()).and_then(|b| b.element(b.len().checked_sub(1)?)).map(|l| {
                let d = l.read_vec3("direction");
                let i = l.read_vec3("intensity");
                let k = l.read_real("solid angle").unwrap_or(0.0) * 0.2;
                ([i.i * k, i.j * k, i.k * k], [d.i, d.j, d.k])
            });
            SkyLight { probe: render_model_default_lightprobe(&root), sun }
        })
        .collect()
}

/// The sun the atmosphere uses with the camera in `camera_bsp`: the BSP's
/// `default sky`'s (D.3.2), `None` where it has none (the caller's white
/// straight down).
pub fn camera_bsp_sun(level: &Level, skies: &[SkyLight], camera_bsp: Option<u8>) -> Option<([f32; 3], [f32; 3])> {
    let bsp = level.scenario.bsps.get(usize::from(camera_bsp?))?;
    skies.get(usize::from(bsp.default_sky?))?.sun
}

/// The sort offset a sky object's transparent parts add
/// (`add_transparent_mesh_part`: `offset += 100000` when the part is the
/// sky's).
pub const SKY_SORT_OFFSET: f32 = 100_000.0;

/// What a sky object's instances are tagged: `SKY`, which the frame's
/// albedo, static lighting and sorted transparent stages select and the
/// object partition and the shadow casters skip; `OBJECT` so its rigid
/// vertices draw as an object's (`vertex_kind`).
pub const SKY_TAGS: DrawableTags = DrawableTags::SKY.union(DrawableTags::OBJECT);

/// A scenario sky made an object.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SkyObject {
    /// Its `ScenarioModel::skies` index (the object's sky identifier).
    pub sky: u16,
    /// Its index in [`Halo3LevelObjects::objects`].
    pub object: u32,
}

/// Make each scenario sky an object in `objects` (module doc, "Made"),
/// lit by its sky's probe (`skies`, [`sky_lights`]'s, by sky index). A sky
/// that is no scenery, or will not read, is left out with a warning, as
/// `create_sky_object` leaves it out with an error.
pub fn append_sky_objects(
    objects: &mut Halo3LevelObjects,
    level: &Level,
    skies: &[SkyLight],
    p: &mut dyn TagProvider,
    warnings: &mut Vec<String>,
) -> Vec<SkyObject> {
    let mut out = Vec::new();
    for (k, sky) in level.scenario.skies.iter().enumerate() {
        let Ok(sky_index) = u16::try_from(k) else { break };
        let Some(reference) = sky.sky.as_ref() else {
            warnings.push(format!("sky {k}: sky objects need to be scenery objects (no reference)"));
            continue;
        };
        if reference.group != "scenery" {
            warnings.push(format!("sky {k}: sky objects need to be scenery objects ({}.{})", reference.path, reference.group));
            continue;
        }
        let Some((mut definition, model)) = halo3_object_definition(p, reference, warnings) else {
            warnings.push(format!("sky {k}: {} did not read", reference.path));
            continue;
        };
        let model = model.map(|m| {
            objects.models.push(m);
            (objects.models.len() - 1) as u32
        });
        definition.model = model;
        let variant_name = definition.default_variant.clone();
        let variant = definition.variants.iter().find(|v| v.name == variant_name);
        let regions = model.and_then(|m| objects.models.get(m as usize)).map(|m| m.region_mask(variant)).unwrap_or_default();
        // No placement: each change colour's first initial permutation that
        // fits the default variant, its lower bound (`object_change_colors`).
        let mut change_colors = [[1.0; 3]; 4];
        for (slot, permutations) in change_colors.iter_mut().zip(&definition.change_colors) {
            if let Some(fit) = permutations.iter().find(|e| e.variant.is_empty() || e.variant == variant_name) {
                *slot = fit.lower;
            }
        }
        let transform = IDENTITY_TRANSFORM;
        let sphere = BoundingSphere { center: transform_point(&transform, definition.bounding_offset), radius: definition.bounding_radius };
        objects.definitions.push(definition);
        let definition = (objects.definitions.len() - 1) as u32;
        let sample = skies.get(k).and_then(|s| s.probe).map_or_else(Sh9Light::default_sample, Sh9Light::from_sh);
        let light = objects.lights.len() as u32;
        objects.lights.push(Halo3ObjectLight::new(sample));
        let index = objects.objects.len() as u32;
        let name = sky.name.and_then(|n| level.scenario.object_names.get(usize::from(n))).map(|n| n.name.clone());
        let instance = model.map(|m| {
            objects.instances.push(ObjectInstance {
                model: ModelId(m),
                transform,
                pose: None,
                regions: regions.clone(),
                change_colors,
                functions: FunctionSlot::default(),
                lighting: ObjectLighting::Probe(light),
                attachments: Vec::new(),
                pick: PickId::object(index),
                sphere,
                fade: FadeRange::default(),
            });
            (objects.instances.len() - 1) as u32
        });
        objects.objects.push(Halo3LevelObject {
            created: u32::MAX,
            placement: u32::MAX,
            kind: ObjectType::Scenery,
            definition: Some(definition),
            model,
            name,
            variant: variant_name,
            regions,
            change_colors,
            transform,
            sphere,
            parent: None,
            root: index,
            bsps: level.active,
            cluster: None,
            device: None,
            light,
            casts_shadow: false,
            cubemap: None,
            fade: FadeRange::default(),
            instance,
        });
        out.push(SkyObject { sky: sky_index, object: index });
    }
    out
}

/// Each sky object's scene instances: its sky index and the range of
/// `Scene::instances` its meshes went to.
pub type SkyInstances = Vec<(u16, std::ops::Range<u32>)>;

/// Put the sky objects into `scene` (module doc, "When it draws"): per
/// mesh `meshes` builds, an instance tagged [`SKY_TAGS`] at `object ∘
/// node`, lit by the object's light, never faded, in no cluster, picked as
/// its object; and its [`ObjectInstance`] after the scene's objects (as
/// [`super::objects::halo3_place_object_meshes`] lists them).
pub fn place_sky_objects(scene: &mut Scene, objects: &Halo3LevelObjects, skies: &[SkyObject], meshes: &mut ObjectMeshes<'_>) -> SkyInstances {
    let mut out = Vec::new();
    for sky in skies {
        let Some(object) = objects.objects.get(sky.object as usize) else { continue };
        let (Some(instance), Some(model)) = (object.instance, object.model) else { continue };
        let Some(model_data) = objects.models.get(model as usize) else { continue };
        let first = scene.instances.len() as u32;
        for (mesh, node) in meshes(scene, model_data, &object.regions) {
            scene.instances.push(Instance {
                mesh,
                transform: compose(&object.transform, &node),
                lighting: InstanceLighting::Probe(object.light),
                cubemap: None,
                fade: FadeRange::default(),
                cluster: None,
                tags: SKY_TAGS,
                pick: PickId::object(sky.object),
            });
        }
        if let Some(listed) = objects.instances.get(instance as usize) {
            scene.objects.push(listed.clone());
        }
        out.push((sky.sky, first..scene.instances.len() as u32));
    }
    out
}

/// Drop from `visible` every sky object instance but those of `sky`, the
/// frame's `skies[0]` (`expand_sky_object` draws only it; none when no
/// visible cluster has a sky). Other `SKY`-tagged drawables (patchy fog,
/// water fog) are not sky objects and stay.
pub fn keep_visible_sky(visible: &mut crate::app::model_preview::next::scene::VisibleSet, skies: &[(u16, std::ops::Range<u32>)], sky: Option<u16>) {
    if skies.is_empty() {
        return;
    }
    visible.instances.retain(|(i, _)| skies.iter().all(|(s, range)| Some(*s) == sky || !range.contains(i)));
    // The sky has no cluster, so the visibility walk never finds it; the
    // game draws `skies[0]` whole, never culled or faded
    // (`expand_sky_object`): add what the walk left out.
    if let Some((_, range)) = skies.iter().find(|(s, _)| Some(*s) == sky) {
        for index in range.clone() {
            if !visible.instances.iter().any(|(i, _)| *i == index) {
                visible.instances.push((index, 1.0));
            }
        }
    }
}

/// The engine's default probe (`m_default_lightprobe_sample`), for tests
/// and for a level with no sky.
pub fn engine_default_probe() -> Sh9Rgb {
    Sh9Rgb(DEFAULT_LIGHTPROBE)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sky's probe gives the default lighting its own light; with none,
    /// the engine default lights from straight down, white.
    #[test]
    fn default_lighting_takes_the_sky_probe_or_the_engine_default() {
        let none = SkyLight::default().default_lighting();
        assert_eq!(none.dominant_direction, [0.0, 0.0, -1.0, 1.0]);
        assert_eq!(none.dominant_intensity, [1.0, 1.0, 1.0, 1.0]);
        // A probe lit from +x only: the derived light points along +x.
        let mut sh = [[0.0f32; 9]; 3];
        for channel in &mut sh {
            channel[0] = 1.0;
            // Term 3 is −0.4886·x: a negative value lights from +x.
            channel[3] = -0.5;
        }
        let lit = SkyLight { probe: Some(Sh9Rgb(sh)), sun: None }.default_lighting();
        assert!(lit.dominant_direction[0] > 0.9, "{:?}", lit.dominant_direction);
        assert_ne!(lit.constants, none.constants, "the sky's probe must change the constants");
    }

    /// The view keeps only its `skies[0]`'s sky object instances; other
    /// instances (structure, patchy fog tagged `SKY`) stay; with no visible
    /// sky, no sky object draws; a level without sky objects is untouched.
    #[test]
    fn the_view_keeps_only_its_visible_sky() {
        use crate::app::model_preview::next::scene::VisibleSet;
        let all = VisibleSet { instances: (0..8).map(|i| (i, 1.0)).collect(), objects: Vec::new() };
        let skies = vec![(0u16, 2..4), (1u16, 5..7)];
        let kept = |sky: Option<u16>| {
            let mut v = all.clone();
            keep_visible_sky(&mut v, &skies, sky);
            v.instances.iter().map(|(i, _)| *i).collect::<Vec<_>>()
        };
        assert_eq!(kept(Some(0)), vec![0, 1, 2, 3, 4, 7]);
        assert_eq!(kept(Some(1)), vec![0, 1, 4, 5, 6, 7]);
        assert_eq!(kept(None), vec![0, 1, 4, 7], "no visible sky: no sky object");
        let mut untouched = all.clone();
        keep_visible_sky(&mut untouched, &[], None);
        assert_eq!(untouched.instances.len(), 8);
        // A walk that found no sky (it has no cluster): the visible one is
        // added whole, unfaded; the control, no visible sky, adds none.
        let walked = VisibleSet { instances: vec![(0, 0.5), (1, 1.0)], objects: Vec::new() };
        let mut v = walked.clone();
        keep_visible_sky(&mut v, &skies, Some(1));
        assert_eq!(v.instances, vec![(0, 0.5), (1, 1.0), (5, 1.0), (6, 1.0)]);
        let mut none = walked.clone();
        keep_visible_sky(&mut none, &skies, None);
        assert_eq!(none.instances, walked.instances);
    }

    /// Riverworld's sky becomes an object at the origin with a model, lit
    /// by its render model's probe (not the default sample), never faded;
    /// placed, its instances are tagged `SKY` with no cluster and picked as
    /// the sky object. The control: the placed objects alone (the scene
    /// before the sky step) hold no `SKY` instance.
    #[test]
    fn riverworld_sky_is_an_object_drawn_as_the_sky() {
        use super::super::objects::{Halo3ObjectInputs, halo3_level_objects, halo3_place_object_meshes};
        use crate::app::model_preview::next::scene::mesh::MeshId;
        use crate::app::model_preview::next::scene::instance::Picked;
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_tags::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join("levels/multi/riverworld/riverworld.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut provider = crate::app::model_preview::next::level::provider::SourceProvider::loose(&tags, GameId::Halo3, &definitions);
        let level = level_load(&mut provider, "levels\\multi\\riverworld\\riverworld", None, &CreationOptions::default()).expect("riverworld loads");
        let mut warnings = Vec::new();
        let lights = sky_lights(&level, &mut provider, &mut warnings);
        let mut objects = halo3_level_objects(&level, &Halo3ObjectInputs::default(), &mut provider);
        let mut scene = Scene::default();
        let mut fake = |_: &mut Scene, _: &super::super::objects::Halo3ObjectModel, _: &crate::app::model_preview::next::scene::RegionMask| vec![(MeshId(0), IDENTITY_TRANSFORM)];
        let placed = halo3_place_object_meshes(&mut scene, &objects, &mut fake);
        let sky_before = scene.instances.iter().filter(|i| i.tags.intersects(DrawableTags::SKY)).count();
        let made = append_sky_objects(&mut objects, &level, &lights, &mut provider, &mut warnings);
        let skies = place_sky_objects(&mut scene, &objects, &made, &mut fake);
        let sky_instances: Vec<&Instance> = scene.instances.iter().filter(|i| i.tags.intersects(DrawableTags::SKY)).collect();
        println!(
            "riverworld: {} scenario skies, {} sky objects, {} placed object instances, {sky_before} SKY before, {} SKY after, warnings {warnings:?}",
            level.scenario.skies.len(),
            made.len(),
            placed.instances.len(),
            sky_instances.len()
        );
        assert_eq!(sky_before, 0, "the control: the placed objects draw no sky");
        assert!(!made.is_empty(), "riverworld has a sky object");
        assert!(!sky_instances.is_empty(), "the sky object is drawn");
        for sky in &made {
            let object = &objects.objects[sky.object as usize];
            assert_eq!(object.transform, IDENTITY_TRANSFORM, "a sky object sits at the origin");
            assert!(object.model.is_some(), "the sky has a model");
            assert_eq!(object.fade, FadeRange::default(), "a sky never fades");
            let probe = lights[usize::from(sky.sky)].probe.expect("the sky's render model has a probe");
            let light = &objects.lights[object.light as usize];
            assert_eq!(light.sample, Sh9Light::from_sh(probe), "lit by its render model's probe");
            assert_ne!(light.sample, Sh9Light::default_sample(), "the control: not the default sample");
        }
        for instance in &sky_instances {
            assert_eq!(instance.tags, SKY_TAGS);
            assert!(instance.cluster.is_none(), "a sky instance is in no cluster");
            assert_eq!(instance.fade, FadeRange::default());
            let Picked::Object(index) = instance.pick.decode() else { panic!("a sky instance is picked as its object") };
            assert!(made.iter().any(|m| m.object == index));
        }
        assert_eq!(skies.iter().map(|(_, r)| r.len()).sum::<usize>(), sky_instances.len());
    }
}
