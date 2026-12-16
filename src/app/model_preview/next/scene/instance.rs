//! Instances of meshes: structure, instanced geometry, sky, decals, water,
//! decorators; and the games' fade rules. Owned by B-2.

use blam_sim::math::bounds::BoundingSphere;
use blam_sim::math::bounds::length;
use blam_sim::math::bounds::sub;
use super::mesh::MeshId;
use blam_sim::render::render_view::View;

/// What picking names: the kind in the top four bits, the index below.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct PickId(pub u32);

/// What a [`PickId`] names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Picked {
    Nothing,
    Instance(u32),
    Object(u32),
    Other(u8, u32),
}

impl PickId {
    pub const NONE: PickId = PickId(0);
    const INDEX_BITS: u32 = 28;
    const INDEX_MASK: u32 = (1 << Self::INDEX_BITS) - 1;

    /// `kind` (1..=15) and `index` (below 2^28).
    pub const fn new(kind: u8, index: u32) -> PickId {
        PickId(((kind as u32) << Self::INDEX_BITS) | (index & Self::INDEX_MASK))
    }

    pub const fn instance(index: u32) -> PickId {
        Self::new(1, index)
    }

    pub const fn object(index: u32) -> PickId {
        Self::new(2, index)
    }

    pub fn decode(self) -> Picked {
        let index = self.0 & Self::INDEX_MASK;
        match self.0 >> Self::INDEX_BITS {
            0 => Picked::Nothing,
            1 => Picked::Instance(index),
            2 => Picked::Object(index),
            kind => Picked::Other(kind as u8, index),
        }
    }
}

/// What kind of drawable an instance is, for stage selection.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct DrawableTags(pub u32);

impl DrawableTags {
    pub const STRUCTURE: DrawableTags = DrawableTags(1 << 0);
    pub const INSTANCE: DrawableTags = DrawableTags(1 << 1);
    pub const SKY: DrawableTags = DrawableTags(1 << 2);
    pub const OBJECT: DrawableTags = DrawableTags(1 << 3);
    pub const DECAL: DrawableTags = DrawableTags(1 << 4);
    pub const WATER: DrawableTags = DrawableTags(1 << 5);
    pub const DECORATOR: DrawableTags = DrawableTags(1 << 6);
    /// Decals drawn after static lighting (`halo3_decal_post_lighting`),
    /// apart from those [`Self::DECAL`] draws into the albedo (B-8).
    pub const DECAL_LIT: DrawableTags = DrawableTags(1 << 7);
    /// Patchy fog's sheets, drawn in the transparents' sort (B-8).
    pub const PATCHY_FOG: DrawableTags = DrawableTags(1 << 8);
    /// Caster mirrors, drawn only by shadow-generate stages (B-7). A rig bit.
    pub const SHADOW_CASTER: DrawableTags = DrawableTags(1 << 9);
    /// Shadow boxes, drawn only by shadow-apply stages (B-7). A rig bit.
    pub const SHADOW_VOLUME: DrawableTags = DrawableTags(1 << 10);
    /// Expensive lights' volumes (B-7). A rig bit.
    pub const LIGHT_VOLUME: DrawableTags = DrawableTags(1 << 11);
    /// Flare quads (B-7). A rig bit.
    pub const FLARE: DrawableTags = DrawableTags(1 << 12);
    /// Halo 3's bump-modulating post-albedo decals' second draw (B-8).
    /// It was `1 << 9` beside the caster mirrors' `1 << 9`, so the decal
    /// bump stage gathered every mirror; every bit is named here now.
    pub const DECAL_BUMP: DrawableTags = DrawableTags(1 << 13);
    /// Halo 4's shadow apply boxes: only the apply stage selects it
    /// (`games/halo4/shadows.rs`, with [`Self::SHADOW_VOLUME`]).
    pub const H4_SHADOW_BOX: DrawableTags = DrawableTags(1 << 14);
    /// Halo 4's object shadow mirrors: only the generate stage selects it
    /// (`games/halo4/shadows.rs`, with [`Self::SHADOW_CASTER`]).
    pub const H4_SHADOW_MIRROR: DrawableTags = DrawableTags(1 << 15);
    /// Particle quads (FX): effect scenery, weather and flock particles.
    pub const PARTICLES: DrawableTags = DrawableTags(1 << 16);
    /// The plain look's model batches (`stages/plain_object.rs`).
    pub const PLAIN_MODEL: DrawableTags = DrawableTags(1 << 17);
    /// Halo CE's detail objects: drawn only by their own stage
    /// (`games/halo_ce/detail_objects.rs`).
    pub const CE_DETAIL_OBJECT: DrawableTags = DrawableTags(1 << 18);
    /// The plain look's collision and physics batches drawn over the model.
    pub const PLAIN_OVERLAY: DrawableTags = DrawableTags(1 << 19);
    /// A full-screen quad a game's frame draws in its own stage (Halo 2's
    /// fog, bloom and gamma passes: H2-B; Halo CE's fog screen).
    pub const SCREEN: DrawableTags = DrawableTags(1 << 20);
    /// Reach and Halo 4 imposters: only the imposter stage selects it
    /// (`games/reach/imposters.rs`, with [`Self::SHADOW_VOLUME`]).
    pub const IMPOSTER: DrawableTags = DrawableTags(1 << 21);
    /// The plain look's hovered material (the Material Editor's highlight).
    pub const PLAIN_HIGHLIGHT: DrawableTags = DrawableTags(1 << 22);
    /// Halo 4's forward-lit duplicates: only the forward stage selects it
    /// (`games/halo4/forward_lights.rs`, with [`Self::SHADOW_VOLUME`]).
    pub const H4_FORWARD_LIGHT: DrawableTags = DrawableTags(1 << 23);
    /// Halo 4's light shadow mirrors: only the light shadow generate stage
    /// selects it (`games/halo4/light_shadows.rs`, with [`Self::SHADOW_CASTER`]).
    pub const H4_LIGHT_SHADOW_MIRROR: DrawableTags = DrawableTags(1 << 24);
    /// Halo 4 object view: the object lights' quad (`games/halo4/object_lights.rs`).
    pub const H4_OBJECT_LIGHTS: DrawableTags = DrawableTags(1 << 25);
    /// Halo 4 object view: the bloom curve quad (`games/halo4/object_bloom.rs`).
    pub const H4_BLOOM_CURVE: DrawableTags = DrawableTags(1 << 26);
    /// Halo 4 object view: the self shadow's depth mirror, drawn only by the
    /// generate stage (`games/halo4/object_shadow.rs`). It was `1 << 27`
    /// beside the plain grid's `1 << 27`.
    pub const H4_SELF_SHADOW_MIRROR: DrawableTags = DrawableTags(1 << 27);
    /// Halo 4 object view: the self shadow apply's quad.
    pub const H4_SELF_SHADOW_APPLY: DrawableTags = DrawableTags(1 << 28);
    /// Halo 4 object view: the camo's mirror of the object (`games/halo4/object_camo.rs`).
    pub const H4_CAMO: DrawableTags = DrawableTags(1 << 29);
    /// The object view's shield mesh: Halo 4's (`games/halo4/object_shield.rs`)
    /// and Reach's (`games/reach/object_shield.rs`) share it.
    pub const SHIELD: DrawableTags = DrawableTags(1 << 30);
    /// The plain look's ground grid (`stages/plain_object.rs`).
    pub const PLAIN_GRID: DrawableTags = DrawableTags(1 << 31);
    /// What a level's rig adds only for its own stages: never drawn by the
    /// frame's stages, never picked.
    pub const RIG: DrawableTags =
        Self::SHADOW_CASTER.union(Self::SHADOW_VOLUME).union(Self::LIGHT_VOLUME).union(Self::FLARE);
    pub const ALL: DrawableTags = DrawableTags(u32::MAX);
    /// Every bit, named: the test keeps them apart, and every bit of the
    /// `u32` is taken (a new tag widens `DrawableTags` to `u64` first).
    #[cfg(test)]
    pub const NAMED: [DrawableTags; 32] = [
        Self::STRUCTURE,
        Self::INSTANCE,
        Self::SKY,
        Self::OBJECT,
        Self::DECAL,
        Self::WATER,
        Self::DECORATOR,
        Self::DECAL_LIT,
        Self::PATCHY_FOG,
        Self::SHADOW_CASTER,
        Self::SHADOW_VOLUME,
        Self::LIGHT_VOLUME,
        Self::FLARE,
        Self::DECAL_BUMP,
        Self::H4_SHADOW_BOX,
        Self::H4_SHADOW_MIRROR,
        Self::PARTICLES,
        Self::PLAIN_MODEL,
        Self::CE_DETAIL_OBJECT,
        Self::PLAIN_OVERLAY,
        Self::SCREEN,
        Self::IMPOSTER,
        Self::PLAIN_HIGHLIGHT,
        Self::H4_FORWARD_LIGHT,
        Self::H4_LIGHT_SHADOW_MIRROR,
        Self::H4_OBJECT_LIGHTS,
        Self::H4_BLOOM_CURVE,
        Self::H4_SELF_SHADOW_MIRROR,
        Self::H4_SELF_SHADOW_APPLY,
        Self::H4_CAMO,
        Self::SHIELD,
        Self::PLAIN_GRID,
    ];

    pub const fn union(self, other: DrawableTags) -> DrawableTags {
        DrawableTags(self.0 | other.0)
    }

    pub const fn intersects(self, other: DrawableTags) -> bool {
        self.0 & other.0 != 0
    }
}

/// How an instance is lit.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum InstanceLighting {
    #[default]
    None,
    PerPixel { bsp: u8 },
    PerVertex { bsp: u8, offset: u32 },
    Probe(u32),
    // Unread outside its Debug report, or kept as the game lays it out
    // (GL removal P5 dead-code sweep).
    #[allow(dead_code)]
    Prt,
}

/// A fade by distance from the camera.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DistanceFade {
    /// Reach and Halo 4 instances: full until `complete − band`, nothing at
    /// `complete`, with band `min(0.15·complete, 3) + 1e-4`
    /// (`compute_alpha_fade_from_distance`, Reach MCC `0x140364CF0`,
    /// 5-reach-visibility-sapien §A4; Halo 4 `visibility_instance_fade_or_imposter_r4`
    /// `0x14077E0F0`, 5-h4-visibility-sapien §A.4). `complete` is the
    /// instance's `imposter transition complete distance` as the engine
    /// rebuilds it. `lod`: the throttle's modifier as MCC applies it
    /// ([`collection_lod_scale`]); `complete` is multiplied by
    /// `lod / collection_lod_scale(view)` before the band is taken
    /// (`fade(d, D, 0.15, 3, s)` = clamp((D·s − d)/(min(0.15·D·s, 3) + 1e-4))).
    /// `None` takes `s` = 1 (the rule without a view's LOD).
    Transition { complete: f32, lod: Option<f32> },
    /// Halo 3 objects: full at `begin`, nothing from `disappear`
    /// (`visibility_render_objects_compute_lod_transparency`, Ares
    /// `visibility/visibility_render_objects.cpp:299`, 2-h3-placed §11).
    Linear { begin: f32, disappear: f32 },
    /// The [`Self::Linear`] rule over the distance from `center` rather than
    /// from the drawn sphere's centre: Halo 3's decal systems, measured from
    /// the system's centre, its primary collision's point
    /// (`c_decal_system::get_distance_fade`, MCC halo3.dll `0x1801C1B54`
    /// reading the point `c_decal_system::collide` stores at +0x44,
    /// `0x1801C13E2`; Ares `decals.cpp:2931`).
    LinearFrom { center: [f32; 3], begin: f32, disappear: f32 },
    /// Halo 3 decorator blocks: whole up to
    /// `(1 − early_cull)(S·end + radius)` from the eye, nothing past it,
    /// `S` the view's decorator distance scale (throttle, fov and
    /// resolution; `games::halo3::decorators::decorator_cull_distance`,
    /// `c_structure_renderer::render_decorators`, MCC `0x18027F8B4`).
    Halo3Decorator { end: f32, radius: f32, early_cull: f32 },
    /// Reach objects: the `Linear` rule over the object's LOD distance
    /// `max(0, |centre − eye| − radius) · collection_lod_scale(view)`
    /// (`sub_18014E9E0` M haloreach.dll, the camera collection's LOD at
    /// +12; [`collection_lod_scale`]), the centre and radius the root
    /// object's bounding sphere, whatever part is drawn.
    ObjectLod { center: [f32; 3], radius: f32, begin: f32, disappear: f32 },
    /// Halo 4 object models: the `Linear` rule over the LOD distance of the
    /// sphere `alpha` is given, `max(0, |centre − eye| − radius) ·
    /// collection_lod_scale(view)` (`c_visibility_collection::
    /// bounding_sphere_compute_lod_distance`, MCC tag_test `0x140495580`:
    /// the distance less the radius times the collection's +28, the LOD
    /// `c_player_view::compute_visibility` hands it).
    SphereLod { begin: f32, disappear: f32 },
}

/// Where an instance fades. The pixel rule is on when `start_px > 0` and
/// `start_px >= end_px`, as `c_visibility_collection::compute_instance_alpha`
/// tests (Ares `visibility_collection_structure.cpp:450`, MCC `0x180510710`);
/// [`FadeRange::default`] never fades.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct FadeRange {
    /// Projected sphere diameter, in pixels, at and above which the
    /// instance is whole.
    pub start_px: f32,
    /// Projected diameter at and below which it is gone.
    pub end_px: f32,
    /// Truncate the projected size to whole pixels first, as the instance
    /// rule does (`static_cast<long>`); the object size rule does not.
    pub whole_pixels: bool,
    pub distance: Option<DistanceFade>,
}

impl FadeRange {

    /// A Halo 3 or ODST instance's fade, chosen as `compute_instance_alpha`
    /// chooses it: the instance's own `fade pixels start/end` if
    /// `start > 0 && start >= end`, else the scenario BSP reference's
    /// `default instance fade start/end pixels` if `start > 0 && start > end`,
    /// else the engine defaults.
    pub fn halo3_instance(instance: (i16, i16), bsp: (i16, i16)) -> FadeRange {
        let (start, end) = blam_sim::visibility::visibility_collection::instance_fade_pixels(bsp, instance);
        FadeRange { start_px: f32::from(start), end_px: f32::from(end), whole_pixels: true, distance: None }
    }

    /// A Reach or Halo 4 instance's fade over its transition distance,
    /// without the view's LOD scale (`s` = 1).
    #[cfg(test)]
    pub fn transition(complete: f32) -> FadeRange {
        FadeRange { distance: Some(DistanceFade::Transition { complete, lod: None }), ..FadeRange::default() }
    }

    /// [`Self::transition`] scaled per view as MCC scales it: `lod` the
    /// throttle's modifier after MCC's video setting ([`collection_lod_scale`]).
    pub fn transition_lod(complete: f32, lod: f32) -> FadeRange {
        FadeRange { distance: Some(DistanceFade::Transition { complete, lod: Some(lod) }), ..FadeRange::default() }
    }

    /// A Halo 3 object's fade from its model's `begin fade distance` and
    /// `disappear distance`: linear between them when
    /// `disappear > 0 && disappear − begin > 0.0001`, else by size,
    /// `clamp((pixels − 30) / 6)` (2-h3-placed §11).
    pub fn halo3_object(begin: f32, disappear: f32) -> FadeRange {
        if disappear > 0.0 && disappear - begin > 0.0001 {
            FadeRange { distance: Some(DistanceFade::Linear { begin, disappear }), ..FadeRange::default() }
        } else {
            FadeRange { start_px: 36.0, end_px: 30.0, whole_pixels: false, distance: None }
        }
    }

    /// A placed object's fade by the engine's numbers
    /// (`render::render_objects::ObjectFade`): none, Halo 3's
    /// ([`Self::halo3_object`]) or Reach's LOD-distance rule
    /// ([`DistanceFade::ObjectLod`]).
    pub fn of_object(fade: blam_sim::render::render_objects::ObjectFade) -> FadeRange {
        use blam_sim::render::render_objects::ObjectFade;
        match fade {
            ObjectFade::None => FadeRange::default(),
            ObjectFade::Halo3 { begin, disappear } => FadeRange::halo3_object(begin, disappear),
            ObjectFade::Reach { center, radius, begin, disappear } => {
                FadeRange { distance: Some(DistanceFade::ObjectLod { center, radius, begin, disappear }), ..FadeRange::default() }
            }
        }
    }

    /// The alpha of something bounded by `sphere` (world space) seen from
    /// `view`: 0 is not drawn, 1 whole.
    pub fn alpha(&self, view: &View, sphere: &BoundingSphere) -> f32 {
        let mut alpha = 1.0;
        if self.start_px > 0.0 && self.start_px >= self.end_px {
            let mut pixels = view.sphere_pixels(sphere);
            if self.whole_pixels {
                // The throttle's `instance_fade_modifier` is 1 in the preview.
                pixels = pixels.trunc();
            }
            alpha = if self.start_px != self.end_px {
                ((pixels - self.end_px) / (self.start_px - self.end_px)).clamp(0.0, 1.0)
            } else if pixels >= self.start_px {
                1.0
            } else {
                0.0
            };
        }
        if let Some(fade) = self.distance {
            let d = length(sub(sphere.center, view.position));
            alpha *= match fade {
                DistanceFade::Transition { complete, lod } => {
                    blam_sim::visibility::visibility_collection::instance_fade_by_distance(d, complete, lod.map_or(1.0, |lod| instance_lod_scale(view, lod)))
                }
                DistanceFade::Halo3Decorator { end, radius, early_cull } => {
                    let cull = crate::app::model_preview::next::games::halo3::decorators::decorator_cull_distance(view, end, radius, early_cull);
                    if d > cull { 0.0 } else { 1.0 }
                }
                DistanceFade::Linear { begin, disappear } => linear_fade(d, begin, disappear),
                DistanceFade::LinearFrom { center, begin, disappear } => linear_fade(length(sub(center, view.position)), begin, disappear),
                DistanceFade::SphereLod { begin, disappear } => {
                    let lod = (d - sphere.radius).max(0.0) * collection_lod_scale(view);
                    linear_fade(lod, begin, disappear)
                }
                DistanceFade::ObjectLod { center, radius, begin, disappear } => {
                    let lod = (length(sub(center, view.position)) - radius).max(0.0) * collection_lod_scale(view);
                    linear_fade(lod, begin, disappear)
                }
            };
        }
        alpha
    }
}

/// Whole to `begin`, nothing from `disappear`, linear between.
fn linear_fade(d: f32, begin: f32, disappear: f32) -> f32 {
    if d >= disappear {
        0.0
    } else {
        ((disappear - d) / (disappear - begin)).clamp(0.0, 1.0)
    }
}

/// The visibility collection's LOD scale for a whole-screen view, as Reach
/// and Halo 4 MCC compute it: `render_camera_build_projection` stores
/// `1 / max(0.001, (vertical fov / 0.86) · (backbuffer height div window
/// height) · stereo)` at projection +0xC0 (Reach MCC `0x1802884BC`, Halo 4
/// MCC tag_test `render_camera_build_projection` `0x1408ACBB0`; the
/// backbuffer height global is 1080 by default and the window is the whole
/// backbuffer, so the integer ratio is 1); `c_player_view::compute_visibility`
/// passes `1 / max(that, 1e-4)` to the collection (Halo 4 MCC `0x1408B57F0`).
pub fn collection_lod_scale(view: &View) -> f32 {
    let py = view.projection[1][1].abs();
    let vfov = if py > 0.0 { 2.0 * (1.0 / py).atan() } else { std::f32::consts::FRAC_PI_2 };
    (vfov / COLLECTION_FOV_DIVISOR).max(0.001)
}

/// The divisor of the vertical field of view in [`collection_lod_scale`]
/// (Reach MCC `0x180A8AE7C`, Halo 4 MCC tag_test `0x141B75E7C`: 0.86).
pub const COLLECTION_FOV_DIVISOR: f32 = 0.86;

/// What an instance's transition distance (and an instance group's
/// imposter distance) is multiplied by for `view`: the throttle's modifier
/// `lod` over [`collection_lod_scale`]. Reach MCC: the collector's
/// `structure instance lod modifier / collection lod` (`sub_18022607C`),
/// read by `compute_alpha_fade_from_distance` (`0x18014EA48`) and the group
/// test (`sub_18022684C`). Halo 4 MCC tag_test: `IO fade modifier · (1 /
/// collection lod) · 1.0` (`visibility_instance_fade_or_imposter_r4`
/// `0x14077E0F0`).
pub fn instance_lod_scale(view: &View, lod: f32) -> f32 {
    lod / collection_lod_scale(view)
}

/// One placed mesh.
#[derive(Debug, Clone)]
pub struct Instance {
    pub mesh: MeshId,
    /// A 4x3 matrix, column major (see [`bounds`](super::bounds)).
    pub transform: [f32; 12],
    pub lighting: InstanceLighting,
    pub cubemap: Option<u16>,
    pub fade: FadeRange,
    /// BSP and cluster.
    pub cluster: Option<(u8, u16)>,
    pub tags: DrawableTags,
    pub pick: PickId,
}

/// Test support: every jump of an instance's fade of at least `jump`
/// between consecutive views of a camera path, `(instance, step, before,
/// after)` (the camera-path pop reproduction). Instances without a rule are
/// skipped.
#[cfg(test)]
pub(crate) fn path_pops(scene: &super::Scene, views: &[View], jump: f32) -> Vec<(u32, usize, f32, f32)> {
    let mut out = Vec::new();
    for (index, instance) in scene.instances.iter().enumerate() {
        if instance.fade == FadeRange::default() {
            continue;
        }
        let Some(sphere) = super::cull::instance_sphere(scene, index as u32) else { continue };
        let mut before: Option<f32> = None;
        for (step, view) in views.iter().enumerate() {
            let alpha = instance.fade.alpha(view, &sphere);
            if let Some(last) = before
                && (alpha - last).abs() >= jump
            {
                out.push((index as u32, step, last, alpha));
            }
            before = Some(alpha);
        }
    }
    out
}

/// Test support: the width (world units along the view's distance) over
/// which `fade`'s distance rule goes from whole to gone for `view`; `None`
/// for the pixel rule or none.
#[cfg(test)]
pub(crate) fn fade_band(fade: &FadeRange, view: &View) -> Option<f32> {
    let lod = collection_lod_scale(view);
    match fade.distance? {
        DistanceFade::Transition { complete, lod: m } => Some((0.15 * complete * m.map_or(1.0, |m| instance_lod_scale(view, m))).min(3.0)),
        DistanceFade::Linear { begin, disappear } | DistanceFade::LinearFrom { begin, disappear, .. } => Some(disappear - begin),
        DistanceFade::ObjectLod { begin, disappear, .. } | DistanceFade::SphereLod { begin, disappear } => Some((disappear - begin) / lod),
        DistanceFade::Halo3Decorator { .. } => Some(0.0),
    }
}

/// Test support: a straight camera path of `steps` views from `from` to
/// `to`, looking along it, `fov_y` tall at `size`.
#[cfg(test)]
pub(crate) fn straight_path(from: [f32; 3], to: [f32; 3], steps: usize, fov_y: f32, size: [u32; 2]) -> Vec<View> {
    let d = sub(to, from);
    let yaw = d[1].atan2(d[0]);
    (0..=steps)
        .map(|k| {
            let t = k as f32 / steps.max(1) as f32;
            let p = [from[0] + d[0] * t, from[1] + d[1] * t, from[2] + d[2] * t];
            blam_sim::camera::flying_camera::FlyingCamera {
                position: blam_tags::math::RealPoint3d { x: p[0], y: p[1], z: p[2] },
                yaw,
                pitch: 0.0,
                fov_y,
                speed: 1.0,
            }
            .view(size)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use blam_sim::camera::flying_camera::FlyingCamera;
    use blam_tags::math::RealPoint3d;

    /// Every named tag is one bit and no two share it (the decal bump bit
    /// once sat on the caster mirrors'); the rig's set holds only the rig's.
    #[test]
    fn drawable_tag_bits_are_apart() {
        let mut seen = 0u32;
        for tag in DrawableTags::NAMED {
            assert_eq!(tag.0.count_ones(), 1, "{tag:?}");
            assert_eq!(seen & tag.0, 0, "{tag:?} shares a bit");
            seen |= tag.0;
        }
        assert_eq!(seen, u32::MAX, "every bit is named");
        assert!(!DrawableTags::PLAIN_GRID.intersects(DrawableTags::H4_SELF_SHADOW_MIRROR), "the grid once drew the self shadow's mirror");
        assert!(!DrawableTags::RIG.intersects(DrawableTags::DECAL_BUMP.union(DrawableTags::OBJECT).union(DrawableTags::STRUCTURE)));
        assert!(DrawableTags::RIG.intersects(DrawableTags::FLARE));
    }

    #[test]
    fn drawable_tags_are_distinct_bits() {
        let tags = [
            DrawableTags::STRUCTURE,
            DrawableTags::INSTANCE,
            DrawableTags::SKY,
            DrawableTags::OBJECT,
            DrawableTags::DECAL,
            DrawableTags::WATER,
            DrawableTags::DECORATOR,
            DrawableTags::DECAL_LIT,
            DrawableTags::PATCHY_FOG,
        ];
        for (i, a) in tags.iter().enumerate() {
            assert_eq!(a.0.count_ones(), 1);
            for b in &tags[i + 1..] {
                assert!(!a.intersects(*b), "{a:?} and {b:?} share a bit");
            }
        }
        // B-8's values (`games/halo3/transparents.rs`).
        assert_eq!((DrawableTags::DECAL_LIT.0, DrawableTags::PATCHY_FOG.0), (1 << 7, 1 << 8));
    }

    /// A 720-pixel-high view at the origin looking down +x, 90° vertical.
    fn view() -> View {
        let camera = FlyingCamera {
            position: RealPoint3d { x: 0.0, y: 0.0, z: 0.0 },
            yaw: 0.0,
            pitch: 0.0,
            fov_y: std::f32::consts::FRAC_PI_2,
            speed: 1.0,
        };
        camera.view([1280, 720])
    }

    /// The pop detector: an instance cut at 10 wu (begin = disappear) jumps
    /// 1 → 0 on a path walking past it in 0.25 wu steps; the transition
    /// rule's 1.5 wu band (0.15 · 10) over the same path never jumps more
    /// than 0.25/1.5.
    #[test]
    fn the_path_detector_finds_a_cut_and_not_a_band() {
        use blam_sim::math::bounds::Aabb;
        use super::super::MeshDesc;
        use super::super::MeshEntry;
        use super::super::MeshId;
        use super::super::Scene;
        let mut scene = Scene::default();
        let bounds = Aabb { min: [-1.0; 3], max: [1.0; 3] };
        let desc = MeshDesc { layout: Default::default(), vertices: std::sync::Arc::from(Vec::new()), indices: std::sync::Arc::from(Vec::new()), parts: Vec::new(), streams: Vec::new(), bounds };
        scene.meshes.push(MeshEntry { desc });
        let at = |fade: FadeRange| Instance {
            mesh: MeshId(0),
            transform: blam_sim::math::bounds::IDENTITY_TRANSFORM,
            lighting: InstanceLighting::None,
            cubemap: None,
            fade,
            cluster: None,
            tags: DrawableTags::INSTANCE,
            pick: PickId::NONE,
        };
        scene.instances.push(at(FadeRange { distance: Some(DistanceFade::Linear { begin: 10.0, disappear: 10.0001 }), ..FadeRange::default() }));
        scene.instances.push(at(FadeRange::transition(10.0)));
        let views = straight_path([-2.0, 0.0, 0.0], [-20.0, 0.0, 0.0], 72, 1.0, [640, 360]);
        let pops = path_pops(&scene, &views, 0.5);
        assert_eq!(pops.len(), 1, "{pops:?}");
        assert_eq!(pops[0].0, 0, "the cut pops, the band does not");
    }

    #[test]
    fn pick_ids_round_trip() {
        assert_eq!(PickId::instance(12345).decode(), Picked::Instance(12345));
        assert_eq!(PickId::object(7).decode(), Picked::Object(7));
        assert_eq!(PickId::NONE.decode(), Picked::Nothing);
        assert_eq!(PickId::new(9, 3).decode(), Picked::Other(9, 3));
    }

    #[test]
    fn halo3_instance_fade_takes_the_engine_overrides_in_order() {
        let defaults = FadeRange::halo3_instance((0, 0), (0, 0));
        assert_eq!((defaults.start_px, defaults.end_px), (36.0, 30.0));
        // The BSP's default needs start strictly above end.
        assert_eq!(FadeRange::halo3_instance((0, 0), (20, 20)).start_px, 36.0);
        assert_eq!(FadeRange::halo3_instance((0, 0), (50, 20)).start_px, 50.0);
        // The instance's own allows start == end, and wins over the BSP.
        let own = FadeRange::halo3_instance((15, 15), (50, 20));
        assert_eq!((own.start_px, own.end_px), (15.0, 15.0));
    }

    #[test]
    fn pixel_fade_follows_projected_size() {
        let view = view();
        // At 90° and 720 pixels, world_to_screen_size_y = 360: a sphere of
        // radius r at distance z covers 720·r/z pixels.
        let at = |z: f32, r: f32| BoundingSphere { center: [z, 0.0, 0.0], radius: r };
        let fade = FadeRange::halo3_instance((0, 0), (0, 0));
        assert!((view.sphere_pixels(&at(100.0, 5.0)) - 36.0).abs() < 1e-3);
        assert_eq!(fade.alpha(&view, &at(100.0, 5.0)), 1.0);
        // 33 pixels: half way between 30 and 36.
        assert!((fade.alpha(&view, &at(100.0, 33.0 / 7.2)) - 0.5).abs() < 0.17);
        assert_eq!(fade.alpha(&view, &at(1000.0, 5.0)), 0.0, "3.6 pixels is gone");
        // Whole pixels: 35.9 truncates to 35, alpha 5/6.
        let a = fade.alpha(&view, &at(100.0, 35.9 / 7.2));
        assert!((a - 5.0 / 6.0).abs() < 1e-4, "{a}");
        // A step when start == end.
        let step = FadeRange::halo3_instance((20, 20), (0, 0));
        assert_eq!(step.alpha(&view, &at(100.0, 19.0 / 7.2)), 0.0);
        assert_eq!(step.alpha(&view, &at(100.0, 20.5 / 7.2)), 1.0);
        assert_eq!(FadeRange::default().alpha(&view, &at(1e6, 0.001)), 1.0, "no rule, no fade");
    }

    #[test]
    fn distance_fades_follow_the_engine_formulas() {
        let view = view();
        let at = |d: f32| BoundingSphere { center: [d, 0.0, 0.0], radius: 1.0 };
        // Reach: complete 100, band min(15, 3) = 3.
        let reach = FadeRange::transition(100.0);
        assert_eq!(reach.alpha(&view, &at(90.0)), 1.0);
        assert!((reach.alpha(&view, &at(98.5)) - 0.5).abs() < 1e-3);
        assert_eq!(reach.alpha(&view, &at(100.0)), 0.0);
        // A short transition: band 0.15·10 = 1.5.
        assert!((FadeRange::transition(10.0).alpha(&view, &at(9.25)) - 0.5).abs() < 1e-3);
        // MCC's per-view LOD: a 90° view has collection LOD (π/2)/0.86, so
        // Reach's modifier 3 scales 100 by 3·0.86/(π/2) ≈ 1.643: the
        // instance is whole at 160 and gone only past 164.3. The control:
        // unscaled it is gone from 100.
        let scaled = FadeRange::transition_lod(100.0, 3.0);
        let s = 3.0 * COLLECTION_FOV_DIVISOR / std::f32::consts::FRAC_PI_2;
        assert!((instance_lod_scale(&view, 3.0) - s).abs() < 1e-4);
        assert_eq!(scaled.alpha(&view, &at(160.0)), 1.0);
        assert!((scaled.alpha(&view, &at(100.0 * s - 1.5)) - 0.5).abs() < 1e-3, "band min(0.15·164, 3) = 3");
        assert_eq!(scaled.alpha(&view, &at(100.0 * s + 0.01)), 0.0);
        assert_eq!(reach.alpha(&view, &at(160.0)), 0.0, "control: unscaled");
        // A 1.0 modifier at a narrower view (60°) reaches farther: LOD below 1.
        let narrow = FlyingCamera { position: RealPoint3d { x: 0.0, y: 0.0, z: 0.0 }, yaw: 0.0, pitch: 0.0, fov_y: std::f32::consts::FRAC_PI_3, speed: 1.0 }.view([1280, 720]);
        assert!((collection_lod_scale(&narrow) - std::f32::consts::FRAC_PI_3 / 0.86).abs() < 1e-4);
        // Halo 3 object: warthog 120 / 130.
        let warthog = FadeRange::halo3_object(120.0, 130.0);
        assert_eq!(warthog.alpha(&view, &at(110.0)), 1.0);
        assert!((warthog.alpha(&view, &at(125.0)) - 0.5).abs() < 1e-4);
        assert_eq!(warthog.alpha(&view, &at(130.0)), 0.0);
        // A crate with 0 / 0 fades by size instead.
        let crate_fade = FadeRange::halo3_object(0.0, 0.0);
        assert_eq!(crate_fade.distance, None);
        assert_eq!((crate_fade.start_px, crate_fade.end_px), (36.0, 30.0));
    }
}
