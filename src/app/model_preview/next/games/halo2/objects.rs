//! Halo 2 objects at rest in a level: their markers in the rest pose, and
//! the lens flares they submit (G-H2d).
//!
//! - **Markers** ([`posed_markers`]): the model's markers (default pose,
//!   model space) moved by the rest pose's skinning rows (G-H2c's
//!   `rest_pose::rest_skinning`), each by its node as the object preview
//!   poses an attachment (`posed_on`), so what hangs on a marker (the
//!   dynamic lights' attachments, the flares) follows the pose.
//! - **Flares** ([`object_flares`]): what the object preview reads of the
//!   object (`h2::lights::read_h2_flares`, its `h2.flares`): its
//!   `lens_flare` attachments, its lights' flares and its effects' `lens
//!   flare` parts, each worked by `H2FlareAt::submit_parts` at rest (time 0,
//!   function values and change colours from the object's state) and placed
//!   by the object's transform into a `LensFlareSubmit`, which the existing
//!   Halo 2 lens flare path draws (`H2LensFlareMaterial::new_light`, its
//!   occlusion and sprites).
//!
//! The engine (MCC Sapien, S addresses):
//!
//! - `render_submit.cpp` S `0x8208A0` (the object's attachments, per
//!   object drawn): each `lens_flare` attachment at every marker of its
//!   name (`object_get_markers_by_string_id` into 65 slots), at most 64
//!   flares an object (warning past it); `lens_flare_submit` (S
//!   `0xA99110`) with brightness 1, scale the attachment's value (S
//!   `0x9C46B0`), colour its change colour (else white) and radius scale
//!   the marker's scale under `scale by marker` (else 1).
//!   The object preview's `LENS_FLARE_MARKERS` takes MCC's 65 (G-H2e; 8
//!   was the 2003 build's).
//! - `light_submit_lens_flares` S `0x9F7E00`: a light on a marker submits
//!   at its first marker (warning past one): brightness `1 −` fade, scale
//!   its value, its colour, radius scale 1.
//! - Effects' `lens_flare` parts: the object preview's `sub_515280` rule
//!   (scale 1, the effect's colour, dimmed by the flare's falloff over its
//!   event), at the first event's age at time 0 `[inferred: a still holds
//!   the moment the object was made]`.
//!
//! - **Object lighting, one object at a time** ([`H2ObjectLighting`],
//!   P3-F1): what H2-E's assembly builds for the object lights and then
//!   drops (each active BSP's lightmap sampler, the placed definitions,
//!   `chocolate_mountain`), kept so an edit can resample one object with
//!   the engine's own `halo2_object_light`, as the assembly runs it.
//!
//! Not done (labelled): a marker's `only_under` (region/permutation) is
//! not applied; an object's own scale multiplies `scale by marker`'s radius
//! `[inferred: the marker matrices carry the object's scale]`; flares of
//! objects outside the view's portal walk still draw when not occluded (the
//! game submits only drawn objects; the occlusion squares hide those behind
//! walls).

use std::collections::HashMap;

use blam_sim::render::render_objects_static_lighting_halo2::{
    ChocolateMountain, Halo2ObjectDefinition, Halo2ObjectLight, Halo2Sampling, chocolate_mountain_load, halo2_object_definition_read, halo2_object_definitions_load,
    halo2_object_light_at, halo2_sampling_load, shader_diffuse_map,
};
use blam_sim::objects::object_placement::CreatedObject;
use blam_sim::render::render_lens_flares_halo2::LensFlareSubmit;
use blam_sim::scenario::scenario::Placement;
use blam_sim::scenario::scenario_zone_state::Level;
use blam_sim::tag_files::{TagProvider, TagRef};

use super::level::H2ObjectState;
use blam_sim::math::real_math::unit_unless_under_micro;
use blam_sim::render::render_view::posed_on;
use blam_sim::models::render_model_markers::RenderModelPreviewMarker;
use blam_sim::objects::lights_halo2::H2FlareAt;
use blam_sim::objects::lights_halo2::H2FlareSubmitParts;
use blam_sim::math::bounds::max_axis_scale;
use blam_sim::math::bounds::normalize;
use blam_sim::math::bounds::transform_point;
use blam_sim::math::bounds::transform_vector;

/// The moment an object's flares are worked at (the dynamic lights' too).
pub const OBJECT_FLARE_TIME: f32 = 0.0;
/// `render_submit_object_attachments`' cap on an object's `lens_flare`
/// attachment flares (S `0x8208A0`).
pub const MAXIMUM_ATTACHMENT_FLARES_PER_OBJECT: usize = 64;

/// `markers` posed by `rows` (three per node, `world × inverse bind`): each
/// moved and turned by its node (a marker on no node, or a node `rows`
/// lacks, stays), its axes made unit again (the rows carry the node's
/// scale). Unchanged without rows.
pub(in crate::app::model_preview) fn posed_markers(markers: &[RenderModelPreviewMarker], rows: Option<&[[f32; 4]]>) -> Vec<RenderModelPreviewMarker> {
    let Some(rows) = rows else { return markers.to_vec() };
    markers
        .iter()
        .map(|marker| {
            let node = marker.node_index.max(0) as usize;
            let (position, forward) = posed_on(node, marker.position, marker.axes[0], Some(rows));
            let (_, left) = posed_on(node, marker.position, marker.axes[1], Some(rows));
            let (_, up) = posed_on(node, marker.position, marker.axes[2], Some(rows));
            RenderModelPreviewMarker { position, axes: [forward, left, up].map(unit_unless_under_micro), ..marker.clone() }
        })
        .collect()
}

/// One flare an object submits at rest.
#[derive(Debug, Clone, PartialEq)]
pub struct H2ObjectFlare {
    /// [`Level::objects`](blam_sim::scenario::scenario_zone_state::Level)'s index.
    pub object: usize,
    /// Which of its model's flares (the object preview's `h2.flares`).
    pub flare: usize,
    /// A `lens_flare` attachment's (not a light's or an effect's).
    pub attachment: bool,
    pub submit: LensFlareSubmit,
}

/// `parts` (model space) placed by the object's `transform`: the submit
/// `lens_flare_submit` is handed.
pub(in crate::app::model_preview) fn object_flare_submit(parts: &H2FlareSubmitParts, transform: &[f32; 12]) -> LensFlareSubmit {
    LensFlareSubmit {
        flare: TagRef { group: "lens_flare".to_owned(), path: parts.path.clone() },
        position: transform_point(transform, parts.position),
        forward: normalize(transform_vector(transform, parts.forward)),
        brightness: parts.brightness,
        scale: parts.value,
        color: parts.color,
        radius_scale: parts.radius_scale * max_axis_scale(transform),
    }
}

/// Object `object`'s flares at rest (module doc): `flares` its model's
/// (the object preview's reading), `rows` its rest pose's skinning rows
/// (none: the default pose), `transform` its placement, `state` its
/// functions and change colours. A flare that is out at rest (its light
/// dark, its effect's event not begun) submits nothing; past
/// [`MAXIMUM_ATTACHMENT_FLARES_PER_OBJECT`] attachment flares, none more.
pub(in crate::app::model_preview) fn object_flares(object: usize, flares: &[H2FlareAt], rows: Option<&[[f32; 4]]>, transform: &[f32; 12], state: Option<&H2ObjectState>) -> Vec<H2ObjectFlare> {
    let mut attached = 0usize;
    let mut out = Vec::new();
    for (index, at) in flares.iter().enumerate() {
        let names: Vec<&str> = at.input_names().into_iter().filter(|name| !name.is_empty()).collect();
        let values = state.and_then(|state| state.values(OBJECT_FLARE_TIME, &names));
        let colors = state.map_or([[1.0; 3]; 4], |state| state.change_colors(values.as_deref()));
        let Some(parts) = at.submit_parts(values.as_deref(), &colors, rows, OBJECT_FLARE_TIME, 0.0) else { continue };
        if parts.attachment {
            if attached == MAXIMUM_ATTACHMENT_FLARES_PER_OBJECT {
                continue;
            }
            attached += 1;
        }
        out.push(H2ObjectFlare { object, flare: index, attachment: parts.attachment, submit: object_flare_submit(&parts, transform) });
    }
    out
}

/// A Halo 2 level's object-lighting context (P3-F1, `Send`): each active
/// BSP's lightmap sampler (`halo2_sampling_load`, one BSP at a time as the
/// assembly builds it), the placed definitions as the lighting reads them
/// (one an edit brings in is read on demand), the global lighting
/// (`chocolate_mountain`), and the shaders' diffuse maps sampled
/// (`Halo2AssemblyOptions::default`). [`Self::sample`] is the engine's
/// `halo2_object_light` over them, so for the level the assembly built it
/// equals `object_lights[index]`.
pub struct H2ObjectLighting {
    sampling: Halo2Sampling,
    definitions: HashMap<String, Halo2ObjectDefinition>,
    global: Option<ChocolateMountain>,
    warnings: Vec<String>,
}

impl H2ObjectLighting {
    /// What `halo2_level_assembly_with` reads for the object lights of
    /// `level`, read again through `p`.
    pub fn new(level: &Level, p: &mut dyn TagProvider) -> Self {
        let mut warnings = Vec::new();
        let mut sampling = Halo2Sampling::default();
        for b in &level.bsps {
            let Some(r) = level.scenario.bsps.get(usize::from(b.index)).and_then(|x| x.structure.clone()) else { continue };
            match p.read_tag(&r.group, &r.path) {
                Ok(tag) => {
                    let one = halo2_sampling_load(p, level, &[(b.index, &tag)]);
                    sampling.bsps.extend(one.bsps);
                    sampling.warnings.extend(one.warnings);
                }
                Err(e) => warnings.push(format!("bsp {} {}: {e}", b.index, r.path)),
            }
        }
        warnings.append(&mut sampling.warnings);
        let global = chocolate_mountain_load(p, level, &mut warnings);
        let definitions = halo2_object_definitions_load(p, level, &mut warnings);
        Self { sampling, definitions, global, warnings }
    }

    /// The lighting of the object `object` creates from `placement`
    /// (`halo2_object_light_at`): the lightmap sample under it through the
    /// global lighting. For the level's own
    /// (`level.scenario.placements[object.placement]`, `level.objects[i]`)
    /// it is the assembly's `object_lights[i]`.
    pub fn sample(&mut self, level: &Level, p: &mut dyn TagProvider, placement: &Placement, object: &CreatedObject) -> Halo2ObjectLight {
        if let Some(r) = placement.definition.as_ref() {
            let key = r.path.to_ascii_lowercase();
            if !self.definitions.contains_key(&key) {
                let read = halo2_object_definition_read(p, r, &mut self.warnings);
                self.definitions.insert(key, read);
            }
        }
        let mut diffuse = |r: &TagRef| shader_diffuse_map(p, r);
        halo2_object_light_at(level, placement, &mut self.sampling, &mut diffuse, &self.definitions, self.global.as_ref(), object)
    }

    /// [`Self::sample`] for the level's own object `index`; `None` past the
    /// level's objects or for an object whose placement is missing.
    #[cfg(test)]
    pub fn sample_level_object(&mut self, level: &Level, p: &mut dyn TagProvider, index: usize) -> Option<Halo2ObjectLight> {
        let object = level.objects.get(index)?;
        let placement = level.scenario.placements.get(object.placement as usize)?;
        Some(self.sample(level, p, placement, object))
    }

    /// What would not read (a BSP, a lightmap page, a definition).
    #[cfg(test)]
    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marker(node: i16) -> RenderModelPreviewMarker {
        RenderModelPreviewMarker {
            name: "light".to_owned(),
            node_index: node,
            position: [1.0, 0.0, 0.0],
            axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            scale: 1.0,
            only_under: None,
        }
    }

    /// Node 0 stays; node 1 turns a quarter about z and moves 1 along y:
    /// its marker moves and turns with it. The controls: no rows leave the
    /// markers as they were, and a node the rows lack keeps its marker.
    #[test]
    fn markers_follow_their_nodes() {
        let rows = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, -1.0, 0.0, 0.0],
            [1.0, 0.0, 0.0, 1.0],
            [0.0, 0.0, 1.0, 0.0],
        ];
        let markers = [marker(0), marker(1), marker(7)];
        let posed = posed_markers(&markers, Some(&rows));
        assert_eq!(posed[0].position, [1.0, 0.0, 0.0]);
        assert_eq!(posed[1].position, [0.0, 2.0, 0.0]);
        assert_eq!(posed[1].axes[0], [0.0, 1.0, 0.0], "forward turns with the node");
        assert_eq!(posed[1].axes[1], [-1.0, 0.0, 0.0]);
        assert_eq!(posed[1].name, "light");
        assert_eq!(posed[2].position, markers[2].position, "a node the rows lack");
        let unposed = posed_markers(&markers, None);
        assert_eq!(unposed[1].position, markers[1].position);
        assert_ne!(posed[1].position, unposed[1].position);
    }

    /// The submit takes the object's placement: moved, turned, its forward
    /// unit, the radius scale grown by the object's scale; the flare is the
    /// `lens_flare` of the path. The control: the identity placement leaves
    /// the model-space values.
    #[test]
    fn a_submit_is_placed_by_its_object() {
        let parts = H2FlareSubmitParts {
            path: "effects\\lens_flares\\fire_looping_medium".to_owned(),
            position: [1.0, 0.0, 0.0],
            forward: [1.0, 0.0, 0.0],
            brightness: 1.0,
            value: 0.5,
            color: [1.0, 0.5, 0.25],
            radius_scale: 3.0,
            attachment: true,
        };
        // A quarter turn about z, scale 2, at (10, 20, 30).
        let transform = [0.0, 2.0, 0.0, -2.0, 0.0, 0.0, 0.0, 0.0, 2.0, 10.0, 20.0, 30.0];
        let submit = object_flare_submit(&parts, &transform);
        assert_eq!(submit.flare, TagRef { group: "lens_flare".to_owned(), path: parts.path.clone() });
        assert_eq!(submit.position, [10.0, 22.0, 30.0]);
        assert_eq!(submit.forward, [0.0, 1.0, 0.0]);
        assert_eq!(submit.radius_scale, 6.0);
        assert_eq!((submit.brightness, submit.scale, submit.color), (1.0, 0.5, [1.0, 0.5, 0.25]));
        let identity = object_flare_submit(&parts, &blam_sim::math::bounds::IDENTITY_TRANSFORM);
        assert_eq!((identity.position, identity.radius_scale), ([1.0, 0.0, 0.0], 3.0));
        assert_ne!(identity.position, submit.position);
    }

    /// Object flares in kit levels (G-H2d): of levels whose scenery palette
    /// names fire scenery (each attaching a `lens_flare`), each prints its
    /// objects' flares; on each that composes one, from 2, 4 or 8 wu off the
    /// flare (along its forward, then four level directions a little above,
    /// straight up, then the four steeply above; inside a cluster of the
    /// active BSPs, the line back clear of the structure), looking back at
    /// it, that flare's reflections alone change the picture against the
    /// frame without flares (each try printed), with no failed pipeline.
    /// The control (must agree on 0): the same view turned away.
    ///
    /// A level where views were drawn and none sees a flare fails. A level
    /// where no eye passes the camera checks (each rejection counted and
    /// printed: outside every active cluster, the line back blocked, no
    /// starting cluster) has nothing to judge and is reported, not passed
    /// (G-H2f: 06b drew none of 14 flares from 15 eyes each; its palette
    /// names no fire scenery, its flares are weapons' and units'
    /// attachments `[inferred: tag strings]`). One level must compose an
    /// object flare AND one must be seen.
    #[cfg(target_os = "macos")]
    #[test]
    fn object_flares_draw() {
        use std::sync::Arc;

        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::physics::collisions::LeafLocator as _;
        use blam_sim::scenario::scenario_level_assembly_halo2::{Halo2AssemblyOptions, halo2_level_assembly_with};
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_sim::visibility::visibility_collection::CameraClusterState;
        use blam_tags::game::GameId;

        use crate::app::model_preview::next::cache::{Budget, ResourceCaches};
        use crate::app::model_preview::next::camera::{FreeCamera, View};
        use crate::app::model_preview::next::games::halo2::lens_flares::LENS_FLARE_STAGE;
        use crate::app::model_preview::next::gpu::SceneTargets;
        use crate::app::model_preview::next::harness::device;
        use crate::app::model_preview::next::harness::shot::shoot_into;
        use crate::app::model_preview::next::level::debug_frame::visible_level;
        use crate::app::model_preview::next::level::halo2_compose::{H2FrameToggles, build_halo2_level_scene};
        use crate::app::model_preview::next::level::provider::SourceProvider;
        use crate::app::model_preview::next::level::scene_build::point3d;
        use crate::app::model_preview::next::games::halo3::level_frame::LevelSource;
        use crate::app::model_preview::next::scene::{Scene, VisibleSet};
        use crate::app::model_preview::next::stages::{FrameDesc, FrameStats, StageView, run_frame};

        const SIZE: [u32; 2] = [640, 360];
        fn draw(gpu: &crate::app::model_preview::next::gpu::Gpu, caches: &mut ResourceCaches, desc: &FrameDesc, scene: &Scene, visible: &VisibleSet, view: &View) -> (Vec<u8>, FrameStats) {
            let targets = SceneTargets::new(gpu, SIZE);
            let mut last = None;
            for _ in 0..24 {
                let shot = shoot_into(gpu, &targets, |encoder| run_frame(gpu, desc, scene, visible, caches, view, encoder, &targets));
                let settled = shot.stats.draws_waiting == 0 && caches.pipelines.pending() == 0;
                last = Some((shot.ldr, shot.stats));
                if settled {
                    break;
                }
                caches.pipelines.wait_idle();
            }
            last.expect("a round")
        }
        fn differing(a: &[u8], b: &[u8]) -> usize {
            a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0.iter()).filter(|(x, y)| x[..3].iter().zip(&y[..3]).any(|(p, q)| p.abs_diff(*q) > 2)).count()
        }

        let scenarios = [
            "scenarios\\multi\\turf\\turf",
            "scenarios\\multi\\elongation\\elongation",
            "scenarios\\solo\\06b_floodzone\\06b_floodzone",
            "scenarios\\solo\\03a_oldmombasa\\03a_oldmombasa",
        ];
        let tags = crate::core::test_kits::kit_tags(GameId::Halo2);
        let mut composed_levels = 0usize;
        let mut seen_levels = 0usize;
        let mut levels = 0usize;
        for scenario in scenarios {
            let file = tags.join(format!("{}.scenario", scenario.replace('\\', "/")));
            if !file.exists() {
                crate::core::test_kits::skip_missing("BLAM_TEST_H2EK", &file);
                continue;
            }
            let Some(gpu) = device::gpu_for(scenario) else { return };
            levels += 1;
            let definitions = crate::core::bundled::locate_definitions_root();
            let mut provider = SourceProvider::loose(&tags, GameId::Halo2, &definitions);
            let level = level_load(&mut provider, scenario, None, &CreationOptions::default()).unwrap_or_else(|error| panic!("{scenario}: {error:?}"));
            let assembly = halo2_level_assembly_with(&level, &mut provider, &Halo2AssemblyOptions::default());
            let source = LevelSource { tags_root: tags.clone(), game: GameId::Halo2, definitions_root: definitions, kit_root: None };
            let scene = build_halo2_level_scene(&level, &source, &assembly);
            let part = scene.halo2.as_ref().expect("a Halo 2 part");
            let attachments = part.object_flare_sources.iter().filter(|f| f.attachment).count();
            println!(
                "{scenario}: {} objects, {} object flares ({attachments} attachments), {} reflections",
                level.objects.len(),
                part.object_flare_sources.len(),
                part.object_flares.len()
            );
            for note in part.notes.iter().filter(|note| note.contains("object flare")).take(8) {
                println!("  note: {note}");
            }
            if part.object_flares.is_empty() {
                continue;
            }
            composed_levels += 1;
            // A frame whose flare stage holds source `source`'s reflections alone.
            let only = |source: usize, view: View| {
                let mut desc = part.frame_toggled(H2FrameToggles::default());
                let instances: Vec<(u32, f32)> = part.object_flares.iter().filter(|(s, _)| *s == source).map(|&(_, i)| (i, 1.0)).collect();
                if let Some(stage) = desc.stages.iter_mut().find(|stage| stage.name == LENS_FLARE_STAGE) {
                    stage.view = Some(Arc::new(StageView { view, visible: Some(VisibleSet { instances, objects: Vec::new() }), viewport: None }));
                }
                desc
            };
            let flares_off = H2FrameToggles { lens_flares: false, ..H2FrameToggles::default() };
            let mut caches = ResourceCaches::new(gpu, Budget { limit_bytes: u64::MAX });
            let look = |position: blam_tags::math::RealPoint3d, d: [f32; 3]| FreeCamera { position, yaw: d[1].atan2(d[0]), pitch: d[2].clamp(-1.0, 1.0).asin(), fov_y: 0.0, speed: 1.0 };
            let mut chosen = None;
            let mut tried = 0usize;
            // Eyes rejected before drawing: outside the active clusters, the
            // line back to the flare blocked, no starting cluster.
            let (mut outside, mut blocked, mut unstarted) = (0usize, 0usize, 0usize);
            'sources: for (index, source) in part.object_flare_sources.iter().enumerate() {
                if !part.object_flares.iter().any(|(s, _)| *s == index) {
                    continue;
                }
                let (p, f) = (source.submit.position, source.submit.forward);
                let directions = [
                    f,
                    normalize([1.0, 0.0, 0.25]),
                    normalize([-1.0, 0.0, 0.25]),
                    normalize([0.0, 1.0, 0.25]),
                    normalize([0.0, -1.0, 0.25]),
                    [0.0, 0.0, 1.0],
                    normalize([1.0, 0.0, 1.0]),
                    normalize([-1.0, 0.0, 1.0]),
                    normalize([0.0, 1.0, 1.0]),
                    normalize([0.0, -1.0, 1.0]),
                ];
                for direction in directions {
                    for distance in [2.0f32, 4.0, 8.0] {
                        let eye = point3d(std::array::from_fn(|k| p[k] + direction[k] * distance));
                        if level.collision.cluster_at(level.active, eye).is_none() {
                            outside += 1;
                            continue;
                        }
                        let back = blam_tags::math::RealVector3d { i: -direction[0] * distance * 0.9, j: -direction[1] * distance * 0.9, k: -direction[2] * distance * 0.9 };
                        if level.collision.test_vector(level.active, eye, back, blam_sim::physics::collision_bsp::CollisionTestFlags::front_facing()).is_some() {
                            blocked += 1;
                            continue;
                        }
                        let camera = look(eye, direction.map(|v| -v));
                        let view = camera.view(SIZE);
                        let mut state = CameraClusterState::default();
                        let visible = visible_level(&level, &scene, &camera, SIZE, false, &mut state);
                        if visible.start.is_none() {
                            unstarted += 1;
                            continue;
                        }
                        part.set_frame_view(view, visible.start, false);
                        let (with, stats) = draw(gpu, &mut caches, &only(index, view), &scene.scene, &visible.visible, &view);
                        let (off, _) = draw(gpu, &mut caches, &part.frame_toggled(flares_off), &scene.scene, &visible.visible, &view);
                        let changed = differing(&with, &off);
                        tried += 1;
                        println!("  tried object {} flare {} ({}) from {distance} wu: {changed} pixels change with it", source.object, source.flare, source.submit.flare.path);
                        if changed > 0 {
                            chosen = Some((index, camera, direction, stats));
                            break 'sources;
                        }
                        if tried >= 48 {
                            break 'sources;
                        }
                    }
                }
            }
            println!("  eyes rejected before drawing: {outside} outside the active clusters, {blocked} with the line back blocked, {unstarted} without a starting cluster");
            if tried == 0 {
                // Nothing drawn: no view to judge the flares by (reported).
                println!("  {scenario}: no eye near any object flare passes the camera checks; not judged");
                continue;
            }
            let Some((index, camera, direction, stats)) = chosen else { panic!("{scenario}: of {tried} views of an object flare, none sees it") };
            seen_levels += 1;
            assert_eq!(stats.pipelines_failed, 0, "{scenario}: object flare pipelines failed: {:?}", stats.errors);
            // Turned away: the flare behind the eye.
            let away = look(camera.position, direction);
            let away_view = away.view(SIZE);
            let mut state = CameraClusterState::default();
            let away_visible = visible_level(&level, &scene, &away, SIZE, false, &mut state);
            part.set_frame_view(away_view, away_visible.start, false);
            let (away_with, _) = draw(gpu, &mut caches, &only(index, away_view), &scene.scene, &away_visible.visible, &away_view);
            let (away_off, _) = draw(gpu, &mut caches, &part.frame_toggled(flares_off), &scene.scene, &away_visible.visible, &away_view);
            let away_changed = differing(&away_with, &away_off);
            println!("  object flare {index} turned away: {away_changed} pixels change with it");
            assert_eq!(away_changed, 0, "{scenario}: an object flare behind the eye changed the picture");
        }
        println!("{composed_levels} of {levels} levels compose an object flare, {seen_levels} see one");
        if levels > 0 {
            assert!(composed_levels > 0, "no level of {scenarios:?} composes an object flare");
            assert!(seen_levels > 0, "no level of {scenarios:?} has a view that sees an object flare");
        }
    }
}
