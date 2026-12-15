//! Halo 4's material shaders as a load reads them: the explicit shaders
//! `rasterizer_globals` names, and each `material_shader` parsed once a
//! load. Their sources and translation are blam-shade's
//! (`shader_compiler::material_shader_halo4`).

use crate::app::model_preview::load::TagReader;
use blam_shade::hlsl::parse::Program;
use blam_shade::shader_compiler::material_shader_halo4::{ExplicitStage, h4_parsed};
use blam_sim::tag_files::tag_fields::elements;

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

#[cfg(test)]
mod tests {
    use blam_shade::hlsl::emit::Stage;
    use blam_shade::shader_compiler::material_shader_halo4::{H4_DEFINES, H4ShaderSource, translate_pass, translate_technique};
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
}
