//! Halo 4's shaders for the wgpu renderer: a `material_shader`'s techniques
//! and `rasterizer_globals`' explicit shaders, translated from the source each
//! tag carries with the emitter's wgpu back end, and linked so both stages of
//! a pass agree on every binding.
//!
//! A Halo 4 material shader is a D3DX effect (`h4::materials::shaders`): one
//! `technique11` per entry point, a `_default` pass naming the pixel shader
//! and one pass per vertex type naming its vertex shader (`world`, `rigid`,
//! `skinned`, ...). The GL preview translates the `skinned` pass of
//! `albedo`, `static_probe` and `single_pass_single_probe` for objects
//! (`H4Shader::pass`); a level adds the `world` and `rigid` passes of
//! `albedo`, the lit entries (`static_per_pixel`, `static_per_vertex`,
//! `static_probe`, the single-pass twins) and `shadow_generate`
//! (4-h4-digest.md section 4). The pass picking is the GL preview's
//! (`translate_pass_feeding`): the pixel stage is the technique's `_default`
//! pass where it has one, else the vertex pass's own.
//!
//! An explicit shader (`rasterizer_globals.explicit shaders[i]`) names its
//! vertex and pixel `material_shader`s apart; their techniques go unnamed and
//! are picked by place (`MAKE_SS_LIGHT_TECHNIQUE`'s sixteen:
//! `h4::materials::shaders::translate_technique`).
//!
//! A stage is kept by [`ShaderId`] (FNV-1a of its text, stage kind first),
//! as S-2 and R-B keep theirs.

use std::collections::HashMap;
use std::sync::Arc;

use crate::app::model_preview::h4::materials::shaders::{ExplicitStage, h4_explicit_path};
use crate::app::model_preview::load::TagReader;
use crate::app::model_preview::next::games::halo3::shaders::Halo3Stage;
use crate::app::model_preview::next::gpu::{PassState, ShaderId, VertexLayoutId};
use crate::app::model_preview::next::scene::PassRef;
use crate::core::hlsl::emit::{Backend, LinkedPass, Stage, TranslateOptions, Translated, link, translate};
use crate::core::hlsl::parse::Program;
use crate::core::shader_interface::WgpuInterface;
use crate::core::source::TagSource;

/// The vertex types a Halo 4 technique has a pass for that the renderer
/// draws: structure clusters (`world`), instances and rigid objects
/// (`rigid`), and every object the preview draws (`skinned`, as the GL
/// preview draws them).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum H4Vertex {
    World,
    Rigid,
    Skinned,
}

impl H4Vertex {
    /// The technique's pass for this vertex type (`core_vertex_types.fxh`'s
    /// names without `s_` and `_vertex`).
    pub fn pass(self) -> &'static str {
        match self {
            Self::World => "world",
            Self::Rigid => "rigid",
            Self::Skinned => "skinned",
        }
    }
}

/// Layout ids of passes on Halo 4's vertex types: the material builds the
/// mesh layout and keys its passes by that layout's own id
/// (`VertexLayout::id`); these name the explicit passes, whose layouts are
/// the screen's.
pub const SCREEN_LAYOUT: VertexLayoutId = VertexLayoutId(0x0500);
/// `s_tiny_position_vertex`: the screen-space lights' volumes and the shadow
/// apply boxes.
pub const TINY_POSITION_LAYOUT: VertexLayoutId = VertexLayoutId(0x0501);

/// FNV-1a over `text`, the stage kind first (S-2's identity of a stage).
pub fn shader_id(text: &str, stage: Stage) -> ShaderId {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let kind = [u8::from(stage == Stage::Pixel)];
    for byte in kind.iter().chain(text.as_bytes()) {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    ShaderId(hash)
}

/// What a technique pass is translated from.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct PassKey {
    shader: String,
    technique: String,
    vertex: H4Vertex,
    layout: VertexLayoutId,
    states: Vec<(String, u32)>,
}

/// What an explicit pass is translated from.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct ExplicitKey {
    index: usize,
    technique: usize,
    pass: String,
    layout: VertexLayoutId,
    states: Vec<(String, u32)>,
}

/// One stage of `technique`'s pass for `vertex_pass`, as the GL preview picks
/// it (`translate_pass_feeding`), with the wgpu back end and `states`.
fn technique_stage(program: &Program, technique: &str, vertex_pass: &str, stage: Stage, states: &[(&str, u32)]) -> Result<Translated, String> {
    let stage_name = if stage == Stage::Vertex { "vs" } else { "ps" };
    let pass = if stage == Stage::Pixel && program.pass_function(technique, "_default", stage_name).is_some() { "_default" } else { vertex_pass };
    let shader = program.pass_function(technique, pass, stage_name).ok_or_else(|| format!("no {stage_name} in {technique}/{pass}"))?;
    translate(
        program,
        &shader.function,
        stage,
        &TranslateOptions { arguments: &shader.arguments, backend: Backend::Wgpu450, sampler_states: states, ..TranslateOptions::default() },
    )
}

/// One stage of the `index`th technique's `pass` (explicit shaders' unnamed
/// techniques), with the wgpu back end.
fn indexed_stage(program: &Program, index: usize, pass: &str, stage: Stage, states: &[(&str, u32)]) -> Result<Translated, String> {
    let stage_name = if stage == Stage::Vertex { "vs" } else { "ps" };
    let technique = program.techniques.get(index).ok_or_else(|| format!("no technique {index}"))?;
    let (_, shaders) = technique.passes.iter().find(|(name, _)| &**name == pass).ok_or_else(|| format!("no pass {pass} in technique {index}"))?;
    let shader = shaders.iter().find(|shader| &*shader.stage == stage_name).ok_or_else(|| format!("no {stage_name} in technique {index}/{pass}"))?;
    translate(
        program,
        &shader.function,
        stage,
        &TranslateOptions { arguments: &shader.arguments, backend: Backend::Wgpu450, sampler_states: states, ..TranslateOptions::default() },
    )
}

/// A Halo 4 kit's passes for the wgpu renderer, translated on first ask.
pub struct H4Shaders {
    reader: TagReader,
    programs: HashMap<String, Result<Arc<Program>, Arc<str>>>,
    stages: HashMap<ShaderId, Halo3Stage>,
    passes: HashMap<PassKey, Result<PassRef, Arc<str>>>,
    explicit: HashMap<ExplicitKey, Result<PassRef, Arc<str>>>,
}

impl H4Shaders {
    pub fn new(source: &TagSource) -> Self {
        Self { reader: TagReader::new(source), programs: HashMap::new(), stages: HashMap::new(), passes: HashMap::new(), explicit: HashMap::new() }
    }

    /// The `material_shader` at `path`, parsed with Halo 4's defines, once.
    pub fn program(&mut self, path: &str) -> Result<Arc<Program>, String> {
        if let Some(known) = self.programs.get(path) {
            return known.clone().map_err(|error| error.to_string());
        }
        let program = crate::app::model_preview::h4::materials::shaders::h4_parsed(&self.reader, path)
            .map_err(|error| Arc::<str>::from(format!("{path}: {error}")));
        self.programs.insert(path.to_owned(), program.clone());
        program.map_err(|error| error.to_string())
    }

    /// `make`'s translation from the `material_shader`s at `paths` (each
    /// carries its own sources), kept on disk between runs under `what`
    /// (TAG-LOAD step 3): read back, no shader is parsed.
    pub(crate) fn kept<T: serde::Serialize + serde::de::DeserializeOwned + Clone + Send + 'static>(
        &mut self,
        paths: &[&str],
        what: &str,
        make: impl FnOnce(&mut Self) -> Result<T, String>,
    ) -> Result<T, String> {
        let kit = self.reader.source.loose_root().map(std::path::Path::to_path_buf);
        let key = kit.as_ref().map(|root| format!("h4|{}|{}|{what}", root.display(), paths.join("|")));
        let sources: Vec<std::path::PathBuf> = kit
            .as_ref()
            .map(|root| paths.iter().map(|path| crate::core::tag_path::resolve_tag_path(root, path, "material_shader")).collect())
            .unwrap_or_default();
        crate::app::model_preview::common::translation_cache::get_or_make_from(key.as_deref(), kit.as_deref(), &sources, || make(self))
    }

    /// Whether the shader at `path` has `technique`.
    pub fn has_technique(&mut self, path: &str, technique: &str) -> bool {
        self.program(path).is_ok_and(|program| program.techniques.iter().any(|candidate| &*candidate.name == technique))
    }

    /// A stage a pass names.
    pub fn stage(&self, id: ShaderId) -> Option<&Halo3Stage> {
        self.stages.get(&id)
    }

    /// `technique`'s pass of the shader at `path` on `vertex`, its textures
    /// sharing sampler slots by `states`, keyed by `layout` (the mesh layout
    /// the material feeds it from).
    pub fn technique_pass(&mut self, path: &str, technique: &str, vertex: H4Vertex, layout: VertexLayoutId, states: &[(&str, u32)]) -> Result<PassRef, String> {
        let key = PassKey {
            shader: path.to_owned(),
            technique: technique.to_owned(),
            vertex,
            layout,
            states: states.iter().map(|(name, id)| ((*name).to_owned(), *id)).collect(),
        };
        if let Some(known) = self.passes.get(&key) {
            return known.clone().map_err(|error| error.to_string());
        }
        // Kept on disk between runs (TAG-LOAD step 3): a pass is made from
        // its `material_shader` alone, which carries its sources.
        let kit = self.reader.source.loose_root().map(std::path::Path::to_path_buf);
        let disk_key = kit.as_ref().map(|root| format!("h4 pass|{}|{path}|{technique}|{}|{states:?}", root.display(), vertex.pass()));
        let sources: Vec<std::path::PathBuf> =
            kit.as_ref().map(|root| crate::core::tag_path::resolve_tag_path(root, path, "material_shader")).into_iter().collect();
        let made = crate::app::model_preview::common::translation_cache::get_or_make_from(disk_key.as_deref(), kit.as_deref(), &sources, || {
            let program = self.program(path)?;
            if !program.techniques.iter().any(|candidate| &*candidate.name == technique) {
                return Err(format!("no technique {technique}"));
            }
            let vertex_stage = technique_stage(&program, technique, vertex.pass(), Stage::Vertex, states)?;
            let pixel_stage = technique_stage(&program, technique, vertex.pass(), Stage::Pixel, states)?;
            link(&vertex_stage, &pixel_stage, states)
        })
        .map(|linked| self.keep(linked, layout))
            .map_err(|error| Arc::<str>::from(format!("{path} {technique} {}: {error}", vertex.pass())));
        self.passes.insert(key, made.clone());
        made.map_err(|error| error.to_string())
    }

    /// Explicit shader `index` of `rasterizer_globals`: technique `technique`
    /// (by place), pass `pass`, its vertex stage from the explicit vertex
    /// shader and its pixel stage from the explicit pixel shader (often the
    /// same `material_shader`).
    pub fn explicit(&mut self, index: usize, technique: usize, pass: &str, layout: VertexLayoutId, states: &[(&str, u32)]) -> Result<PassRef, String> {
        let key = ExplicitKey { index, technique, pass: pass.to_owned(), layout, states: states.iter().map(|(name, id)| ((*name).to_owned(), *id)).collect() };
        if let Some(known) = self.explicit.get(&key) {
            return known.clone().map_err(|error| error.to_string());
        }
        let made = self
            .explicit_linked(index, technique, pass, states)
            .map(|linked| self.keep(linked, layout))
            .map_err(|error| Arc::<str>::from(format!("explicit {index} technique {technique} {pass}: {error}")));
        self.explicit.insert(key, made.clone());
        made.map_err(|error| error.to_string())
    }

    fn explicit_linked(&mut self, index: usize, technique: usize, pass: &str, states: &[(&str, u32)]) -> Result<LinkedPass, String> {
        let vertex_path = h4_explicit_path(&self.reader, index, ExplicitStage::Vertex)?;
        let pixel_path = h4_explicit_path(&self.reader, index, ExplicitStage::Pixel)?;
        self.kept(&[&vertex_path, &pixel_path], &format!("explicit|{technique}|{pass}|{states:?}"), |shaders| {
            let vertex_program = shaders.program(&vertex_path)?;
            let pixel_program = shaders.program(&pixel_path)?;
            let vertex = indexed_stage(&vertex_program, technique, pass, Stage::Vertex, states)?;
            let pixel = indexed_stage(&pixel_program, technique, pass, Stage::Pixel, states)?;
            link(&vertex, &pixel, states)
        })
    }

    fn keep(&mut self, linked: LinkedPass, layout: VertexLayoutId) -> PassRef {
        let LinkedPass { vertex, pixel, interface } = linked;
        let vertex_id = shader_id(&vertex, Stage::Vertex);
        let pixel_id = shader_id(&pixel, Stage::Pixel);
        self.stages.entry(vertex_id).or_insert_with(|| Halo3Stage { source: Arc::from(vertex), stage: Stage::Vertex });
        self.stages.entry(pixel_id).or_insert_with(|| Halo3Stage { source: Arc::from(pixel), stage: Stage::Pixel });
        PassRef { vertex: vertex_id, fragment: Some(pixel_id), layout, interface: Some(Arc::<WgpuInterface>::new(interface)), state: PassState::default() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::harness::kit::kit_source;
    use crate::core::game::GameId;
    use crate::core::hlsl::wgpu_tests::{block_disagreement, naga_check};

    fn validate(shaders: &H4Shaders, pass: &PassRef) -> Result<(), String> {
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

    const BLINN: &str = "shaders\\material_shaders\\materials\\srf_blinn";

    /// With `BLAM_TEST_H4EK`: `srf_blinn`'s object and level passes translate,
    /// link and validate in naga on every vertex type the renderer draws; one
    /// pass is translated once; another vertex type is another stage; a
    /// technique the shader lacks is refused (the control: the gate's passes
    /// are real techniques, not refusals that agree).
    ///
    /// The level's techniques (`static_per_pixel`, `static_per_vertex`, the
    /// single-pass per-pixel twin) are swept on every vertex type although
    /// objects draw them on none, so a failure on `world` or `rigid` shows
    /// here before a level draws.
    #[test]
    fn halo4_blinn_passes_validate_in_naga() {
        let Some(source) = kit_source(GameId::Halo4) else {
            eprintln!("halo4_blinn_passes_validate_in_naga: kit skipped (no Halo 4 kit)");
            return;
        };
        let mut shaders = H4Shaders::new(&source);
        let layout = VertexLayoutId(1);
        // The engine's textures share their two samplers, as the materials
        // bind them (`engine_sampler_groups`).
        let groups = crate::app::model_preview::next::games::halo4::materials::engine_sampler_groups(0);
        let states: Vec<(&str, u32)> = groups.iter().map(|(name, id)| (name.as_str(), *id)).collect();
        let mut failures = Vec::new();
        let mut passes = 0;
        for technique in ["albedo", "static_probe", "static_per_pixel", "static_per_vertex", "single_pass_single_probe", "single_pass_per_pixel"] {
            for vertex in [H4Vertex::World, H4Vertex::Rigid, H4Vertex::Skinned] {
                match shaders.technique_pass(BLINN, technique, vertex, layout, &states).and_then(|pass| validate(&shaders, &pass)) {
                    Ok(()) => passes += 1,
                    Err(error) => failures.push(format!("{technique} {vertex:?}: {}", error.lines().take(4).collect::<Vec<_>>().join(" "))),
                }
            }
        }
        for failure in &failures {
            eprintln!("NOTE FAIL {failure}");
        }
        eprintln!("NOTE srf_blinn: {passes} passes valid, {} failed", failures.len());
        assert!(failures.is_empty(), "{} srf_blinn passes failed", failures.len());
        let albedo = shaders.technique_pass(BLINN, "albedo", H4Vertex::World, layout, &[]).unwrap();
        let again = shaders.technique_pass(BLINN, "albedo", H4Vertex::World, layout, &[]).unwrap();
        assert_eq!((albedo.vertex, albedo.fragment), (again.vertex, again.fragment));
        let rigid = shaders.technique_pass(BLINN, "albedo", H4Vertex::Rigid, layout, &[]).unwrap();
        assert_ne!(rigid.vertex, albedo.vertex, "another vertex type is another vertex stage");
        assert!(shaders.technique_pass(BLINN, "no_such_technique", H4Vertex::World, layout, &[]).is_err());
        assert!(!shaders.has_technique(BLINN, "no_such_technique"));
        assert!(shaders.has_technique(BLINN, "static_per_pixel"));
    }
}
