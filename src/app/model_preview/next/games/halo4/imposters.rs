//! Halo 4's instance imposters on the wgpu renderer (package W8): the BSP
//! connect's build (`blam_sim::structures::structure_instance_imposters_reach`,
//! Reach's builder; Halo 4's own not read) drawn in the single-pass lighting
//! stage (stage 5: decorators and imposters, packed RGBk into the albedo,
//! 1-h4-level.md §2.3), then moved into the light by stage 12's composite
//! where their stencil bit 7 is set.
//!
//! # The draw (`c_imposter_renderer::render_instances` X `0x82A980F8`, 1-h4 §2.3)
//!
//! Explicit 117 (`rasterizer_globals.explicit shaders[117]`,
//! `explicit_shaders\imposters\render_instance_imposter`) on vertex type 26,
//! its `_default` technique (the polygon) for every imposter but the cards,
//! `albedo` (the card) for the cards, each on its `structure_instance_imposter`
//! pass. The polygon's colour is `rgb · 2^(a · 63.75 − 31.75) · brightness.x`
//! with `brightness` = the instance's `imposter brightness` + 1; the pixel
//! stage writes `PackRGBk(colour)` into the albedo and the encoded normal
//! into the normal. Z test and write, no cull, stencil mode 9 (stamps 0xA0:
//! bit 7 is stage 12's composite test).
//!
//! The vertex is Reach's ([`reach::imposters`]: four floats of world
//! position, the ARGB dword as D3DCOLOR's bytes), the mesh compression the
//! identity (`vs_mesh_position_compression_scale` 1, `_offset` 0). Which
//! imposters a view draws is Reach's per-view selection
//! ([`ImposterSelection`]): each whose fade, the inverse of its instance's,
//! is above 0, within the frustum.
//!
//! Deviations named: the stipple cross-fade (mode 20 at `0xA0 | (255 − fade)
//! >> 4`) needs the executor's per-draw reference (the decorators' note,
//! Lead): an imposter inside its instance's band draws whole beside it.
//! The frustum stands in for the clusters' MOPP query. Halo 4's builder is
//! taken to be Reach's (`[inferred]`, W1 to confirm in M).

use std::collections::HashMap;
use std::sync::Arc;

use blam_sim::structures::structure_instance_imposters_reach::{InstanceImposter, InstanceImposterKind, LevelInstanceImposters};

use super::decorators::{h4_stencil_mode, share_slot_samplers, translated_pass};
use super::level_frame::{ALBEDO_TARGET, H4Slot, NORMAL_TARGET};
use super::shaders::H4Shaders;
use blam_sim::render_methods::render_method_types::Gen3Value;
use crate::app::model_preview::h4::lighting::h4_frame_value;
use blam_shade::shader_compiler::material_shader_halo4::ExplicitStage;
use crate::app::model_preview::h4::materials::shaders::h4_explicit_path;
use crate::app::model_preview::load::TagReader;
use blam_render::rasterizer::rasterizer_shader_definitions::ShaderStage;
use blam_sim::render::render_view::View;
use blam_render::render::views::render_player_view::BitmapSource;
use blam_render::render::views::render_player_view::constant_texture;
use blam_render::render_methods::render_method_submit::MemberValue;
use blam_render::render_methods::render_method_submit::write_member;
use blam_render::structures::structure_instance_imposters_reach::IMPOSTER_SELECT;
use blam_render::structures::structure_instance_imposters_reach::IMPOSTER_STENCIL_REFERENCE;
use blam_render::structures::structure_instance_imposters_reach::ImposterSelection;
use blam_render::structures::structure_instance_imposters_reach::ImpostersPlaced;
use blam_render::structures::structure_instance_imposters_reach::imposter_layout;
use blam_render::structures::structure_instance_imposters_reach::place_imposters;
use blam_render::structures::structure_instance_imposters_reach::try_imposter_layout;
use blam_render::rasterizer::CullKey;
use blam_render::rasterizer::Filter;
use blam_render::rasterizer::PassState;
use blam_render::rasterizer::SamplerState;
use blam_render::rasterizer::ShaderId;
use blam_render::render_methods::render_method_submit::DrawContext;
use blam_render::render_methods::render_method_submit::MaterialTexture;
use blam_render::render_methods::render_method_submit::EntryName;
use blam_render::render_methods::render_method_submit::MaterialEntry;
use blam_render::render_methods::render_method_submit::MaterialId;
use blam_render::render_methods::render_method_submit::MaterialPasses;
use blam_render::render_methods::render_method_submit::PassRef;
use blam_render::render::render_scene::Scene;
use blam_render::render_methods::render_method_submit::VertexKind;
use blam_render::render::render_visibility::VisibleSet;
use blam_render::render::render_stages::TargetRef;
use blam_render::render::PassFilter;
use blam_render::render::Select;
use blam_render::render::StageDesc;
use blam_render::render::StageKind;
use blam_render::render::StageView;
use blam_render::render::TargetSet;
use blam_shade::interface::{TextureKind as InterfaceTextureKind, WgpuInterface};
use crate::core::source::TagSource;

/// The imposter stage's entry.
pub const H4_IMPOSTER: EntryName = EntryName("halo4_instance_imposter");

/// `render_instance_imposter`'s place in `rasterizer_globals.explicit shaders`.
pub const INSTANCE_IMPOSTER_EXPLICIT: usize = 117;

/// The technique pass both techniques draw on (`pass structure_instance_imposter`).
pub const IMPOSTER_PASS: &str = "structure_instance_imposter";

/// The state imposters draw in (module doc): both targets written.
pub fn h4_imposter_state() -> PassState {
    PassState {
        depth_write: true,
        cull: CullKey::NONE,
        stencil: h4_stencil_mode(9),
        write_mask: [wgpu::ColorWrites::ALL.bits() as u8, wgpu::ColorWrites::ALL.bits() as u8, 0, 0],
        ..PassState::default()
    }
}

/// The imposter stage from `view` over `visible`: into the albedo and the
/// normal with the depth, mode 9's reference.
pub fn h4_imposter_stage(view: &View, visible: Vec<(u32, f32)>) -> StageDesc {
    StageDesc {
        name: "instance imposters",
        kind: StageKind::Draw,
        targets: TargetSet { color: vec![ALBEDO_TARGET, NORMAL_TARGET], depth: Some(TargetRef::Depth), inputs: Vec::new() },
        select: Select { tags: IMPOSTER_SELECT, pass: PassFilter::All },
        entry: H4_IMPOSTER,
        stencil_reference: IMPOSTER_STENCIL_REFERENCE,
        view: Some(Arc::new(StageView { view: *view, visible: Some(VisibleSet { instances: visible, objects: Vec::new() }), viewport: None })),
        ..StageDesc::default()
    }
}

/// The sampler groups of an imposter pass: the atlas apart, one for the
/// rest (constant textures).
pub fn imposter_sampler_group(name: &str) -> u32 {
    u32::from(!name.contains("imposter_atlas"))
}

/// One imposter material: a technique's pass, the atlas for a card, the
/// brightness of its instances.
pub struct H4ImposterMaterial {
    pass: PassRef,
    interface: Arc<WgpuInterface>,
    stages: Arc<[ShaderStage]>,
    atlas: Option<MaterialTexture>,
    atlas_scale: [f32; 2],
    /// `imposter brightness` + 1.
    brightness: f32,
}

impl H4ImposterMaterial {
    fn value(&self, name: &str, view: &View) -> Option<MemberValue> {
        let floats = |v: [f32; 4]| Some(MemberValue::Value(Gen3Value::Floats(v)));
        match name {
            "vs_view_view_projection_matrix" => {
                let vp = view.view_projection();
                return Some(MemberValue::Matrix(std::array::from_fn(|i| vp[i / 4][i % 4])));
            }
            "vs_view_camera_position" | "ps_camera_position" => {
                let [x, y, z] = view.position;
                return floats([x, y, z, 0.0]);
            }
            "vs_view_camera_backward" => {
                let [x, y, z] = view.forward;
                return floats([-x, -y, -z, 0.0]);
            }
            "vs_mesh_position_compression_scale" => return floats([1.0, 1.0, 1.0, 0.0]),
            "vs_mesh_position_compression_offset" => return floats([0.0; 4]),
            name if name.contains("atlas_tile_texcoord_scalar") => return floats([self.atlas_scale[0], self.atlas_scale[1], 0.0, 0.0]),
            name if name.contains("brightness") => return floats([self.brightness; 4]),
            _ => {}
        }
        h4_frame_value(name).map(MemberValue::Value)
    }
}

impl MaterialPasses for H4ImposterMaterial {
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef> {
        let _ = vertex;
        (entry == H4_IMPOSTER).then(|| self.pass.clone())
    }

    fn merges_instances(&self, entry: EntryName) -> bool {
        let _ = entry;
        false
    }

    /// The atlas at `k_ps_texture_imposter_atlas`; white for the vMF table,
    /// which neither technique samples.
    fn draw_textures(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<MaterialTexture> {
        let _ = (entry, draw);
        let mut bindings: Vec<_> = self.interface.textures.iter().collect();
        bindings.sort_by_key(|binding| binding.binding);
        let textures = bindings
            .iter()
            .map(|binding| match (&self.atlas, binding.name.contains("imposter_atlas")) {
                (Some(atlas), true) => atlas.clone(),
                _ => constant_texture(binding.kind, [255; 4]),
            })
            .collect();
        share_slot_samplers(&bindings, textures)
    }

    fn draw_uniforms(&self, entry: EntryName, draw: &DrawContext<'_>) -> Vec<u8> {
        let _ = entry;
        let Some(block) = self.interface.block.as_ref() else { return Vec::new() };
        let mut bytes = vec![0u8; block.size as usize];
        for member in &block.members {
            if let Some(value) = self.value(&member.name, draw.view) {
                write_member(&mut bytes, member, &value);
            }
        }
        bytes
    }

    fn stage(&self, id: ShaderId) -> Option<ShaderStage> {
        self.stages.iter().find(|stage| stage.id() == id).cloned()
    }
}

/// Technique `technique` of explicit 117 on its imposter pass, translated
/// and patched, on the imposter layout in the imposter state; the paths it
/// read (so a gate can name the file).
pub fn h4_imposter_pass(shaders: &mut H4Shaders, source: &TagSource, technique: &str) -> Result<(PassRef, Arc<WgpuInterface>, Vec<ShaderStage>, String), String> {
    let reader = TagReader::new(source);
    let vertex_path = h4_explicit_path(&reader, INSTANCE_IMPOSTER_EXPLICIT, ExplicitStage::Vertex)?;
    let pixel_path = h4_explicit_path(&reader, INSTANCE_IMPOSTER_EXPLICIT, ExplicitStage::Pixel)?;
    let (stages, vertex, fragment, interface) =
        translated_pass(shaders, &vertex_path, &pixel_path, technique, (IMPOSTER_PASS, IMPOSTER_PASS), &[], &imposter_sampler_group, "halo4 instance imposter")?;
    let pass = PassRef { vertex, fragment: Some(fragment), layout: imposter_layout().id(), interface: Some(interface.clone()), state: h4_imposter_state() };
    Ok((pass, interface, stages, vertex_path))
}

/// The level's imposters, made per view.
#[derive(Debug, Clone, Default)]
pub struct H4Imposters {
    pub selection: ImposterSelection,
}

impl H4Imposters {
    /// `view`'s imposter stage at the decorators' slot (stage 5), none when
    /// no imposter shows.
    pub fn stages(&self, view: &View) -> Vec<(H4Slot, StageDesc)> {
        let visible = self.selection.visible(view);
        if visible.is_empty() {
            return Vec::new();
        }
        vec![(H4Slot::Decorators, h4_imposter_stage(view, visible))]
    }
}

/// What [`h4_imposters_layer`] added.
#[derive(Debug, Clone, Default)]
pub struct H4ImpostersBuilt {
    pub placed: ImpostersPlaced,
    pub notes: Vec<String>,
}

type MadePass = Result<(PassRef, Arc<WgpuInterface>, Arc<[ShaderStage]>), String>;

/// Every Halo 4 BSP's imposters into `scene` (module doc): one material per
/// BSP, technique and brightness, a mesh and instance each.
pub fn h4_imposters_layer(scene: &mut Scene, found: &LevelInstanceImposters, source: &TagSource, shaders: &mut H4Shaders) -> (H4Imposters, H4ImpostersBuilt) {
    let mut built = H4ImpostersBuilt::default();
    if let Err(why) = try_imposter_layout() {
        built.notes.push(format!("imposters left out: {why}"));
        return (H4Imposters::default(), built);
    }
    let mut passes: HashMap<&'static str, MadePass> = HashMap::new();
    let mut materials: HashMap<(u8, bool, u32), MaterialId> = HashMap::new();
    let atlas_of: HashMap<u8, (Option<String>, [f32; 2])> = found.bsps.iter().map(|b| (b.bsp, (b.atlas.as_ref().map(|a| a.path.clone()), b.atlas_tile_scale))).collect();
    let mut material_for = |scene: &mut Scene, bsp: u8, imposter: &InstanceImposter| -> Result<MaterialId, String> {
        let card = imposter.kind == InstanceImposterKind::Card;
        let brightness = imposter.brightness + 1.0;
        let key = (bsp, card, brightness.to_bits());
        if let Some(&known) = materials.get(&key) {
            return Ok(known);
        }
        let technique = if card { "albedo" } else { "_default" };
        let made = passes
            .entry(technique)
            .or_insert_with(|| h4_imposter_pass(shaders, source, technique).map(|(pass, interface, stages, _)| (pass, interface, Arc::from(stages))));
        let (pass, interface, stages) = made.as_ref().map_err(Clone::clone)?;
        let (atlas_path, atlas_scale) = atlas_of.get(&bsp).cloned().unwrap_or((None, [0.0; 2]));
        if card && atlas_path.is_none() {
            return Err("a card in a BSP whose imposter tag names no atlas".to_owned());
        }
        let sampler = SamplerState { address: [wgpu::AddressMode::ClampToEdge; 3], filter: Filter::Bilinear, anisotropy: 1, border: None, lod: [None; 2] };
        let atlas = atlas_path.filter(|_| card).map(|path| BitmapSource { source: source.clone(), path, image: 0, kind: InterfaceTextureKind::D2 }.texture(sampler));
        let id = MaterialId(scene.materials.len() as u32);
        scene.materials.push(MaterialEntry {
            passes: Arc::new(H4ImposterMaterial { pass: pass.clone(), interface: Arc::clone(interface), stages: Arc::clone(stages), atlas, atlas_scale, brightness }),
        });
        materials.insert(key, id);
        Ok(id)
    };
    let (selection, placed) = place_imposters(scene, found, &mut material_for);
    built.placed = placed;
    built.notes.extend(found.warnings.iter().map(|w| format!("imposters: {w}")));
    (H4Imposters { selection }, built)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::harness::kit::kit_source;
    use crate::core::game::GameId;
    use blam_shade::hlsl::naga_check::naga_check;

    /// The state writes both targets in mode 9; the stage draws into the
    /// albedo and normal at the decorators' slot, stamping bit 7 (what stage
    /// 12's mode 25 composites), where the decorators' whole reference 0xAF
    /// also does (the control: mode 25 fails on a pixel without bit 7).
    #[test]
    fn h4_imposters_stamp_the_composite_bit() {
        let state = h4_imposter_state();
        assert_eq!(state.stencil, h4_stencil_mode(9));
        let stamped = IMPOSTER_STENCIL_REFERENCE & state.stencil.state().write_mask;
        let composite = h4_stencil_mode(25).state();
        assert_eq!(stamped & composite.read_mask, 0x80);
        assert_eq!(0x20 & composite.read_mask, 0, "a pixel with bit 5 alone is not composited");
        let stage = h4_imposter_stage(&View::default(), vec![(1, 1.0)]);
        assert_eq!(stage.targets.color, vec![ALBEDO_TARGET, NORMAL_TARGET]);
        assert_eq!((imposter_sampler_group("k_ps_texture_imposter_atlas"), imposter_sampler_group("k_ps_texture_vmf_diffuse")), (0, 1));
    }

    /// With `BLAM_TEST_H4EK`: `ca_warhouse`'s imposters place with their
    /// materials (none left out), a view from far outside shows them and a
    /// view at an imposter's own instance does not show it (the control).
    #[test]
    fn warhouse_imposters_place_and_show_from_afar() {
        use blam_sim::camera::flying_camera::FlyingCamera;
        use blam_sim::objects::object_placement::CreationOptions;
        use blam_sim::scenario::scenario_zone_state::level_load;
        use blam_sim::structures::structure_instance_imposters_reach::instance_imposters_load;
        use blam_tags::math::RealPoint3d;
        let Some(source) = kit_source(GameId::Halo4) else {
            eprintln!("warhouse_imposters_place_and_show_from_afar: kit skipped (no Halo 4 kit)");
            return;
        };
        let tags = crate::core::test_kits::kit_tags(blam_tags::game::GameId::Halo4);
        let scenario = "levels\\multi\\ca_warhouse\\ca_warhouse";
        let provider = crate::core::source::store::loose_tags(&tags, blam_tags::game::GameId::Halo4, &crate::core::bundled::locate_definitions_root());
        let level = level_load(&provider, scenario, None, &CreationOptions::default()).unwrap_or_else(|e| panic!("{scenario}: {e:?}"));
        let found = instance_imposters_load(&provider, &level);
        let mut scene = Scene::default();
        let mut shaders = H4Shaders::new(&source);
        let (imposters, built) = h4_imposters_layer(&mut scene, &found, &source, &mut shaders);
        println!("ca_warhouse imposters: {:?}; notes {:?}", built.placed, built.notes);
        assert!(built.placed.imposters > 100 && built.placed.notes.is_empty(), "{:?}", built.placed);
        assert_eq!(built.placed.rainbow_boxes, 0);
        let bounds = scene.meshes.iter().fold(blam_sim::math::bounds::Aabb::EMPTY, |b, m| b.union(m.desc.bounds));
        let (centre, radius) = (bounds.center(), bounds.radius());
        let camera = |at: [f32; 3]| {
            let d: [f32; 3] = std::array::from_fn(|k| centre[k] - at[k]);
            let length = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1e-6);
            FlyingCamera { position: RealPoint3d { x: at[0], y: at[1], z: at[2] }, yaw: d[1].atan2(d[0]), pitch: (d[2] / length).asin(), fov_y: 1.2, speed: 1.0 }.view([640, 360])
        };
        // Past every transition distance from anywhere in the level.
        let farthest = imposters.selection.entries.iter().map(|e| e.imposter.transition_distance).fold(0.0f32, f32::max);
        let off = farthest + 2.0 * radius;
        let far = camera([centre[0] + off * 0.9, centre[1], centre[2] + off * 0.43]);
        let shown = imposters.selection.visible(&far);
        let total = imposters.selection.entries.len();
        println!("ca_warhouse from {off} wu: {} of {total} imposters shown (farthest transition {farthest})", shown.len());
        assert!(shown.len() * 10 >= total * 9, "{} of {total} shown from past every transition distance", shown.len());
        let entry = &imposters.selection.entries[0];
        let near = camera(entry.imposter.world_center);
        assert!(!imposters.selection.visible(&near).iter().any(|(i, _)| *i == entry.scene), "an imposter shows at its own instance");
    }

    /// With `BLAM_TEST_H4EK`: explicit 117 is the kit's
    /// `render_instance_imposter`, and both techniques translate, link and
    /// validate in naga on the imposter pass; a technique the file lacks is
    /// refused (the control).
    #[test]
    fn halo4_instance_imposter_passes_validate_in_naga() {
        let Some(source) = kit_source(GameId::Halo4) else {
            eprintln!("halo4_instance_imposter_passes_validate_in_naga: kit skipped (no Halo 4 kit)");
            return;
        };
        let mut shaders = H4Shaders::new(&source);
        for technique in ["_default", "albedo"] {
            let (pass, interface, stages, path) = h4_imposter_pass(&mut shaders, &source, technique).unwrap_or_else(|e| panic!("{technique}: {e}"));
            eprintln!("NOTE explicit {INSTANCE_IMPOSTER_EXPLICIT} {technique}: {path}, {} block bytes, {} textures", interface.block.as_ref().map_or(0, |b| b.size), interface.textures.len());
            assert!(path.contains("render_instance_imposter"), "explicit {INSTANCE_IMPOSTER_EXPLICIT} is {path}");
            assert_eq!(pass.layout, imposter_layout().id());
            for stage in &stages {
                let blam_render::rasterizer::rasterizer_shader_definitions::StageSource::Glsl { source, fragment } = &stage.source else { continue };
                let kind = if *fragment { blam_shade::hlsl::emit::Stage::Pixel } else { blam_shade::hlsl::emit::Stage::Vertex };
                if let Err(e) = naga_check(source, kind) {
                    panic!("{technique}: {e}");
                }
            }
        }
        assert!(h4_imposter_pass(&mut shaders, &source, "no_such_technique").is_err());
    }

    /// With the H2AMP kit, at the user's ca_sanctuary cameras (game field
    /// of view, every layer on). (1) From (−31, 22.04, 4.68) the instance
    /// imposters, read in memory order, draw the cliffs' rock and the
    /// foliage cards: few of the pixels they cover are blue. The control
    /// swaps each imposter vertex's colour to D3DCOLOR order (the old
    /// upload). Its imposters turn blue (the user's blue rocks), and its
    /// cards turn into striped slats. (2) From (−1.96, −7.40, 4.75) the
    /// plasma grenades' object imposters (and their bloom) draw no saturated red. The control
    /// sets each record's diffuse `.w` to 1, which is what the old `float3`
    /// upload fed H2AMP's `.abgr`, and the red dots come back.
    #[test]
    fn ca_sanctuary_imposters_draw_their_own_colours() {
        use blam_render::cache::Budget;
        use blam_render::cache::ResourceCaches;
        use blam_sim::camera::flying_camera::FlyingCamera;
        use crate::app::model_preview::next::games::halo4::object_imposters::{ObjectImposterPacking, object_imposter_layout_for};
        use blam_render::rasterizer::SceneTargets;
        use blam_render::rasterizer::read_back_rgba8;
        use crate::app::model_preview::next::host::layers::{LevelLayers, layered_frame, visible_level_layered};
        use blam_render::render::render_debug_structure::DebugColour;
        use blam_render::render::render::LevelMoment;
        use blam_render::render::render::advance_level;
        use blam_render::render::render::draw_until_ready;
        use blam_render::render::render::scene_at;
        use crate::app::model_preview::next::level::load::{LevelRequest, LoadedLevel, load_level};
        use blam_sim::visibility::visibility_collection::CameraClusterState;
        use blam_tags::math::RealPoint3d;
        // The user's picture size: the grenades are a few pixels across.
        const SIZE: [u32; 2] = [1476, 946];
        let game = GameId::Halo2Amp;
        let tags = crate::core::test_kits::kit_tags(game);
        let file = tags.join("levels/sway/ca_sanctuary/ca_sanctuary.scenario");
        if !file.exists() {
            crate::core::test_kits::skip_missing("BLAM_TEST_H2AEK", &file);
            return;
        }
        let Some(gpu) = blam_render::harness::device::gpu_for("ca_sanctuary_imposters_draw_their_own_colours") else { return };
        let request = LevelRequest {
            tags_root: tags,
            kit_root: None,
            game,
            definitions_root: crate::core::bundled::locate_definitions_root(),
            scenario: "levels\\sway\\ca_sanctuary\\ca_sanctuary".to_owned(),
            document: None,
            selection: None,
        };
        let mut loaded: LoadedLevel = Arc::into_inner(load_level(request).expect("ca_sanctuary loads")).expect("the test holds the only reference to the level");
        let camera = |p: [f32; 3], yaw: f32, pitch: f32| FlyingCamera {
            position: RealPoint3d { x: p[0], y: p[1], z: p[2] },
            yaw,
            pitch,
            fov_y: crate::app::model_preview::next::host::input::level_fov_y(Some(game), None, SIZE),
            speed: 1.0,
        };
        // The still from `camera`, without the stage `drop` when named.
        let shoot = |loaded: &LoadedLevel, camera: &FlyingCamera, drop: Option<&str>| -> Vec<[u8; 4]> {
            let mut walk = CameraClusterState::default();
            let visible = visible_level_layered(&loaded.level, &loaded.scene, camera, SIZE, false, &mut walk, LevelLayers::ALL_ON);
            advance_level(&loaded.scene, camera, SIZE, LevelMoment::still(0.0));
            let scene = scene_at(&loaded.scene.scene, 0.0);
            let mut frame = layered_frame(&loaded.scene, DebugColour::Game, LevelLayers::ALL_ON);
            if let Some(name) = drop {
                let before = frame.stages.len();
                frame.stages.retain(|s| s.name != name);
                assert!(frame.stages.len() < before, "the frame has a stage {name:?}");
            }
            let targets = SceneTargets::new(gpu, SIZE);
            let mut caches = ResourceCaches::new(gpu, Budget::default());
            let stats = draw_until_ready(gpu, &frame, &scene, &visible.visible, &mut caches, &camera.view(SIZE), &targets);
            assert_eq!(stats.draws_waiting, 0, "every draw ready");
            read_back_rgba8(gpu, &targets.ldr).as_chunks::<4>().0.to_vec()
        };
        // The pixels `stage` changes (its draws and their bloom: they differ
        // when it is dropped), and how many of those it makes `wrong`.
        let count = |loaded: &LoadedLevel, camera: &FlyingCamera, stage: &str, wrong: &dyn Fn([u8; 4]) -> bool| {
            let whole = shoot(loaded, camera, None);
            let without = shoot(loaded, camera, Some(stage));
            let drawn: Vec<([u8; 4], [u8; 4])> = whole.iter().zip(&without).filter(|(a, b)| a != b).map(|(a, b)| (*a, *b)).collect();
            // A pixel `wrong` picks only with the stage: a lamp already red
            // without it (the doorway's orange light, whose glow the stage
            // nudges) is not the stage's.
            (drawn.len(), drawn.iter().filter(|(a, b)| wrong(*a) && !wrong(*b)).count())
        };
        let blue = |p: [u8; 4]| i32::from(p[2]) > i32::from(p[0]) + 20 && p[2] > p[1];
        let red = |p: [u8; 4]| p[0] > 160 && i32::from(p[0]) > 2 * i32::from(p[1]).max(i32::from(p[2]));
        // Rewrites every mesh on `layout` with `edit` over each record.
        let rewrite = |loaded: &mut LoadedLevel, layout: &blam_render::render::render_mesh::VertexLayout, edit: &dyn Fn(&mut [u8])| {
            let (id, stride) = (layout.id(), layout.stride);
            let mut meshes = 0;
            let level_scene = Arc::get_mut(&mut loaded.scene).expect("the test holds the only reference to the level scene");
            for mesh in &mut level_scene.scene.meshes {
                if mesh.desc.layout.id() != id {
                    continue;
                }
                let mut bytes = mesh.desc.vertices.to_vec();
                bytes.chunks_exact_mut(stride as usize).for_each(edit);
                mesh.desc.vertices = Arc::from(bytes);
                meshes += 1;
            }
            meshes
        };

        let instance_layout = imposter_layout();
        let object_layout = object_imposter_layout_for(ObjectImposterPacking::Halo2Amp).expect("the H2AMP layout");

        // (1) The instance imposters.
        let slats = camera([-31.0, 22.04, 4.68], -0.58, 0.11);
        let (drawn, blue_px) = count(&loaded, &slats, "instance imposters", &blue);
        println!("instance imposters from (-31, 22.04, 4.68): {drawn} px, {blue_px} blue");
        assert!(drawn > 2000, "the imposters draw ({drawn} px)");
        let swapped = rewrite(&mut loaded, &instance_layout, &|record| record.swap(16, 18));
        assert!(swapped > 0, "the level has imposter meshes");
        let (control_drawn, control_blue) = count(&loaded, &slats, "instance imposters", &blue);
        println!("control, D3DCOLOR order: {control_drawn} px, {control_blue} blue");
        rewrite(&mut loaded, &instance_layout, &|record| record.swap(16, 18));
        assert!(blue_px * 10 < drawn, "{blue_px} of {drawn} imposter px are blue");
        assert!(control_blue > 2 * blue_px + 1000, "control: read as D3DCOLOR the imposters turn blue ({control_blue} of {control_drawn} px, against {blue_px})");

        // (2) The plasma grenades' object imposters.
        let grenades = camera([-1.96, -7.40, 4.75], 0.4, -0.05);
        let (drawn, red_px) = count(&loaded, &grenades, "object imposters", &red);
        println!("object imposters from (-1.96, -7.40, 4.75): {drawn} px, {red_px} saturated red");
        assert!(drawn > 0, "the grenades' imposters draw");
        let edited = rewrite(&mut loaded, &object_layout, &|record| record[40..44].copy_from_slice(&1.0f32.to_le_bytes()));
        assert!(edited > 0, "the level has H2AMP object imposter meshes");
        let (control_drawn, control_red) = count(&loaded, &grenades, "object imposters", &red);
        println!("control, the old float3 upload: {control_drawn} px, {control_red} saturated red");
        assert!(red_px <= 2, "the grenades' imposters draw {red_px} saturated red px");
        assert!(control_red >= 10 && control_red > 4 * red_px, "control: diffuse .w = 1 draws them red ({control_red} of {control_drawn} px, against {red_px})");
    }
}
