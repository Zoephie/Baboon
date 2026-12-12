//! Halo 3's sky for a view: which sky the frame draws, and the two things
//! the rest of the frame takes from it: the default lighting of parts
//! without a lightmap, and the sun. Owned by B-6.
//!
//! Sources (1-h3-level.md §3.6, §3.7, §4):
//! - A sky is a scenery object; during the visibility pass sky objects found
//!   in visible clusters go to the frame's sky list, and only `skies[0]` is
//!   drawn (`c_visibility_collection::expand_sky_object`, Ares
//!   `visibility_collection_objects.cpp:156-169, 240`; MCC the same:
//!   `collect_objects_and_lights_from_regions` `0x180252100` lists source-4
//!   (sky) noncollideable objects in a camera collection, and
//!   `submit_and_render_sky` `0x1802B193C` adds `skies[0]` with radius
//!   999999). A sky object sits only in the clusters whose **attached** sky
//!   index is its own (`calculate_sky_object_cluster_visibility`, Ares
//!   `scenario_sky.cpp:144`, replacing its cluster set in
//!   `objects.cpp:8454`), so `skies[0]` is the attached sky of the first
//!   walked cluster that has one; the visible sky index plays no part
//!   ([`visible_sky`], F9-SKYVIS).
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

use std::collections::HashMap;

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
use crate::app::model_preview::next::scene::mesh::MeshId;
use crate::app::model_preview::next::scene::object::{FunctionSlot, ModelId, ObjectInstance, ObjectLighting};

/// The frame's `skies[0]`, as a `ScenarioModel::skies` index: the attached
/// sky of the first cluster, in the walk's order, that has one. The sky
/// object lives only in its attached clusters, and the camera collection
/// keeps the first sky object it meets walking the region's clusters
/// (`collect_objects_and_lights_from_regions`, MCC `0x180252100`). A
/// cluster's visible sky index (which tool widens over every cluster that
/// can see a sky cluster) does not make the sky draw.
pub fn visible_sky(level: &Level, clusters: &[ClusterReference]) -> Option<u16> {
    let count = level.scenario.skies.len();
    clusters.iter().find_map(|c| {
        let cluster = level.portals.bsp(c.bsp)?.clusters.get(usize::from(c.cluster))?;
        cluster.attached_sky.and_then(|s| u16::try_from(s).ok()).filter(|s| usize::from(*s) < count)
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
        let variant = definition.variant(&variant_name);
        let regions = model.and_then(|m| objects.models.get(m as usize)).map(|m| m.region_mask(variant)).unwrap_or_default();
        // No placement: each change colour's first initial permutation that
        // fits the default variant, its lower bound (`object_change_colors`).
        let chosen = definition.variant_name(&variant_name);
        let mut change_colors = [[1.0; 3]; 4];
        for (slot, permutations) in change_colors.iter_mut().zip(&definition.change_colors) {
            if let Some(fit) = permutations.iter().find(|e| e.variant.is_empty() || e.variant == chosen) {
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
            pose: None,
        });
        out.push(SkyObject { sky: sky_index, object: index });
    }
    out
}

/// The placed objects that hang from a sky object, each with that sky's
/// index: every object whose ultimate parent's placement names a scenario
/// sky as its `parent object` (`build_objects` attached it at the sky's
/// marker; no created object holds the name). Construct's waterfalls
/// (`070_waste\sky\waterfall`) hang from its sky's `waterfall` marker.
///
/// The game draws them with the sky, not as objects of the level's
/// clusters: `scenario_objects_synchronize_parent_placement` attaches them
/// to the sky object; the cluster walk never lists them (a child is no
/// root of the cluster partition); `expand_sky_object` adds the sky as a
/// root, never faded (`lod_transparency` 255, radius 999999), and
/// `object_add_to_items` walks its `first_child_object_index` chain with
/// the sky's per-child frustum test (Ares
/// `visibility_collection_objects.cpp:240-560`); `submit_object_hierarchy`
/// takes `is_sky` from the root, so every part of the hierarchy draws in
/// the sky's passes with the `+100000` transparent offset, under the
/// root's lighting (`render_context->lighting = root_object_lighting`,
/// `render_objects.cpp:719-750`).
pub fn sky_children(level: &Level, objects: &Halo3LevelObjects) -> Vec<(u32, u16)> {
    let skies = &level.scenario.skies;
    let mut out = Vec::new();
    for (index, object) in objects.objects.iter().enumerate() {
        let Some(root) = objects.objects.get(object.root as usize) else { continue };
        // A sky parent resolves to no object: the root keeps `parent` None.
        if root.parent.is_some() {
            continue;
        }
        let Some(parent) = level.scenario.placements.get(root.placement as usize).and_then(|p| p.parent.as_ref()) else { continue };
        let Some(sky) = skies.iter().position(|s| s.name == Some(parent.name)).and_then(|k| u16::try_from(k).ok()) else { continue };
        out.push((index as u32, sky));
    }
    out
}

/// Each sky object's scene instances: its sky index and the range of
/// `Scene::instances` its meshes went to (its hierarchy's: the sky's own
/// meshes, then its [`sky_children`]'s).
pub type SkyInstances = Vec<(u16, std::ops::Range<u32>)>;

/// Put the sky objects into `scene` (module doc, "When it draws"): per
/// mesh `meshes` builds, an instance tagged [`SKY_TAGS`] at `object ∘
/// node`, lit by the object's light, never faded, in no cluster, picked as
/// its object; and its [`ObjectInstance`] after the scene's objects (as
/// [`super::objects::halo3_place_object_meshes`] lists them). Then the
/// sky's [`sky_children`] (`children`, which the placed objects' meshes
/// left out; their [`ObjectInstance`]s are already listed), the same way:
/// tagged [`SKY_TAGS`], never faded, in no cluster, lit by the sky's light,
/// each picked as its own object, in the sky's range.
pub fn place_sky_objects(scene: &mut Scene, objects: &Halo3LevelObjects, skies: &[SkyObject], children: &[(u32, u16)], meshes: &mut ObjectMeshes<'_>) -> SkyInstances {
    let mut out = Vec::new();
    let mut built: HashMap<(u32, Vec<Option<u16>>), Vec<(MeshId, [f32; 12])>> = HashMap::new();
    for sky in skies {
        let Some(object) = objects.objects.get(sky.object as usize) else { continue };
        let (Some(instance), Some(model)) = (object.instance, object.model) else { continue };
        let Some(model_data) = objects.models.get(model as usize) else { continue };
        let first = scene.instances.len() as u32;
        let sky_light = object.light;
        let push = |scene: &mut Scene, mesh: MeshId, transform: [f32; 12], cubemap: Option<u16>, pick: PickId| {
            scene.instances.push(Instance {
                mesh,
                transform,
                lighting: InstanceLighting::Probe(sky_light),
                cubemap,
                fade: FadeRange::default(),
                cluster: None,
                tags: SKY_TAGS,
                pick,
            });
        };
        for (mesh, node) in meshes(scene, model_data, &object.regions, None) {
            push(scene, mesh, compose(&object.transform, &node), None, PickId::object(sky.object));
        }
        if let Some(listed) = objects.instances.get(instance as usize) {
            scene.objects.push(listed.clone());
        }
        for &(child, _) in children.iter().filter(|(_, s)| *s == sky.sky) {
            let Some(object) = objects.objects.get(child as usize) else { continue };
            let (Some(instance), Some(model)) = (object.instance, object.model) else { continue };
            let Some(model_data) = objects.models.get(model as usize) else { continue };
            let pick = objects.instances.get(instance as usize).map_or(PickId::object(child), |i| i.pick);
            let key = (model, object.regions.permutations.clone());
            let pieces = built.entry(key).or_insert_with(|| meshes(scene, model_data, &object.regions, None)).clone();
            for (mesh, node) in pieces {
                push(scene, mesh, compose(&object.transform, &node), object.cubemap.map(|c| c.bitmap_index), pick);
            }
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
        let mut fake = |_: &mut Scene, _: &super::super::objects::Halo3ObjectModel, _: &crate::app::model_preview::next::scene::RegionMask, _: Option<&[[f32; 4]]>| vec![(MeshId(0), IDENTITY_TRANSFORM)];
        let placed = halo3_place_object_meshes(&mut scene, &objects, &mut fake);
        let sky_before = scene.instances.iter().filter(|i| i.tags.intersects(DrawableTags::SKY)).count();
        let made = append_sky_objects(&mut objects, &level, &lights, &mut provider, &mut warnings);
        let skies = place_sky_objects(&mut scene, &objects, &made, &[], &mut fake);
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

    /// Construct's waterfalls (`070_waste\sky\waterfall`, the scenery
    /// resource's `scenerys[94]`) hang from its sky's `waterfall` marker
    /// (`parent object` names `skyzor`, the sky's object name). They draw
    /// with the sky (`expand_sky_object`'s hierarchy): placed with the sky,
    /// they are in its instance range, tagged `SKY` with no cluster, never
    /// faded, lit by the sky's light, picked as the waterfall object, and the
    /// placed objects' meshes leave them out. The control: every other
    /// created object is no sky child, and placed with no children named
    /// the sky's range holds only the sky's own instances.
    #[test]
    fn construct_waterfalls_draw_with_their_sky() {
        use super::super::objects::{Halo3ObjectInputs, halo3_level_objects, halo3_place_object_meshes_except};
        use crate::app::model_preview::next::scene::instance::Picked;
        use crate::app::model_preview::next::scene::mesh::MeshId;
        let Some(level) = kit_level("levels\\multi\\construct\\construct") else { return };
        let tags = crate::core::test_kits::kit_tags(blam_tags::game::GameId::Halo3);
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut provider = crate::app::model_preview::next::level::provider::SourceProvider::loose(&tags, blam_tags::game::GameId::Halo3, &definitions);
        let mut warnings = Vec::new();
        let lights = sky_lights(&level, &mut provider, &mut warnings);
        let mut objects = halo3_level_objects(&level, &Halo3ObjectInputs::default(), &mut provider);
        let children = sky_children(&level, &objects);
        let path = |o: u32| {
            let object = &objects.objects[o as usize];
            level.scenario.placements.get(object.placement as usize).and_then(|p| p.definition.as_ref()).map(|d| d.path.clone()).unwrap_or_default()
        };
        println!("construct: sky children {:?}", children.iter().map(|&(o, s)| (o, s, path(o))).collect::<Vec<_>>());
        assert!(!children.is_empty(), "construct's waterfall hangs from its sky");
        assert!(children.iter().all(|&(o, s)| s == 0 && path(o).ends_with("sky\\waterfall\\waterfall")), "only the waterfall, from sky 0");
        let waterfall = children[0].0;
        assert!(objects.objects[waterfall as usize].transform[9..12] != [0.0; 3], "placed at the sky's marker, not the origin");
        let others = objects.objects.iter().enumerate().filter(|(i, o)| o.created != u32::MAX && !children.iter().any(|&(c, _)| c as usize == *i)).count();
        assert!(others > 100, "the control: construct's other objects ({others}) are no sky children");

        let mut scene = Scene::default();
        let mut fake = |_: &mut Scene, _: &super::super::objects::Halo3ObjectModel, _: &crate::app::model_preview::next::scene::RegionMask, _: Option<&[[f32; 4]]>| vec![(MeshId(0), IDENTITY_TRANSFORM)];
        let left_out: Vec<u32> = children.iter().map(|&(o, _)| o).collect();
        let placed = halo3_place_object_meshes_except(&mut scene, &objects, &left_out, &mut fake);
        let picked = |i: &Instance| matches!(i.pick.decode(), Picked::Object(o) if o == waterfall);
        assert!(!scene.instances.iter().any(picked), "the placed objects leave the waterfall to the sky");
        let made = append_sky_objects(&mut objects, &level, &lights, &mut provider, &mut warnings);
        let mut control = Scene::default();
        let alone = place_sky_objects(&mut control, &objects, &made, &[], &mut fake);
        let skies = place_sky_objects(&mut scene, &objects, &made, &children, &mut fake);
        let range = skies[0].1.clone();
        let sky_light = objects.objects[made[0].object as usize].light;
        let ours: Vec<&Instance> = scene.instances[range.start as usize..range.end as usize].iter().filter(|i| picked(i)).collect();
        println!("construct: {} placed object instances, sky range {range:?} ({} waterfall), alone {:?}", placed.instances.len(), ours.len(), alone[0].1);
        assert!(!ours.is_empty(), "the waterfall draws in its sky's range");
        for instance in &ours {
            assert_eq!(instance.tags, SKY_TAGS);
            assert!(instance.cluster.is_none());
            assert_eq!(instance.fade, FadeRange::default(), "the sky hierarchy never fades");
            assert_eq!(instance.lighting, InstanceLighting::Probe(sky_light), "lit by the root, the sky");
        }
        assert_eq!(range.len(), alone[0].1.len() + ours.len(), "the control: without children the range is the sky's own");
        assert!(!control.instances.iter().any(picked), "the control draws no waterfall");
    }

    /// A kit level loaded as the app loads it, or `None` (skip printed).
    fn kit_level(path: &str) -> Option<Level> {
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_tags::game::GameId;
        let tags = crate::core::test_kits::kit_tags(GameId::Halo3);
        let file = tags.join(format!("{}.scenario", path.replace('\\', "/")));
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return None;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut provider = crate::app::model_preview::next::level::provider::SourceProvider::loose(&tags, GameId::Halo3, &definitions);
        Some(level_load(&mut provider, path, None, &CreationOptions::default()).expect("the level loads"))
    }

    /// F9-SKYVIS: riverworld's stored PVS is stale (23 clusters, checksum
    /// 503976223, against a 26-cluster BSP with import checksum 270403843),
    /// so the game rebuilds its sky arrays from the BSP: the sky object
    /// lives in cluster 2 (`scenario sky index` 0), which the walk from the
    /// first player spawn reaches, and the view's sky is 0. Before the
    /// engine fix the stale array put it in cluster 1, which no walk from
    /// the spawn reaches. The control: the same walk without the sky's
    /// clusters has no sky.
    #[test]
    fn riverworld_spawn_sees_its_sky_through_the_rebuilt_attached_cluster() {
        use crate::app::model_preview::next::camera::FreeCamera;
        use crate::app::model_preview::next::level::debug_frame::walk_projection;
        use crate::app::model_preview::next::level::scene_build::point3d;
        use blam_sim::visibility::visibility_collection::{CameraClusterState, VisibilityRules, starting_cluster};
        use blam_sim::visibility::visibility_portal_activation::PortalActivity;
        use blam_sim::visibility::visibility_portal_traversal::visibility_build_region;
        let Some(level) = kit_level("levels\\multi\\riverworld\\riverworld") else { return };
        let attached = level.portals.clusters_attached_to_sky(0);
        // The first `player starting locations` element, at eye height
        // (`LoadedLevel::start_camera`).
        let camera = FreeCamera { position: point3d([78.09, -56.76, 2.18 + 0.62]), yaw: -1.32, pitch: 0.0, ..FreeCamera::default() };
        let mut state = CameraClusterState::default();
        let start = starting_cluster(&level.collision, &level.portals, level.active, camera.position, &mut state).expect("the spawn is in a cluster");
        let rules = VisibilityRules::for_family(level.scenario.family);
        let region = visibility_build_region(&level.portals, &rules, &walk_projection(&camera, [1280, 720]), start, &PortalActivity::all_open(&level.portals));
        let walked: Vec<ClusterReference> = region.clusters.iter().map(|c| c.cluster).collect();
        let without: Vec<ClusterReference> = walked.iter().copied().filter(|c| !attached.contains(c)).collect();
        println!(
            "riverworld: attached to sky 0 {attached:?}, start {start:?}, walked {:?}, sky {:?}, without the attached clusters {:?}",
            walked.iter().map(|c| c.cluster).collect::<Vec<_>>(),
            visible_sky(&level, &walked),
            visible_sky(&level, &without)
        );
        assert_eq!(attached, vec![ClusterReference { bsp: 0, cluster: 2 }], "rebuilt from the BSP's own cluster skies");
        assert!(walked.iter().any(|c| attached.contains(c)), "the spawn's walk reaches the sky's cluster");
        assert_eq!(visible_sky(&level, &walked), Some(0));
        assert_eq!(visible_sky(&level, &without), None, "the control: no attached cluster walked, no sky");
    }

    /// The view's sky follows the attached sky, not the visible one:
    /// `040_voi`'s valid stored PVS sees sky 0 from clusters the sky object
    /// does not live in; a walk of only those has no `skies[0]`, and one
    /// that adds an attached cluster has it.
    #[test]
    fn a_visible_sky_alone_does_not_make_the_sky_draw() {
        let Some(level) = kit_level("levels\\solo\\040_voi\\040_voi") else { return };
        let mut seen_only = Vec::new();
        let mut attached = Vec::new();
        for b in &level.portals.bsps {
            for (c, cluster) in b.clusters.iter().enumerate() {
                let r = ClusterReference { bsp: b.index, cluster: c as u16 };
                if cluster.attached_sky.is_some() {
                    attached.push(r);
                } else if cluster.visible_sky.is_some() {
                    seen_only.push(r);
                }
            }
        }
        println!("040_voi: {} clusters see a sky without holding one, {} hold one", seen_only.len(), attached.len());
        assert!(!seen_only.is_empty(), "040_voi has clusters that see a sky they do not hold");
        assert!(!attached.is_empty());
        assert_eq!(visible_sky(&level, &seen_only), None);
        let mut with = seen_only.clone();
        with.push(attached[0]);
        let sky = level.portals.bsp(attached[0].bsp).and_then(|b| b.clusters[usize::from(attached[0].cluster)].attached_sky);
        assert_eq!(visible_sky(&level, &with).map(i16::try_from).and_then(Result::ok), sky);
    }

    /// F13-H3: what moves riverworld's clouds. The sky scenery has no
    /// functions, no attachments and its model no animation graph, so the
    /// only motion the game gives the clouds is their render methods'
    /// clocked `animated parameters` (`render_method_submit`'s
    /// `evaluate_function`: no input name, so `game_time / period`): the
    /// detail maps' translations, on 35-700 s periods. The level draws the
    /// sky object through `Halo3Material`, whose `value` applies its
    /// animations at the draw's `scene.constants.view.time` (the live
    /// view's clock), so the clouds scroll as the game scrolls them. Each
    /// map checked is one its shader's albedo option samples. The control:
    /// the cloud masks (`base_map`) have no animation that runs, so the
    /// clouds' outlines stay put while their detail drifts through them.
    #[test]
    fn riverworld_clouds_scroll_on_the_clock() {
        use crate::app::model_preview::gen3::materials::parameter_animations;
        use crate::app::model_preview::gen3::shaders::Gen3Clock;
        use blam_tags::render_method::RenderMethod;
        let tags = crate::core::test_kits::kit_tags(blam_tags::game::GameId::Halo3);
        let file = tags.join("levels/multi/riverworld/sky/sky.render_model");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H3EK", &file);
            return;
        }
        let definitions = crate::core::bundled::locate_definitions_root();
        let mut provider = crate::app::model_preview::next::level::provider::SourceProvider::loose(&tags, blam_tags::game::GameId::Halo3, &definitions);
        let scenery = provider.read_tag("scenery", "levels\\multi\\riverworld\\sky\\riverworld").expect("riverworld's sky scenery");
        // Both blocks are the object struct's (`scenery → object`): the root has neither.
        let object = blam_sim::geometry::geometry_sampling::object_struct(scenery.root(), 0).expect("the sky scenery's object struct");
        let functions = super::super::objects::elements(&object, "functions").len();
        let attachments = super::super::objects::elements(&object, "attachments").len();
        println!("riverworld sky scenery: {functions} functions, {attachments} attachments");
        assert_eq!((functions, attachments), (0, 0), "nothing on the sky object drives it");
        // (shader, albedo option's maps that scroll)
        let shaders = [
            ("clouds_patchy", &["detail_map", "detail_map2"][..]),
            ("clouds_horizon", &["detail_map"][..]),
            ("clouds_cumulus", &["detail_map2"][..]),
            ("clouds_fore_frontlit", &["detail_map", "detail_map2"][..]),
            ("clouds_hazy_wisps", &["detail_map", "detail_map2"][..]),
        ];
        for (shader, maps) in shaders {
            let path = format!("levels\\multi\\riverworld\\sky\\shaders\\{shader}");
            let tag = provider.read_tag("shader", &path).expect("a cloud shader");
            let method = RenderMethod::from_tag(&tag).expect("a render method");
            let animations: Vec<_> = parameter_animations(&method, Gen3Clock::IndexShift).into_iter().filter(|a| a.moves()).collect();
            let xform_at = |uniform: &str, t: f32| {
                let mut slot = [1.0, 1.0, 0.0, 0.0];
                for animation in animations.iter().filter(|a| a.uniform == uniform) {
                    animation.apply(&mut slot, t, 0, None);
                }
                slot
            };
            for map in maps {
                let uniform = format!("UserParameter_{map}_xform");
                let (start, later) = (xform_at(&uniform, 0.0), xform_at(&uniform, 10.0));
                let periods: Vec<f32> = animations.iter().filter(|a| a.uniform == uniform).map(|a| a.period).collect();
                println!("{shader} {map}: periods {periods:?}, xform at 0 s {start:?}, at 10 s {later:?}");
                let moved = (later[2] - start[2]).abs().max((later[3] - start[3]).abs());
                assert!(moved > 1e-3, "{shader}'s {map} scrolls in 10 s");
            }
            let mask = "UserParameter_base_map_xform";
            assert!(!animations.iter().any(|a| a.uniform == mask), "{shader}'s mask does not run on the clock");
            assert_eq!(xform_at(mask, 0.0), xform_at(mask, 10.0));
        }
    }
}
