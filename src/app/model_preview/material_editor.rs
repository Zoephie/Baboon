//! The Material Editor's view of a preview: the shaders its objects are drawn
//! with, each once, and the parts each one covers.
//!
//! A world has a material for every way a shader is used: one per model that
//! names it, and again for a part of another vertex type. Editing the shader
//! changes every one, as saving it would. So the editor lists each shader
//! once, as a [`MaterialKey`].
//!
//! The window that lists them and edits their tags is the tag pane's
//! (`editor::material_editor`); this is what it reads from the preview, and
//! what the viewport lights for its hover.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Weak};

use blam_render::main::preview_load::LoadedPreview;
use blam_render::render::render_instance::{DrawableTags, Instance, PartChoice};
use blam_render::render::render_mesh::MeshPart;
use blam_render::render::render_world::{LevelAssets, RenderWorld};
use blam_render::render::views::render_view_frame::ViewFrame;
use blam_render::render_methods::render_method_submit::MaterialId;
use blam_sim::objects::object_definitions::FarModelKind;
use blam_sim::objects::object_placement::{LevelObjects, ObjectIndex};
use blam_sim::render_methods::render_method_forms::MethodPlace;
use blam_sim::tag_files::TagKit;
use blam_tags::{TagFile, TagKey};
use eframe::egui;

use crate::app::GameId;
use crate::app::model_preview::load::job::{JobKind, LoadJob};
use crate::core::tag_path;

/// One shader the preview draws with: its group and tag path, the path
/// compared without case or slash style, as tag paths are.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(in crate::app) struct MaterialKey {
    pub(in crate::app) group: u32,
    pub(in crate::app) path: String,
}

impl MaterialKey {
    pub(in crate::app) fn new(group: u32, path: &str) -> Self {
        Self {
            group,
            path: crate::core::tag_path::comparable(path),
        }
    }
}

/// The Material Editor of one preview, while it is open.
#[derive(Clone, Debug, Default)]
pub(in crate::app) struct MaterialEditorState {
    /// The material it shows.
    pub(in crate::app) selected: Option<MaterialKey>,
    /// The material the pointer is over in its lists, this pass: the
    /// viewport lights its parts.
    pub(in crate::app) hovered: Option<MaterialKey>,
    /// The shader documents a Reset is waiting on a second click to discard.
    pub(in crate::app) confirm_reset: Option<Vec<String>>,
    /// A render model slot whose shader was just switched, and the load it
    /// was switched under: once the preview has loaded again, the editor
    /// shows the material now in that slot.
    pub(in crate::app) follow_slot: Option<(u16, u64)>,
}

/// How tall the Materials card's room is before the editor has drawn in
/// it: its dropdown's row.
pub(in crate::app) const MATERIAL_SLOT_PICKER_HEIGHT: f32 = 28.0;

/// What the Material Editor of a preview keeps of the shaders it has opened,
/// while the editor is closed too: a shader left with unsaved edits stays held.
#[derive(Default)]
pub(in crate::app) struct MaterialLive {
    /// The key of each material's shader tag in the kit, once looked up,
    /// or why it has none.
    pub(in crate::app) documents: std::collections::BTreeMap<MaterialKey, Result<String, String>>,
    /// The definition docs of each held shader, by its key: the card draws a
    /// shader with its own group's explanations, not the previewed model's.
    pub(in crate::app) docs: std::collections::HashMap<String, Arc<crate::app::help::DefDocs>>,
    /// The render model whose material slots the editor's shader reference
    /// switches.
    pub(in crate::app) render_model: Option<EditorRenderModel>,
}

/// The render model the Material Editor's shader reference edits: the
/// opened model's own, whose material block names the shaders its parts draw
/// with. Its document is held for the preview, as the shaders are.
#[derive(Clone, Debug)]
pub(in crate::app) struct EditorRenderModel {
    /// The tag path the preview names it by, which a load that draws another
    /// render model no longer matches.
    pub(in crate::app) path: String,
    /// Its document's key in the kit, or why it has none.
    pub(in crate::app) key: Result<String, String>,
    /// The groups its shader reference takes, as its definition lists them
    /// (empty: any).
    pub(in crate::app) allowed: Vec<u32>,
}

/// A material's shader slots by index and reference, and the reference the first of
/// them writes.
pub(in crate::app) type ShaderSlots = (Vec<(u16, String)>, Option<(u32, String)>);

/// The slots of a render model's material block that name the shader `key`:
/// each one's index and field path, with the reference as the first of them
/// writes it.
pub(in crate::app) fn shader_slots(tag: &TagFile, key: &MaterialKey) -> ShaderSlots {
    let mut slots = Vec::new();
    let mut reference = None;
    for slot in material_slots(tag) {
        if slot.key() == *key {
            slots.push((slot.index, slot.field));
            reference.get_or_insert((slot.group, slot.path));
        }
    }
    (slots, reference)
}

/// An element of a render model's material block that names a shader.
struct MaterialSlot {
    index: u16,
    /// The field path of its reference.
    field: String,
    group: u32,
    path: String,
}

impl MaterialSlot {
    fn key(&self) -> MaterialKey {
        MaterialKey::new(self.group, &self.path)
    }
}

/// Every slot of a render model that names a shader, by the field each game
/// has for it: a Halo CE `gbxmodel`'s `shaders[].shader`, Halo 2's
/// `materials[].shader`, the later games' `materials[].render method`.
fn material_slots(tag: &TagFile) -> Vec<MaterialSlot> {
    let root = tag.root();
    let held = ["materials", "shaders"].into_iter().find_map(|name| Some((name, root.field(name)?.as_block()?)));
    let Some((block_name, block)) = held else { return Vec::new() };
    let slot = |index: u16| {
        let element = block.element(usize::from(index))?;
        let field = if element.field("render method").is_some() { "render method" } else { "shader" };
        let (group, path) = element.read_tag_ref_with_group(field)?;
        let path = path.trim_end_matches('\0').to_owned();
        Some(MaterialSlot { index, field: format!("{block_name}[{index}]/{field}"), group, path })
    };
    (0..block.len()).filter_map(|index| slot(u16::try_from(index).ok()?)).collect()
}

/// A shader as the Material Editor lists it.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct EditorMaterial {
    pub(in crate::app) key: MaterialKey,
    /// Its tag path.
    pub(in crate::app) path: String,
    /// Its file name, which the list shows.
    pub(in crate::app) label: String,
    /// Where it draws besides the opened model's own parts, which the list
    /// adds after the name: an object it holds, its LOD model.
    pub(in crate::app) places: Vec<String>,
    /// The slots of the opened model's material block that name it: of a mesh
    /// that is no render model from the start, of a render model once
    /// [`read_slots`] has looked.
    pub(in crate::app) indices: Vec<u16>,
    /// Drawn over its object's parts rather than on parts of its own: Halo
    /// CE's modifier shader, Halo 2's hologram and shield shaders. Hovering
    /// one lights the object it covers.
    pub(in crate::app) overlay: bool,
    /// The materials of the world that are this shader.
    drawn: Vec<MaterialId>,
}

impl EditorMaterial {
    /// The name with where it draws, as the dropdown shows it.
    pub(in crate::app) fn display_name(&self) -> String {
        if self.places.is_empty() {
            self.label.clone()
        } else {
            format!("{} ({})", self.label, self.places.join(", "))
        }
    }
}

/// [`editor_materials`] of one world.
struct Listed {
    world: Weak<LevelAssets>,
    materials: Arc<[EditorMaterial]>,
    slots: SlotRead,
}

type NamedSlots = BTreeMap<MaterialKey, (Vec<u16>, String)>;

enum SlotRead {
    NotAsked,
    Reading(LoadJob<NamedSlots>),
    Ready,
}

thread_local! {
    /// The list of each world on show in some tab, for as long as its assets
    /// live: the Material Editor and the viewport's highlight ask for it every
    /// frame. A refresh or a completed load makes other assets, and so another
    /// list.
    static LISTED: RefCell<Vec<Listed>> = const { RefCell::new(Vec::new()) };
}

/// [`editor_materials`] of `shown`, found once for its world.
pub(in crate::app) fn editor_materials_of(shown: &LoadedPreview) -> Arc<[EditorMaterial]> {
    with_listed(shown, |listed| Arc::clone(&listed.materials))
}

fn with_listed<R>(shown: &LoadedPreview, read: impl FnOnce(&mut Listed) -> R) -> R {
    LISTED.with_borrow_mut(|worlds| {
        worlds.retain(|listed| listed.world.strong_count() > 0);
        let assets = &shown.world.assets;
        let at = worlds.iter().position(|listed| listed.world.as_ptr() == Arc::as_ptr(assets)).unwrap_or_else(|| {
            worlds.push(Listed { world: Arc::downgrade(assets), materials: editor_materials(shown).into(), slots: SlotRead::NotAsked });
            worlds.len() - 1
        });
        read(&mut worlds[at])
    })
}

/// Look up, once for each world, which slots of the opened model's render
/// model name each listed shader, and how they spell it: for a shader that was
/// just switched in one of them. No loaded form keeps the slots, and nothing
/// else asks for them.
pub(in crate::app::model_preview) fn read_slots(ctx: &egui::Context, shown: &LoadedPreview, kit: &TagKit) -> bool {
    let Some(model) = shown.object.as_ref().and_then(|object| object.objects.model_of(ObjectIndex(0))) else { return true };
    with_listed(shown, |listed| {
        match &mut listed.slots {
            SlotRead::Ready => true,
            SlotRead::NotAsked => {
                let (kit, reference) = (kit.clone(), model.render_model.clone());
                listed.slots = SlotRead::Reading(LoadJob::start(ctx, JobKind::Small, true, move |_| {
                    let tags = kit.tags();
                    let mut named = NamedSlots::new();
                    if let Some(model) = tags.noted(tags.tag(&reference)) {
                        for slot in material_slots(&model) {
                            named.entry(slot.key()).or_insert_with(|| (Vec::new(), slot.path)).0.push(slot.index);
                        }
                    }
                    Ok(named)
                }));
                false
            }
            SlotRead::Reading(job) => {
                let Some(answer) = job.poll() else { return false };
                if let Ok(mut named) = answer {
                    listed.materials = listed.materials.iter().map(|material| match named.remove(&material.key) {
                        Some((indices, path)) => EditorMaterial { indices, label: tag_path::name(&path).to_owned(), path, ..material.clone() },
                        None => EditorMaterial { indices: Vec::new(), ..material.clone() },
                    }).collect();
                }
                listed.slots = SlotRead::Ready;
                true
            }
        }
    })
}

/// Where a shader is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place<'a> {
    /// On the opened model's own parts.
    Own,
    /// On its LOD model's.
    Lod,
    /// On an object it holds or wears, by its name.
    Held(&'a str),
    /// Over an object's parts: a shield, a hologram.
    Over,
}

/// The shaders `shown` draws its objects with, in the order its world first
/// names them. What has no shader tag of its own (a helper, an effect's
/// embedded shader) is left out, and so is what only effects draw with.
pub(in crate::app) fn editor_materials(shown: &LoadedPreview) -> Vec<EditorMaterial> {
    let world = &shown.world;
    let objects = &**world.objects.objects();
    let mut places: Vec<Vec<Place<'_>>> = vec![Vec::new(); world.assets.materials.len()];
    let mut by_effects = vec![false; places.len()];
    for (_, instance) in world.instances.iter() {
        let Some(mesh) = world.assets.meshes.get(instance.mesh.0 as usize) else { continue };
        let place = place_of(instance, objects);
        for part in &mesh.desc.parts {
            let material = part.material.0 as usize;
            let (Some(places), Some(by_effects)) = (places.get_mut(material), by_effects.get_mut(material)) else { continue };
            match place {
                Some(place) if !places.contains(&place) => places.push(place),
                Some(_) => {}
                None => *by_effects = true,
            }
        }
    }
    // The shaders of a mesh that is no render model, by slot.
    let own: Vec<(u16, MaterialKey)> = shown
        .object
        .as_ref()
        .and_then(|object| object.mesh.as_ref())
        .into_iter()
        .flat_map(|mesh| (0..).zip(&mesh.materials))
        .filter(|(_, material)| !material.shader_path.trim().is_empty())
        .map(|(slot, material)| (slot, MaterialKey::new(material.shader_group, &material.shader_path)))
        .collect();
    let covers = lays_shaders_over_objects(world.assets.game);
    let named = (0u32..).zip(&world.assets.materials).zip(places.iter().zip(by_effects));
    let named = named.filter_map(|((id, material), (places, by_effects))| {
        let origin = material.origin.as_ref().filter(|origin| origin.place == MethodPlace::Tag)?;
        let (group, path) = (origin.shader.group, origin.shader.name.as_str());
        let key = MaterialKey::new(group, path);
        let listed = !places.is_empty() || (covers && !by_effects) || own.iter().any(|(_, own)| *own == key);
        listed.then_some(NamedShader { id: MaterialId(id), key, path, places })
    });
    list_shaders(named, &own)
}

/// Whether a game's objects can wear a shader that is on no part of theirs:
/// Halo CE's `modifier shader`, Halo 2's holograms and shields. Its material
/// then stands in the world with no instance.
fn lays_shaders_over_objects(game: Option<GameId>) -> bool {
    match game {
        Some(GameId::HaloCe | GameId::Halo2) => true,
        Some(
            GameId::Halo2Amp
            | GameId::Halo3
            | GameId::Halo3Odst
            | GameId::HaloReach
            | GameId::Halo4
            | GameId::CampaignEvolved
            | GameId::Halo5 | GameId::HaloCeSpeartest,
        )
        | None => false,
    }
}

/// What a model's own meshes are tagged as.
const MODEL: DrawableTags = DrawableTags::OBJECT.union(DrawableTags::PLAIN_MODEL).union(DrawableTags::DECORATOR);

/// Each object's material tags, including overlays with their own mesh.
pub(in crate::app::model_preview) fn shaders_of_objects(world: &RenderWorld) -> Vec<(ObjectIndex, TagKey)> {
    let mut shaders = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for (_, instance) in world.instances.iter() {
        let Some(object) = instance.object else { continue };
        let Some(mesh) = world.assets.meshes.get(instance.mesh.0 as usize) else { continue };
        for part in &mesh.desc.parts {
            if !seen.insert((object, part.material)) {
                continue;
            }
            let origin = world.assets.materials.get(part.material.0 as usize).and_then(|material| material.origin.as_ref());
            if let Some(origin) = origin.filter(|origin| origin.place == MethodPlace::Tag) {
                shaders.push((object, origin.shader.clone()));
            }
        }
    }
    shaders
}

/// Where the parts of `instance` are. `None`: they are no object's surface but
/// an effect's, a shadow's or the frame's own.
fn place_of<'a>(instance: &Instance, objects: &'a LevelObjects) -> Option<Place<'a>> {
    let object = instance.object;
    if !instance.tags.intersects(MODEL) {
        return (object.is_some() && instance.tags.intersects(DrawableTags::SHIELD)).then_some(Place::Over);
    }
    match object {
        Some(held) if held != ObjectIndex(0) => {
            Some(objects.definition_of(held).map_or(Place::Own, |definition| Place::Held(tag_path::name(&definition.tag.path))))
        }
        _ if is_lod_model(instance, objects) => Some(Place::Lod),
        _ => Some(Place::Own),
    }
}

/// Whether `instance` is of its object's LOD model, whose instances show
/// nothing by themselves: the view shows them in the model's place.
fn is_lod_model(instance: &Instance, objects: &LevelObjects) -> bool {
    instance.parts == PartChoice::None && instance.object.is_some_and(|object| has_lod_model(object, objects))
}

fn has_lod_model(object: ObjectIndex, objects: &LevelObjects) -> bool {
    let far = objects.definition_of(object).and_then(|definition| definition.far_model.as_ref());
    far.is_some_and(|far| matches!(far.kind, FarModelKind::LodRenderModel))
}

/// A material of the world made of a shader tag.
struct NamedShader<'a> {
    id: MaterialId,
    key: MaterialKey,
    path: &'a str,
    places: &'a [Place<'a>],
}

/// Each shader once, however many materials it is.
fn list_shaders<'a>(named: impl Iterator<Item = NamedShader<'a>>, slots: &[(u16, MaterialKey)]) -> Vec<EditorMaterial> {
    let mut list: Vec<(EditorMaterial, Vec<Place<'a>>)> = Vec::new();
    let mut listed: HashMap<MaterialKey, usize> = HashMap::new();
    for NamedShader { id, key, path, places } in named {
        let at = *listed.entry(key).or_insert_with_key(|key| {
            let material = EditorMaterial {
                key: key.clone(),
                path: path.to_owned(),
                label: tag_path::name(path).to_owned(),
                places: Vec::new(),
                indices: slots.iter().filter(|(_, named)| named == key).map(|(slot, _)| *slot).collect(),
                overlay: false,
                drawn: Vec::new(),
            };
            list.push((material, Vec::new()));
            list.len() - 1
        });
        let (material, all) = &mut list[at];
        material.drawn.push(id);
        for place in places {
            if !all.contains(place) {
                all.push(*place);
            }
        }
    }
    let finished = |(mut material, places): (EditorMaterial, Vec<Place<'a>>)| {
        material.overlay = places.iter().all(|place| *place == Place::Over);
        if material.overlay {
            material.places.push("overlay".to_owned());
        }
        for place in places {
            let name = match place {
                Place::Own | Place::Over => continue,
                Place::Lod => "LOD",
                Place::Held(name) => name,
            };
            if !material.places.iter().any(|known| known == name) {
                material.places.push(name.to_owned());
            }
        }
        material
    };
    list.into_iter().map(finished).collect()
}

/// The parts that hovering `material` lights, for an overlay over the picture:
/// those it draws of what is shown, or, for one that lies over an object, all
/// that is shown of that object. The actual view chooses the visible LOD and
/// permutations; an invisible alternative never receives the highlight.
pub(in crate::app::model_preview) fn highlighted_parts(
    world: &RenderWorld,
    material: &EditorMaterial,
    frame: &ViewFrame,
) -> Vec<(u32, PartChoice)> {
    let parts_of = |instance: &Instance| world.assets.meshes.get(instance.mesh.0 as usize).map(|mesh| mesh.desc.parts.as_slice()).unwrap_or_default();
    let is_drawn = |part: &MeshPart| material.drawn.contains(&part.material);
    let mut covered: Vec<Option<ObjectIndex>> = Vec::new();
    if material.overlay {
        let over = world.instances.iter().filter(|(_, instance)| parts_of(instance).iter().any(is_drawn));
        covered.extend(over.map(|(_, instance)| instance.object));
        if covered.is_empty() {
            covered.push(Some(ObjectIndex(0)));
        }
    }
    let lit = frame.visible.set.instances.iter().filter_map(|&(slot, _)| {
        if slot as usize >= world.instances.len() {
            return None;
        }
        let instance = world.instances.get(slot);
        if !instance.tags.intersects(MODEL) {
            return None;
        }
        let chosen = frame.visible.set.parts_of(slot).map(|parts| PartChoice::Some(Arc::clone(parts)));
        let shown = chosen.as_ref().unwrap_or(&instance.parts);
        if material.overlay {
            let covers = covered.contains(&instance.object) && *shown != PartChoice::None;
            return covers.then(|| (slot, shown.clone()));
        }
        Some((slot, lit_parts(parts_of(instance), shown, is_drawn)?))
    });
    lit.collect()
}

/// Those of the `shown` parts that `is_drawn` picks, each stretch of the mesh
/// once: a surface drawn by two parts, one for each of its passes, would be
/// lit twice. `None`: none.
fn lit_parts(parts: &[MeshPart], shown: &PartChoice, is_drawn: impl Fn(&MeshPart) -> bool) -> Option<PartChoice> {
    let is_shown = |at: u16| match shown {
        PartChoice::All => true,
        PartChoice::Some(shown) => shown.contains(&at),
        PartChoice::None => false,
    };
    let mut stretches: Vec<(u32, u32)> = Vec::new();
    let mut lit: Vec<u16> = Vec::new();
    for (at, part) in (0..=u16::MAX).zip(parts) {
        let stretch = (part.index_start, part.index_count);
        if is_shown(at) && is_drawn(part) && !stretches.contains(&stretch) {
            stretches.push(stretch);
            lit.push(at);
        }
    }
    (!lit.is_empty()).then(|| PartChoice::Some(lit.into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RMSH: u32 = u32::from_be_bytes(*b"rmsh");

    /// A unit holding a rifle, with an LOD model and a shield over it.
    #[test]
    fn each_shader_is_listed_once_with_every_material_that_draws_it() {
        const RIFLE: Place<'static> = Place::Held("rifle");
        let named: [(&str, &[Place<'static>]); 6] = [
            ("objects\\unit\\shaders\\body", &[Place::Own]),
            ("objects\\unit\\shaders\\visor", &[Place::Own]),
            // The LOD model's copy of the body, written another way.
            ("objects/unit/shaders/BODY", &[Place::Lod]),
            // The rifle, sharing the unit's visor.
            ("objects\\rifle\\shaders\\rifle", &[RIFLE]),
            ("objects\\unit\\shaders\\visor", &[RIFLE]),
            ("objects\\unit\\shaders\\shield", &[Place::Over]),
        ];
        let named = (0..).zip(named).map(|(id, (path, places))| NamedShader { id: MaterialId(id), key: MaterialKey::new(RMSH, path), path, places });
        let slots = [(0, MaterialKey::new(RMSH, "objects\\unit\\shaders\\visor")), (3, MaterialKey::new(RMSH, "objects\\unit\\shaders\\visor"))];
        let list = list_shaders(named, &slots);
        let names: Vec<String> = list.iter().map(EditorMaterial::display_name).collect();
        assert_eq!(names, ["body (LOD)", "visor (rifle)", "rifle (rifle)", "shield (overlay)"]);
        assert_eq!(list[0].drawn, [MaterialId(0), MaterialId(2)], "the LOD's copy, though written another way");
        assert_eq!(list[1].drawn, [MaterialId(1), MaterialId(4)], "the unit's and the rifle's visor");
        assert_eq!(list[1].indices, [0, 3]);
        assert!(list[3].overlay && !list[0].overlay);
    }

    /// What is lit is what the instance shows, and a surface drawn in two
    /// passes once.
    #[test]
    fn hovering_lights_the_shown_parts_of_a_shader_once_each() {
        let part = |start, material| MeshPart::new(start, 3, MaterialId(material));
        let parts = [part(0, 7), part(3, 8), part(6, 7), part(6, 7), part(9, 7)];
        let of_seven = |shown: PartChoice| lit_parts(&parts, &shown, |part| part.material == MaterialId(7));
        assert_eq!(of_seven(PartChoice::All), Some(PartChoice::Some([0, 2, 4].into())));
        assert_eq!(of_seven(PartChoice::Some([1, 2, 3].into())), Some(PartChoice::Some([2].into())));
        assert_eq!(of_seven(PartChoice::Some([1].into())), None);
        assert_eq!(of_seven(PartChoice::None), None);
    }

    /// The slots a render model's material block names a shader in, by the
    /// field each game names it with: Halo 3's `materials[].render method`,
    /// Halo CE's `shaders[].shader`. Compared as tag paths, without case.
    #[test]
    fn shader_slots_are_the_slots_naming_the_shader_by_each_games_field() {
        use blam_tags::{TagFieldData, TagFile, TagReferenceData};
        let root = crate::core::bundled::locate_definitions_root();
        let build = |game: &str, group: &str, block: &str, field: &str, shader_group: &[u8; 4], paths: &[&str]| {
            let mut tag = TagFile::new(root.join(game).join(format!("{group}.json"))).unwrap();
            let mut tag_root = tag.root_mut();
            let mut materials = tag_root.field_mut(block).unwrap();
            let mut materials = materials.as_block_mut().unwrap();
            for (at, path) in paths.iter().enumerate() {
                materials.add_element();
                materials.element_mut(at).unwrap().field_mut(field).unwrap()
                    .set(TagFieldData::TagReference(TagReferenceData {
                        group_tag_and_name: Some((u32::from_be_bytes(*shader_group), (*path).to_owned())),
                    }))
                    .unwrap();
            }
            tag
        };
        let h3 = build("halo3_mcc", "render_model", "materials", "render method", b"rmsh", &["shaders\\a", "shaders\\b", "Shaders\\A"]);
        let (slots, reference) = shader_slots(&h3, &MaterialKey::new(u32::from_be_bytes(*b"rmsh"), "shaders/a"));
        assert_eq!(slots, [(0, "materials[0]/render method".to_owned()), (2, "materials[2]/render method".to_owned())]);
        assert_eq!(reference, Some((u32::from_be_bytes(*b"rmsh"), "shaders\\a".to_owned())));
        let (slots, reference) = shader_slots(&h3, &MaterialKey::new(u32::from_be_bytes(*b"rmsh"), "shaders\\c"));
        assert!(slots.is_empty() && reference.is_none(), "a shader it doesn't name");

        let ce = build("haloce_mcc", "gbxmodel", "shaders", "shader", b"soso", &["shaders\\x", "shaders\\x"]);
        let (slots, _) = shader_slots(&ce, &MaterialKey::new(u32::from_be_bytes(*b"soso"), "shaders\\x"));
        assert_eq!(slots, [(0, "shaders[0]/shader".to_owned()), (1, "shaders[1]/shader".to_owned())]);
    }
}
