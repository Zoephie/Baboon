//! The shader sweeps' passes through the emitter's wgpu back end and naga
//! (docs/scenario-preview-build.md section 3, B-3's gate): every Halo 3,
//! ODST and Reach template × entry point × {rigid, skinned}, and every Halo
//! 4 material shader's techniques, translated with `Backend::Wgpu450` and
//! each stage validated and written by naga as wgpu 30 would, the pixel
//! stage's inputs checked against what its vertex stage writes, and the
//! uniform block checked against naga's own offsets. Every pass is
//! translated by the wgpu back end itself (the renderer has no OpenGL path
//! left), so a pass it refuses is a failure; textures for a pass past the
//! sampler limit come from its wgpu reflection.

use super::kit::{kit_root, kit_source_at, tags_under};
use blam_render::rasterizer::rasterizer_shader_definitions_gen3::Gen3Sources;
use blam_sim::render_methods::render_method_types::read_gen3_definition as read_h3_definition;
use blam_shade::shader_compiler::shader_compiler_gen3::{VERTEX_RIGID, VERTEX_SKINNED};
use blam_shade::shader_compiler::material_shader_halo4::{H4_DEFINES, H4ShaderSource};
use crate::core::game::GameId;
use blam_shade::hlsl::emit::{Backend, Stage, TranslateOptions, Translated, link, reflect, translate};
use blam_shade::hlsl::parse::Program;
use blam_shade::hlsl::naga_check::{block_disagreement, interface_mismatch, naga_check};
use std::collections::BTreeMap;

/// What a sweep found, with the first example of each failure kept.
#[derive(Default)]
struct Tally {
    /// Pairs whose two stages validate and meet.
    good: usize,
    /// Pairs only the wgpu back end refused to translate, by reason.
    translation: BTreeMap<String, (usize, String)>,
    /// Stages naga refused, by its first line.
    naga: BTreeMap<String, (usize, String)>,
    /// Pairs whose interfaces or blocks disagree.
    interface: BTreeMap<String, (usize, String)>,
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
        [&self.translation, &self.naga, &self.interface].iter().map(|map| map.values().map(|(count, _)| count).sum::<usize>()).sum()
    }

    fn report(&self, name: &str) {
        for (kind, map) in [("TR", &self.translation), ("NAGA", &self.naga), ("IFACE", &self.interface)] {
            for (count, example) in map.values() {
                eprintln!("NOTE {name} {kind} x{count} {example}");
            }
        }
        eprintln!(
            "NOTE {name} WGPU good {} pairs ({} stages validated); sampler-limited {} (validated shared); failures {}",
            self.good,
            self.stages,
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
        // The vertex stage as linked: an output its pixel stage reads wider
        // is widened (`emit::widened_varyings`).
        let linked_vertex = blam_shade::interface::WgpuInterface { varyings: blam_shade::hlsl::emit::widened_varyings(vertex, pixel), ..vertex.clone() };
        // The pixel stage as linked: an input its vertex stage never writes
        // reads 0 (`emit::unwritten_inputs`).
        let unwritten = blam_shade::hlsl::emit::unwritten_inputs(vertex, pixel);
        let linked_pixel = blam_shade::interface::WgpuInterface {
            varyings: pixel.varyings.iter().filter(|input| !unwritten.contains(&input.semantic)).cloned().collect(),
            ..pixel.clone()
        };
        if let Some(error) = interface_mismatch(&linked_vertex, &linked_pixel) {
            Self::note(&mut self.interface, &error, what);
            ok = false;
        }
        if ok {
            self.good += 1;
        }
    }
}

/// Each texture of a sampler-limited stage under one state id.
fn one_state(textures: &[(String, blam_shade::hlsl::parse::TextureKind)]) -> Vec<(&str, u32)> {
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
    let mut sources = Gen3Sources::new(&crate::app::model_preview::load::render_host::render_host(), &source);
    let mut tally = Tally::default();
    for family in tags_under(&root, &root.join("shaders"), "render_method_definition") {
        let Some(definition) = read_h3_definition(&reader, &family) else {
            continue;
        };
        let folder = root.join(format!("{}_templates", family.replace('\\', "/")));
        if !folder.is_dir() {
            continue;
        }
        // What the game draws, and so what the renderer translates: the
        // vertex types the definition lists (of the rigid and skinned ones
        // the sweep covers; particles, beams, light volumes and contrails
        // list their own and are drawn natively), and the entry points each
        // template compiles (its `entry points` element with a pass).
        let Ok(rmdf) = reader.load(&family, "render_method_definition", *b"rmdf") else { continue };
        let listed: Vec<String> = blam_sim::tag_files::tag_fields::elements(rmdf.root(), "vertex_types")
            .into_iter()
            .filter_map(|element| element.read_enum_option("vertex type"))
            .collect();
        // Water lists its own `water` vertex; the renderer translates it on
        // the world vertex with water's layout (`games::halo3::shaders`).
        let vertex_types: Vec<usize> = if definition.name == "water" {
            vec![0]
        } else {
            [(VERTEX_RIGID, "rigid"), (VERTEX_SKINNED, "skinned")]
                .into_iter()
                .filter(|(_, name)| listed.iter().any(|kind| kind == name))
                .map(|(index, _)| index)
                .collect()
        };
        let indices: Vec<(String, usize)> = blam_sim::tag_files::tag_fields::elements(rmdf.root(), "entry_points")
            .into_iter()
            .filter_map(|entry| Some((entry.read_enum_option("entry point")?, usize::try_from(entry.read_int_any("entry point")?).ok()?)))
            .collect();
        drop(rmdf);
        for template in tags_under(&root, &folder, "render_method_template").iter().take(limit) {
            let name = template.rsplit('\\').next().unwrap_or(template);
            let options: Vec<usize> = name.split('_').filter_map(|digit| digit.parse().ok()).collect();
            let compiled: Vec<bool> = match reader
                .load(template, "render_method_template", *b"rmt2")
                .ok()
                .and_then(|tag| blam_tags::render_method::RenderMethodTemplate::from_tag(&tag).ok())
            {
                Some(rmt2) => definition
                    .entry_points
                    .iter()
                    .map(|entry| {
                        indices
                            .iter()
                            .find(|(raw, _)| raw == entry || raw.replace(' ', "_") == *entry)
                            .and_then(|&(_, index)| rmt2.entry_points.get(index))
                            .is_some_and(|at| at.count() > 0)
                    })
                    .collect(),
                None => vec![true; definition.entry_points.len()],
            };
            // Water draws `static_per_vertex` alone (`games::halo3::water::WATER_ENTRY`).
            let drawn = |entry: &String| definition.name != "water" || entry == "static_per_vertex";
            for (entry, _) in definition.entry_points.iter().zip(&compiled).filter(|(entry, compiled)| **compiled && drawn(entry)) {
                for &vertex_type in &vertex_types {
                    let what = format!("{template} {entry} {vertex_type}");
                    // Both stages' textures, from the wgpu reflection, for a pass past 16 samplers.
                    let textures = match sources.reflect_entry_for(&definition, &options, entry, vertex_type, false) {
                        Ok((vertex, pixel)) => vertex.textures.iter().chain(pixel.textures.iter()).cloned().collect(),
                        Err(_) => Vec::new(),
                    };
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

/// [`h4_stage`]'s wgpu reflection ([`reflect`]: its textures, no text).
pub(super) fn h4_reflect(program: &Program, technique: &str, pass: &str, stage: Stage) -> Result<Translated, String> {
    let stage_name = if stage == Stage::Vertex { "vs" } else { "ps" };
    let pass = if stage == Stage::Pixel && program.pass_function(technique, "_default", stage_name).is_some() { "_default" } else { pass };
    let shader = program
        .pass_function(technique, pass, stage_name)
        .ok_or_else(|| format!("no {stage_name} in {technique}/{pass}"))?;
    reflect(program, &shader.function, stage, &TranslateOptions { arguments: &shader.arguments, backend: Backend::Wgpu450, ..TranslateOptions::default() })
}

/// Halo 4: `limit` material shaders of every folder, each technique's
/// vertex passes against its pixel stage.
/// `game`: Halo 4, or Halo 2 Anniversary multiplayer, whose material shaders
/// are Halo 4's kind (each embeds its `.fx` and includes).
fn sweep_h4(game: GameId, limit: usize) -> Option<Tally> {
    let root = kit_root(game)?;
    let source = kit_source_at(&root, game);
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
            let wgpu = TranslateOptions { backend: Backend::Wgpu450, ..TranslateOptions::default() };
            for technique in &program.techniques {
                let technique = &*technique.name;
                let passes: Vec<String> = program
                    .techniques
                    .iter()
                    .find(|candidate| &*candidate.name == technique)
                    // The vertex passes the renderer draws (`H4Vertex`: world,
                    // rigid, skinned); the blendshaped and boned ones are not.
                    .map(|found| found.passes.iter().map(|(name, _)| name.to_string()).filter(|name| matches!(name.as_str(), "world" | "rigid" | "skinned")).collect())
                    .unwrap_or_default();
                for pass in passes {
                    let what = format!("{tag} {technique} {pass}");
                    // A technique with no pixel stage is depth-only; the
                    // renderer draws no material technique that way (its
                    // shadows use explicit shaders).
                    if h4_reflect(&program, technique, &pass, Stage::Pixel).is_err_and(|error| error.starts_with("no ps in")) {
                        continue;
                    }
                    // Both stages' textures, from the wgpu reflection, for a pass past 16 samplers.
                    let textures: Vec<_> = [Stage::Vertex, Stage::Pixel]
                        .into_iter()
                        .filter_map(|stage| h4_reflect(&program, technique, &pass, stage).ok())
                        .flat_map(|reflected| reflected.textures)
                        .collect();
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
/// for all) and the Halo 3, ODST, Reach, Halo 4 and H2AMP kits' tags folders. It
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
    for game in [GameId::Halo4, GameId::Halo2Amp] {
        if let Some(tally) = sweep_h4(game, limit) {
            tally.report(&format!("{game:?}"));
            failures += tally.failures();
        }
    }
    assert_eq!(failures, 0, "wgpu passes failed; the NOTE lines above say which");
}

/// With the Reach kit: the zero-fill at link (`emit::unwritten_inputs`)
/// finds nothing unwritten in a pass whose vertex stage writes all its
/// pixel stage reads: `forge_halo`'s pine (`forge_pine_tree_foliage`,
/// `foliage` template `_1_1_2_0`), `static_per_vertex` on the world and
/// rigid vertices, whose pixel stage reads `front_face_lighting :
/// TEXCOORD1` and `back_face_lighting : COLOR1`. The control: `custom`'s
/// additive `single_pass_per_pixel` (`_0_0_0_0_3_0_3_1_0_0_0`), whose
/// shared vertex stage writes no COLOR0, has exactly COLOR0 unwritten.
#[test]
fn reach_zero_fill_touches_only_truly_unwritten_inputs() {
    use blam_shade::hlsl::emit::unwritten_inputs;
    let Some(root) = kit_root(GameId::HaloReach) else {
        eprintln!("no Reach kit, skipped");
        return;
    };
    let source = kit_source_at(&root, GameId::HaloReach);
    let reader = crate::app::model_preview::load::TagReader::new(&source);
    let mut sources = Gen3Sources::new(&crate::app::model_preview::load::render_host::render_host(), &source);
    let unwritten = |sources: &mut Gen3Sources, family: &str, template: &str, entry: &str, vertex_type: usize| -> Vec<String> {
        let definition = read_h3_definition(&reader, family).expect("the definition reads");
        let options: Vec<usize> = template.split('_').filter_map(|digit| digit.parse().ok()).collect();
        let (vertex, pixel) = sources
            .translate_entry_for(Backend::Wgpu450, &[], &definition, &options, entry, vertex_type, false)
            .unwrap_or_else(|error| panic!("{family} {template} {entry} {vertex_type}: {error}"));
        unwritten_inputs(vertex.interface.as_ref().unwrap(), pixel.interface.as_ref().unwrap())
    };
    for vertex_type in [0, VERTEX_RIGID] {
        let found = unwritten(&mut sources, "shaders\\foliage", "_1_1_2_0", "static_per_vertex", vertex_type);
        assert!(found.is_empty(), "the pine's per-vertex pass on vertex type {vertex_type}: {found:?}");
    }
    let control = unwritten(&mut sources, "shaders\\custom", "_0_0_0_0_3_0_3_1_0_0_0", "single_pass_per_pixel", VERTEX_RIGID);
    assert_eq!(control, ["COLOR0"], "control: the custom additive pass reads a COLOR0 its vertex stage never writes");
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
    if let Some(tally) = sweep_h4(GameId::Halo4, 2) {
        tally.report("Halo4 sample");
        assert!(tally.good > 0, "no Halo 4 pass was swept");
        assert_eq!(tally.failures(), 0);
    }
    // H2AMP's banks through the same path; Halo 4's above is the control.
    if let Some(tally) = sweep_h4(GameId::Halo2Amp, 2) {
        tally.report("Halo2Amp sample");
        assert!(tally.good > 0, "no H2AMP pass was swept");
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
#[allow(clippy::type_complexity, reason = "a one-off type, spelled where it is used")]
fn sweep_template_routing(game: GameId, limit: usize) -> Option<(usize, BTreeMap<String, (usize, String)>)> {
    use blam_tags::render_method::RenderMethodTemplate;
    let root = kit_root(game)?;
    let source = kit_source_at(&root, game);
    let reader = crate::app::model_preview::load::TagReader::new(&source);
    let mut sources = Gen3Sources::new(&crate::app::model_preview::load::render_host::render_host(), &source);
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
        let indices: Vec<(String, usize)> = blam_sim::tag_files::tag_fields::elements(rmdf.root(), "entry_points")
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
