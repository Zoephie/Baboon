//! ODST's shaders for the wgpu renderer: every pass Halo 3 has, through
//! [`Halo3Shaders`] (ODST's render methods compile as Halo 3's: one source
//! folder, one dialect), and the one entry Halo 3 lacks, `stipple` (index
//! 18 of ODST's `entry_point_enum`, 1-odst-level.md section 2.2), which S-2
//! refuses ("Halo 3 has none") and this file translates through the same
//! gen3 translator.
//!
//! `stipple` is the instance fade's pre-pass (1-odst section 4.2;
//! `render_instance_mesh_part`, ODST `0x1409403D0`): colour writes off,
//! stencil mode 21 (`c_rasterizer::set_stencil_mode`, ODST `0x14090E330`),
//! drawn with `stipple_vs` / `stipple_ps` of `entry_points.fx` (`terrain.fx`
//! has its own pair, without the alpha test). `stipple_ps` is
//! `stipple_test(screen position)` — `clip(stipple_threshold -
//! stipple_texture.Load(xy & 7).r)` (`stipple.fx`) — then the method's
//! `calc_alpha_test_ps`. Halo 3 MCC has no such entry: its fade is a dither
//! written into stencil bits 0–5 once per frame (Ares
//! `rasterizer/rasterizer_stipple.cpp`, `rasterizer_stipple_initialize`) and
//! compared per part (`rasterizer_stipple_set_fade_byte`); that difference
//! is ODST's binary over Ares, read in ODST's `render_instance_mesh_part`.

use std::collections::HashMap;
use std::sync::Arc;

use super::stipple::{OdstStencilMode, stencil_mode};
use crate::app::model_preview::gen3::shaders::Gen3Sources;
use blam_tags::render_method::RenderMethodDefinition;
use crate::app::model_preview::next::games::halo3::shaders::{Halo3Shaders, Halo3Stage, Halo3Vertex, halo3_layout};
use blam_render::rasterizer::CullKey;
use blam_render::rasterizer::PassState;
use blam_render::rasterizer::ShaderId;
use blam_render::render_methods::render_method_submit::PassRef;
use blam_shade::hlsl::emit::{Backend, Stage, link};
use blam_shade::interface::WgpuInterface;
use crate::core::source::TagSource;

/// ODST's fade pre-pass entry (1-odst section 2.2: `entry_point_enum` 18).
pub const STIPPLE_ENTRY: &str = "stipple";

/// The vertex types `VERTEX_TYPES` numbers (`gen3::shaders`), as
/// [`Halo3Vertex`] does.
fn vertex_index(vertex: Halo3Vertex) -> usize {
    match vertex {
        Halo3Vertex::World => 0,
        Halo3Vertex::Rigid => 1,
        Halo3Vertex::Skinned => 2,
        Halo3Vertex::FlatWorld => 3,
        Halo3Vertex::FlatRigid => 4,
    }
}

/// What a stipple pass is translated from.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct StippleKey {
    definition: String,
    options: Vec<usize>,
    vertex: Halo3Vertex,
}

/// FNV-1a over `text`, the stage kind first (S-2's identity of a stage, so
/// one stage translated by either half has one id).
fn shader_id(text: &str, stage: Stage) -> ShaderId {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let kind = [u8::from(stage == Stage::Pixel)];
    for byte in kind.iter().chain(text.as_bytes()) {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    ShaderId(hash)
}

/// The stipple pre-pass's state (mode 21): no colour, depth tested (the
/// renderer's reversed test) and not written, nothing culled (the level's
/// passes cull nothing: `Halo3MaterialBuilder::pass`), stencil bit 0
/// replaced by the stage's reference 1 where the pixel survives the clip.
pub fn stipple_state() -> PassState {
    PassState {
        depth_write: false,
        cull: CullKey::NONE,
        stencil: stencil_mode(OdstStencilMode::StipplePrePass),
        write_mask: [0; 4],
        ..PassState::default()
    }
}

/// A kit's ODST passes: Halo 3's through [`Halo3Shaders`], and `stipple`.
pub struct OdstShaders {
    halo3: Halo3Shaders,
    sources: Gen3Sources,
    stages: HashMap<ShaderId, Halo3Stage>,
    passes: HashMap<StippleKey, Result<PassRef, Arc<str>>>,
}

impl OdstShaders {
    pub fn new(source: &TagSource) -> Self {
        Self { halo3: Halo3Shaders::new(source), sources: Gen3Sources::new(source), stages: HashMap::new(), passes: HashMap::new() }
    }

    /// Every entry but `stipple`: Halo 3's translation, unchanged.
    #[cfg(test)]
    pub fn halo3(&mut self) -> &mut Halo3Shaders {
        &mut self.halo3
    }

    /// The render method definition at `path`, read once.
    #[cfg(test)]
    pub fn definition(&mut self, path: &str) -> Option<Arc<RenderMethodDefinition>> {
        self.halo3.definition(path)
    }

    /// A stage either half kept.
    pub fn stage(&self, id: ShaderId) -> Option<&Halo3Stage> {
        self.stages.get(&id).or_else(|| self.halo3.stage(id))
    }

    /// `definition`'s `stipple` pass on `vertex` with `options`: its two
    /// stages translated for wgpu and linked, in [`stipple_state`]. A
    /// definition that lists no `stipple` entry (Halo 3's, or a family
    /// ODST gave none) is refused, as is a blended method: the pre-pass is
    /// drawn only for opaque instance parts (`render_instance_mesh_part`
    /// runs in the albedo and static lighting passes, which draw opaque
    /// parts; 1-odst section 4.1).
    pub fn stipple_pass(&mut self, definition: &RenderMethodDefinition, options: &[usize], vertex: Halo3Vertex) -> Result<PassRef, String> {
        if !definition.entry_points.iter().any(|known| known == STIPPLE_ENTRY) {
            return Err(format!("{} has no stipple entry point (an ODST definition lists it as entry 18)", definition.path));
        }
        let key = StippleKey { definition: definition.path.clone(), options: options.to_vec(), vertex };
        if let Some(known) = self.passes.get(&key) {
            return known.clone().map_err(|error| error.to_string());
        }
        let made = self
            .sources
            .translate_entry_for(Backend::Wgpu450, &[], definition, options, STIPPLE_ENTRY, vertex_index(vertex), false)
            .and_then(|(vertex_stage, pixel_stage)| link(&vertex_stage, &pixel_stage, &[]))
            .map(|linked| {
                let vertex_id = shader_id(&linked.vertex, Stage::Vertex);
                let pixel_id = shader_id(&linked.pixel, Stage::Pixel);
                self.stages.entry(vertex_id).or_insert_with(|| Halo3Stage { source: Arc::from(linked.vertex), stage: Stage::Vertex });
                self.stages.entry(pixel_id).or_insert_with(|| Halo3Stage { source: Arc::from(linked.pixel), stage: Stage::Pixel });
                PassRef {
                    vertex: vertex_id,
                    fragment: Some(pixel_id),
                    layout: halo3_layout(vertex),
                    interface: Some(Arc::<WgpuInterface>::new(linked.interface)),
                    state: stipple_state(),
                }
            })
            .map_err(|error| Arc::<str>::from(format!("{} stipple: {error}", definition.path)));
        self.passes.insert(key, made.clone());
        made.map_err(|error| error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::harness::kit::{kit_root, kit_source_at};
    use crate::app::model_preview::load::TagReader;
    use crate::core::game::GameId;
    use blam_shade::hlsl::naga_check::{block_disagreement, naga_check};
    use blam_tags::render_method::RenderMethod;
    use std::collections::{BTreeMap, BTreeSet};

    /// The level entries an ODST structure part selects (as Halo 3's, plus
    /// the stipple pre-pass), each tried on world and rigid.
    const LEVEL_ENTRIES: [&str; 5] = ["albedo", "static_per_pixel", "static_per_vertex", "static_sh", "static_prt_quadratic"];

    fn validate(shaders: &OdstShaders, pass: &PassRef) -> Result<(), String> {
        let interface = pass.interface.as_deref().ok_or("a pass without an interface")?;
        for id in [Some(pass.vertex), pass.fragment].into_iter().flatten() {
            let stage = shaders.stage(id).ok_or("a pass naming a stage not kept")?;
            let module = naga_check(&stage.source, stage.stage)?;
            if let Some(error) = block_disagreement(&module, interface) {
                return Err(error);
            }
        }
        Ok(())
    }

    /// Tag path → (definition path, options).
    type LevelMethods = BTreeMap<String, (String, Vec<usize>)>;

    /// Every render method of `scenario`'s BSPs' materials: tag path →
    /// (definition path, options). `None` when the scenario is missing.
    fn level_methods(reader: &TagReader, scenario: &str) -> Option<(usize, LevelMethods)> {
        let scenario = reader.load(scenario, "scenario", *b"scnr").ok()?;
        let mut methods = BTreeMap::new();
        let mut bsps = 0;
        for bsp in blam_sim::tag_files::tag_fields::elements(scenario.root(), "structure bsps") {
            let Some(path) = bsp.read_tag_ref_path("structure bsp") else { continue };
            let Ok(sbsp) = reader.load(&path, "scenario_structure_bsp", *b"sbsp") else { continue };
            bsps += 1;
            for material in blam_sim::tag_files::tag_fields::elements(sbsp.root(), "materials") {
                let Some((group, method_path)) = material.read_tag_ref_with_group("render method") else { continue };
                let Some(extension) = blam_tags::paths::group_tag_to_extension(group) else { continue };
                let Ok(tag) = reader.load(&method_path, extension, group.to_be_bytes()) else { continue };
                let Ok(found) = RenderMethod::from_tag(&tag) else { continue };
                let options = found.options.iter().map(|option| (*option).max(0) as usize).collect();
                methods.insert(method_path, (found.definition_path, options));
            }
        }
        Some((bsps, methods))
    }

    /// The gate on one ODST level: every structure render method, each
    /// level entry it has on world and rigid, and `stipple` wherever the
    /// definition lists it, translated, linked and validated in naga.
    /// Prints counts; fails on any refusal. The control: Halo 3's
    /// translator refuses the same stipple entry (S-2), so the pass here is
    /// ODST's own work.
    fn level_passes_validate(scenario: &str, name: &str) {
        let Some(root) = kit_root(GameId::Halo3Odst) else { return };
        let source = kit_source_at(&root, GameId::Halo3Odst);
        let reader = TagReader::new(&source);
        let Some((bsps, methods)) = level_methods(&reader, scenario) else {
            crate::core::test_kits::skip_missing("BLAM_TEST_ODSTEK", &root.join(format!("{scenario}.scenario")));
            return;
        };
        let mut shaders = OdstShaders::new(&source);
        let (mut passes, mut stipples, mut without, mut halo3_refusals) = (0usize, 0usize, 0usize, 0usize);
        let mut failures = Vec::new();
        let mut pairs = BTreeSet::new();
        for (tag, (definition_path, options)) in &methods {
            let Some(definition) = shaders.definition(definition_path) else {
                failures.push(format!("{tag}: {definition_path} did not read"));
                continue;
            };
            if definition.name == "water" {
                continue;
            }
            let opaque = blam_sim::render::render_blend::RenderMethodDefinitionBlend::blend(&*definition, options) == blam_sim::render::render_blend::Gen3Blend::Opaque;
            for vertex in [Halo3Vertex::World, Halo3Vertex::Rigid] {
                for entry in LEVEL_ENTRIES.iter().filter(|e| definition.entry_points.iter().any(|k| k == *e)) {
                    match shaders.halo3().method_pass(&definition, options, entry, vertex, &[]) {
                        Ok(pass) => match validate(&shaders, &pass) {
                            Ok(()) => {
                                passes += 1;
                                pairs.insert((pass.vertex.0, pass.fragment.map_or(0, |f| f.0)));
                            }
                            Err(e) => failures.push(format!("{tag} {entry} {vertex:?}: {}", e.lines().take(3).collect::<Vec<_>>().join(" "))),
                        },
                        Err(e) => failures.push(format!("{tag} {entry} {vertex:?}: {e}")),
                    }
                }
                if !definition.entry_points.iter().any(|k| k == STIPPLE_ENTRY) {
                    without += 1;
                    continue;
                }
                if shaders.halo3().method_pass(&definition, options, STIPPLE_ENTRY, vertex, &[]).is_err() {
                    halo3_refusals += 1;
                }
                if !opaque {
                    continue;
                }
                match shaders.stipple_pass(&definition, options, vertex) {
                    Ok(pass) => match validate(&shaders, &pass) {
                        Ok(()) => {
                            stipples += 1;
                            assert_eq!(pass.state.write_mask, [0; 4], "the pre-pass writes no colour");
                            let interface = pass.interface.as_deref().unwrap();
                            let block = interface.block.as_ref().map(|b| b.members.iter().any(|m| m.name == "stipple_threshold"));
                            assert_eq!(block, Some(true), "{tag}: the pre-pass reads stipple_threshold");
                            assert!(
                                interface.textures.iter().any(|t| t.name.trim_start_matches("GlobalTexture_") == "stipple_texture"),
                                "{tag}: the pre-pass samples the dither"
                            );
                        }
                        Err(e) => failures.push(format!("{tag} stipple {vertex:?}: {}", e.lines().take(3).collect::<Vec<_>>().join(" "))),
                    },
                    Err(e) => failures.push(format!("{tag} stipple {vertex:?}: {e}")),
                }
            }
        }
        eprintln!(
            "NOTE {name}: {bsps} BSPs, {} render methods; {passes} level passes and {stipples} stipple passes valid, {} distinct pairs, {without} (method, vertex) without stipple, {} failed",
            methods.len(),
            pairs.len(),
            failures.len()
        );
        for failure in failures.iter().take(40) {
            eprintln!("NOTE {name} FAIL {failure}");
        }
        assert!(bsps > 0 && !methods.is_empty(), "{name}'s BSPs or materials did not read");
        assert!(stipples > 0, "{name}: no stipple pass was made");
        assert!(halo3_refusals >= stipples, "the control: Halo 3's translator refuses every stipple entry this one makes");
        assert!(failures.is_empty(), "{} passes failed; the NOTE lines say which", failures.len());
    }

    #[test]
    fn odst_h100_level_and_stipple_passes_validate_in_naga() {
        level_passes_validate("levels\\atlas\\h100\\h100", "h100");
    }

    #[test]
    fn odst_sc100_level_and_stipple_passes_validate_in_naga() {
        level_passes_validate("levels\\atlas\\sc100\\sc100", "sc100");
    }

    /// Externs by name (1-odst section 2.2: ODST's `render_method_extern_enum`
    /// drops `change color quinary`, so every extern from index 19 is one
    /// lower than Halo 3's): every `source extern` of every ODST
    /// `render_method_option` decodes to the name ODST's own layout gives
    /// it. The control: for at least one, the stored index is not Halo 3's
    /// index of that name (decoding it by Halo 3's numbering would be wrong).
    #[test]
    fn odst_externs_resolve_by_name() {
        use blam_tags::render_method::{RenderMethodExtern, RenderMethodOption};
        let Some(root) = kit_root(GameId::Halo3Odst) else { return };
        let mut files = Vec::new();
        let mut folders = vec![root.join("shaders")];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    folders.push(path);
                } else if path.extension().is_some_and(|e| e == "render_method_option") {
                    files.push(path);
                }
            }
        }
        let (mut externs, mut shifted, mut wrong) = (0usize, 0usize, Vec::new());
        for file in &files {
            let Ok(tag) = blam_tags::TagFile::read(file) else { continue };
            let Ok(option) = RenderMethodOption::from_tag(&tag) else { continue };
            let parameters = blam_sim::tag_files::tag_fields::elements(tag.root(), "parameters");
            for (parameter, read) in parameters.iter().zip(&option.parameters) {
                let Some(raw) = parameter.read_int_any("source extern") else { continue };
                let Some(stored) = parameter.read_enum_option("source extern") else { continue };
                let Some(resolved) = read.source_extern.map(|e| e.get()) else { continue };
                if resolved == RenderMethodExtern::None {
                    continue;
                }
                externs += 1;
                let name: &'static str = resolved.into();
                if !name.eq_ignore_ascii_case(&stored) {
                    wrong.push(format!("{}: stored {stored:?}, read {name:?}", file.display()));
                }
                // The enum's discriminants are Halo 3's indices (0–49).
                if i128::from(resolved as u32) != raw {
                    shifted += 1;
                }
            }
        }
        eprintln!("NOTE ODST externs: {} options, {externs} extern parameters, {shifted} whose index means another extern in Halo 3", files.len());
        for line in wrong.iter().take(20) {
            eprintln!("NOTE ODST extern WRONG {line}");
        }
        assert!(externs > 0, "no ODST extern parameter read");
        assert!(wrong.is_empty(), "{} externs read under another name", wrong.len());
        assert!(shifted > 0, "the control: some ODST extern sits past index 19, where Halo 3's numbering differs");
    }

    /// A Halo 3 definition has no stipple entry, so the ODST path refuses
    /// it (the must-disagree case for the entry check), and an ODST
    /// `shader` pass is kept once.
    #[test]
    fn stipple_is_odst_only_and_translated_once() {
        if let Some(root) = kit_root(GameId::Halo3) {
            let source = kit_source_at(&root, GameId::Halo3);
            let mut shaders = OdstShaders::new(&source);
            let definition = shaders.definition("shaders\\shader").expect("Halo 3's shader definition reads");
            let refused = shaders.stipple_pass(&definition, &[0; 32], Halo3Vertex::Rigid).unwrap_err();
            assert!(refused.contains("no stipple entry"), "{refused}");
        }
        let Some(root) = kit_root(GameId::Halo3Odst) else { return };
        let source = kit_source_at(&root, GameId::Halo3Odst);
        let mut shaders = OdstShaders::new(&source);
        let definition = shaders.definition("shaders\\shader").expect("ODST's shader definition reads");
        assert!(definition.entry_points.iter().any(|e| e == STIPPLE_ENTRY), "ODST's shader lists stipple: {:?}", definition.entry_points);
        let pass = shaders.stipple_pass(&definition, &[0; 32], Halo3Vertex::Rigid).unwrap();
        validate(&shaders, &pass).unwrap();
        assert_eq!(pass.layout, halo3_layout(Halo3Vertex::Rigid));
        let again = shaders.stipple_pass(&definition, &[0; 32], Halo3Vertex::Rigid).unwrap();
        assert_eq!((again.vertex, again.fragment), (pass.vertex, pass.fragment));
        let world = shaders.stipple_pass(&definition, &[0; 32], Halo3Vertex::World).unwrap();
        assert_ne!(world.vertex, pass.vertex, "another vertex type is another stage");
    }
}
