//! Reach's instanced-geometry order: within a cluster, the static lighting
//! stage (`DrawOrder::ClusterTwoPass`) draws instances in the order MCC
//! Reach collects them (`s_visibility_structure_collector`, Sapien
//! `0x140A553A0`), through the BSP's instance-group MOPPs
//! (`blam_sim::structures::structure_instance_group_visibility_reach`).
//!
//! The order matters where alpha-tested cards overlap: a lit draw clips on
//! the albedo target's alpha, so the last lit draw at a pixel wins (FALLS-3,
//! forge_halo's pines, shots 442/443).
//!
//! Here the walk's region (clusters in walk order, each with its volumes)
//! is collected per BSP for the frame, and the visible set's instanced
//! geometry is put into that order ([`ReachInstanceOrder::arrange`]). What
//! is visible stays the cull's decision: an instance the cull keeps and the
//! game's walk does not reach goes after those it reaches (deviation: the
//! game would not draw it).

use std::collections::HashMap;

use blam_sim::scenario::scenario_constants::BspIndex;
use blam_sim::scenario::scenario_zone_state::Level;
use blam_sim::structures::structure_instance_group_visibility_reach::{
    CollectorView, GROUP_DECORATOR_TYPE, InstanceGroupCollector, InstanceGroupTree, instance_draws_single_pass, instance_group_trees_load,
};
use blam_sim::structures::structure_instance_imposters_reach::LevelInstanceImposters;
use blam_sim::tag_files::BackendTags;
use blam_sim::visibility::visibility_collection::VisibilityRegion;

use blam_sim::render::render_view::View;
use crate::app::model_preview::next::level::scene_build::InstanceOrigin;
use blam_sim::visibility::visibility_collection::instance_lod_scale;
use blam_render::render::render_instance::DrawableTags;
use blam_render::render::render_scene::Scene;
use blam_render::render::render_visibility::VisibleSet;
use blam_render::render::FrameDesc;
use blam_render::render::StageKind;
use blam_render::render::StageView;

/// A Reach level's instance-group trees and where their instances went in
/// the scene.
#[derive(Debug, Clone, Default)]
pub struct ReachInstanceOrder {
    trees: Vec<(BspIndex, InstanceGroupTree)>,
    /// (BSP, sbsp instance) → scene instance.
    scene_index: HashMap<(BspIndex, u16), u32>,
    /// The throttle's `structure instance lod modifier` after MCC's video
    /// setting (the imposters' `lod`).
    lod: f32,
    /// [`GROUP_DECORATOR_TYPE`] when the throttle sets `disable decorator
    /// type instances` (Sapien `0x140A564E0`), else 0.
    flag_mask: u16,
    /// Per scene instance that may draw single-pass: its world sphere
    /// (the tag's `world bounding sphere center` and `radius`) and its tag
    /// `single pass render distance`. An instance with a part flagged
    /// `cannot render single pass render` is left out: it stays two-pass
    /// [deviation: the game keeps only that part two-pass; none in
    /// forge_halo].
    single_pass: HashMap<u32, SinglePassRecord>,
}

/// What [`instance_draws_single_pass`] reads of an instance.
#[derive(Debug, Clone, Copy, PartialEq)]
struct SinglePassRecord {
    center: [f32; 3],
    radius: f32,
    tag_distance: f32,
}

impl ReachInstanceOrder {
    /// The level's trees, each group's `maximum imposter distance` taken
    /// from the imposter build where it ran (the build recomputes it, as
    /// the imposters' own test reads it).
    pub fn load(p: &BackendTags, level: &Level, origins: &[InstanceOrigin], imposters: &LevelInstanceImposters, lod: f32, disable_decorator_type: bool) -> Self {
        let mut trees = instance_group_trees_load(p, level);
        for (bsp, tree) in &mut trees {
            let Some(built) = imposters.bsp(*bsp) else { continue };
            for (group, rebuilt) in tree.groups.iter_mut().zip(&built.build.groups) {
                group.maximum_imposter_distance = rebuilt.maximum_imposter_distance;
            }
        }
        let scene_index: HashMap<(BspIndex, u16), u32> = origins
            .iter()
            .enumerate()
            .filter_map(|(i, origin)| match origin {
                InstanceOrigin::Instance { bsp, index } => Some(((*bsp, *index), i as u32)),
                _ => None,
            })
            .collect();
        let mut single_pass = HashMap::new();
        for bsp in &level.bsps {
            let tree = trees.iter().find(|(index, _)| *index == bsp.index).map(|(_, tree)| tree);
            for (i, instance) in bsp.structure.instances.iter().enumerate() {
                let Some(&scene) = scene_index.get(&(bsp.index, i as u16)) else { continue };
                let definition = instance.definition.and_then(|d| bsp.structure.definitions.get(usize::from(d)));
                let mesh = definition.and_then(|d| d.mesh).or(instance.mesh).and_then(|m| bsp.geometry.meshes.get(usize::from(m)));
                if mesh.is_some_and(|mesh| mesh.parts.iter().any(|part| part.part_flags.cannot_render_single_pass)) {
                    continue;
                }
                let c = instance.world_sphere_center;
                let tag_distance = tree.and_then(|tree| tree.single_pass_distances.get(i)).copied().unwrap_or(0.0);
                single_pass.insert(scene, SinglePassRecord { center: [c.x, c.y, c.z], radius: instance.world_sphere_radius, tag_distance });
            }
        }
        ReachInstanceOrder { trees, scene_index, lod, flag_mask: if disable_decorator_type { GROUP_DECORATOR_TYPE } else { 0 }, single_pass }
    }

    /// Keep in the single-pass set only the instances every one of whose
    /// opaque two-pass parts (those answering albedo or static lighting)
    /// also answers [`super::level_frame::SINGLE_PASS_FAR`] with a pass on
    /// the mesh's layout, as the executor gathers it: an instance whose
    /// material has no single-pass twin for its lighting, or whose twin did
    /// not build, stays two-pass rather than vanish (the 17:37 regression,
    /// the user's shots 475–477). Run once the scene's materials are made.
    /// Returns (kept, left two-pass).
    pub fn keep_single_pass_capable(&mut self, scene: &Scene) -> (usize, usize) {
        use super::level_frame::{ALBEDO, SINGLE_PASS_FAR, STATIC_LIGHTING};
        use blam_render::render::PassFilter;
        use blam_render::render::render::vertex_kind;
        let before = self.single_pass.len();
        self.single_pass.retain(|&index, _| {
            let Some(instance) = scene.instances.get(index as usize) else { return false };
            let Some(mesh) = scene.meshes.get(instance.mesh.0 as usize) else { return false };
            let layout = mesh.desc.layout_id();
            let kind = vertex_kind(instance.tags);
            mesh.desc.parts.iter().filter(|part| PassFilter::Opaque.admits(part.kind)).all(|part| {
                let Some(material) = scene.materials.get(part.material.0 as usize) else { return true };
                let passes = &material.passes;
                let two_pass = passes.pass(ALBEDO, kind).is_some() || passes.pass(STATIC_LIGHTING, kind).is_some();
                !two_pass || passes.pass(SINGLE_PASS_FAR, kind).is_some_and(|pass| pass.layout == layout)
            })
        });
        (self.single_pass.len(), before - self.single_pass.len())
    }

    /// The instances of `visible` that draw single-pass from `view`
    /// ([`instance_draws_single_pass`] from the camera to each one's world
    /// sphere centre). The decal mark and the scenario instance bit vector
    /// are taken as clear [deviation: neither is ported; forge_halo has no
    /// scenario or preplaced decals].
    pub fn single_pass_instances(&self, view: &View, visible: &VisibleSet) -> std::collections::HashSet<u32> {
        let eye = view.position;
        visible
            .instances
            .iter()
            .filter_map(|&(index, _)| {
                let record = self.single_pass.get(&index)?;
                let c = record.center;
                let d2 = (c[1] - eye[1]) * (c[1] - eye[1]) + (c[0] - eye[0]) * (c[0] - eye[0]) + (c[2] - eye[2]) * (c[2] - eye[2]);
                instance_draws_single_pass(d2, record.radius, record.tag_distance).then_some(index)
            })
            .collect()
    }

    /// `frame`'s stages for `view` with the far instances single-pass (MCC
    /// Reach: the single-pass iterator sets their visible entries' bit 4
    /// before albedo, reach_tag_test `0x140809DC0`; the albedo `0x140809630`
    /// and two-pass `0x140809250` iterators skip them): the far stage and
    /// its faded stages draw exactly the far ones, and the albedo and
    /// static lighting stages (and theirs) draw everything else. A stage
    /// without its own set reads `visible`. Run after the stipple split.
    pub fn split_single_pass(&self, frame: &mut FrameDesc, view: &View, visible: &VisibleSet) {
        use super::level_frame::{ALBEDO, SINGLE_PASS_FAR, STATIC_LIGHTING};
        #[cfg(test)]
        if SINGLE_PASS_OFF.with(std::cell::Cell::get) {
            return;
        }
        let far = self.single_pass_instances(view, visible);
        for stage in &mut frame.stages {
            if !matches!(stage.kind, StageKind::Draw) {
                continue;
            }
            let base = super::stipple::unfade(stage.entry).0;
            let keep_far = if base == SINGLE_PASS_FAR {
                true
            } else if base == ALBEDO || base == STATIC_LIGHTING {
                false
            } else {
                continue;
            };
            if keep_far {
                stage.select.tags = DrawableTags::INSTANCE;
            }
            let held = stage.view.as_ref().and_then(|own| own.visible.clone()).unwrap_or_else(|| visible.clone());
            let filtered = VisibleSet { instances: held.instances.into_iter().filter(|(index, _)| far.contains(index) == keep_far).collect(), objects: held.objects };
            let at = stage.view.as_ref().map_or(*view, |own| own.view);
            let viewport = stage.view.as_ref().and_then(|own| own.viewport);
            stage.view = Some(std::sync::Arc::new(StageView { view: at, visible: Some(filtered), viewport }));
        }
    }

    /// The scene instances `region` collects from `view`, in the game's
    /// order: per visible cluster in walk order, per volume, the groups'
    /// members as the MOPP walk reaches them, each once.
    #[cfg(test)]
    pub fn collect(&self, region: &VisibilityRegion, view: &View) -> Vec<u32> {
        self.collect_by_cluster(region, view).into_iter().map(|(_, index)| index).collect()
    }

    /// [`Self::collect`] with the cluster that collected each instance (BSP,
    /// cluster): the game draws an instance in the visible list of that
    /// cluster (`s_visible_structure_part_iterator_two_pass` walks each
    /// visible cluster's instances, then its structure).
    pub fn collect_by_cluster(&self, region: &VisibilityRegion, view: &View) -> Vec<((u8, u16), u32)> {
        let collector_view = CollectorView { camera: view.position, distance_scale: instance_lod_scale(view, self.lod), flag_mask: self.flag_mask };
        let mut collectors: Vec<(BspIndex, InstanceGroupCollector<'_>)> = self.trees.iter().map(|(bsp, tree)| (*bsp, InstanceGroupCollector::new(tree, collector_view))).collect();
        let mut order = Vec::new();
        for reached in &region.clusters {
            let Some((bsp, collector)) = collectors.iter_mut().find(|(bsp, _)| *bsp == reached.cluster.bsp) else { continue };
            let volumes: Vec<Vec<[f32; 4]>> = region.cluster_volumes(reached).iter().map(|v| v.planes.iter().map(|p| [p.i, p.j, p.k, p.d]).collect()).collect();
            let before = collector.instances.len();
            collector.collect_cluster(reached.cluster.cluster, &volumes);
            let key = (reached.cluster.bsp, reached.cluster.cluster);
            order.extend(collector.instances[before..].iter().filter_map(|&i| self.scene_index.get(&(*bsp, i)).map(|&scene| (key, scene))));
        }
        order
    }

    /// `visible` arranged as the game draws it in static lighting
    /// (`s_visible_structure_part_iterator_two_pass` reach_tag_test
    /// `0x140809250`): per visible cluster in `clusters` (walk order), the
    /// instances that cluster collected (`collected`, from
    /// [`Self::collect_by_cluster`]) in collection order, then the cluster's
    /// structure; then every other entry in its own order (objects, layers,
    /// the sky, instances the walk does not reach). Only what `visible`
    /// holds is kept, with its fade. `DrawOrder::ClusterTwoPass` keys an
    /// instance by the cluster whose structure follows it.
    pub fn arrange(scene: &Scene, visible: &mut VisibleSet, collected: &[((u8, u16), u32)], clusters: &[(u8, u16)]) {
        let fades: HashMap<u32, f32> = visible.instances.iter().copied().collect();
        let instanced = |index: u32| scene.instances.get(index as usize).is_some_and(|i| i.tags.intersects(DrawableTags::INSTANCE) && !i.tags.intersects(DrawableTags::OBJECT));
        let structure = |index: u32| scene.instances.get(index as usize).is_some_and(|i| i.tags.intersects(DrawableTags::STRUCTURE));
        let mut taken: std::collections::HashSet<u32> = std::collections::HashSet::new();
        let mut out: Vec<(u32, f32)> = Vec::with_capacity(visible.instances.len());
        let mut by_cluster: HashMap<(u8, u16), Vec<u32>> = HashMap::new();
        for &(cluster, index) in collected {
            by_cluster.entry(cluster).or_default().push(index);
        }
        let mut structure_of: HashMap<(u8, u16), Vec<u32>> = HashMap::new();
        for &(index, _) in &visible.instances {
            if structure(index)
                && let Some(cluster) = scene.instances[index as usize].cluster
            {
                structure_of.entry(cluster).or_default().push(index);
            }
        }
        for cluster in clusters {
            for &index in by_cluster.get(cluster).into_iter().flatten() {
                if instanced(index)
                    && let Some(&fade) = fades.get(&index)
                    && taken.insert(index)
                {
                    out.push((index, fade));
                }
            }
            for &index in structure_of.get(cluster).into_iter().flatten() {
                if taken.insert(index) {
                    out.push((index, fades[&index]));
                }
            }
        }
        for &(index, fade) in &visible.instances {
            if !taken.contains(&index) {
                out.push((index, fade));
            }
        }
        visible.instances = out;
    }
}

#[cfg(test)]
thread_local! {
    /// Test control: this thread's frames keep every instance two-pass
    /// (the split not run), as before the single-pass port.
    pub static SINGLE_PASS_OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
