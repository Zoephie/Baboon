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
use crate::app::model_preview::gen3::shaders::Gen3Value;
use crate::app::model_preview::h4::lighting::h4_frame_value;
use crate::app::model_preview::h4::materials::shaders::{ExplicitStage, h4_explicit_path};
use crate::app::model_preview::load::TagReader;
use crate::app::model_preview::next::cache::shaders::ShaderStage;
use crate::app::model_preview::next::camera::View;
use crate::app::model_preview::next::games::halo3::level_frame::{BitmapSource, constant_texture};
use crate::app::model_preview::next::games::halo3::materials::{MemberValue, write_member};
use crate::app::model_preview::next::games::reach::imposters::{
    IMPOSTER_SELECT, IMPOSTER_STENCIL_REFERENCE, ImposterSelection, ImpostersPlaced, imposter_layout, place_imposters, try_imposter_layout,
};
use crate::app::model_preview::next::gpu::{CullKey, Filter, PassState, SamplerState, ShaderId};
use crate::app::model_preview::next::scene::material::{DrawContext, MaterialTexture};
use crate::app::model_preview::next::scene::{EntryName, MaterialEntry, MaterialId, MaterialPasses, PassRef, Scene, VertexKind, VisibleSet};
use crate::app::model_preview::next::stages::desc::TargetRef;
use crate::app::model_preview::next::stages::{PassFilter, Select, StageDesc, StageKind, StageView, TargetSet};
use crate::core::shader_interface::{TextureKind as InterfaceTextureKind, WgpuInterface};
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
        let sampler = SamplerState { address: [wgpu::AddressMode::ClampToEdge; 3], filter: Filter::Bilinear, anisotropy: 1, border: None };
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
    use crate::core::hlsl::wgpu_tests::naga_check;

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
        use crate::app::model_preview::next::camera::FreeCamera;
        use crate::app::model_preview::next::level::provider::SourceProvider;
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
        let mut provider = SourceProvider::loose(&tags, blam_tags::game::GameId::Halo4, &crate::core::bundled::locate_definitions_root());
        let level = level_load(&mut provider, scenario, None, &CreationOptions::default()).unwrap_or_else(|e| panic!("{scenario}: {e:?}"));
        let found = instance_imposters_load(&mut provider, &level);
        let mut scene = Scene::default();
        let mut shaders = H4Shaders::new(&source);
        let (imposters, built) = h4_imposters_layer(&mut scene, &found, &source, &mut shaders);
        println!("ca_warhouse imposters: {:?}; notes {:?}", built.placed, built.notes);
        assert!(built.placed.imposters > 100 && built.placed.notes.is_empty(), "{:?}", built.placed);
        assert_eq!(built.placed.rainbow_boxes, 0);
        let bounds = scene.meshes.iter().fold(crate::app::model_preview::next::scene::Aabb::EMPTY, |b, m| b.union(m.desc.bounds));
        let (centre, radius) = (bounds.center(), bounds.radius());
        let camera = |at: [f32; 3]| {
            let d: [f32; 3] = std::array::from_fn(|k| centre[k] - at[k]);
            let length = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1e-6);
            FreeCamera { position: RealPoint3d { x: at[0], y: at[1], z: at[2] }, yaw: d[1].atan2(d[0]), pitch: (d[2] / length).asin(), fov_y: 1.2, speed: 1.0 }.view([640, 360])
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
                let crate::app::model_preview::next::cache::shaders::StageSource::Glsl { source, fragment } = &stage.source else { continue };
                let kind = if *fragment { crate::core::hlsl::emit::Stage::Pixel } else { crate::core::hlsl::emit::Stage::Vertex };
                if let Err(e) = naga_check(source, kind) {
                    panic!("{technique}: {e}");
                }
            }
        }
        assert!(h4_imposter_pass(&mut shaders, &source, "no_such_technique").is_err());
    }
}
