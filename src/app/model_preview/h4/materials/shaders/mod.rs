//! Halo 4's material shaders, from the source each tag carries.
//!
//! A `material_shader` embeds every file its offline compile opened, its
//! `.fx` first, under `source shader files` (`data\shaders\material_shaders\..`
//! paths). The `.fx` is a D3DX effect: one `technique11` per entry point, a
//! `_default` pass naming the pixel shader and a pass per vertex kind
//! (`world`, `rigid`, `skinned`, `rigid_boned`, `rigid_blendshaped`,
//! `skinned_blendshaped`) naming its vertex shader. `DX_VERSION=11` is the
//! only define the compile needs; `pc` follows from it in `core.fxh`.

use crate::app::model_preview::load::TagReader;
use std::collections::HashMap;
use std::sync::Arc;

use crate::app::model_preview::common::fields::elements;
use crate::core::hlsl::emit::{Stage, TranslateOptions, Translated, translate};
use crate::core::hlsl::parse::{Program, parse};
use crate::core::hlsl::pre::{Preprocessor, Token};

/// Where an `#include` falls back to when the including file's own folder
/// doesn't hold it.
const INCLUDE_ROOT: &str = "data\\shaders\\material_shaders\\include";

/// A path as the tool wrote it, folded to one spelling: backslashes, `.` and
/// `..` resolved, lowercase (Windows paths ignore case).
pub(crate) fn normalize_path(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split(['\\', '/']) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    parts.join("\\").to_ascii_lowercase()
}

/// One `material_shader`'s embedded sources.
#[derive(Debug)]
pub(crate) struct H4ShaderSource {
    /// The `.fx` the material shader was compiled from.
    pub(crate) main: Arc<str>,
    /// Normalized path to the path as stored and the text.
    files: HashMap<String, (Arc<str>, Arc<str>)>,
}

impl H4ShaderSource {
    pub(crate) fn read(reader: &TagReader, path: &str) -> Result<Self, String> {
        let tag = reader
            .load(path, "material_shader", *b"mats")
            .map_err(|error| format!("{path}: {error}"))?;
        let mut files = HashMap::new();
        let mut main = None;
        for file in elements(tag.root(), "source shader files") {
            let Some(name) = file.read_long_string("shader path") else {
                continue;
            };
            let data = file
                .field("shader data")
                .and_then(|field| field.as_data().map(<[u8]>::to_vec))
                .unwrap_or_default();
            // The tool kept the bytes as read: CRLF line ends, a trailing NUL.
            let text: String = String::from_utf8_lossy(&data)
                .chars()
                .filter(|&c| c != '\0' && c != '\r')
                .collect();
            let name: Arc<str> = Arc::from(name);
            main.get_or_insert_with(|| name.clone());
            files.insert(normalize_path(&name), (name, Arc::from(text)));
        }
        let main = main.ok_or_else(|| format!("{path}: no source shader files"))?;
        Ok(Self { main, files })
    }

    /// An `#include`: beside the including file first, then the include root.
    pub(crate) fn resolve(&self, name: &str, includer: &str) -> Option<(Arc<str>, Arc<str>)> {
        let folder = includer
            .rsplit_once(['\\', '/'])
            .map_or("", |(folder, _)| folder);
        [
            format!("{folder}\\{name}"),
            format!("{INCLUDE_ROOT}\\{name}"),
        ]
        .iter()
        .find_map(|candidate| self.files.get(&normalize_path(candidate)))
        .map(|(path, text)| (path.clone(), text.clone()))
    }

    /// The whole effect, preprocessed.
    pub(crate) fn tokens(&self, defines: &[(&str, &str)]) -> Result<Vec<Token>, String> {
        let (main, text) = self
            .files
            .get(&normalize_path(&self.main))
            .cloned()
            .ok_or("main file missing")?;
        // Each file is read once per effect, so it is split as it is read.
        let mut include = |name: &str, includer: &str| {
            let includer = if includer.is_empty() { &main } else { includer };
            let (path, text) = self.resolve(name, includer)?;
            // Every `material_shader` embeds its own copy of the shared
            // includes: split once a load by their text (LOAD-PERF C).
            Some((path, crate::app::model_preview::common::program_memo::memo_lines(&text)))
        };
        Preprocessor::new(defines, &mut include).run(&text)
    }

    /// The whole effect, preprocessed and parsed.
    pub(crate) fn program(&self, defines: &[(&str, &str)]) -> Result<Program, String> {
        parse(&self.tokens(defines)?)
    }
}

/// The defines every PC material shader compiles with: the DX11 path, and
/// `BLEND_MODE_<mode>` for each `alpha_blend_mode_enum` option by its index,
/// which effect shaders compare `vs_alpha_blend_mode` and
/// `ps_alpha_blend_mode` against (`blend_modes.fxh`) [inferred: the engine's
/// compile passes them]. Built once from the engine's
/// [`MaterialAlphaBlendMode`](blam_tags::material::MaterialAlphaBlendMode),
/// whose options are the definitions' by name and order; its strings live
/// for the process.
pub(crate) static H4_DEFINES: std::sync::LazyLock<Vec<(&'static str, &'static str)>> =
    std::sync::LazyLock::new(|| {
        use blam_tags::SchemaEnum;
        use blam_tags::material::MaterialAlphaBlendMode;
        std::iter::once(("DX_VERSION", "11"))
            .chain(MaterialAlphaBlendMode::variants().iter().map(|&mode| {
                let name: &'static str = format!("BLEND_MODE_{}", mode.schema_name()).leak();
                let index: &'static str = mode.to_index().to_string().leak();
                (name, index)
            }))
            .collect()
    });

/// One stage of a technique's pass, translated.
#[cfg(test)]
pub(crate) fn translate_pass(
    program: &Program,
    technique: &str,
    pass: &str,
    stage: Stage,
) -> Result<Translated, String> {
    translate_pass_feeding(program, technique, pass, stage, &[])
}

/// [`translate_pass`], with the vertex inputs `integer_inputs` names fed as
/// integers ([`TranslateOptions::integer_inputs`]).
#[cfg(test)]
pub(crate) fn translate_pass_feeding(
    program: &Program,
    technique: &str,
    pass: &str,
    stage: Stage,
    integer_inputs: &[&str],
) -> Result<Translated, String> {
    translate_pass_for(program, technique, pass, stage, integer_inputs, crate::core::hlsl::emit::Backend::Gl410)
}

/// [`translate_pass_feeding`] for `backend`.
#[cfg(test)]
pub(crate) fn translate_pass_for(
    program: &Program,
    technique: &str,
    pass: &str,
    stage: Stage,
    integer_inputs: &[&str],
    backend: crate::core::hlsl::emit::Backend,
) -> Result<Translated, String> {
    pass_stage(program, technique, pass, stage, integer_inputs, backend, false)
}

/// [`translate_pass_for`], or with `reflect_only` its reflection alone.
fn pass_stage(
    program: &Program,
    technique: &str,
    pass: &str,
    stage: Stage,
    integer_inputs: &[&str],
    backend: crate::core::hlsl::emit::Backend,
    reflect_only: bool,
) -> Result<Translated, String> {
    let stage_name = match stage {
        Stage::Vertex => "vs",
        Stage::Pixel => "ps",
    };
    // A material technique's pixel shader is its `_default` pass, beside one
    // vertex pass per vertex type; an explicit shader's one pass holds both.
    let pass = match stage {
        Stage::Pixel
            if program
                .pass_function(technique, "_default", stage_name)
                .is_some() =>
        {
            "_default"
        }
        _ => pass,
    };
    let shader = program
        .pass_function(technique, pass, stage_name)
        .ok_or_else(|| format!("no {stage_name} in {technique}/{pass}"))?;
    let options = TranslateOptions { arguments: &shader.arguments, integer_inputs, backend, ..TranslateOptions::default() };
    if reflect_only {
        crate::core::hlsl::emit::reflect(program, &shader.function, stage, &options)
    } else {
        translate(program, &shader.function, stage, &options)
    }
}

/// One stage of a technique's pass as the wgpu back end reflects it
/// (`emit::reflect`: its uniforms and textures, no text, so no sampler
/// limit): what a material binds by (GL removal P4).
pub(crate) fn reflect_pass(program: &Program, technique: &str, pass: &str, stage: Stage) -> Result<Translated, String> {
    pass_stage(program, technique, pass, stage, &[], crate::core::hlsl::emit::Backend::Wgpu450, true)
}

/// Which of an explicit shader's two stages a path names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExplicitStage {
    Vertex,
    Pixel,
}

impl ExplicitStage {
    /// The explicit shader's field naming this stage's `material_shader`.
    fn field(self) -> &'static str {
        match self {
            Self::Vertex => "explicit vertex shader",
            Self::Pixel => "explicit pixel shader",
        }
    }
}

/// `rasterizer_globals`' explicit shader `index`: the path its `stage`
/// names, or why there is none.
pub(crate) fn h4_explicit_path(
    reader: &TagReader,
    index: usize,
    stage: ExplicitStage,
) -> Result<String, String> {
    let globals = reader
        .load("globals\\rasterizer_globals", "rasterizer_globals", *b"rasg")
        .map_err(|error| error.to_string())?;
    let explicit = elements(globals.root(), "explicit shaders");
    let entry = explicit
        .get(index)
        .ok_or_else(|| format!("no explicit shader {index}"))?;
    entry
        .read_tag_ref_path(stage.field())
        .filter(|path| !path.is_empty())
        .ok_or_else(|| format!("no {}", stage.field()))
}

/// The `material_shader` at `path` read and parsed with Halo 4's defines,
/// once a level load for every reader on the load's thread (LOAD-PERF C:
/// the object resolve and the wgpu passes parsed each shader apart). The
/// error is [`H4ShaderSource::read`]'s or the parse's, as before.
pub(crate) fn h4_parsed(reader: &TagReader, path: &str) -> Result<std::sync::Arc<Program>, String> {
    use crate::app::model_preview::common::program_memo::memo_program;
    let key = reader.source.loose_root().map(|root| format!("h4|{}|{path}", root.display()));
    memo_program(key, || H4ShaderSource::read(reader, path)?.program(&H4_DEFINES))
}

/// The `material_shader` at `path`, parsed with Halo 4's defines: once a
/// load, a failure too, in the load's caches
/// ([`TagReader::with_resolve_caches`]), so explicit shaders the light,
/// shield and flare passes share (or one pass names for both stages) parse
/// once.
pub(crate) fn h4_program(reader: &TagReader, path: &str) -> Result<std::sync::Arc<Program>, String> {
    if let Some(known) = reader.with_resolve_caches(|caches| caches.h4.programs.get(path).cloned()) {
        return known.map_err(|error| error.to_string());
    }
    let program = h4_parsed(reader, path).map_err(std::sync::Arc::<str>::from);
    reader.with_resolve_caches(|caches| caches.h4.programs.insert(path.to_owned(), program.clone()));
    program.map_err(|error| error.to_string())
}

/// One stage of the `index`th technique's `pass`, for an explicit shader
/// whose techniques go unnamed and are picked by their place
/// (`MAKE_SS_LIGHT_TECHNIQUE`'s sixteen, entry `flags`).
pub(crate) fn translate_technique(
    program: &Program,
    index: usize,
    pass: &str,
    stage: Stage,
) -> Result<Translated, String> {
    let stage_name = match stage {
        Stage::Vertex => "vs",
        Stage::Pixel => "ps",
    };
    let technique = program
        .techniques
        .get(index)
        .ok_or_else(|| format!("no technique {index}"))?;
    let (_, shaders) = technique
        .passes
        .iter()
        .find(|(name, _)| &**name == pass)
        .ok_or_else(|| format!("no pass {pass} in technique {index}"))?;
    let shader = shaders
        .iter()
        .find(|shader| &*shader.stage == stage_name)
        .ok_or_else(|| format!("no {stage_name} in technique {index}/{pass}"))?;
    translate(program, &shader.function, stage, &TranslateOptions { arguments: &shader.arguments, ..TranslateOptions::default() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::model_preview::harness::kit::{kit_root, kit_source, tags_under};
    use crate::core::game::GameId;
    use crate::core::source::TagSource;

    /// Every object material shader in the kit reads its own sources and
    /// translates the passes an object draws. Water (`materials\water`,
    /// level geometry) reads its triangles from a `StructuredBuffer`, which
    /// waits on the effects work.
    #[test]
    fn every_kit_object_material_shader_translates() {
        let Some(source) = kit_source(GameId::Halo4) else {
            return;
        };
        let TagSource::LooseFolder { root, .. } = &source else {
            unreachable!("a kit is a loose folder")
        };
        let folder = root.join("shaders/material_shaders/materials");
        let tags = tags_under(root, &folder, "material_shader");
        assert!(
            tags.len() > 200,
            "the kit's material shaders: {}",
            tags.len()
        );
        let mut failures = Vec::new();
        let mut passes = 0;
        for tag in &tags {
            if tag.contains("\\water\\") {
                continue;
            }
            let program = match H4ShaderSource::read(
                &crate::app::model_preview::load::TagReader::new(&source),
                tag,
            )
            .and_then(|shader| shader.program(&H4_DEFINES))
            {
                Ok(program) => program,
                Err(error) => {
                    failures.push(format!("{tag}: {error}"));
                    continue;
                }
            };
            for technique in ["albedo", "static_probe", "single_pass_single_probe"] {
                if !program
                    .techniques
                    .iter()
                    .any(|candidate| &*candidate.name == technique)
                {
                    continue;
                }
                for (pass, stage) in [
                    ("_default", Stage::Pixel),
                    ("rigid", Stage::Vertex),
                    ("skinned", Stage::Vertex),
                ] {
                    match translate_pass(&program, technique, pass, stage) {
                        Ok(_) => passes += 1,
                        Err(error) => failures.push(format!("{tag} {technique} {pass}: {error}")),
                    }
                }
            }
        }
        assert!(
            failures.is_empty(),
            "{} failures, first: {:?}",
            failures.len(),
            &failures[..failures.len().min(5)]
        );
        assert!(passes > 1500, "translated passes: {passes}");
    }

    /// The screen-space light shaders (`rasterizer_globals` explicit 187 and
    /// 204) compile their sixteen techniques from `default_ps`'s uniform
    /// switches; each translates, and the switches reach the GLSL as
    /// constants. A shader whose technique asks no switch (`write_depth`,
    /// explicit 17) still translates, and one past the last does not.
    #[test]
    fn the_screen_space_light_techniques_translate_with_their_switches() {
        let Some(source) = kit_source(GameId::Halo4) else {
            return;
        };
        for path in ["gobo_specular", "pointphysicallycorrect"] {
            let path = format!("shaders\\material_shaders\\explicit_shaders\\lighting\\{path}");
            let program = H4ShaderSource::read(
                &crate::app::model_preview::load::TagReader::new(&source),
                &path,
            )
            .unwrap()
            .program(&H4_DEFINES)
            .unwrap();
            assert_eq!(program.techniques.len(), 16, "{path}");
            for index in 0..16 {
                let pixel = translate_technique(&program, index, "tiny_position", Stage::Pixel)
                    .unwrap_or_else(|error| panic!("{path} {index}: {error}"));
                // `useGobo` is the first switch.
                let gobo = if index & 1 != 0 { "true" } else { "false" };
                assert!(
                    pixel.source.contains(&format!("hlsl_p1 = {gobo};")),
                    "{path} {index}:\n{}",
                    pixel.source
                );
                translate_technique(&program, index, "tiny_position", Stage::Vertex)
                    .unwrap_or_else(|error| panic!("{path} {index} vertex: {error}"));
            }
            assert!(translate_technique(&program, 16, "tiny_position", Stage::Pixel).is_err());
        }
    }

    /// Every effect material shader in the kit (`shaders\\material_shaders\\fx`)
    /// translates its effect passes: particles' `particle` and
    /// `particle_model` vertex shaders, tracers' and light volumes' own,
    /// and the `_default` pixel shader. Their vertex shaders read their
    /// state from a `StructuredBuffer`.
    #[test]
    fn every_kit_effect_material_shader_translates() {
        let Some(root) = kit_root(GameId::Halo4) else {
            return;
        };
        let folder = root.join("shaders/material_shaders/fx");
        let source = TagSource::LooseFolder {
            root,
            game: Some(GameId::Halo4),
            definitions_root: crate::core::test_kits::definitions().to_path_buf(),
        };
        let mut failures = Vec::new();
        let mut passes = 0;
        for entry in std::fs::read_dir(&folder).unwrap().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some(stem) = name.strip_suffix(".material_shader") else {
                continue;
            };
            let path = format!("shaders\\material_shaders\\fx\\{stem}");
            let program = match H4ShaderSource::read(
                &crate::app::model_preview::load::TagReader::new(&source),
                &path,
            )
            .and_then(|shader| shader.program(&H4_DEFINES))
            {
                Ok(program) => program,
                Err(error) => {
                    failures.push(format!("{stem}: {error}"));
                    continue;
                }
            };
            let Some(technique) = program
                .techniques
                .iter()
                .find(|technique| &*technique.name == "_default")
            else {
                eprintln!(
                    "NOTE {stem}: techniques {:?}",
                    program
                        .techniques
                        .iter()
                        .map(|t| t.name.clone())
                        .collect::<Vec<_>>()
                );
                continue;
            };
            let pass_names: Vec<_> = technique
                .passes
                .iter()
                .map(|(name, _)| name.clone())
                .collect();
            for pass in pass_names {
                let stage = if &*pass == "_default" {
                    Stage::Pixel
                } else {
                    Stage::Vertex
                };
                match translate_pass(&program, "_default", &pass, stage) {
                    Ok(translated) => {
                        passes += 1;
                        if stage == Stage::Vertex && !translated.source.contains("usamplerBuffer") {
                            eprintln!("NOTE {stem}/{pass}: no buffer");
                        }
                    }
                    Err(error) => failures.push(format!("{stem} {pass}: {error}")),
                }
            }
        }
        for failure in &failures {
            eprintln!("NOTE FAIL {failure}");
        }
        assert!(failures.is_empty(), "{} failures", failures.len());
        assert!(passes > 40, "translated passes: {passes}");
    }

    #[test]
    fn paths_fold_case_folders_and_parents() {
        assert_eq!(
            normalize_path(
                "data\\shaders\\material_shaders\\include\\parameters\\..\\core\\Core.fxh"
            ),
            "data\\shaders\\material_shaders\\include\\core\\core.fxh"
        );
        assert_eq!(normalize_path("a/./b//c"), "a\\b\\c");
    }

    #[test]
    fn includes_look_beside_the_includer_before_the_root() {
        let file =
            |path: &str, text: &str| (normalize_path(path), (Arc::from(path), Arc::from(text)));
        let source = H4ShaderSource {
            main: Arc::from("data\\shaders\\material_shaders\\materials\\a.fx"),
            files: HashMap::from([
                file("data\\shaders\\material_shaders\\materials\\a.fx", "main"),
                file(
                    "data\\shaders\\material_shaders\\materials\\common.fxh",
                    "beside",
                ),
                file(
                    "data\\shaders\\material_shaders\\include\\common.fxh",
                    "root",
                ),
                file(
                    "data\\shaders\\material_shaders\\include\\core\\core.fxh",
                    "core",
                ),
            ]),
        };
        let materials = "data\\shaders\\material_shaders\\materials\\a.fx";
        assert_eq!(
            &*source.resolve("common.fxh", materials).unwrap().1,
            "beside"
        );
        let core = "data\\shaders\\material_shaders\\include\\core\\core.fxh";
        assert_eq!(&*source.resolve("common.fxh", core).unwrap().1, "root");
        assert_eq!(
            &*source.resolve("core/core.fxh", materials).unwrap().1,
            "core"
        );
        assert!(source.resolve("missing.fxh", materials).is_none());
    }
}
