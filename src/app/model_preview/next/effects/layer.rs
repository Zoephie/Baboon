//! Particle sets in a scene, and the stage that draws them.
//!
//! The scene a level view draws is immutable (the host holds an
//! `Arc<LevelScene>`), and the GL preview builds its quads from the view
//! each frame (billboards face it). So [`EffectsLayer::attach`] gives each
//! system of each set a placeholder mesh of as many indices as the system
//! can draw, one instance tagged [`PARTICLES`] (transparent, at the
//! identity: the corners are world space) and one material, and the material
//! asks the set's [`SetFeed`] for the draw's corners, which builds every
//! system's quads once per view (`ParticleSet::quads`) and keeps them while
//! the view holds.
//!
//! Each part sorts from its system's place with its sort bias as the offset
//! ([`ParticleSet::sort_place`]), so the executor's back-to-front order
//! (`c_transparency_renderer`'s layer then `z_sort`) is the GL preview's
//! sorted sprite queue (`SpriteQueue`, by `ParticleField::distance`).
//!
//! A game frame adds [`particle_stage`] where its transparents draw (Halo 3:
//! after the transparents, into the lit target, before the composite), and
//! adds [`EffectsLayer::instances`] to its visible set (a set that follows
//! the camera has no fixed bounds to cull by).
//!
//! Distortion systems (W3) are attached like the rest: their materials
//! answer only the distortion entry, so the particle stage skips them and
//! the distortion stage ([`super::distortion`]) draws them
//! ([`LayerCounts::distortions`] says whether a frame needs that stage).
//! Halo 2's frame distortion draws through the particle stage when the frame
//! gives the layer a copy of the frame ([`EffectsLayer::attach_reading`]).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use super::material::{CornerFeed, MaterialFeed, ParticleMaterial, distorts, left_out};
use super::shader::{PARTICLE_ENTRY, pack_corners, particle_layout};
use super::systems::{ParticleSet, SystemQuads};
use blam_sim::render::render_view::view_frame_of;
use blam_sim::render::render_view::View;
use blam_sim::render::render_view::ViewFrame;
use blam_sim::math::bounds::Aabb;
use blam_sim::math::bounds::IDENTITY_TRANSFORM;
use blam_sim::math::bounds::cross;
use blam_sim::math::bounds::normalize;
use blam_render::render::render_instance::DrawableTags;
use blam_sim::visibility::visibility_collection::FadeRange;
use blam_render::render::render_instance::Instance;
use blam_render::render::render_instance::InstanceLighting;
use blam_render::render::render_instance::PickId;
use blam_render::render_methods::render_method_submit::MaterialEntry;
use blam_render::render_methods::render_method_submit::StorageData;
use blam_render::render::render_mesh::MeshDesc;
use blam_render::render::render_mesh::MeshEntry;
use blam_render::render::render_mesh::MeshPart;
use blam_render::render::render_mesh::PartKind;
use blam_render::render::render_mesh::SortPoint;
use blam_render::render_methods::render_method_submit::MaterialId;
use blam_render::render::render_scene::Scene;
use blam_render::render::render_stages::DrawOrder;
use blam_render::render::render_stages::PassFilter;
use blam_render::render::render_stages::Select;
use blam_render::render::render_stages::StageDesc;
use blam_render::render::render_stages::StageKind;
use blam_render::render::render_stages::TargetRef;
use blam_render::render::render_stages::TargetSet;
use blam_sim::effects::particles::ParticleCorner;
use blam_sim::sky_atm::atmosphere::AtmosphereConstants;

/// The particles' drawable tag ([`DrawableTags::PARTICLES`]).
pub const PARTICLES: DrawableTags = DrawableTags::PARTICLES;

/// The stage that draws the particles into `color`, tested against `depth`,
/// which the soft fade reads (so the depth is attached read only), far to
/// near within each sort layer.
pub fn particle_stage(color: TargetRef, depth: TargetRef) -> StageDesc {
    StageDesc {
        name: "particles",
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![color], depth: Some(depth), inputs: Vec::new() },
        clear: None,
        select: Select { tags: PARTICLES, pass: PassFilter::Transparent },
        entry: PARTICLE_ENTRY,
        order: DrawOrder::BackToFront,
        depth_read_only: true,
        ..StageDesc::default()
    }
}

/// How many corners a part draws at most, for `corners` drawn when it was
/// attached: twice as many (a view can bring particles out of the near
/// fade), in whole triangles, at least one quad. A part with none at all
/// draws none.
pub fn corner_capacity(corners: usize) -> u32 {
    if corners == 0 {
        return 0;
    }
    ((corners * 2).max(6).div_ceil(3) * 3) as u32
}

/// A part's placeholder mesh: `capacity` indices over as many unread
/// floats, one transparent part of `material` sorting from `sort`, bounded
/// by `bounds` (none when it draws nothing).
pub(in crate::app::model_preview) fn placeholder_mesh(capacity: u32, material: MaterialId, sort: [f32; 3], bounds: Aabb) -> MeshDesc {
    let parts = if capacity >= 3 {
        vec![MeshPart { index_start: 0, index_count: capacity, material, kind: PartKind::Transparent, sort: Some(SortPoint { position: sort, farther: 0.0, plane: None }) }]
    } else {
        Vec::new()
    };
    MeshDesc {
        layout: particle_layout(),
        vertices: Arc::from(vec![0u8; capacity as usize * 4]),
        indices: Arc::from((0..capacity).collect::<Vec<u32>>()),
        parts,
        streams: Vec::new(),
        bounds,
    }
}

/// Where a part's corners can reach: their box grown by the longest edge of
/// any of their triangles (a billboard turns about its centre), or the point
/// `rest` with none.
pub(in crate::app::model_preview) fn reach_of(corners: &[ParticleCorner], rest: [f32; 3]) -> Aabb {
    if corners.is_empty() {
        return Aabb { min: rest, max: rest };
    }
    let mut longest = 0.0f32;
    for triangle in corners.as_chunks::<3>().0 {
        for (a, b) in [(0, 1), (1, 2), (2, 0)] {
            let edge: f32 = (0..3).map(|k| (triangle[a].place[k] - triangle[b].place[k]).powi(2)).sum::<f32>().sqrt();
            longest = longest.max(edge);
        }
    }
    let boxed = Aabb::from_points(corners.iter().map(|corner| corner.place));
    Aabb { min: boxed.min.map(|v| v - longest), max: boxed.max.map(|v| v + longest) }
}

/// One scene instance of a part: the placeholder mesh and the instance,
/// tagged [`PARTICLES`] in `cluster`.
pub(in crate::app::model_preview) fn add_part(scene: &mut Scene, mesh: MeshDesc, cluster: Option<(u8, u16)>) -> u32 {
    scene.meshes.push(MeshEntry { desc: mesh });
    let mesh = blam_render::render::render_mesh::MeshId(scene.meshes.len() as u32 - 1);
    scene.instances.push(Instance {
        mesh,
        transform: IDENTITY_TRANSFORM,
        lighting: InstanceLighting::None,
        cubemap: None,
        fade: FadeRange::default(),
        cluster,
        tags: PARTICLES,
        pick: PickId::NONE,
    });
    scene.instances.len() as u32 - 1
}

/// Six views of `origin`, each from six units off along one axis, looking
/// at it.
fn probe_frames(origin: [f32; 3]) -> Vec<ViewFrame> {
    let axes = [[1.0, 0.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0, -1.0]];
    axes.iter()
        .map(|&forward: &[f32; 3]| {
            let lift = if forward[2].abs() > 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 0.0, 1.0] };
            let right = normalize(cross(forward, lift));
            let up = cross(right, forward);
            ViewFrame { eye: std::array::from_fn(|k| origin[k] - forward[k] * 6.0), forward, right, up }
        })
        .collect()
}

/// Whether `a` and `b` look from the same place the same way: a set's quads
/// follow the view's frame alone, not its size (the distortion stage draws
/// from the frame's view at half its size, which builds nothing again).
fn same_frame(a: &View, b: &View) -> bool {
    View { size: [0, 0], ..*a } == View { size: [0, 0], ..*b }
}

/// A set's corners for the views it is drawn from (module doc).
pub struct SetFeed {
    state: Mutex<FeedState>,
}

struct FeedState {
    set: ParticleSet,
    view: Option<View>,
    parts: Vec<StorageData>,
    /// Corners and triangles at the last view.
    counts: (usize, usize),
}

impl SetFeed {
    pub(in crate::app::model_preview) fn new(set: ParticleSet) -> Self {
        Self { state: Mutex::new(FeedState { set, view: None, parts: Vec::new(), counts: (0, 0) }) }
    }

    /// The set's quads for `view`, kept for the next ask from the same view.
    fn refresh(state: &mut FeedState, view: &View) {
        if state.view.as_ref().is_some_and(|last| same_frame(last, view)) {
            return;
        }
        let frame = view_frame_of(view);
        if state.set.follows_camera {
            state.set.follow_camera(view);
        }
        let quads = state.set.quads(&frame);
        state.counts = (quads.len(), quads.iter().map(|q| q.corners.len() / 3).sum());
        state.parts = quads.iter().map(|q| StorageData::new(Arc::from(pack_corners(&q.corners)))).collect();
        state.view = Some(*view);
    }

    /// Run `with` on the set.
    pub(in crate::app::model_preview) fn with_set<R>(&self, with: impl FnOnce(&mut ParticleSet) -> R) -> R {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        with(&mut state.set)
    }

    /// Run the set to `time` seen from `eye` (world space) and drop the
    /// quads kept for the last view, so the next view builds them again (the
    /// live level clock, `debug_frame::advance_level`). A time the set is
    /// already at changes nothing.
    pub(in crate::app::model_preview) fn advance_to(&self, time: f32, eye: [f32; 3]) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if state.set.time() == time {
            return;
        }
        state.set.advance_to(time, eye);
        state.view = None;
    }

    /// Every feed's set run to `time` together with `heap` (Reach, Halo 4:
    /// [`advance_sets_lockstep`](super::systems::advance_sets_lockstep)),
    /// their kept quads dropped: the live clock's lockstep.
    pub(in crate::app::model_preview) fn advance_together(feeds: &[Arc<SetFeed>], heap: &blam_sim::effects::particles::collision_heap::CollisionHeap, time: f32, view: &View) {
        let mut states: Vec<_> = feeds.iter().map(|feed| feed.state.lock().unwrap_or_else(PoisonError::into_inner)).collect();
        if states.iter().all(|state| state.set.time() == time) {
            return;
        }
        let mut sets: Vec<&mut ParticleSet> = states.iter_mut().map(|state| &mut state.set).collect();
        super::systems::advance_sets_lockstep(&mut sets, heap, time, view, Some(view.position));
        for state in &mut states {
            state.view = None;
        }
    }

    /// Draw the set through the view's atmosphere constants (its fogging
    /// systems') and at the view's exposure (`v_exposure.x`,
    /// `V_ILLUM_EXPOSURE`), dropping the quads kept when either changes.
    pub(in crate::app::model_preview) fn set_view_terms(&self, atmosphere: Option<AtmosphereConstants>, exposure: Option<[f32; 2]>) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if state.set.atmosphere != atmosphere || state.set.exposure != exposure {
            state.set.atmosphere = atmosphere;
            state.set.exposure = exposure;
            state.view = None;
        }
    }

    /// Reach's particle fog for the view to come
    /// ([`ParticleSet::reach_fog`]).
    pub(in crate::app::model_preview) fn set_reach_fog(&self, fog: Option<super::shader::ReachParticleFog>) {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).set.reach_fog = fog;
    }

    /// Halo 2's particle fog for the view to come
    /// ([`ParticleSet::h2_fog`](super::systems::ParticleSet)).
    pub(in crate::app::model_preview) fn set_h2_fog(&self, fog: Option<super::shader::H2ParticleFog>) {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).set.h2_fog = fog;
    }

}

impl CornerFeed for SetFeed {
    fn corners(&self, part: usize, view: &View) -> StorageData {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        Self::refresh(&mut state, view);
        state.parts.get(part).cloned().unwrap_or_else(|| StorageData::new(Arc::from(Vec::new())))
    }

    fn illum_exposure(&self) -> Option<f32> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).set.exposure.map(|[_, illum]| illum)
    }

    fn reach_fog(&self) -> Option<super::shader::ReachParticleFog> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).set.reach_fog
    }

    fn h2_fog(&self) -> Option<super::shader::H2ParticleFog> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).set.h2_fog
    }
}

/// What a layer attached.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LayerCounts {
    pub sets: usize,
    pub systems: usize,
    /// Systems drawn (with corners when attached).
    pub drawn: usize,
    /// Triangles when attached.
    pub triangles: usize,
    /// Drawn systems that bend the scene (gen3 distortion): a frame with
    /// any adds the distortion stages.
    pub distortions: usize,
}

/// Particle sets in a scene (module doc).
pub struct EffectsLayer {
    pub feeds: Vec<Arc<SetFeed>>,
    /// Scene instances of the drawn systems.
    instances: Vec<u32>,
    /// Per set, the scene instances of its drawn systems.
    set_instances: Vec<Vec<u32>>,
    /// Per set, which of its systems each of those instances draws.
    set_systems: Vec<Vec<usize>>,
    /// What was left out, and why.
    pub notes: Vec<String>,
    pub counts: LayerCounts,
}

impl EffectsLayer {
    /// `sets` into `scene`, sized and sorted from `view` (the load's
    /// camera), their soft fade reading `depth` (`None` for a game with no
    /// depth copy: Halo 2).
    pub fn attach(sets: Vec<ParticleSet>, scene: &mut Scene, view: &View, depth: Option<TargetRef>) -> Self {
        Self::attach_reading(sets, scene, view, depth, None)
    }

    /// [`Self::attach`], Halo 2's frame distortions reading `frame_copy`
    /// (a copy of the frame the frame makes before its particle stage:
    /// `GLOBAL particle distortion`); without one they are left out.
    pub fn attach_reading(sets: Vec<ParticleSet>, scene: &mut Scene, view: &View, depth: Option<TargetRef>, frame_copy: Option<TargetRef>) -> Self {
        Self::attach_with(sets, scene, view, (depth, frame_copy, None))
    }

    /// [`Self::attach_reading`], Reach's fogging looks reading `fog_table`
    /// (the level's fog table target) for their particle fog.
    pub fn attach_with(sets: Vec<ParticleSet>, scene: &mut Scene, view: &View, (depth, frame_copy, fog_table): (Option<TargetRef>, Option<TargetRef>, Option<TargetRef>)) -> Self {
        let frame = view_frame_of(view);
        let mut layer = Self { feeds: Vec::with_capacity(sets.len()), instances: Vec::new(), set_instances: Vec::new(), set_systems: Vec::new(), notes: Vec::new(), counts: LayerCounts::default() };
        let mut left: HashMap<&'static str, usize> = HashMap::new();
        let mut own = 0usize;
        for mut set in sets {
            layer.counts.sets += 1;
            if set.follows_camera {
                set.follow_camera(view);
            }
            let quads: Vec<SystemQuads> = set.quads(&frame);
            // What each system can draw: the most corners it shows from the
            // load's view or from six units off its set along each axis,
            // looking at it (a particle behind a view, or inside its near
            // fade, gives none there).
            let mut most: Vec<usize> = quads.iter().map(|q| q.corners.len()).collect();
            for probe in probe_frames(set.origin()) {
                for q in set.quads(&probe) {
                    if let Some(count) = most.get_mut(q.system) {
                        *count = (*count).max(q.corners.len());
                    }
                }
            }
            // A burst between passes when the layer is built (the still)
            // shows nothing from any probe: room for what its emitters can
            // make at once (`ParticleField::corner_bound`). A child run's
            // instances are not counted there and keep what was seen.
            for (index, count) in most.iter_mut().enumerate() {
                if let Some(system) = set.systems().get(index) {
                    *count = (*count).max(blam_sim::effects::particles::ParticleField::corner_bound(system));
                }
            }
            // A camera-attached set's particles come round in front of any
            // view (its tile): room for every one it holds.
            if set.follows_camera {
                for (index, count) in most.iter_mut().enumerate() {
                    *count = (*count).max(set.particle_count(index) * 6);
                }
            }
            let looks = set.looks();
            let places: Vec<([f32; 3], f32)> = (0..set.len()).map(|index| set.sort_place(index)).collect();
            let (lighting, stops, origin) = (set.lighting, set.stops, set.origin());
            let feed = Arc::new(SetFeed::new(set));
            let mut own_instances = Vec::new();
            let mut own_systems = Vec::new();
            for (quad, (look, (place, offset))) in quads.iter().zip(looks.into_iter().zip(places)) {
                layer.counts.systems += 1;
                if feed.with_set(|set| set.own_material(quad.system)) {
                    own += 1;
                    continue;
                }
                if let Some(why) = left_out(&look, frame_copy.is_some()) {
                    *left.entry(why).or_default() += 1;
                    continue;
                }
                let capacity = corner_capacity(most.get(quad.system).copied().unwrap_or(0));
                if capacity == 0 {
                    continue;
                }
                layer.counts.drawn += 1;
                layer.counts.triangles += most.get(quad.system).copied().unwrap_or(0) / 3;
                if distorts(&look) {
                    layer.counts.distortions += 1;
                }
                let fed = MaterialFeed { feed: Arc::clone(&feed) as Arc<dyn CornerFeed>, part: quad.system, sort_offset: offset };
                let mut material = ParticleMaterial::new(look, lighting, stops, depth, fed);
                if let Some(copy) = frame_copy {
                    material = material.reading_frame(copy);
                }
                if let Some(table) = fog_table {
                    material = material.reading_fog_table(table);
                }
                scene.materials.push(MaterialEntry { passes: Arc::new(material) });
                let material = MaterialId(scene.materials.len() as u32 - 1);
                let mesh = placeholder_mesh(capacity, material, place, reach_of(&quad.corners, origin));
                let instance = add_part(scene, mesh, None);
                layer.instances.push(instance);
                own_instances.push(instance);
                own_systems.push(quad.system);
            }
            layer.feeds.push(feed);
            layer.set_instances.push(own_instances);
            layer.set_systems.push(own_systems);
        }
        if own > 0 {
            layer.notes.push(format!("{own} particle systems draw through a material of their own (Halo 4: halo4_material)"));
        }
        for (why, count) in left {
            layer.notes.push(format!("{count} particle systems left out: {why}"));
        }
        layer
    }

    /// Set `set`'s scene instances (in the order the sets were given).
    pub fn instances_of(&self, set: usize) -> &[u32] {
        self.set_instances.get(set).map(Vec::as_slice).unwrap_or_default()
    }

    /// Set `set`'s systems, one for each of [`Self::instances_of`].
    pub fn systems_of(&self, set: usize) -> &[usize] {
        self.set_systems.get(set).map(Vec::as_slice).unwrap_or_default()
    }

    /// The layer's instances, whole (fade 1), for a frame's visible set.
    pub fn instances(&self) -> Vec<(u32, f32)> {
        self.instances.iter().map(|&instance| (instance, 1.0)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::render::render_blend::Gen3Blend;
    use blam_sim::camera::flying_camera::FlyingCamera;
    use blam_render::render::render_visibility::VisibleSet;
    use blam_render::render_methods::render_method_submit::MaterialPasses;
    use blam_render::render::FrameDesc;
    use blam_render::render::render_stages::TargetFormats;
    use blam_render::render::render::plan_frame;
    use blam_sim::effects::particles::SpriteShader;
    use blam_tags::math::RealPoint3d;

    /// Room for twice the corners, in whole triangles; none for none.
    #[test]
    fn capacity_is_whole_triangles_with_room() {
        assert_eq!(corner_capacity(0), 0);
        assert_eq!(corner_capacity(3), 6);
        assert_eq!(corner_capacity(6), 12);
        assert_eq!(corner_capacity(7), 15);
    }

    /// A placeholder is one transparent part over its capacity, in the
    /// particle layout; no capacity is no part.
    #[test]
    fn a_placeholder_is_one_transparent_part() {
        let bounds = Aabb { min: [0.0; 3], max: [1.0; 3] };
        let mesh = placeholder_mesh(12, MaterialId(3), [1.0, 2.0, 3.0], bounds);
        assert_eq!(mesh.parts.len(), 1);
        assert_eq!((mesh.parts[0].index_count, mesh.parts[0].kind, mesh.parts[0].material), (12, PartKind::Transparent, MaterialId(3)));
        assert_eq!(mesh.parts[0].sort.map(|s| s.position), Some([1.0, 2.0, 3.0]));
        assert_eq!((mesh.vertices.len(), mesh.indices.len()), (48, 12));
        assert_eq!(mesh.layout, particle_layout());
        assert!(placeholder_mesh(0, MaterialId(3), [0.0; 3], bounds).parts.is_empty());
    }

    /// A billboard's reach covers it turned: its box grown by its longest edge.
    #[test]
    fn a_parts_reach_covers_its_quads_turned() {
        let corner = |y: f32, z: f32| ParticleCorner { place: [5.0, y, z], ..ParticleCorner::default() };
        let quad = [corner(-1.0, -1.0), corner(1.0, -1.0), corner(1.0, 1.0)];
        let reach = reach_of(&quad, [0.0; 3]);
        let longest = 8f32.sqrt();
        assert!((reach.min[0] - (5.0 - longest)).abs() < 1e-5 && (reach.max[1] - (1.0 + longest)).abs() < 1e-5);
        let rest = reach_of(&[], [7.0, 8.0, 9.0]);
        assert_eq!((rest.min, rest.max), ([7.0, 8.0, 9.0], [7.0, 8.0, 9.0]));
    }

    /// A view at another size is the same frame (the quads are kept); a
    /// view moved or turned is not (the control).
    #[test]
    fn a_view_at_another_size_keeps_the_quads() {
        let camera = FlyingCamera { position: RealPoint3d { x: 1.0, y: 2.0, z: 3.0 }, yaw: 0.4, pitch: 0.1, fov_y: 1.0, speed: 1.0 };
        let view = camera.view([640, 360]);
        assert!(same_frame(&view, &View { size: [320, 180], ..view }));
        assert!(!same_frame(&view, &FlyingCamera { yaw: 0.5, ..camera }.view([640, 360])));
        let mut moved = view;
        moved.position[0] += 1.0;
        assert!(!same_frame(&view, &moved));
    }

    struct Fixed;

    impl CornerFeed for Fixed {
        fn corners(&self, part: usize, view: &View) -> StorageData {
            let _ = (part, view);
            StorageData::new(Arc::from(Vec::new()))
        }
    }

    /// The stage draws only the particles' transparent parts with their
    /// entry, far to near by the point each part sorts from, a sort bias
    /// (the offset) moving a part as if it were that much farther; a stage
    /// selecting another tag draws neither; the read-only depth is written
    /// by none.
    #[test]
    fn the_stage_draws_particles_far_to_near_by_their_sort_points() {
        let view = FlyingCamera { position: RealPoint3d { x: 0.0, y: 0.0, z: 0.0 }, yaw: 0.0, pitch: 0.0, fov_y: 1.0, speed: 1.0 }.view([320, 240]);
        let frame = view_frame_of(&view);
        let ahead = |d: f32| std::array::from_fn::<f32, 3, _>(|k| frame.eye[k] + frame.forward[k] * d);
        let plan = |parts: [(f32, f32); 2]| {
            let mut scene = Scene::default();
            for (distance, offset) in parts {
                let fed = MaterialFeed { feed: Arc::new(Fixed), part: 0, sort_offset: offset };
                let material = ParticleMaterial::new(Arc::new(SpriteShader::plain(Gen3Blend::Additive)), [[0.0; 4]; 10], 0.0, Some(TargetRef::Depth), fed);
                assert!(material.pass(PARTICLE_ENTRY, blam_render::render_methods::render_method_submit::VertexKind::World).is_some());
                scene.materials.push(MaterialEntry { passes: Arc::new(material) });
                let id = MaterialId(scene.materials.len() as u32 - 1);
                let bounds = Aabb { min: ahead(distance), max: ahead(distance) };
                add_part(&mut scene, placeholder_mesh(6, id, ahead(distance), bounds), None);
            }
            let desc = FrameDesc { targets: Vec::new(), stages: vec![particle_stage(TargetRef::Hdr, TargetRef::Depth)], shaders: Vec::new() };
            let vis = VisibleSet { instances: vec![(0, 1.0), (1, 1.0)], objects: Vec::new() };
            let planned = plan_frame(&desc, &scene, &vis, &view, &TargetFormats::scene(&desc));
            assert!(planned.stages[0].batches.iter().all(|b| !b.key.state.depth_write), "the read-only stage writes no depth");
            let mut other = desc;
            other.stages[0].select.tags = DrawableTags::OBJECT;
            assert!(plan_frame(&other, &scene, &vis, &view, &TargetFormats::scene(&other)).stages[0].batches.is_empty());
            planned.stages[0].batches.iter().map(|b| b.instance).collect::<Vec<u32>>()
        };
        assert_eq!(plan([(10.0, 0.0), (20.0, 0.0)]), vec![1, 0], "the farther first");
        assert_eq!(plan([(20.0, 0.0), (10.0, 0.0)]), vec![0, 1]);
        // A sort bias of 15 (offset 15) sorts the nearer as at 25.
        assert_eq!(plan([(10.0, 15.0), (20.0, 0.0)]), vec![0, 1], "the offset moves it back");
    }
}
