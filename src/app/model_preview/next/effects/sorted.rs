//! Materials that put a level's effects and patchy fog into its game's one
//! sorted transparent list.
//!
//! Halo 3, ODST, Reach and Halo 4 queue every particle emitter, beam, light
//! volume, contrail (Halo 4: tracer, light cone) and the patchy fog quad on
//! the same `c_transparency_renderer` as the structure's and objects'
//! transparent parts, each at its own sort point and sort layer, and draw
//! that list once, far to near (Halo 3: Ares `particle_emitter.cpp:486`,
//! `beams.cpp:877`, `light_volumes.cpp:873`, `contrails.cpp:1065`,
//! `render_player_view.cpp:957`; Reach `haloreach_tag_debug.xex` and Halo 4
//! `midnight_tag_debug.xex`: `c_transparency_renderer::add_element`'s
//! callers include `c_particle_emitter::submit`, `c_light_volume::submit`
//! and `c_player_view::queue_patchy_fog`). Drawn in stages of their own
//! before or after that list, every effect lay under patchy fog, or over
//! nearer glass (guardian's man cannon beam, cut wherever the scene behind
//! it was far).
//!
//! - [`SortedEffect`]: an effect's material answering the sorted stage's
//!   entry with its own pass, and no longer its own entry (so a stage left
//!   for other particles, Reach's rain, does not draw it twice).
//! - [`ViewSorted`]: a material sorting `distance` ahead of each view's eye
//!   (`queue_patchy_fog`: the render camera's `position + forward ×
//!   transparent sort distance`), for a quad built once, for another camera.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_sim::render::render_view::View;
use blam_render::rasterizer::ShaderId;
use blam_render::render_methods::render_method_submit::DrawContext;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render_methods::render_method_submit::SortLayer;
use blam_render::render::render_instance::DrawableTags;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_render::render_methods::render_method_submit::MaterialPasses;
use blam_render::render_methods::render_method_submit::PassRef;
use blam_render::render::render_scene::Scene;
use blam_render::render::render_mesh::SortPlane;
use blam_render::render_methods::render_method_submit::StorageData;
use blam_render::render_methods::render_method_submit::VertexKind;

/// An entry mapping: `sorted` (the sorted list's entry) answered with the
/// inner material's `own`; `own` itself answered by nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SortedEntry {
    pub sorted: EntryName,
    pub own: EntryName,
}

impl SortedEntry {
    fn map(self, entry: EntryName) -> Option<EntryName> {
        if entry == self.sorted {
            Some(self.own)
        } else if entry == self.own {
            None
        } else {
            Some(entry)
        }
    }
}

/// An effect's material in a sorted transparent list ([module doc](self)).
/// The list's stage may draw into more targets than the effect's own stage
/// did: the pass writes the first `written` alone (`fs_particle` has one
/// output), leaving the rest as they were.
pub struct SortedEffect {
    pub inner: Arc<dyn MaterialPasses>,
    pub entry: SortedEntry,
    pub written: usize,
}

impl MaterialPasses for SortedEffect {
    fn lod_biases(&self) -> Vec<(String, blam_sim::bitmaps::bitmap_images::LodBias)> {
        self.inner.lod_biases()
    }


    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let mut pass = self.inner.pass(self.entry.map(entry)?, vertex)?;
        if entry == self.entry.sorted {
            for mask in pass.state.write_mask.iter_mut().skip(self.written) {
                *mask = 0;
            }
        }
        Some(pass)
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        self.entry.map(entry).map(|e| self.inner.textures(e)).unwrap_or_default()
    }

    fn uniforms(&self, entry: EntryName) -> Vec<u8> {
        self.entry.map(entry).map(|e| self.inner.uniforms(e)).unwrap_or_default()
    }

    fn merges_instances(&self, entry: EntryName) -> bool {
        self.entry.map(entry).is_none_or(|e| self.inner.merges_instances(e))
    }

    fn draw_block(&self, entry: EntryName, draw: &DrawContext<'_>) -> Option<Vec<u8>> {
        self.inner.draw_block(self.entry.map(entry)?, draw)
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        self.inner.stage(id)
    }

    fn draw_textures(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        self.entry.map(entry).map(|e| self.inner.draw_textures(e, draw)).unwrap_or_default()
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        self.entry.map(entry).map(|e| self.inner.draw_uniforms(e, draw)).unwrap_or_default()
    }

    fn draw_storage(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<StorageData> {
        self.entry.map(entry).map(|e| self.inner.draw_storage(e, draw)).unwrap_or_default()
    }

    fn blend_constant(&self, entry: EntryName) -> Option<[f64; 4]> {
        self.inner.blend_constant(self.entry.map(entry)?)
    }

    fn stencil_reference(&self, entry: EntryName) -> Option<u32> {
        self.inner.stencil_reference(self.entry.map(entry)?)
    }

    fn sort_layer(&self) -> SortLayer {
        self.inner.sort_layer()
    }

    fn sort_offset(&self) -> f32 {
        self.inner.sort_offset()
    }
}

/// Put the materials of `scene`'s instances from `first` on that `admit`
/// (by index and tags) under [`SortedEffect`]; a material is wrapped once.
pub fn sort_effects(scene: &mut Scene, first: u32, entry: SortedEntry, written: usize, admit: impl Fn(u32, DrawableTags) -> bool) {
    let mut wrapped = std::collections::HashSet::new();
    for (index, instance) in scene.instances.iter().enumerate().skip(first as usize) {
        if !admit(index as u32, instance.tags) {
            continue;
        }
        let Some(mesh) = scene.meshes.get(instance.mesh.0 as usize) else { continue };
        for part in &mesh.desc.parts {
            let at = part.material.0 as usize;
            if !wrapped.insert(at) {
                continue;
            }
            if let Some(material) = scene.materials.get_mut(at) {
                material.passes = Arc::new(SortedEffect { inner: Arc::clone(&material.passes), entry, written });
            }
        }
    }
}

/// A material sorting `distance` ahead of the eye of the view
/// [`Self::follow`] last saw, whatever its part's sort point (`point`, the
/// built quad's); with `entry`, answering the sorted list's entry with its
/// own pass ([`SortedEntry`]). The sort key is `−forward · (point − eye) −
/// offset` (`SortKey::new`), so an offset of `distance − forward · (point −
/// eye)` makes it `−distance`: the game's key.
pub struct ViewSorted {
    pub inner: Arc<dyn MaterialPasses>,
    pub point: [f32; 3],
    pub distance: f32,
    pub layer: Option<SortLayer>,
    pub entry: Option<SortedEntry>,
    /// Queued with a plane facing the eye at the sort point, its distance
    /// the radius ([`MaterialPasses::view_sort`]): Halo 3's
    /// `queue_patchy_fog` (MCC `0x18068BFB0`, Ares
    /// `render_player_view.cpp:936`) hands `add_element` the plane
    /// `n = −forward`, `d = n · point`, so the fog takes part in the plane
    /// split; Reach's (MCC `0x18026EFEC`) and Halo 4's patchy fog and
    /// volume fog apply (Sapien `0x140C70460`, the calls for
    /// `0x140C728B0` and `0x140C732F0`) do the same. `false`: a point.
    pub plane: bool,
    /// The view's correction, `f32` bits.
    offset: AtomicU32,
    /// The distance ahead it was last queued at ([`Self::follow_at`]),
    /// `f32` bits.
    followed: AtomicU32,
    /// Whether the element is queued for the view ([`Self::set_shown`]).
    shown: AtomicBool,
}

impl ViewSorted {
    pub fn new(inner: Arc<dyn MaterialPasses>, point: [f32; 3], distance: f32) -> Self {
        ViewSorted { inner, point, distance, layer: None, entry: None, plane: false, offset: AtomicU32::new(0f32.to_bits()), followed: AtomicU32::new(distance.to_bits()), shown: AtomicBool::new(true) }
    }

    /// Whether the view queues the element (Reach's patchy fog draws only
    /// where `render_patchy_fog`'s checks pass): while not, no entry is
    /// answered.
    pub fn set_shown(&self, shown: bool) {
        self.shown.store(shown, Ordering::Relaxed);
    }

    /// Sort as the element queued for `view`: `distance` ahead of its eye.
    pub fn follow(&self, view: &View) {
        self.follow_at(view, self.distance);
    }

    /// Sort `distance` ahead of `view`'s eye (an element whose distance is
    /// the view's own: Halo 4's volume fog at its nearest part).
    pub fn follow_at(&self, view: &View, distance: f32) {
        let ahead: f32 = (0..3).map(|k| view.forward[k] * (self.point[k] - view.position[k])).sum();
        self.offset.store((distance - ahead).to_bits(), Ordering::Relaxed);
        self.followed.store(distance.to_bits(), Ordering::Relaxed);
    }

    fn map(&self, entry: EntryName) -> Option<EntryName> {
        if !self.shown.load(Ordering::Relaxed) {
            return None;
        }
        match self.entry {
            Some(mapping) => mapping.map(entry),
            None => Some(entry),
        }
    }
}

impl MaterialPasses for ViewSorted {
    fn lod_biases(&self) -> Vec<(String, blam_sim::bitmaps::bitmap_images::LodBias)> {
        self.inner.lod_biases()
    }


    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        self.inner.pass(self.map(entry)?, vertex)
    }

    fn textures(&self, entry: EntryName) -> Vec<MaterialTexture> {
        self.map(entry).map(|e| self.inner.textures(e)).unwrap_or_default()
    }

    fn uniforms(&self, entry: EntryName) -> Vec<u8> {
        self.map(entry).map(|e| self.inner.uniforms(e)).unwrap_or_default()
    }

    fn merges_instances(&self, entry: EntryName) -> bool {
        self.map(entry).is_none_or(|e| self.inner.merges_instances(e))
    }

    fn draw_block(&self, entry: EntryName, draw: &DrawContext<'_>) -> Option<Vec<u8>> {
        self.inner.draw_block(self.map(entry)?, draw)
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        self.inner.stage(id)
    }

    fn draw_textures(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        self.map(entry).map(|e| self.inner.draw_textures(e, draw)).unwrap_or_default()
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        self.map(entry).map(|e| self.inner.draw_uniforms(e, draw)).unwrap_or_default()
    }

    fn draw_storage(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<StorageData> {
        self.map(entry).map(|e| self.inner.draw_storage(e, draw)).unwrap_or_default()
    }

    fn blend_constant(&self, entry: EntryName) -> Option<[f64; 4]> {
        self.inner.blend_constant(self.map(entry)?)
    }

    fn stencil_reference(&self, entry: EntryName) -> Option<u32> {
        self.inner.stencil_reference(self.map(entry)?)
    }

    fn sort_layer(&self) -> SortLayer {
        self.layer.unwrap_or_else(|| self.inner.sort_layer())
    }

    fn sort_offset(&self) -> f32 {
        self.inner.sort_offset() + f32::from_bits(self.offset.load(Ordering::Relaxed))
    }

    /// With [`Self::plane`]: the distance it was last queued at ahead of
    /// `view`'s eye, on the plane facing it there, of that radius
    /// (`queue_patchy_fog`'s `far_forward_point` and `fit_plane`).
    fn view_sort(&self, view: &View) -> Option<([f32; 3], SortPlane)> {
        if !self.plane {
            return None;
        }
        let distance = f32::from_bits(self.followed.load(Ordering::Relaxed));
        let point: [f32; 3] = std::array::from_fn(|k| view.position[k] + view.forward[k] * distance);
        let n = view.forward.map(|x| -x);
        let d = (0..3).map(|k| n[k] * point[k]).sum();
        Some((point, SortPlane { plane: [n[0], n[1], n[2], d], radius: distance }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_render::render::render_plain::MATERIAL;
    use blam_render::render::render_plain::PlainMaterial;

    struct Answers(EntryName);

    impl MaterialPasses for Answers {
        fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
            (entry == self.0).then(|| PlainMaterial::new([1.0; 4]).pass(MATERIAL, vertex)).flatten()
        }
    }

    const SORTED: EntryName = EntryName("sorted");
    const OWN: EntryName = EntryName("own");

    /// The sorted entry draws the inner material's own pass, writing only
    /// its first target; the own entry is answered by nothing, so a stage
    /// left over for it draws the effect no second time. The control, the
    /// bare material, answers its own entry and not the sorted list's.
    #[test]
    fn a_sorted_effect_answers_the_list_and_not_its_own_stage() {
        let inner: Arc<dyn MaterialPasses> = Arc::new(Answers(OWN));
        assert!(inner.pass(OWN, VertexKind::World).is_some() && inner.pass(SORTED, VertexKind::World).is_none(), "the control");
        let sorted = SortedEffect { inner: Arc::clone(&inner), entry: SortedEntry { sorted: SORTED, own: OWN }, written: 1 };
        let pass = sorted.pass(SORTED, VertexKind::World).expect("the list's entry");
        assert_eq!(pass.state.write_mask[0], inner.pass(OWN, VertexKind::World).expect("own").state.write_mask[0]);
        assert!(pass.state.write_mask[1..].iter().all(|&m| m == 0));
        assert!(sorted.pass(OWN, VertexKind::World).is_none(), "not twice");
    }

    /// A transparent sort bias of −30 at 120 ahead, nearer than patchy
    /// fog's 100 by key (`z_sort` −90 against −100), still lies behind the
    /// plane the engine queues the fog with (`queue_patchy_fog`'s
    /// `fit_plane`, radius `Transparent sort distance`), so the plane split
    /// draws it before the fog. The control: the fog queued as a point
    /// (`plane` false) draws before the biased element.
    #[test]
    fn patchy_fog_queued_with_its_plane_takes_part_in_the_split() {
        use blam_sim::camera::flying_camera::FlyingCamera;
        use blam_render::render::render_mesh::PartKind;
        use blam_sim::math::bounds::scale_translation;
        use blam_render::render_methods::render_method_submit::MaterialEntry;
        use blam_render::render_methods::render_method_submit::MaterialId;
        use blam_render::render::render_stages::DrawOrder;
        use blam_render::render::render_stages::PassFilter;
        use blam_render::render::render_stages::Select;
        use blam_render::render::render_stages::StageKind;
        use blam_render::render::render_stages::TargetFormats;
        use blam_render::render::render_stages::TargetSet;
        use blam_render::render::render::plan_frame;
        use blam_render::render::render::tests::cube;
        use blam_render::render::render::tests::place;
        use blam_render::render::FrameDesc;
        use blam_render::render::StageDesc;
        use blam_render::render::TargetRef;
        use blam_render::render::render_plain as plain;
        use blam_render::render::render_visibility::VisibleSet;
        struct Biased(f32);
        impl MaterialPasses for Biased {
            fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
                PlainMaterial::new([1.0; 4]).pass(entry, vertex)
            }
            fn sort_offset(&self) -> f32 {
                self.0
            }
        }
        let view = FlyingCamera { fov_y: 1.2, speed: 1.0, ..FlyingCamera::default() }.view([256, 144]);
        let order = |plane: bool| -> Vec<u32> {
            let mut fog = ViewSorted::new(Arc::new(PlainMaterial::new([1.0; 4])), [0.0; 3], 100.0);
            fog.plane = plane;
            fog.follow(&view);
            let scene = Scene {
                materials: vec![MaterialEntry { passes: Arc::new(fog) }, MaterialEntry { passes: Arc::new(Biased(-30.0)) }],
                meshes: vec![cube(MaterialId(0), PartKind::Transparent, 1.0), cube(MaterialId(1), PartKind::Transparent, 1.0)],
                instances: vec![place(0, scale_translation(1.0, [0.0; 3]), 0), place(1, scale_translation(1.0, [120.0, 0.0, 0.0]), 1)],
                ..Default::default()
            };
            let stage = StageDesc {
                name: "transparents",
                kind: StageKind::Draw,
                targets: TargetSet { color: vec![TargetRef::Hdr], depth: Some(TargetRef::Depth), inputs: Vec::new() },
                select: Select { tags: DrawableTags::ALL, pass: PassFilter::Transparent },
                entry: plain::MATERIAL,
                order: DrawOrder::BackToFront,
                state_override: Some(plain::transparent_state()),
                ..StageDesc::default()
            };
            let frame = FrameDesc { stages: vec![stage], ..FrameDesc::default() };
            let visible = VisibleSet { instances: vec![(0, 1.0), (1, 1.0)], objects: Vec::new() };
            let plan = plan_frame(&frame, &scene, &visible, &view, &TargetFormats::scene(&FrameDesc::default()));
            (0..plan.record_count()).map(|r| plan.record_instance(r)).collect()
        };
        assert_eq!(order(true), vec![1, 0], "behind the fog's plane, the biased element draws first");
        assert_eq!(order(false), vec![0, 1], "the control: as a point the fog sorts by key alone");
    }

    /// The queued plane sits at the distance the element was last queued
    /// at (Halo 4's volume fog: its nearest part, `follow_at`), facing the
    /// eye, that distance its radius. The control: without `plane` the
    /// element has no queued place and sorts from its part.
    #[test]
    fn the_queued_plane_follows_the_last_distance() {
        use blam_sim::camera::flying_camera::FlyingCamera;
        let view = FlyingCamera { fov_y: 1.2, speed: 1.0, ..FlyingCamera::default() }.view([256, 144]);
        let mut fog = ViewSorted::new(Arc::new(PlainMaterial::new([1.0; 4])), [0.0; 3], 0.0);
        assert!(fog.view_sort(&view).is_none(), "the control: a point");
        fog.plane = true;
        fog.follow_at(&view, 37.5);
        let (point, plane) = fog.view_sort(&view).expect("queued with a plane");
        let ahead: f32 = (0..3).map(|k| view.forward[k] * (point[k] - view.position[k])).sum();
        assert!((ahead - 37.5).abs() < 1e-4, "{ahead}");
        assert_eq!(plane.radius, 37.5);
        let n = [plane.plane[0], plane.plane[1], plane.plane[2]];
        assert!((0..3).all(|k| (n[k] + view.forward[k]).abs() < 1e-6), "facing the eye: {n:?}");
        let on: f32 = (0..3).map(|k| n[k] * point[k]).sum::<f32>() - plane.plane[3];
        assert!(on.abs() < 1e-4, "the point is on its plane: {on}");
    }
}
