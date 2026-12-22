//! Object helpers, including collision and physics edges loaded on demand.

use std::collections::{BTreeMap, BTreeSet};
use blam_render::main::preview_load::LoadError;
use blam_render::render::old_render_debug::{HANDLE_COLORS, ModelPart, NAME_COLOR, SPHERE_COLOR, object_label_text, preview_edges};
use blam_render::render::render_layer_filter::{Layer, LevelLayers};
use blam_sim::geometry::derived_geometry::physics_model_geometry;
use blam_sim::objects::object_markers::{Follow, MarkerAt};
use blam_sim::objects::object_placement::{ObjectIndex, ObjectOrigin};
use blam_sim::physics::collision_models::CollisionModel;
use blam_sim::scenario::scenario::Placement;
use blam_sim::scenario::scenario_subjects::SubjectRef;
use blam_sim::tag_files::Tags;
use blam_tags::game::{GameId, GameSet};
use blam_tags::math::matrix_math::{IDENTITY_TRANSFORM, transform_point};
use blam_tags::math::real_math::{length, plus, scaled};
use eframe::egui;

use super::{LabelRole, OverlayCx, OverlayDataCx, OverlayKey, OverlayKind, OverlayOut, OverlayTab, ShownLevel};
use crate::app::model_preview::next::host::sidebar::{CardCx, CardId, ToolbarMenu};
use crate::app::ui_kit::CheckboxUi as _;

/// The games whose tool page has Show all marker handles (ODST's template
/// added it: `halo3odst.md` §3.4, control 1052; Reach, Halo 4, H2AMP keep it).
pub const MARKER_HANDLE_GAMES: GameSet = GameSet::from_games(&[GameId::Halo3Odst, GameId::HaloReach, GameId::Halo4, GameId::Halo2Amp]);

pub const ONLY_SELECTED: OverlayKey = OverlayKey("only_selected");
pub const MARKER_HANDLES: OverlayKey = OverlayKey("marker_handles");
pub const BOUNDING_SPHERES: OverlayKey = OverlayKey("bounding_spheres");
pub const COLLISION_MODELS: OverlayKey = OverlayKey("collision_models");
pub const PHYSICS_MODELS: OverlayKey = OverlayKey("physics_models");
pub const OBJECT_NAMES: OverlayKey = OverlayKey("object_names");

/// C2's object kinds, in the card's order.
pub const KINDS: &[OverlayKind] = &[
    OverlayKind { key: ONLY_SELECTED, label: "Only draw selected items", card: CardId::LAYERS, games: GameSet::ALL, default_on: false, dynamic: false, build: build_nothing },
    OverlayKind { key: MARKER_HANDLES, label: "Show all marker handles", card: CardId::LAYERS, games: MARKER_HANDLE_GAMES, default_on: false, dynamic: false, build: build_marker_handles },
    OverlayKind { key: BOUNDING_SPHERES, label: "Bounding spheres", card: CardId::LAYERS, games: GameSet::ALL, default_on: false, dynamic: false, build: build_bounding_spheres },
    OverlayKind { key: COLLISION_MODELS, label: "Collision models", card: CardId::LAYERS, games: GameSet::ALL, default_on: false, dynamic: false, build: build_collision },
    OverlayKind { key: PHYSICS_MODELS, label: "Physics models", card: CardId::LAYERS, games: GameSet::ALL, default_on: false, dynamic: false, build: build_physics },
    OverlayKind { key: OBJECT_NAMES, label: "Object names", card: CardId::LAYERS, games: GameSet::ALL, default_on: false, dynamic: false, build: build_names },
];

fn build_nothing(_: &OverlayTab, _: &OverlayCx<'_>, _: &mut OverlayOut) {}

fn placed<'a>(cx: &'a OverlayCx<'_>) -> impl Iterator<Item = (ObjectIndex, SubjectRef, &'a Placement)> + 'a {
    let scenario = &cx.shown.level.scenario;
    cx.world.objects.objects().iter().filter_map(move |(object, row)| {
        let ObjectOrigin::Placed { placement, .. } = row.origin else { return None };
        if !cx.world.objects.row(object).shown {
            return None;
        }
        let placement = scenario.placements.get(placement as usize)?;
        let subject = SubjectRef::of_placement(placement);
        Some((object, subject, &**placement))
    })
}

fn shown<'a>(tab: &OverlayTab, cx: &'a OverlayCx<'_>) -> impl Iterator<Item = (ObjectIndex, SubjectRef, &'a Placement)> + 'a {
    let only = tab.is_on(ONLY_SELECTED);
    placed(cx).filter(move |(_, subject, _)| !cx.hides(subject) && (!only || cx.selection.contains(subject)))
}

fn at_node(cx: &OverlayCx<'_>, object: ObjectIndex, node: u16) -> [f32; 12] {
    cx.world.objects.marker(&MarkerAt { object, node, marker: None, local: IDENTITY_TRANSFORM, follow: Follow::Node })
}

pub(super) fn pose_revision(cx: &OverlayCx<'_>) -> u64 {
    // Count changed object poses without hashing their matrices. The sum is
    // monotone within a shown generation; deleted rows remain in ObjectStates.
    cx.world.objects.objects().iter().filter(|(_, object)| matches!(object.origin, ObjectOrigin::Placed { .. }))
        .fold(0_u64, |revision, (object, _)| revision.wrapping_add(cx.world.objects.revision(object)))
}

fn build_marker_handles(tab: &OverlayTab, cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    for (object, _, _) in shown(tab, cx) {
        let transform = at_node(cx, object, u16::MAX);
        let origin = transform_point(&transform, [0.0; 3]);
        let radius = cx.world.objects.row(object).sphere.radius.clamp(0.25, 2.0);
        for (axis, color) in HANDLE_COLORS.into_iter().enumerate() {
            let offset = axis * 3;
            let direction = [transform[offset], transform[offset + 1], transform[offset + 2]];
            let size = length(direction);
            if size > 1e-6 {
                out.lines.line(origin, plus(origin, scaled(direction, radius / size)), color);
            }
        }
    }
}

fn build_bounding_spheres(tab: &OverlayTab, cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    for (object, _, _) in shown(tab, cx) {
        let sphere = cx.world.objects.row(object).sphere;
        out.lines.sphere(sphere.center, sphere.radius, SPHERE_COLOR);
    }
}

fn build_names(tab: &OverlayTab, cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    let names = &cx.shown.level.scenario.object_names;
    for (object, subject, placement) in shown(tab, cx) {
        let name = placement.name.and_then(|index| names.get(usize::from(index))).map(|row| row.name.as_str());
        let definition = placement.definition.as_ref().map(|reference| {
            (reference.group.and_then(blam_tags::paths::group_tag_to_extension).unwrap_or_default(), reference.path.as_str())
        });
        if let Some(name) = object_label_text(name, definition) {
            let at = transform_point(&at_node(cx, object, u16::MAX), [0.0; 3]);
            out.label(at, name, NAME_COLOR, LabelRole::Name, Some(subject));
        }
    }
}

#[derive(Default)]
pub(super) struct DebugModels {
    by_definition: BTreeMap<u32, DefinitionEdges>,
    pub notes: Vec<String>,
}

#[derive(Default)]
struct DefinitionEdges {
    collision: BTreeMap<u16, Vec<[[f32; 3]; 2]>>,
    physics: Vec<[[f32; 3]; 2]>,
}

pub(super) fn service(tab: &mut OverlayTab, cx: &OverlayDataCx<'_>) {
    if tab.is_on(COLLISION_MODELS) || tab.is_on(PHYSICS_MODELS) {
        tab.reads.models.service(cx, read_models);
    }
}

fn read_models(shown: &ShownLevel, tags: &Tags) -> Result<DebugModels, LoadError> {
    let objects = &shown.level.objects;
    let definitions: BTreeSet<_> = objects.iter().filter_map(|(_, object)| {
        matches!(object.origin, ObjectOrigin::Placed { .. }).then_some(object.definition).flatten()
    }).collect();
    let mut data = DebugModels::default();
    for index in definitions {
        if tags.is_cancelled() {
            return Err(LoadError::Cancelled);
        }
        let Some(definition) = objects.definitions.get(index as usize) else { continue };
        let mut edges = DefinitionEdges::default();
        if let Some(reference) = &definition.collision {
            match tags.runtime::<CollisionModel>(reference, &()) {
                Ok(model) => {
                    let sections: BTreeSet<_> = model.regions.iter().flat_map(|region| region.permutations.iter().flat_map(|(_, sections)| sections.iter().copied())).collect();
                    for (node, index) in sections {
                        if let Some(bsp) = model.bsps.get(index as usize) {
                            let lines = edges.collision.entry(node).or_default();
                            for edge in &bsp.edges {
                                let (Some(a), Some(b)) = (bsp.vertices.get(edge.start_vertex as usize), bsp.vertices.get(edge.end_vertex as usize)) else { continue };
                                lines.push([a.to_array(), b.to_array()]);
                            }
                        }
                    }
                }
                Err(error) => data.notes.push(error.to_string()),
            }
        }
        if let Some(reference) = &definition.physics {
            // A CE mass-point `physics` tag has no debug shape.
            if reference.group == Some(u32::from_be_bytes(*b"phmo")) {
                let skeleton = definition.model.as_ref().and_then(|model| tags.raw(&model.render_model).ok())
                    .and_then(|model| blam_tags::jms::render_model_skeleton(&model).ok());
                match tags.raw(reference).map_err(|error| error.to_string()).and_then(|tag| physics_model_geometry(&tag, skeleton.as_deref())) {
                    Ok(model) => edges.physics = preview_edges(&model),
                    Err(error) => data.notes.push(error),
                }
            }
        }
        data.by_definition.insert(index, edges);
    }
    Ok(data)
}

fn build_collision(tab: &OverlayTab, cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    build_models(tab, cx, out, ModelPart::Collision);
}

fn build_physics(tab: &OverlayTab, cx: &OverlayCx<'_>, out: &mut OverlayOut) {
    build_models(tab, cx, out, ModelPart::Physics);
}

fn build_models(tab: &OverlayTab, cx: &OverlayCx<'_>, out: &mut OverlayOut, part: ModelPart) {
    let Some(models) = &tab.reads.models.data else { return };
    let objects = cx.world.objects.objects();
    for (object, _, _) in shown(tab, cx) {
        let Some(model) = objects.get(object).and_then(|object| object.definition).and_then(|definition| models.by_definition.get(&definition)) else { continue };
        let mut draw = |edges: &[[[f32; 3]; 2]], transform: [f32; 12]| {
            for [a, b] in edges {
                out.lines.line(transform_point(&transform, *a), transform_point(&transform, *b), part.color());
            }
        };
        match part {
            ModelPart::Collision => {
                for (&node, edges) in &model.collision {
                    draw(edges, at_node(cx, object, node));
                }
            }
            ModelPart::Physics => draw(&model.physics, at_node(cx, object, u16::MAX)),
        }
    }
}

/// View > Don't draw objects / Draw transparent geometry: C2's Objects and
/// Transparents layers (C2's menu calls it; its body has the layer rows).
pub fn layers_menu(ui: &mut egui::Ui, menu: ToolbarMenu, cx: &mut CardCx<'_, '_>) {
    if menu != ToolbarMenu::View {
        return;
    }
    layer_toggles(ui, &mut cx.tab.picture.layers);
}

/// Sapien's names for two layers: Don't draw objects is the Objects layer
/// off, Draw transparent geometry the Transparents layer on.
pub fn layer_toggles(ui: &mut egui::Ui, layers: &mut LevelLayers) {
    let mut hide_objects = !layers.shown(Layer::Objects);
    if ui.baboon_checkbox(&mut hide_objects, "Don't draw objects").changed() {
        layers.set(Layer::Objects, !hide_objects);
    }
    let mut transparents = layers.shown(Layer::Transparents);
    if ui.baboon_checkbox(&mut transparents, "Draw transparent geometry").changed() {
        layers.set(Layer::Transparents, transparents);
    }
}

