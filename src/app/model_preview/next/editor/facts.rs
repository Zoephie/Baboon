//! What the cards show of the selection ([`SelectionFacts`]): its names,
//! places, tags and what its elements have in common. Worked out once for a
//! generation of the level and a selection, so a card may ask every frame
//! whatever the size of the selection.
//!
//! [`SubjectLookup`] finds many subjects of a scenario in one pass over its
//! rows. A search per subject costs the product of both, and "select all of
//! this kind" takes thousands.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use blam_sim::objects::object_placement::{LevelObjects, ObjectIndex, ObjectOrigin};
use blam_sim::scenario::scenario::{Placement, PlacementSource, ScenarioModel};
use blam_sim::scenario::scenario_constants::{BspIndex, PlacementSlot};
use blam_sim::scenario::scenario_edit::{WriteTarget, subject_paths, target_of};
use blam_sim::scenario::scenario_layers::{Category, LayerKind};
use blam_sim::scenario::scenario_subjects::{NameField, SubjectBlockId, SubjectElement, SubjectRef, SubjectShape, row};
use blam_sim::sound::sound_acoustics_definitions::box_axes;
use blam_tags::math::RealPoint3d;
use blam_tags::math::real_math::{Aabb, basis_apply};
use blam_tags_definitions::runtime::TagReference;

use super::selection::Selection;
use super::sync::ShownLevel;

/// What the cards show of the selection.
#[derive(Default, Clone)]
pub struct SelectionFacts {
    selection: Selection,
    has_target: bool,
    /// In selection order.
    pub subjects: Vec<SubjectFact>,
    /// The middle of [`Self::bounds`].
    pub center: Option<[f32; 3]>,
    /// Around the objects at rest and the elements' shapes.
    pub bounds: Option<Aabb>,
    /// The same thing in all of them, or `None`: "mixed".
    pub kind: Option<SubjectBlockId>,
    pub definition: Option<TagReference>,
    /// As the game takes it: a stored 0 is 1.
    pub scale: Option<f32>,
}

/// One selected subject.
#[derive(Clone)]
pub struct SubjectFact {
    pub subject: SubjectRef,
    /// The object the placement stands for now.
    pub object: Option<ObjectIndex>,
    /// Its own or its object name, else its kind and number.
    pub name: Arc<str>,
    /// The tag that holds the element. `None`: nothing an edit can write (a
    /// cluster, a row the game replaces or makes itself).
    pub target: Option<WriteTarget>,
    /// The element's path in the tag of [`Self::target`]:
    /// `squads[3]/spawn points[1]`.
    pub path: Option<Arc<str>>,
}

impl SelectionFacts {
    pub fn of(shown: &ShownLevel, selection: &Selection) -> Arc<Self> {
        let scenario = &*shown.level.scenario;
        let mut lookup = SubjectLookup::of(scenario, selection.iter().copied());
        let objects = objects_of(&shown.level.objects, &lookup);
        let mut facts = SelectionFacts { selection: selection.clone(), ..SelectionFacts::default() };
        let mut bounds = Aabb::EMPTY;
        let (mut kinds, mut definitions, mut scales) = (Common::Nothing, Common::Nothing, Common::Nothing);
        for subject in selection.iter() {
            let slot = lookup.slot(subject);
            let object = slot.and_then(|slot| objects.get(&slot).copied());
            let (placement, element) = (lookup.placement(subject), lookup.element(subject));
            bounds = bounds.union(match (object.and_then(|object| shown.level.objects.get(object)), placement, element) {
                (Some(object), _, _) if object.sphere.radius > 0.0 => around(object.sphere.center, object.sphere.radius),
                (_, Some(placement), _) => Aabb::from_points([placement.position.to_array()]),
                (_, None, Some(element)) => element_bounds(element),
                (_, None, None) => Aabb::EMPTY,
            });
            kinds.add(subject.block_id());
            definitions.add(placement.map(|p| p.definition.as_ref()).or_else(|| element.map(|e| e.definition.as_ref())).flatten());
            scales.add(placement.map(Placement::scale_or_one));
            let target = lookup.target(subject);
            facts.has_target |= target.is_some();
            facts.subjects.push(SubjectFact {
                subject: *subject,
                object,
                name: lookup.name(subject).into(),
                path: target.as_ref().and_then(|target| element_path(scenario, subject, target)).map(Arc::from),
                target,
            });
        }
        if !bounds.is_empty() {
            facts.center = Some(bounds.center());
            facts.bounds = Some(bounds);
        }
        facts.kind = kinds.value();
        facts.definition = definitions.value().cloned();
        facts.scale = scales.value();
        Arc::new(facts)
    }

    pub(super) fn has_target(&self, subjects: &[SubjectRef]) -> Option<bool> {
        let known = self.selection.subjects();
        (std::ptr::eq(known, subjects) || known == subjects).then_some(self.has_target)
    }
}

/// The path of `subject` in the tag that holds it.
fn element_path(scenario: &ScenarioModel, subject: &SubjectRef, target: &WriteTarget) -> Option<String> {
    Some(subject_paths(scenario.game, subject.block_id()?, target.role)?.element_path(&subject.element_index()?))
}

/// The value that all have.
enum Common<T> {
    Nothing,
    One(T),
    Mixed,
}

impl<T: PartialEq> Common<T> {
    /// `None`: one that has no such thing, which makes it mixed.
    fn add(&mut self, value: Option<T>) {
        *self = match (std::mem::replace(self, Common::Mixed), value) {
            (Common::Nothing, Some(value)) => Common::One(value),
            (Common::One(known), Some(value)) if known == value => Common::One(known),
            (Common::Nothing | Common::One(_) | Common::Mixed, _) => Common::Mixed,
        };
    }

    fn value(self) -> Option<T> {
        match self {
            Common::One(value) => Some(value),
            Common::Nothing | Common::Mixed => None,
        }
    }
}

/// The object that each placement of `lookup` stands for: the last one made of
/// it, since a deleted object keeps its row and an undo makes another.
fn objects_of(objects: &LevelObjects, lookup: &SubjectLookup<'_>) -> HashMap<PlacementSlot, ObjectIndex> {
    if lookup.slots.is_empty() {
        return HashMap::new();
    }
    let wanted: HashSet<PlacementSlot> = lookup.slots.values().copied().collect();
    let placed = objects.iter().filter_map(|(index, object)| {
        let ObjectOrigin::Placed { placement, .. } = object.origin else { return None };
        Some((PlacementSlot(placement), index))
    });
    placed.filter(|(slot, _)| wanted.contains(slot)).collect()
}

fn around(center: [f32; 3], radius: f32) -> Aabb {
    Aabb { min: center.map(|c| c - radius), max: center.map(|c| c + radius) }
}

/// The box around an element's shape; around its position for one without.
fn element_bounds(element: &SubjectElement) -> Aabb {
    let at = element.position.to_array();
    let prism = |points: &[RealPoint3d], height: f32| {
        let base = Aabb::from_points(points.iter().map(|point| point.to_array()));
        if base.is_empty() {
            return Aabb::from_points([at]);
        }
        base.with_point([base.max[0], base.max[1], base.max[2] + height.max(0.0)])
    };
    match &element.shape {
        SubjectShape::Point | SubjectShape::Frustum => Aabb::from_points([at]),
        SubjectShape::OrientedBox { extents } => {
            let (axes, size) = (box_axes(&element.orientation), extents.to_array());
            Aabb::from_points((0..8).map(|corner| {
                let along = std::array::from_fn(|k| if (corner >> k) & 1 == 1 { size[k] } else { 0.0 });
                let from = basis_apply(&axes, along);
                [at[0] + from[0], at[1] + from[1], at[2] + from[2]]
            }))
        }
        SubjectShape::Sector { extents, points, .. } => prism(points, extents.z),
        SubjectShape::Polygon { points, height } => prism(points, *height),
        SubjectShape::Sphere { radius } => around(at, radius.max(0.0)),
        SubjectShape::Cylinder { radius, lower, upper } => {
            let radius = radius.max(0.0);
            Aabb::from_points([[at[0] - radius, at[1] - radius, at[2] - lower.abs()], [at[0] + radius, at[1] + radius, at[2] + upper.max(0.0)]])
        }
    }
}

/// Beside `subjects`, why an edit cannot move each. `None`: it can.
pub(in crate::app) fn why_not_moved(scenario: &ScenarioModel, subjects: &[SubjectRef]) -> Vec<Option<String>> {
    let mut lookup = SubjectLookup::of(scenario, subjects.iter().copied());
    subjects.iter().map(|subject| lookup.why_not_moved(subject)).collect()
}

/// Many subjects of one scenario, found in one pass over its rows.
pub(super) struct SubjectLookup<'a> {
    scenario: &'a ScenarioModel,
    slots: HashMap<SubjectRef, PlacementSlot>,
    elements: HashMap<SubjectRef, &'a SubjectElement>,
    /// Elements of one kind in one tag, bound to one BSP, are written to the
    /// same place.
    targets: HashMap<(PlacementSource, Category, Option<BspIndex>), Option<WriteTarget>>,
}

impl<'a> SubjectLookup<'a> {
    pub(super) fn of(scenario: &'a ScenarioModel, subjects: impl IntoIterator<Item = SubjectRef>) -> Self {
        let wanted: HashSet<SubjectRef> = subjects.into_iter().collect();
        let mut placed = false;
        let mut blocks = BTreeSet::new();
        for subject in &wanted {
            match subject {
                SubjectRef::Placement { .. } => placed = true,
                SubjectRef::Element { .. } => blocks.extend(subject.block_id()),
                SubjectRef::Cluster { .. } => {}
            }
        }
        let mut lookup = SubjectLookup { scenario, slots: HashMap::new(), elements: HashMap::new(), targets: HashMap::new() };
        if placed {
            let living = scenario.placements.living().map(|(slot, placement)| (SubjectRef::of_placement(placement), slot));
            lookup.slots = living.filter(|(subject, _)| wanted.contains(subject)).collect();
        }
        for block in blocks {
            let elements = scenario.subjects.block(block).into_iter().flat_map(|read| &read.elements);
            let named = elements.map(|element| (SubjectRef::element(element.source, block, element.index), element));
            lookup.elements.extend(named.filter(|(subject, _)| wanted.contains(subject)));
        }
        lookup
    }

    pub(super) fn slot(&self, subject: &SubjectRef) -> Option<PlacementSlot> {
        self.slots.get(subject).copied()
    }

    pub(super) fn placement(&self, subject: &SubjectRef) -> Option<&'a Placement> {
        Some(&self.scenario.placements[self.slot(subject)?])
    }

    pub(super) fn element(&self, subject: &SubjectRef) -> Option<&'a SubjectElement> {
        self.elements.get(subject).copied()
    }

    /// Whether the scenario has it; a structure cluster always counts as there.
    pub(super) fn is_there(&self, subject: &SubjectRef) -> bool {
        match subject {
            SubjectRef::Placement { .. } => self.slots.contains_key(subject),
            SubjectRef::Element { .. } => self.elements.contains_key(subject),
            SubjectRef::Cluster { .. } => true,
        }
    }

    /// The BSP the element is bound to (`editing bound to bsp`), as the
    /// scenario counts them: its own field, or the BSP of the layer it is in.
    pub(super) fn editing_bsp(&self, subject: &SubjectRef) -> Option<BspIndex> {
        self.placement(subject).and_then(|placement| placement.editing_bsp).or_else(|| match self.scenario.layer(subject.source()?).kind {
            LayerKind::BspLayer(bsp) => Some(bsp),
            LayerKind::Scenario | LayerKind::Resource | LayerKind::Child => None,
        })
    }

    /// The tag that holds it; `None` for what no edit can write.
    pub(super) fn target(&mut self, subject: &SubjectRef) -> Option<WriteTarget> {
        let scenario = self.scenario;
        let bsp = match subject {
            // Its number says that the game made the row, not a tag.
            SubjectRef::Placement { block_index, .. } if u16::try_from(*block_index).is_err() => return target_of(scenario, subject),
            SubjectRef::Placement { .. } => self.placement(subject)?.editing_bsp,
            SubjectRef::Element { .. } => {
                self.element(subject)?;
                None
            }
            SubjectRef::Cluster { .. } => return None,
        };
        let place = (subject.source()?, Category::of_block(subject.block_id()?), bsp);
        self.targets.entry(place).or_insert_with(|| target_of(scenario, subject)).clone()
    }

    /// Why [`Self::target`] has none for it.
    pub(super) fn why_not_written(&self, subject: &SubjectRef) -> String {
        let why = match subject {
            SubjectRef::Cluster { .. } => "not an element of a block",
            SubjectRef::Placement { .. } | SubjectRef::Element { .. } if self.is_there(subject) => "the game makes it itself, no scenario tag holds it",
            SubjectRef::Placement { .. } | SubjectRef::Element { .. } => "no longer in the scenario",
        };
        format!("{}: {why}", subject.label())
    }

    /// Why no edit can give it another place. `None`: one can.
    fn why_not_moved(&mut self, subject: &SubjectRef) -> Option<String> {
        if self.target(subject).is_none() {
            return Some(self.why_not_written(subject));
        }
        let row = row(self.scenario.game, subject.block_id()?)?;
        row.position.is_none().then(|| format!("{}: it stores no position, only the points of its shape", subject.label()))
    }

    /// Its own or its object name, else its kind and number.
    pub(super) fn name(&self, subject: &SubjectRef) -> String {
        let own = self.element(subject).and_then(|element| element.name.as_deref()).filter(|name| !name.is_empty());
        own.or_else(|| self.object_name(subject)).map_or_else(|| subject.label(), str::to_owned)
    }

    /// The object name that its number names. Other elements have a text of
    /// their own as their name, or none.
    pub(super) fn object_name(&self, subject: &SubjectRef) -> Option<&'a str> {
        let name = match self.placement(subject) {
            Some(placement) => self.scenario.object_names.get(usize::from(placement.name?))?.name.as_str(),
            None => {
                let element = self.element(subject)?;
                let row = row(self.scenario.game, subject.block_id()?)?;
                element.name.as_deref().filter(|_| matches!(row.name, Some(NameField::ObjectName(_))))?
            }
        };
        (!name.is_empty()).then_some(name)
    }
}

#[cfg(test)]
mod tests {
    use blam_sim::objects::object_placement::ObjectType;
    use blam_sim::scenario::scenario_subjects::{ElementIndex, SubjectOrientation};
    use blam_tags::math::RealEulerAngles3d;

    use super::*;

    fn element(shape: SubjectShape, orientation: SubjectOrientation) -> SubjectElement {
        SubjectElement {
            source: PlacementSource::Scenario,
            index: ElementIndex::new(&[0]),
            position: RealPoint3d { x: 1.0, y: 2.0, z: 3.0 },
            orientation,
            shape,
            field_of_view: None,
            name: None,
            palette_index: None,
            definition: None,
            defaulted: Vec::new(),
        }
    }

    fn close(a: [f32; 3], b: [f32; 3]) -> bool {
        a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-4)
    }

    /// A box stands on its corner along its own axes; a quarter turn puts it
    /// on the other side of the corner. A volume by points goes up by its
    /// height, and one without points is where its element is.
    #[test]
    fn a_shape_is_boxed_where_it_stands() {
        let size = SubjectShape::OrientedBox { extents: RealPoint3d { x: 2.0, y: 4.0, z: 6.0 } };
        let straight = element_bounds(&element(size.clone(), SubjectOrientation::Euler(RealEulerAngles3d { yaw: 0.0, pitch: 0.0, roll: 0.0 })));
        assert!(close(straight.min, [1.0, 2.0, 3.0]) && close(straight.max, [3.0, 6.0, 9.0]), "{straight:?}");
        let quarter = RealEulerAngles3d { yaw: std::f32::consts::FRAC_PI_2, pitch: 0.0, roll: 0.0 };
        let turned = element_bounds(&element(size, SubjectOrientation::Euler(quarter)));
        assert!(close(turned.min, [-3.0, 2.0, 3.0]) && close(turned.max, [1.0, 4.0, 9.0]), "{turned:?}");

        let points = [[0.0, 0.0, 1.0], [5.0, 0.0, 1.0], [0.0, 5.0, 2.0]].map(|[x, y, z]| RealPoint3d { x, y, z }).to_vec();
        let volume = element_bounds(&element(SubjectShape::Polygon { points, height: 3.0 }, SubjectOrientation::None));
        assert!(close(volume.min, [0.0, 0.0, 1.0]) && close(volume.max, [5.0, 5.0, 5.0]), "{volume:?}");
        let empty = element_bounds(&element(SubjectShape::Polygon { points: Vec::new(), height: 3.0 }, SubjectOrientation::None));
        assert!(close(empty.min, [1.0, 2.0, 3.0]) && close(empty.max, [1.0, 2.0, 3.0]), "{empty:?}");
    }

    /// One value for all, or "mixed"; an element without the thing counts too.
    #[test]
    fn a_common_value_is_one_that_all_have() {
        let common = |values: &[Option<u32>]| {
            let mut common = Common::Nothing;
            values.iter().for_each(|value| common.add(*value));
            common.value()
        };
        assert_eq!(common(&[]), None);
        assert_eq!(common(&[Some(1), Some(1)]), Some(1));
        assert_eq!(common(&[Some(1), Some(2), Some(1)]), None);
        assert_eq!(common(&[Some(1), None]), None);
        assert_eq!(common(&[None, Some(1)]), None);
    }

    /// The lookup finds what the scenario has, names it, and gives no tag for
    /// a row that is not there or that the game makes itself.
    #[test]
    fn a_lookup_finds_only_what_is_there() {
        let mut tag = blam_tags::TagFile::new(crate::core::bundled::locate_definitions_root().join("halo3_mcc/scenario.json")).expect("the scenario definition");
        tag.root_mut().field_mut("scenery").expect("scenery").as_block_mut().expect("a block").add_element();
        let path = "levels\\test\\facts\\facts";
        let kit = blam_sim::tag_files::test_kits::documents(blam_tags::game::GameId::Halo3, vec![(b"scnr", path, tag)]);
        let scenario = ScenarioModel::load(&kit.tags(), path).expect("the scenario");
        let scenery = |block_index| SubjectRef::Placement { source: PlacementSource::Scenario, kind: ObjectType::Scenery, block_index };
        let mut lookup = SubjectLookup::of(&scenario, [scenery(0), scenery(7), scenery(1 << 16)]);
        assert!(lookup.is_there(&scenery(0)) && !lookup.is_there(&scenery(7)));
        assert_eq!(lookup.name(&scenery(0)), scenery(0).label());
        assert_eq!(lookup.target(&scenery(0)).map(|target| target.source), Some(PlacementSource::Scenario));
        assert_eq!(lookup.target(&scenery(7)), None);
        assert_eq!(lookup.target(&scenery(1 << 16)), None);
        let why = why_not_moved(&scenario, &[scenery(0), scenery(7), scenery(1 << 16)]);
        assert_eq!(why[0], None);
        assert!(why[1].as_deref().is_some_and(|why| why.contains("no longer in the scenario")), "{why:?}");
        assert!(why[2].is_some(), "{why:?}");
    }
}
