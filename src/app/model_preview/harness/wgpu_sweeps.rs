//! The shader sweeps' passes through the emitter's wgpu back end and naga
//! (docs/scenario-preview-build.md section 3, B-3's gate): every Halo 3,
//! ODST and Reach template × entry point × {rigid, skinned}, and every Halo
//! 4 material shader's techniques, translated with `Backend::Wgpu450` and
//! each stage validated and written by naga as wgpu 30 would, the pixel
//! stage's inputs checked against what its vertex stage writes, and the
//! uniform block checked against naga's own offsets. A pass the OpenGL back
//! end cannot translate is counted apart: the wgpu back end owes nothing
//! more than OpenGL does.

use super::kit::{kit_root, kit_source_at, tags_under};
use crate::app::model_preview::gen3::shaders::{Gen3Sources, VERTEX_RIGID, VERTEX_SKINNED, read_h3_definition};
use crate::app::model_preview::h4::materials::shaders::{H4_DEFINES, H4ShaderSource};
use crate::core::game::GameId;
use crate::core::hlsl::emit::{Backend, Stage, TranslateOptions, Translated, link, translate};
use crate::core::hlsl::parse::Program;
use crate::core::hlsl::wgpu_tests::{block_disagreement, interface_mismatch, naga_check};
use std::collections::BTreeMap;

/// What a sweep found, with the first example of each failure kept.
#[derive(Default)]
struct Tally {
    /// Pairs whose two stages validate and meet.
    good: usize,
    /// Pairs OpenGL cannot translate either, left out.
    opengl_refuses: usize,
    /// Pairs only the wgpu back end refused to translate, by reason.
    translation: BTreeMap<String, (usize, String)>,
    /// Stages naga refused, by its first line.
    naga: BTreeMap<String, (usize, String)>,
    /// Pairs whose interfaces or blocks disagree.
    interface: BTreeMap<String, (usize, String)>,
    /// Stages whose `uniforms` or `textures` differ between the OpenGL and
    /// the wgpu translation (LOAD-PERF E / GL removal P4: materials learn
    /// their values and textures from the wgpu translation's).
    reflection: BTreeMap<String, (usize, String)>,
    /// Stages whose reflections were compared.
    reflected: usize,
    /// Pairs refused for more than 16 sampler states, then validated with one
    /// shared state, as a caller's grouping would.
    sampler_limited: usize,
    stages: usize,
}

impl Tally {
    fn note(map: &mut BTreeMap<String, (usize, String)>, error: &str, what: &str) {
        let key: String = error.lines().next().unwrap_or("").chars().filter(|c| !c.is_ascii_digit()).take(120).collect();
        map.entry(key).or_insert_with(|| (0, format!("{what}: {}", error.chars().take(600).collect::<String>()))).0 += 1;
    }

    fn failures(&self) -> usize {
        [&self.translation, &self.naga, &self.interface, &self.reflection].iter().map(|map| map.values().map(|(count, _)| count).sum::<usize>()).sum()
    }

    fn report(&self, name: &str) {
        for (kind, map) in [("TR", &self.translation), ("NAGA", &self.naga), ("IFACE", &self.interface), ("REFLECT", &self.reflection)] {
            for (count, example) in map.values() {
                eprintln!("NOTE {name} {kind} x{count} {example}");
            }
        }
        eprintln!(
            "NOTE {name} WGPU good {} pairs ({} stages validated, {} reflections compared); opengl refuses {}; sampler-limited {} (validated shared); failures {}",
            self.good,
            self.stages,
            self.reflected,
            self.opengl_refuses,
            self.sampler_limited,
            self.failures()
        );
    }

    /// One pair: linked, both stages through naga, the interfaces met.
    fn pair(&mut self, vertex: &Translated, pixel: &Translated, states: &[(&str, u32)], what: &str) {
        let linked = match link(vertex, pixel, states) {
            Ok(linked) => linked,
            Err(error) => {
                Self::note(&mut self.interface, &error, what);
                return;
            }
        };
        let mut ok = true;
        for (source, stage) in [(&linked.vertex, Stage::Vertex), (&linked.pixel, Stage::Pixel)] {
            match naga_check(source, stage) {
                Ok(module) => {
                    self.stages += 1;
                    if let Some(error) = block_disagreement(&module, &linked.interface) {
                        Self::note(&mut self.interface, &error, what);
                        ok = false;
                    }
                }
                Err(error) => {
                    // The line naga names, for the example.
                    Self::note(&mut self.naga, &error, &format!("{what} {stage:?}"));
                    ok = false;
                }
            }
        }
        let (Some(vertex), Some(pixel)) = (&vertex.interface, &pixel.interface) else {
            return;
        };
        if let Some(error) = interface_mismatch(vertex, pixel) {
            Self::note(&mut self.interface, &error, what);
            ok = false;
        }
        if ok {
            self.good += 1;
        }
    }
}

/// `gl` and `wgpu` (one stage under each back end) reflect the same
/// uniforms and textures, in the same order; else what differs.
fn reflection_differs(gl: &Translated, wgpu: &Translated) -> Option<String> {
    if gl.uniforms != wgpu.uniforms {
        let only_gl: Vec<_> = gl.uniforms.iter().filter(|u| !wgpu.uniforms.contains(u)).collect();
        let only_wgpu: Vec<_> = wgpu.uniforms.iter().filter(|u| !gl.uniforms.contains(u)).collect();
        return Some(format!("uniforms differ: OpenGL only {only_gl:?}, wgpu only {only_wgpu:?} (empty both: the order)"));
    }
    if gl.textures != wgpu.textures {
        return Some(format!("textures differ: OpenGL {:?}, wgpu {:?}", gl.textures, wgpu.textures));
    }
    None
}

impl Tally {
    /// Each stage's reflection under both back ends.
    fn reflect(&mut self, gl: [&Translated; 2], wgpu: [&Translated; 2], what: &str) {
        for (stage, (gl, wgpu)) in ["vertex", "pixel"].into_iter().zip(gl.into_iter().zip(wgpu)) {
            self.reflected += 1;
            if let Some(error) = reflection_differs(gl, wgpu) {
                Self::note(&mut self.reflection, &error, &format!("{what} {stage}"));
            }
        }
    }
}

/// Each texture of a sampler-limited stage under one state id.
fn one_state(textures: &[(String, crate::core::hlsl::parse::TextureKind)]) -> Vec<(&str, u32)> {
    textures.iter().map(|(name, _)| (name.as_str(), 0)).collect()
}

fn sampler_limited(error: &str) -> bool {
    error.contains("sampler states among")
}

/// One gen3 kit: `limit` templates of every family.
fn sweep_gen3(game: GameId, limit: usize) -> Option<Tally> {
    let root = kit_root(game)?;
    let source = kit_source_at(&root, game);
    let reader = crate::app::model_preview::load::TagReader::new(&source);
    let mut sources = Gen3Sources::new(&source);
    let mut tally = Tally::default();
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
                    let what = format!("{template} {entry} {vertex_type}");
                    if sources.translate_entry_for(Backend::Gl410, &[], &definition, &options, entry, vertex_type, false).is_err() {
                        tally.opengl_refuses += 1;
                        continue;
                    }
                    // Both stages' textures, from the OpenGL translation, for a pass past 16 samplers.
                    let (gl_vertex, gl_pixel) = sources
                        .translate_entry_for(Backend::Gl410, &[], &definition, &options, entry, vertex_type, false)
                        .expect("translated above");
                    let mut textures = gl_vertex.textures.clone();
                    textures.extend(gl_pixel.textures.iter().cloned());
                    let shared = one_state(&textures);
                    let mut states: &[(&str, u32)] = &[];
                    let mut translated =
                        sources.translate_entry_for(Backend::Wgpu450, states, &definition, &options, entry, vertex_type, false);
                    if let Err(error) = &translated
                        && sampler_limited(error)
                    {
                        tally.sampler_limited += 1;
                        states = &shared;
                        translated = sources.translate_entry_for(Backend::Wgpu450, states, &definition, &options, entry, vertex_type, false);
                    }
                    if let Ok((vertex, pixel)) = &translated {
                        tally.reflect([&gl_vertex, &gl_pixel], [vertex, pixel], &what);
                    }
                    match translated {
                        Ok((vertex, pixel)) => match link(&vertex, &pixel, states) {
                            Err(error) if sampler_limited(&error) && states.is_empty() => {
                                tally.sampler_limited += 1;
                                tally.pair(&vertex, &pixel, &shared, &what);
                            }
                            _ => tally.pair(&vertex, &pixel, states, &what),
                        },
                        Err(error) => Tally::note(&mut tally.translation, &error, &what),
                    }
                }
            }
        }
    }
    Some(tally)
}

/// A Halo 4 technique's stage, as `translate_pass_feeding` picks it, for
/// `options`' backend.
fn h4_stage(program: &Program, technique: &str, pass: &str, stage: Stage, options: TranslateOptions<'_>) -> Result<Translated, String> {
    let stage_name = if stage == Stage::Vertex { "vs" } else { "ps" };
    let pass = if stage == Stage::Pixel && program.pass_function(technique, "_default", stage_name).is_some() { "_default" } else { pass };
    let shader = program
        .pass_function(technique, pass, stage_name)
        .ok_or_else(|| format!("no {stage_name} in {technique}/{pass}"))?;
    translate(program, &shader.function, stage, &TranslateOptions { arguments: &shader.arguments, ..options })
}

/// Halo 4: `limit` material shaders of every folder, each technique's
/// vertex passes against its pixel stage.
fn sweep_h4(limit: usize) -> Option<Tally> {
    let root = kit_root(GameId::Halo4)?;
    let source = kit_source_at(&root, GameId::Halo4);
    let reader = crate::app::model_preview::load::TagReader::new(&source);
    let mut tally = Tally::default();
    let base = root.join("shaders/material_shaders");
    let mut folders: Vec<_> = std::fs::read_dir(&base).ok()?.flatten().map(|entry| entry.path()).filter(|path| path.is_dir()).collect();
    folders.sort();
    for folder in folders {
        for tag in tags_under(&root, &folder, "material_shader").iter().take(limit) {
            let Ok(program) = H4ShaderSource::read(&reader, tag).and_then(|shader| shader.program(&H4_DEFINES)) else {
                continue;
            };
            let gl = TranslateOptions::default();
            let wgpu = TranslateOptions { backend: Backend::Wgpu450, ..TranslateOptions::default() };
            for technique in &program.techniques {
                let technique = &*technique.name;
                let passes: Vec<String> = program
                    .techniques
                    .iter()
                    .find(|candidate| &*candidate.name == technique)
                    .map(|found| found.passes.iter().map(|(name, _)| name.to_string()).filter(|name| name != "_default").collect())
                    .unwrap_or_default();
                for pass in passes {
                    let what = format!("{tag} {technique} {pass}");
                    let opengl = h4_stage(&program, technique, &pass, Stage::Vertex, gl)
                        .and_then(|_| h4_stage(&program, technique, &pass, Stage::Pixel, gl));
                    if opengl.is_err() {
                        tally.opengl_refuses += 1;
                        continue;
                    }
                    let pixel = opengl.as_ref().expect("translated above");
                    let gl_vertex = h4_stage(&program, technique, &pass, Stage::Vertex, gl).expect("translated above");
                    let mut textures = gl_vertex.textures.clone();
                    textures.extend(pixel.textures.iter().cloned());
                    let shared = one_state(&textures);
                    let mut states: &[(&str, u32)] = &[];
                    let mut stages = (
                        h4_stage(&program, technique, &pass, Stage::Vertex, wgpu),
                        h4_stage(&program, technique, &pass, Stage::Pixel, wgpu),
                    );
                    if let (_, Err(error)) | (Err(error), _) = &stages
                        && sampler_limited(error)
                    {
                        tally.sampler_limited += 1;
                        states = &shared;
                        let options = TranslateOptions { sampler_states: states, ..wgpu };
                        stages = (
                            h4_stage(&program, technique, &pass, Stage::Vertex, options),
                            h4_stage(&program, technique, &pass, Stage::Pixel, options),
                        );
                    }
                    if let (Ok(vertex), Ok(wgpu_pixel)) = &stages {
                        tally.reflect([&gl_vertex, pixel], [vertex, wgpu_pixel], &what);
                    }
                    match stages {
                        (Ok(vertex), Ok(pixel)) => match link(&vertex, &pixel, states) {
                            Err(error) if sampler_limited(&error) && states.is_empty() => {
                                tally.sampler_limited += 1;
                                tally.pair(&vertex, &pixel, &shared, &what);
                            }
                            _ => tally.pair(&vertex, &pixel, states, &what),
                        },
                        (Err(error), _) | (_, Err(error)) => Tally::note(&mut tally.translation, &error, &what),
                    }
                }
            }
        }
    }
    Some(tally)
}

/// The whole gate: set `WGPU_SWEEP=<templates per family>` (a large number
/// for all) and the Halo 3, ODST, Reach and Halo 4 kits' tags folders. It
/// fails on any pass the wgpu back end translates worse than OpenGL, any
/// stage naga refuses, and any pair whose stages or block disagree.
#[test]
#[ignore = "manual: set WGPU_SWEEP and the gen3 kits"]
fn wgpu_every_swept_pass_validates_in_naga() {
    let Ok(limit) = std::env::var("WGPU_SWEEP") else {
        return;
    };
    let limit: usize = limit.parse().unwrap();
    let mut failures = 0;
    for game in [GameId::Halo3, GameId::Halo3Odst, GameId::HaloReach] {
        if let Some(tally) = sweep_gen3(game, limit) {
            tally.report(&format!("{game:?}"));
            failures += tally.failures();
        }
    }
    if let Some(tally) = sweep_h4(limit) {
        tally.report("Halo4");
        failures += tally.failures();
    }
    assert_eq!(failures, 0, "wgpu passes failed; the NOTE lines above say which");
}

/// A sample of the gate on every run with the kits: two templates of every
/// Halo 3 family, two Halo 4 material shaders a folder.
#[test]
fn wgpu_a_sample_of_the_kits_passes_validates_in_naga() {
    if let Some(tally) = sweep_gen3(GameId::Halo3, 2) {
        tally.report("Halo3 sample");
        assert!(tally.good > 0, "no Halo 3 pass was swept");
        assert_eq!(tally.failures(), 0);
    }
    if let Some(tally) = sweep_h4(2) {
        tally.report("Halo4 sample");
        assert!(tally.good > 0, "no Halo 4 pass was swept");
        assert_eq!(tally.failures(), 0);
    }
}

/// LOAD-PERF E2 research: what the game's `render_method_template` (its
/// per-entry routing into the template's texture and constant name tables,
/// what `render_method_submit` binds) says each pass binds, against the
/// user parameters the translator reflects for the same pass. The level
/// load may take a material's textures and values from the template only
/// where the two agree for every pass of the corpus. `RMT2_SWEEP=<templates
/// per family>` and the gen3 kits; prints one NOTE per kind of
/// disagreement and fails on any.
#[test]
#[ignore = "manual: set RMT2_SWEEP and the gen3 kits"]
fn template_routing_names_what_the_translation_binds() {
    let Ok(limit) = std::env::var("RMT2_SWEEP") else {
        return;
    };
    let limit: usize = limit.parse().unwrap();
    let mut failures = 0;
    for game in [GameId::Halo3, GameId::Halo3Odst, GameId::HaloReach] {
        if let Some((compared, notes)) = sweep_template_routing(game, limit) {
            for (key, (count, example)) in &notes {
                eprintln!("NOTE {game:?} RMT2 x{count} {key}: {example}");
            }
            let bad: usize = notes.values().map(|(count, _)| count).sum();
            eprintln!("NOTE {game:?} RMT2 {compared} passes compared, {bad} disagree");
            failures += bad;
        }
    }
    assert_eq!(failures, 0, "the template's routing disagrees with the translation; the NOTE lines say where");
}

/// The user parameters (`UserParameterTexture_<n>`, `UserParameter_<n>`
/// and `_<n>_xform`) one translated stage reflects, by kind.
fn user_names(stage: &Translated) -> (std::collections::BTreeSet<String>, std::collections::BTreeSet<String>) {
    let textures = stage.textures.iter().filter_map(|(name, _)| name.strip_prefix("UserParameterTexture_").map(str::to_owned)).collect();
    let values = stage
        .uniforms
        .iter()
        .filter_map(|(name, _)| name.strip_prefix("UserParameter_"))
        .map(|name| name.strip_suffix("_xform").unwrap_or(name).to_owned())
        .collect();
    (textures, values)
}

/// One gen3 kit: `limit` templates of every family, each entry point the
/// template compiles, the routing's names against the translation's.
fn sweep_template_routing(game: GameId, limit: usize) -> Option<(usize, BTreeMap<String, (usize, String)>)> {
    use blam_tags::render_method::RenderMethodTemplate;
    let root = kit_root(game)?;
    let source = kit_source_at(&root, game);
    let reader = crate::app::model_preview::load::TagReader::new(&source);
    let mut sources = Gen3Sources::new(&source);
    let mut notes: BTreeMap<String, (usize, String)> = BTreeMap::new();
    let mut note = |key: String, example: String| {
        notes.entry(key).or_insert_with(|| (0, example)).0 += 1;
    };
    let mut compared = 0;
    for family in tags_under(&root, &root.join("shaders"), "render_method_definition") {
        let Some(definition) = read_h3_definition(&reader, &family) else {
            continue;
        };
        // The engine's entry point index of each entry the definition lists.
        let Ok(rmdf) = reader.load(&family, "render_method_definition", *b"rmdf") else { continue };
        let indices: Vec<(String, usize)> = crate::app::model_preview::common::fields::elements(rmdf.root(), "entry_points")
            .into_iter()
            .filter_map(|entry| Some((entry.read_enum_option("entry point")?, usize::try_from(entry.read_int_any("entry point")?).ok()?)))
            .collect();
        let folder = root.join(format!("{}_templates", family.replace('\\', "/")));
        if !folder.is_dir() {
            continue;
        }
        for template in tags_under(&root, &folder, "render_method_template").iter().take(limit) {
            let name = template.rsplit('\\').next().unwrap_or(template);
            let options: Vec<usize> = name.split('_').filter_map(|digit| digit.parse().ok()).collect();
            let Ok(tag) = reader.load(template, "render_method_template", *b"rmt2") else {
                note("template unreadable".to_owned(), template.clone());
                continue;
            };
            let Ok(rmt2) = RenderMethodTemplate::from_tag(&tag) else {
                note("template unparsed".to_owned(), template.clone());
                continue;
            };
            for entry in &definition.entry_points {
                let Some(&(_, index)) = indices.iter().find(|(raw, _)| raw == entry || raw.replace(' ', "_") == *entry) else {
                    note("entry index unknown".to_owned(), format!("{family} {entry}"));
                    continue;
                };
                let Some(pass) = rmt2.entry_points.get(index).filter(|at| at.count() > 0).and_then(|at| rmt2.passes.get(at.start() as usize)) else {
                    continue;
                };
                let Ok((vertex, pixel)) = sources.translate_entry_for(Backend::Gl410, &[], &definition, &options, entry, VERTEX_SKINNED, false) else {
                    continue;
                };
                compared += 1;
                let (mut textures, mut values) = user_names(&vertex);
                let (pixel_textures, pixel_values) = user_names(&pixel);
                textures.extend(pixel_textures);
                values.extend(pixel_values);
                let routed = |range: blam_tags::render_method::TagBlockIndex, table: &[String]| -> Vec<String> {
                    rmt2.routing_info.get(range.range()).unwrap_or_default().iter().filter_map(|routing| table.get(routing.source_index as usize).cloned()).collect()
                };
                let routed_textures: std::collections::BTreeSet<String> = routed(pass.bitmaps, &rmt2.textures).into_iter().collect();
                let mut routed_values: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
                for (range, table) in [
                    (pass.vertex_real_constants, &rmt2.float_constants),
                    (pass.pixel_real_constants, &rmt2.float_constants),
                    (pass.vertex_int_constants, &rmt2.int_constants),
                    (pass.pixel_int_constants, &rmt2.int_constants),
                    (pass.vertex_bool_constants, &rmt2.bool_constants),
                    (pass.pixel_bool_constants, &rmt2.bool_constants),
                ] {
                    routed_values.extend(routed(range, table));
                }
                let what = format!("{template} {entry}");
                for (kind, translated, routed) in [("texture", &textures, &routed_textures), ("value", &values, &routed_values)] {
                    let only_translated: Vec<_> = translated.difference(routed).cloned().collect();
                    let only_routed: Vec<_> = routed.difference(translated).cloned().collect();
                    for name in &only_translated {
                        note(format!("{kind} only translated: {name}"), what.clone());
                    }
                    for name in &only_routed {
                        note(format!("{kind} only routed: {name}"), what.clone());
                    }
                }
            }
        }
    }
    Some((compared, notes))
}
