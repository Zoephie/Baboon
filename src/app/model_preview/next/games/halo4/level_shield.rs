//! Halo 4 level objects' shields at rest (SHIELD-CAMO): what MCC's
//! `halo4_tag_test.exe` submits, read through the bridge (nothing renamed;
//! the X360 build for names only).
//!
//! - **Effect shields** (`shit` parts): `EffectsSubmitCheapParts` (M
//!   0x14036BFF0) walks each live effect's running events (event flags bit 0
//!   set, bit 1 clear, unless the effect's flag 0x2000) and their parts; a
//!   `shit` part, on the model pass, on an effect with an object (`effect +
//!   0x2C`), at its location's first instance (M 0x140371560) placed by
//!   `effect_get_part_to_world` (M 0x140370A30), goes third person (camera
//!   mode 2) to M 0x1408EDD00 with the event's age over its duration
//!   (`event + 0x14 / event + 0x18`) and the effect's scale A (`effect +
//!   0x54`). That refuses a shield flagged `dont render third person` (bit
//!   2 in Halo 4) and keeps the effect object (M 0x14088F1F0: object, tag,
//!   age at +16, point, scale A at +32); its callback (M 0x1408EE610) draws
//!   `render_object_internal` (M 0x1408EE840) with recent and current damage
//!   1, **the scale A where Reach passes vitality 1**, and the age as
//!   `event_time` ([`H4EffectShieldPart`]). The walk is Reach's
//!   (`cheap_attachments_reach::effect_shield_parts`), which this reuses.
//! - **An object's own shield** (`render always`): `get_object_values` (M
//!   0x140657470) asks M 0x140F28760 only when the model's runtime flag 0x200
//!   (`model can have shield impact effect`, set by the tool) is set: from
//!   the last damage section back, the first live one (vitality, a
//!   `rendering` element, a shield material, not disabled, health above 0;
//!   `starts inactive` disables) gives its first rendering's third-person
//!   parameters, shown with no damage only under `render always` (bit 0):
//!   Reach's rule (MCC `haloreach.dll` 0x18049DFE4), as
//!   `gen3::shield::shield_impact_path` reads it ([`h4_always_shield`]).
//!
//! In the kit's 21 Halo 4 levels no attachment starts a `shit` or `cmoe`
//! part at rest (H4-FX-AUDIT's census), and the only models whose live
//! shield renders always are the drop shield's bubble and the Storm
//! hologram, which equipment spawns at run time (no scenario places them);
//! a user may place them in the scenario view, so the level draws them
//! ([`place_h4_level_shields`]): a mesh of the object's parts that take a
//! shield, drawn by `object_shield::H4ShieldMaterial`'s level mode in the
//! transparents (the game adds the shield's object to the transparency
//! list), placed as the object is. `render_object_internal`'s draw gate on
//! the shield's colours is not traced for Halo 4: the draw adds what it
//! computes, as the object view does.

use std::sync::Arc;

use super::object_shield::{H4LevelShieldSource, H4ShieldMaterial, h4_shield_mesh};
use super::objects::H4ObjectMeshes;
use crate::app::model_preview::load::TagReader;
use blam_sim::render::render_view::DepthConvention;
use blam_sim::effects::effect_scenery::object_group_tag;
use blam_sim::objects::lights::OBJECT_FUNCTION_TIME;
use crate::app::model_preview::next::games::halo3::objects::{Halo3LevelObjects, region_mask};
use blam_render::render::render_instance::DrawableTags;
use blam_sim::visibility::visibility_collection::FadeRange;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_render::render::render_instance::Instance;
use blam_render::render::render_instance::InstanceLighting;
use blam_render::render_methods::render_method_submit::MaterialEntry;
use blam_render::render_methods::render_method_submit::MaterialId;
use blam_render::render::render_mesh::MeshDesc;
use blam_render::render::render_mesh::MeshEntry;
use blam_render::render::render_mesh::MeshId;
use blam_render::render::render_mesh::MeshPart;
use blam_render::render::render_mesh::PartKind;
use blam_render::render::render_instance::PickId;
use blam_render::render::render_scene::Scene;
use crate::core::source::TagSource;

/// The level shields' instances: [`DrawableTags::SHIELD`], which the level's
/// transparents select (`level_frame::TRANSPARENTS_SELECT`).
pub const LEVEL_SHIELD_TAGS: DrawableTags = DrawableTags::SHIELD;

/// One started effect's `shit` part on a Halo 4 level object, as M
/// 0x1408EDD00 keeps it.
#[derive(Debug, Clone, PartialEq)]
pub struct H4EffectShieldPart {
    /// Reach's walk's part: object, `shield_impact`, age over duration and
    /// the location's first instance.
    pub part: blam_sim::effects::cheap_attachments_reach::EffectShieldPart,
    /// The effect's scale A (its attachment's primary scale at rest, 1 when
    /// it names none), which `render_object_internal` reads where Reach
    /// reads vitality 1.
    pub scale: f32,
}

/// The `shit` parts object `index`'s started effects submit at rest (module
/// doc).
pub(in crate::app::model_preview) fn h4_effect_shield_parts(objects: &Halo3LevelObjects, index: usize, tag: &blam_tags::TagFile, reader: &TagReader) -> Vec<H4EffectShieldPart> {
    use blam_sim::objects::object_functions::object_value;
    let parts = blam_sim::effects::cheap_attachments_reach::effect_shield_parts(objects, index, tag, reader);
    if parts.is_empty() {
        return Vec::new();
    }
    // Each part's effect's primary scale, by the shield it names.
    let mut scales = Vec::new();
    blam_sim::effects::effects::for_each_attached_part(reader, tag, |part| {
        if part.group == u32::from_be_bytes(*b"shit") {
            scales.push((part.path.clone(), part.effect.scale_by.clone()));
        }
    });
    parts
        .into_iter()
        .map(|part| {
            let name = scales.iter().find(|(path, _)| *path == part.path).map(|(_, name)| name.clone()).unwrap_or_default();
            let scale = if name.is_empty() {
                1.0
            } else {
                let values = objects.function_values_at_rest(index, std::slice::from_ref(&name), OBJECT_FUNCTION_TIME);
                object_value(Some(&values), &name)
            };
            H4EffectShieldPart { part, scale }
        })
        .collect()
}

/// The object's own third-person shield where it renders always at rest
/// (module doc): its settings and path.
pub(in crate::app::model_preview) fn h4_always_shield(reader: &TagReader, tag: &blam_tags::TagFile) -> Option<(blam_sim::render::render_shield_reach::ShieldSettings, String)> {
    let model = blam_sim::tag_files::tag_fields::object_block(tag, "model")?.read_tag_ref_path("model").filter(|path| !path.is_empty())?;
    let model = reader.load(&model, "model", *b"hlmt").ok()?;
    let path = blam_sim::render::render_shield_reach::shield_impact_path(&model)?;
    let settings = blam_sim::render::render_shield_reach::ShieldSettings::read(reader, &path)?;
    settings.showing(0.0).then_some((settings, path))
}

/// The level's shields: their materials (which take the level's globals at
/// [`H4ShieldMaterial::set_level`]), their instances and what was left out.
pub struct H4LevelShields {
    pub materials: Vec<Arc<H4ShieldMaterial>>,
    pub instances: std::ops::Range<u32>,
    pub notes: Vec<String>,
}

impl H4LevelShields {
    /// Every shield reads `globals` (the level objects' lighting and
    /// exposure).
    pub fn set_level(&self, globals: &Arc<dyn super::materials::H4LevelGlobals>) {
        for material in &self.materials {
            material.set_level(Arc::clone(globals));
        }
    }
}

/// Every level object's shields into `scene` (module doc): its started
/// effects' `shit` parts first, then its own where it renders always; each a
/// mesh of the object's parts that take a shield, the shield's level
/// material answering `entry` (the transparents'), an instance at the
/// object's placement.
pub(in crate::app::model_preview) fn place_h4_level_shields(
    scene: &mut Scene,
    objects: &Halo3LevelObjects,
    builder: &mut H4ObjectMeshes<'_>,
    source: &TagSource,
    entry: EntryName,
) -> H4LevelShields {
    let reader = TagReader::new(source);
    let first = scene.instances.len() as u32;
    let mut out = H4LevelShields { materials: Vec::new(), instances: first..first, notes: Vec::new() };
    // (object, shield path, source): the effects' first, the objects' own after.
    let mut jobs: Vec<(usize, String, H4LevelShieldSource)> = Vec::new();
    let mut owns = Vec::new();
    for (index, object) in objects.objects.iter().enumerate() {
        let Some(definition) = objects.definition_of(index) else { continue };
        let Some(group) = object_group_tag(&definition.tag.group) else { continue };
        let Ok(tag) = reader.load(&definition.tag.path, &definition.tag.group, group) else { continue };
        let values = || objects.function_values_at_rest(index, &[], OBJECT_FUNCTION_TIME);
        for part in h4_effect_shield_parts(objects, index, &tag, &reader) {
            let source = H4LevelShieldSource { own: false, age: part.part.age, scale: part.scale, point: part.part.point, values: values() };
            jobs.push((index, part.part.path, source));
        }
        if let Some((_, path)) = h4_always_shield(&reader, &tag) {
            let source = H4LevelShieldSource { own: true, age: 0.0, scale: 1.0, point: object.sphere.center, values: values() };
            owns.push((index, path, source));
        }
    }
    jobs.extend(owns);
    let mut read: std::collections::HashMap<String, Option<Arc<blam_sim::render::render_shield_halo4::H4Shield>>> = std::collections::HashMap::new();
    for (index, path, shield_source) in jobs {
        let object = &objects.objects[index];
        let Some(model) = object.model.and_then(|model| objects.models.get(model as usize)) else {
            out.notes.push(format!("object {index}: a shield on an object with no model"));
            continue;
        };
        let Some(shield) = read.entry(path.clone()).or_insert_with(|| blam_sim::render::render_shield_halo4::read_h4_shield_at(&reader, &path)).clone() else {
            out.notes.push(format!("{path}: did not read"));
            continue;
        };
        // M 0x1408EDD00: bit 2 submits nothing for an effect; an object's
        // own reads its third-person shield, which the flag cannot refuse.
        if !shield_source.own && !shield.settings.shows_third_person() {
            out.notes.push(format!("{path}: dont render third person"));
            continue;
        }
        let shape = match builder.shield_source(scene, model, &region_mask(object), object.pose.as_deref()) {
            Ok(shape) if !shape.parts.is_empty() => shape,
            Ok(_) => {
                out.notes.push(format!("{path}: no part of {} takes a shield", model.render_model));
                continue;
            }
            Err(why) => {
                out.notes.push(format!("{path}: {}: {why}", model.render_model));
                continue;
            }
        };
        let (own, age, scale) = (shield_source.own, shield_source.age, shield_source.scale);
        let material = match H4ShieldMaterial::level_shield(shield, builder.shaders(), &reader, DepthConvention::Direct, entry, shield_source) {
            Ok(material) => material,
            Err(why) => {
                out.notes.push(format!("{path}: the shield pass does not translate: {why}"));
                continue;
            }
        };
        let id = MaterialId(scene.materials.len() as u32);
        let parts = shape.parts.iter().map(|&(index_start, index_count)| MeshPart { index_start, index_count, material: id, kind: PartKind::Transparent, sort: None }).collect();
        let (vertices, indices, parts, maps) = match h4_shield_mesh(&shape.vertices, &shape.indices, parts, material.node_slots()) {
            Ok(made) => made,
            Err(why) => {
                out.notes.push(format!("{path}: the shield's vertices: {why}"));
                continue;
            }
        };
        let material = Arc::new(material.with_maps(maps));
        scene.materials.push(MaterialEntry { passes: material.clone() });
        scene.meshes.push(MeshEntry {
            desc: MeshDesc { layout: super::materials::h4_skinned_layout(), vertices: Arc::from(vertices), indices: Arc::from(indices), parts, streams: Vec::new(), bounds: shape.bounds },
        });
        scene.instances.push(Instance {
            mesh: MeshId(scene.meshes.len() as u32 - 1),
            transform: object.transform,
            lighting: InstanceLighting::None,
            cubemap: None,
            fade: FadeRange::of_object(object.fade),
            cluster: object.cluster,
            tags: LEVEL_SHIELD_TAGS,
            pick: PickId::NONE,
        });
        let what = if own { "own, render always" } else { "effect" };
        out.notes.push(format!("{path} ({what}) on object {index} ({}): age {age:.3}, scale {scale:.3}", model.render_model));
        out.materials.push(material);
    }
    out.instances = first..scene.instances.len() as u32;
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::effects::effect_scenery::object_group_tag;

    /// With the Halo 4 kit: the drop shield's bubble shows its live
    /// `base_shield` section's `fx\reach\shield_impacts\drop_shield`
    /// (`render always`) with no damage taken. Control: the Chief's shield
    /// shows only from damage.
    #[test]
    fn a_halo4_render_always_shield_shows_at_rest() {
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(crate::core::game::GameId::Halo4) else {
            eprintln!("a_halo4_render_always_shield_shows_at_rest: kit skipped (no Halo 4 kit)");
            return;
        };
        let reader = TagReader::new(&source);
        let bubble = reader.load("objects\\equipment\\drop_shield\\drop_shield_shield\\drop_shield_shield", "equipment", *b"eqip").expect("the drop shield's bubble");
        let (settings, path) = h4_always_shield(&reader, &bubble).expect("the bubble's shield renders always");
        assert_eq!(path, "fx\\reach\\shield_impacts\\drop_shield");
        assert!(settings.showing(0.0));
        let chief = reader.load("objects\\characters\\storm_masterchief\\storm_masterchief", "biped", *b"bipd").expect("the Chief");
        assert!(h4_always_shield(&reader, &chief).is_none(), "control: the Chief's shield shows only from damage");
    }

    /// With the Halo 4 kit, through the scenario view's add path
    /// (`reach::level_shield::tests::kit_objects_placing`): a drop shield
    /// bubble placed on ca_warhouse draws its own shield (`render always`)
    /// in the transparents, at the object's placement, its pass translated.
    /// Controls: no other object of the level draws one, and the level as
    /// loaded (without the bubble) draws none.
    #[test]
    fn a_placed_halo4_drop_shield_draws_its_shield() {
        use crate::app::model_preview::next::games::reach::level_shield::tests::kit_objects_placing;
        use blam_sim::objects::object_placement::ObjectType;
        let scenario = "levels\\multi\\ca_warhouse\\ca_warhouse";
        let bubble = "objects\\equipment\\drop_shield\\drop_shield_shield\\drop_shield_shield";
        let Some((objects, source, added)) = kit_objects_placing(blam_tags::game::GameId::Halo4, scenario, &[(ObjectType::Equipment, "equipment", bubble)]) else { return };
        assert_eq!(added.len(), 1, "the placed bubble is created");
        let place = |objects: &Halo3LevelObjects| {
            let mut shaders = super::super::shaders::H4Shaders::new(&source);
            let mut scene = Scene::default();
            let mut builder = H4ObjectMeshes::new(&source, &mut shaders);
            let shields = place_h4_level_shields(&mut scene, objects, &mut builder, &source, super::super::level_frame::TRANSPARENT);
            (scene, shields)
        };
        let (scene, shields) = place(&objects);
        eprintln!("NOTE placed Halo 4 bubble: {:?}", shields.notes);
        assert_eq!(shields.materials.len(), 1, "{:?}", shields.notes);
        assert!(shields.notes.iter().any(|note| note.contains(&format!("(own, render always) on object {} ", added[0]))), "{:?}", shields.notes);
        let instance = &scene.instances[shields.instances.start as usize];
        assert_eq!((instance.tags, instance.transform), (LEVEL_SHIELD_TAGS, objects.objects[added[0]].transform));
        assert!(super::super::level_frame::TRANSPARENTS_SELECT.intersects(LEVEL_SHIELD_TAGS));
        assert!(!scene.meshes[instance.mesh.0 as usize].desc.parts.is_empty());
        let Some((plain, _)) = crate::app::model_preview::next::games::reach::attached_lights::tests::kit_objects(blam_tags::game::GameId::Halo4, scenario) else { return };
        let (_, none) = place(&plain);
        assert!(none.materials.is_empty(), "control: {:?}", none.notes);
    }

    /// The walk is Reach's: on Reach's m52 (with Sapien's `not
    /// automatically` option) the club hologram's unscaled effect submits
    /// its shield at scale A 1. Control: Halo 4's ca_warhouse starts no
    /// `shit` part at rest (the census's zero).
    #[test]
    fn effect_shields_carry_their_effects_scale() {
        use crate::app::model_preview::next::games::reach::attached_lights::tests::{kit_objects, kit_objects_with};
        let options = blam_sim::objects::object_placement::CreationOptions { not_automatically: true, ..Default::default() };
        let Some((objects, source)) = kit_objects_with(blam_tags::game::GameId::HaloReach, "levels\\solo\\m52\\m52", None, &options) else { return };
        let gather = |objects: &Halo3LevelObjects, source: &crate::core::source::TagSource| {
            let reader = TagReader::new(source);
            let mut found = Vec::new();
            for index in 0..objects.objects.len() {
                let Some(definition) = objects.definition_of(index) else { continue };
                let Some(group) = object_group_tag(&definition.tag.group) else { continue };
                let Ok(tag) = reader.load(&definition.tag.path, &definition.tag.group, group) else { continue };
                found.extend(h4_effect_shield_parts(objects, index, &tag, &reader));
            }
            found
        };
        let found = gather(&objects, &source);
        assert!(!found.is_empty(), "the club hologram starts its shield");
        assert!(found.iter().all(|part| part.scale == 1.0 && part.part.path.ends_with("m52_club_holo_shield1")), "{found:?}");
        let Some((warhouse, h4)) = kit_objects(blam_tags::game::GameId::Halo4, "levels\\multi\\ca_warhouse\\ca_warhouse") else { return };
        assert!(gather(&warhouse, &h4).is_empty(), "control: no Halo 4 kit level starts a shield part at rest");
    }
}
