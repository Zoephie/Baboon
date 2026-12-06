//! Manual shader tools, each run by its own variable: one pass's inputs, and
//! sweeps of a family's or a kit's passes through translation and the driver.
//! Each is `#[ignore]`d, so a plain run reports it as ignored: run one with
//! `cargo test --release <name> -- --ignored` and its variable set.

use crate::app::model_preview::renderer::ModelGlRenderer;
use super::gl::headless_gl;
use super::shot::*;
use crate::core::game::GameId;
use crate::core::source::TagSource;
use eframe::glow::{self, HasContext as _};
use std::collections::HashMap;
use std::sync::Arc;

/// The game a Halo 3 family kit's tags folder is: ODST's or Reach's when the
/// path says so, else Halo 3's.
fn h3_kit_game(root: &str) -> GameId {
    if root.contains("odst") {
        GameId::Halo3Odst
    } else if root.contains("reach") {
        GameId::HaloReach
    } else {
        GameId::Halo3
    }
}

/// What one pass reads: `H3_PASS=<family>|<template>|<entry>`, or
/// `H3_PASS=explicit|<file>` for one of the explicit shaders, and
/// `BLAM_TEST_H3EK` to the tags folder (as [`h3_kit_game`] tells its game).
/// `H3_PASS_SOURCE` prints the GLSL too.
#[test]
#[ignore = "manual: set H3_PASS and BLAM_TEST_H3EK"]
fn h3_pass_inputs() {
    use crate::app::model_preview::gen3::shaders::{Gen3Sources, VERTEX_SKINNED, read_h3_definition};
    let Ok(spec) = std::env::var("H3_PASS") else {
        return;
    };
    let root = std::env::var("BLAM_TEST_H3EK").unwrap();
    let game = h3_kit_game(&root);
    let source = TagSource::LooseFolder {
        root: root.into(),
        game: Some(game),
        definitions_root: crate::core::bundled::locate_definitions_root(),
    };
    // `explicit|<file>` translates one of the explicit shaders.
    let pass = if let Some(file) = spec.strip_prefix("explicit|") {
        Gen3Sources::new(&source).explicit_pass(file).unwrap()
    } else {
        let [family, template, entry]: [&str; 3] =
            spec.split('|').collect::<Vec<_>>().try_into().unwrap();
        let definition = read_h3_definition(
            &crate::app::model_preview::load::TagReader::new(&source),
            &format!("shaders\\{family}"),
        )
        .unwrap();
        let options: Vec<usize> = template
            .split('_')
            .filter_map(|digit| digit.parse().ok())
            .collect();
        Arc::new(
            Gen3Sources::new(&source)
                .translate_entry(&definition, &options, entry, VERTEX_SKINNED)
                .unwrap(),
        )
    };
    for (name, ty) in &pass.uniforms {
        eprintln!("NOTE UNIFORM {name} {ty:?}");
    }
    for (name, kind) in &pass.textures {
        eprintln!("NOTE TEXTURE {name} {kind:?}");
    }
    if std::env::var_os("H3_PASS_SOURCE").is_some() {
        eprintln!("{}\n-----\n{}", pass.vertex, pass.pixel);
    }
}

/// Every template of one family through translation and the driver. Set
/// `H3_SWEEP=<limit>` and `BLAM_TEST_H3EK` to the tags folder ([`h3_kit_game`]);
/// `H3_FAMILY` names the family (default `shader`).
#[test]
#[ignore = "manual: set H3_SWEEP and BLAM_TEST_H3EK"]
fn h3_sweep() {
    use crate::app::model_preview::gen3::shaders::{
        Gen3Sources, VERTEX_RIGID, VERTEX_SKINNED, read_h3_definition,
    };
    let Ok(limit) = std::env::var("H3_SWEEP") else {
        return;
    };
    let limit: usize = limit.parse().unwrap();
    let root = std::env::var("BLAM_TEST_H3EK").unwrap();
    let family = std::env::var("H3_FAMILY").unwrap_or_else(|_| "shader".to_owned());
    let source = TagSource::LooseFolder {
        root: root.clone().into(),
        game: Some(h3_kit_game(&root)),
        definitions_root: crate::core::bundled::locate_definitions_root(),
    };
    let gl = headless_gl();
    let definition = read_h3_definition(
        &crate::app::model_preview::load::TagReader::new(&source),
        &format!("shaders\\{family}"),
    )
    .unwrap();
    let mut sources = Gen3Sources::new(&source);
    let folder = format!("{root}/shaders/{family}_templates");
    let mut templates: Vec<String> = std::fs::read_dir(&folder)
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter_map(|name| {
            name.strip_suffix(".render_method_template")
                .map(str::to_owned)
        })
        .collect();
    templates.sort();
    let (mut good, mut translation, mut compile) = (0, 0, 0);
    let mut seen: HashMap<String, usize> = HashMap::new();
    for template in templates.iter().take(limit) {
        let options: Vec<usize> = template
            .split('_')
            .filter_map(|digit| digit.parse().ok())
            .collect();
        for entry in &definition.entry_points {
            for vertex_type in [VERTEX_RIGID, VERTEX_SKINNED] {
                match sources.translate_entry(&definition, &options, entry, vertex_type) {
                    Err(error) => {
                        translation += 1;
                        let key: String = error.chars().take(140).collect();
                        if *seen
                            .entry(key.clone())
                            .and_modify(|count| *count += 1)
                            .or_insert(1)
                            == 1
                        {
                            eprintln!("NOTE TR {template} {entry}: {key}");
                        }
                    }
                    Ok(pass) => {
                        let stages = [
                            (glow::VERTEX_SHADER, pass.vertex.as_str()),
                            (glow::FRAGMENT_SHADER, pass.pixel.as_str()),
                        ];
                        let built = unsafe { crate::app::model_preview::gl::link::link(&gl, &stages, &[]) };
                        let failed = built.is_err();
                        match built {
                            Ok(program) => unsafe { gl.delete_program(program) },
                            // Every error is keyed and printed, those naming no
                            // line (driver and resource limits) with no source
                            // beside them.
                            Err(error) => match super::build_failure(&error, &pass.vertex, &pass.pixel) {
                                super::BuildFailure::Compile { first, bad, .. } => {
                                    let key: String = first
                                        .chars()
                                        .skip(8)
                                        .filter(|c| !c.is_ascii_digit())
                                        .take(70)
                                        .collect();
                                    if *seen.entry(key).and_modify(|count| *count += 1).or_insert(1) == 1 {
                                        eprintln!(
                                            "NOTE GL {template} {entry}: {first}\n    {}",
                                            bad.chars().take(170).collect::<String>()
                                        );
                                    }
                                }
                                // A stage built from other options than its
                                // partner can disagree on what passes between them.
                                super::BuildFailure::Link(log) => {
                                    let key: String =
                                        log.lines().next().unwrap_or("").chars().take(120).collect();
                                    if *seen
                                        .entry(format!("LINK {key}"))
                                        .and_modify(|count| *count += 1)
                                        .or_insert(1)
                                        == 1
                                    {
                                        eprintln!("NOTE LINK {template} {entry}: {key}");
                                    }
                                }
                            },
                        }
                        if failed { compile += 1 } else { good += 1 }
                    }
                }
            }
        }
    }
    let mut common: Vec<_> = seen.into_iter().collect();
    common.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    for (error, count) in common.iter().take(12) {
        eprintln!("NOTE TOP {count} {error}");
    }
    eprintln!("NOTE SWEEP good {good} translation {translation} compile {compile}");
}

/// The object passes of the Halo 4 material shaders in one folder through
/// translation and the driver. Set `H4_SWEEP=<limit>` and `BLAM_TEST_H4EK`
/// to the tags folder. `H4_FOLDER` names the folder under
/// `shaders\material_shaders` (default `materials`, so `decals`, `fx`,
/// `screen` and `explicit_shaders` are not swept unless named);
/// `H4_TECHNIQUES` the comma-separated techniques (default
/// `albedo,static_probe,single_pass_single_probe`). `H4_DUMP=<needle>`
/// replaces the sweep with the tokens around `<needle>` in the first tag.
#[test]
#[ignore = "manual: set H4_SWEEP and BLAM_TEST_H4EK"]
fn h4_sweep() {
    use crate::app::model_preview::h4::materials::shaders::{H4_DEFINES, H4ShaderSource, translate_pass};
    use crate::core::hlsl::emit::Stage;
    let Ok(limit) = std::env::var("H4_SWEEP") else {
        return;
    };
    let limit: usize = limit.parse().unwrap();
    let root = std::env::var("BLAM_TEST_H4EK").unwrap();
    let folder = std::env::var("H4_FOLDER").unwrap_or_else(|_| "materials".to_owned());
    let techniques: Vec<String> = std::env::var("H4_TECHNIQUES")
        .unwrap_or_else(|_| "albedo,static_probe,single_pass_single_probe".to_owned())
        .split(',')
        .map(str::to_owned)
        .collect();
    let source = TagSource::LooseFolder {
        root: root.clone().into(),
        game: Some(GameId::Halo4),
        definitions_root: crate::core::bundled::locate_definitions_root(),
    };
    let gl = headless_gl();
    let tags = crate::app::model_preview::harness::kit::tags_under(
        std::path::Path::new(&root),
        &std::path::Path::new(&root).join("shaders/material_shaders").join(&folder),
        "material_shader",
    );
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut note = |kind: &str, tag: &str, what: &str, error: &str| {
        let key: String = format!("{kind} {}", error.chars().take(140).collect::<String>());
        if *seen
            .entry(key)
            .and_modify(|count| *count += 1)
            .or_insert(1)
            == 1
        {
            eprintln!(
                "NOTE {kind} {tag} {what}: {}",
                error.chars().take(400).collect::<String>()
            );
        }
    };
    if let Ok(needle) = std::env::var("H4_DUMP") {
        let shader = H4ShaderSource::read(
            &crate::app::model_preview::load::TagReader::new(&source),
            &tags[0],
        )
        .unwrap();
        let tokens = shader.tokens(&H4_DEFINES).unwrap();
        let text: Vec<&str> = tokens.iter().map(|token| &*token.text).collect();
        let at = text.iter().position(|token| *token == needle).unwrap_or(0);
        eprintln!(
            "NOTE DUMP {}",
            text[at.saturating_sub(80)..(at + 40).min(text.len())].join(" ")
        );
        return;
    }
    let (mut good, mut parse_failed, mut translation, mut driver) = (0, 0, 0, 0);
    // (technique, vertex pass) pairs left unlinked because their pixel stage
    // failed: each pair builds through `gl::link::link`, vertex stage first,
    // so a vertex stage's own errors still show, and the summary counts
    // every pair. A technique's pixel failure is noted and counted once.
    let mut unpaired = 0;
    for tag in tags.iter().take(limit) {
        let program = match H4ShaderSource::read(
            &crate::app::model_preview::load::TagReader::new(&source),
            tag,
        )
        .and_then(|shader| shader.program(&H4_DEFINES))
        {
            Ok(program) => program,
            Err(error) => {
                parse_failed += 1;
                note("PARSE", tag, "", &error);
                continue;
            }
        };
        for technique in &techniques {
            if !program
                .techniques
                .iter()
                .any(|candidate| &*candidate.name == technique.as_str())
            {
                continue;
            }
            let pixel = match translate_pass(&program, technique, "_default", Stage::Pixel) {
                Ok(pixel) => Some(pixel),
                Err(error) => {
                    translation += 1;
                    note("TR", tag, &format!("{technique} ps"), &error);
                    None
                }
            };
            let mut pixel_failed = false;
            for pass in ["rigid", "skinned", "rigid_boned"] {
                let vertex = match translate_pass(&program, technique, pass, Stage::Vertex) {
                    Ok(vertex) => vertex,
                    Err(error) => {
                        translation += 1;
                        note("TR", tag, &format!("{technique} {pass}"), &error);
                        continue;
                    }
                };
                // With no pixel stage the vertex stage builds alone, for its
                // own errors; linking it alone says nothing.
                let pixel_source = pixel.as_ref().map_or("", |pixel| pixel.source.as_str());
                let mut stages = vec![(glow::VERTEX_SHADER, vertex.source.as_str())];
                if pixel.is_some() && !pixel_failed {
                    stages.push((glow::FRAGMENT_SHADER, pixel_source));
                }
                let paired = stages.len() == 2;
                // SAFETY: the headless context is current on this thread.
                let built = unsafe { crate::app::model_preview::gl::link::link(&gl, &stages, &[]) };
                match built {
                    Ok(linked) => {
                        // SAFETY: as above; `linked` was made in it.
                        unsafe { gl.delete_program(linked) };
                        if paired {
                            good += 1;
                        } else {
                            unpaired += 1;
                        }
                    }
                    Err(error) => match super::build_failure(&error, &vertex.source, pixel_source) {
                        super::BuildFailure::Compile { stage, first, bad } => {
                            driver += 1;
                            let what = if stage == "ps" {
                                pixel_failed = true;
                                unpaired += 1;
                                format!("{technique} ps")
                            } else {
                                format!("{technique} {pass}")
                            };
                            note("GL", tag, &what, &format!("{first} || {}", bad.trim()));
                        }
                        super::BuildFailure::Link(log) if paired => {
                            driver += 1;
                            note("LINK", tag, &format!("{technique} {pass}"), &log);
                        }
                        // A lone vertex stage that compiled: only its link
                        // failed, which a pair would have needed.
                        super::BuildFailure::Link(_) => unpaired += 1,
                    },
                }
            }
        }
    }
    let mut common: Vec<_> = seen.into_iter().collect();
    common.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    for (error, count) in common.iter().take(15) {
        eprintln!("NOTE TOP {count} {error}");
    }
    eprintln!(
        "NOTE SWEEP {} tags: good {good} pairs, {unpaired} pairs without a pixel stage; \
         stage errors: parse {parse_failed} translation {translation} driver {driver}",
        tags.len().min(limit)
    );
}

/// What one Halo 4 pass reads: `H4_PASS=<material_shader>|<technique>|<vertex pass>`
/// and `BLAM_TEST_H4EK`. `H4_PASS_SOURCE` prints the GLSL too.
#[test]
#[ignore = "manual: set H4_PASS and BLAM_TEST_H4EK"]
fn h4_pass_inputs() {
    use crate::app::model_preview::h4::materials::shaders::{H4_DEFINES, H4ShaderSource, translate_pass};
    use crate::core::hlsl::emit::Stage;
    let Ok(spec) = std::env::var("H4_PASS") else {
        return;
    };
    let root = std::env::var("BLAM_TEST_H4EK").unwrap();
    let source = TagSource::LooseFolder {
        root: root.into(),
        game: Some(GameId::Halo4),
        definitions_root: crate::core::bundled::locate_definitions_root(),
    };
    let [shader, technique, pass]: [&str; 3] =
        spec.split('|').collect::<Vec<_>>().try_into().unwrap();
    let program = H4ShaderSource::read(
        &crate::app::model_preview::load::TagReader::new(&source),
        shader,
    )
    .unwrap()
    .program(&H4_DEFINES)
    .unwrap();
    for technique in &program.techniques {
        let passes: Vec<String> = technique
            .passes
            .iter()
            .map(|(name, shaders)| {
                format!(
                    "{name}[{}]",
                    shaders
                        .iter()
                        .map(|shader| &*shader.stage)
                        .collect::<Vec<_>>()
                        .join(",")
                )
            })
            .collect();
        eprintln!("NOTE TECHNIQUE {} {}", technique.name, passes.join(" "));
    }
    for stage in [Stage::Vertex, Stage::Pixel] {
        let translated = translate_pass(&program, technique, pass, stage).unwrap();
        for (name, ty) in &translated.uniforms {
            eprintln!("NOTE {stage:?} UNIFORM {name} {ty:?}");
        }
        for (name, kind) in &translated.textures {
            eprintln!("NOTE {stage:?} TEXTURE {name} {kind:?}");
        }
        for attribute in &translated.attributes {
            eprintln!(
                "NOTE {stage:?} IO {} {} {:?}",
                attribute.semantic, attribute.glsl, attribute.ty
            );
        }
        if std::env::var_os("H4_PASS_SOURCE").is_some() {
            eprintln!("{}", translated.source);
        }
    }
}

/// Every Halo 4 `.model` through the shot harness, each caught on its own,
/// or with `H4_KIT_OBJECTS=1` every object tag by its kind. Set
/// `H4_KIT=<limit>` and `BLAM_TEST_H4EK` to the tags folder. Translation and
/// link failures print as `h3 program:` and do not stop the draw, so the
/// closing tally's "drew" counts every model that did not panic.
#[test]
#[ignore = "manual: set H4_KIT and BLAM_TEST_H4EK"]
fn h4_kit_sweep() {
    let Ok(limit) = std::env::var("H4_KIT") else {
        return;
    };
    let Some(root) = super::kit::kit_root(GameId::Halo4) else {
        return;
    };
    let limit: usize = limit.parse().unwrap();
    let source = TagSource::LooseFolder {
        root: root.clone(),
        game: Some(GameId::Halo4),
        definitions_root: crate::core::bundled::locate_definitions_root(),
    };
    // `H4_KIT_OBJECTS=1` takes the object tags instead, each by its kind:
    // their attachments, held weapons and effects load as well.
    let objects = std::env::var_os("H4_KIT_OBJECTS").is_some();
    let mut models: Vec<(String, Option<String>)> = Vec::new();
    let mut stack = vec![root.clone()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            let Some(extension) = path.extension().and_then(|extension| extension.to_str()) else {
                continue;
            };
            let kind = if objects {
                match OBJECT_KINDS
                    .iter()
                    .find(|(_, known, _, swept)| *swept && *known == extension)
                {
                    Some((kind, ..)) => Some((*kind).to_owned()),
                    None => continue,
                }
            } else if extension == "model" {
                None
            } else {
                continue;
            };
            let relative = path.strip_prefix(&root).unwrap().with_extension("");
            models.push((relative.to_string_lossy().replace('/', "\\"), kind));
        }
    }
    models.sort();
    let gl = Arc::new(headless_gl());
    let mut renderer = ModelGlRenderer::new(&gl).unwrap();
    let options = ShotOptions::new(GameId::Halo4);
    let (mut good, mut failed) = (0, Vec::new());
    for (model, kind) in models.iter().take(limit) {
        let shot = Shot {
            model: model.clone(),
            shaders: true,
            lights: true,
            yaw: -1.57,
            pitch: 0.3,
            kind: kind.clone(),
        };
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            render(&gl, &mut renderer, &source, &shot, &options)
        }));
        match caught {
            Ok(_) => good += 1,
            Err(panic) => {
                let detail = crate::app::shell::worker::panic_detail(&*panic);
                eprintln!(
                    "NOTE FAIL {model}: {}",
                    detail.chars().take(200).collect::<String>()
                );
                failed.push(model.clone());
                // A panic mid-frame can leave state bound and errors raised;
                // start clean, so the next model is not failed for this one.
                for _ in 0..8 {
                    if unsafe { gl.get_error() } == glow::NO_ERROR {
                        break;
                    }
                }
                renderer = ModelGlRenderer::new(&gl).unwrap();
            }
        }
    }
    eprintln!(
        "NOTE KIT {} models: drew {good}, panicked {}",
        models.len().min(limit),
        failed.len()
    );
}

/// Every text patch `pass_of` makes still finds its anchor: each of
/// [`PATCH_ANCHORS`](crate::app::model_preview::gen3::shaders::PATCH_ANCHORS) occurs in
/// some kit pass as translated, before the patches (WP16b-03; a miss is
/// silent in the preview). Set `ANCHOR_SWEEP=<templates per family>` and the
/// Halo 3, Reach and Halo 4 kits (`BLAM_TEST_H3EK`, `BLAM_TEST_HREK`,
/// `BLAM_TEST_H4EK`): each family's templates are translated through every
/// entry point, rigid and skinned, and Halo 4's material shaders through
/// their default techniques. With every kit set it asserts each anchor was
/// found; with fewer it only reports.
#[test]
#[ignore = "manual: set ANCHOR_SWEEP and the Halo 3, Reach and Halo 4 kits"]
fn every_pass_patch_anchor_occurs_in_a_kit_pass() {
    use crate::app::model_preview::gen3::shaders::{
        Gen3Sources, PATCH_ANCHORS, VERTEX_RIGID, VERTEX_SKINNED, anchors_in, read_h3_definition,
    };
    use crate::app::model_preview::h4::materials::shaders::{H4_DEFINES, H4ShaderSource, translate_pass};
    use super::kit::{kit_root, kit_source_at, tags_under};
    use crate::core::hlsl::emit::Stage;
    let Ok(limit) = std::env::var("ANCHOR_SWEEP") else {
        return;
    };
    let limit: usize = limit.parse().unwrap();
    let mut found = [false; PATCH_ANCHORS.len()];
    let mut kits = 0;
    for game in [GameId::Halo3, GameId::HaloReach] {
        let Some(root) = kit_root(game) else {
            continue;
        };
        kits += 1;
        let source = kit_source_at(&root, game);
        let reader = crate::app::model_preview::load::TagReader::new(&source);
        let mut sources = Gen3Sources::new(&source);
        for family in tags_under(&root, &root.join("shaders"), "render_method_definition") {
            let Some(definition) = read_h3_definition(&reader, &family) else {
                continue;
            };
            let folder = root.join(format!("{}_templates", family.replace('\\', "/")));
            if !folder.is_dir() {
                continue;
            }
            for template in tags_under(&root, &folder, "render_method_template").iter().take(limit) {
                let name = template.rsplit('\\').next().unwrap_or(template);
                let options: Vec<usize> = name.split('_').filter_map(|digit| digit.parse().ok()).collect();
                for entry in &definition.entry_points {
                    for vertex_type in [VERTEX_RIGID, VERTEX_SKINNED] {
                        if let Ok((vertex, pixel)) =
                            sources.translate_entry_unpatched(&definition, &options, entry, vertex_type)
                        {
                            for index in anchors_in(&vertex.source, &pixel.source) {
                                found[index] = true;
                            }
                        }
                    }
                }
            }
        }
    }
    if let Some(root) = kit_root(GameId::Halo4) {
        kits += 1;
        let source = kit_source_at(&root, GameId::Halo4);
        let reader = crate::app::model_preview::load::TagReader::new(&source);
        let tags = tags_under(&root, &root.join("shaders/material_shaders"), "material_shader");
        for tag in tags.iter().take(limit) {
            let Ok(program) = H4ShaderSource::read(&reader, tag).and_then(|shader| shader.program(&H4_DEFINES))
            else {
                continue;
            };
            for technique in ["albedo", "static_probe", "single_pass_single_probe"] {
                let Ok(pixel) = translate_pass(&program, technique, "_default", Stage::Pixel) else {
                    continue;
                };
                for pass in ["rigid", "skinned", "rigid_boned"] {
                    let vertex = translate_pass(&program, technique, pass, Stage::Vertex)
                        .map(|vertex| vertex.source)
                        .unwrap_or_default();
                    for index in anchors_in(&vertex, &pixel.source) {
                        found[index] = true;
                    }
                }
            }
        }
    }
    let missing: Vec<&str> = PATCH_ANCHORS
        .iter()
        .zip(found)
        .filter(|(_, found)| !found)
        .map(|((_, anchor), _)| *anchor)
        .collect();
    eprintln!("NOTE ANCHORS {kits} kits; not found: {missing:?}");
    if kits == 3 {
        assert!(missing.is_empty(), "patches whose anchor no kit pass has: {missing:?}");
    }
}
