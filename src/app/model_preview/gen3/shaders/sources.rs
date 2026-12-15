//! The kit's shader sources and their includes.

use crate::app::model_preview::load::TagReader;
use super::defines::{base_defines, option_defines};
use super::definition::{Gen3Definition, VERTEX_SKINNED, entry_functions, read_h3_definition};
use super::dialect::RenderMethodDialect;
use super::pass::{Gen3Pass, reflection_of};
use super::{Preprocessor, Stage, TagSource, Translated, parse};
use crate::core::hlsl::emit::{Backend, LinkedPass, TranslateOptions, link, reflect, translate};
use crate::core::hlsl::parse::Program;
use crate::core::hlsl::pre::Lines;
use std::collections::HashMap;
use std::sync::Arc;

/// The tag behind an `#include`. Halo 3 keeps every source in one folder:
/// `global.fx` is `shaders\global_fx`. Reach's `c_tag_d3dx_include`
/// (tool `sub_141219410`) keeps the folder and cuts the last extension:
/// `templated\albedo.fx` is `shaders\templated\albedo`.
fn include_tag(dialect: RenderMethodDialect, name: &str) -> String {
    match dialect {
        RenderMethodDialect::Halo3 => {
            let file = name.rsplit(['/', '\\']).next().unwrap_or(name);
            format!("shaders\\{}", file.replace('.', "_"))
        }
        RenderMethodDialect::Reach => {
            let path = name.replace('/', "\\");
            let stem = crate::core::tag_path::without_extension(&path);
            format!("shaders\\{stem}")
        }
    }
}

/// Headers a kit's sources include that the kit has no tag of their own for,
/// with what the game's compiled shaders show they held. Reach's
/// `decorators.hlsl` includes `decorators\decorators.h`, which the include
/// rule above cuts to `decorators\decorators`, the decorator source itself;
/// the header only sets the alpha test, and Reach's compiled decorator
/// shaders clip at 0.5.
const HEADER_SHIMS: [(RenderMethodDialect, &str, &str); 1] = [(
    RenderMethodDialect::Reach,
    "decorators\\decorators.h",
    "#define k_decorator_alpha_test_threshold 0.5f\n",
)];

/// Text a kit's include holds that names the game's own projection, and what
/// the preview's projection puts in its place: `(dialect, include, game's
/// text, preview's text)`.
///
/// Halo 3 MCC's `common.fx` turns the scene depth back into view distance
/// for the soft fade (`apply_soft_fade_on`, `use_soft_z`) with the game's
/// planes written in (`z_to_w_coeffs`: near 1/128, far 10240, reversed).
/// The level's free camera draws reversed depth with no far plane, `near /
/// distance` ([`reversed_infinite_projection`] at [`FREE_CAMERA_NEAR`]):
/// its own near and a far past any distance make `z_to_w` exact for the
/// depth the level binds as `depth_map` (`next::games::halo3::materials`,
/// [`SOFT_FADE_DEPTH`]). Cleared depth (0) reads as past everything, as the
/// game's cleared 0 reads as its far plane.
///
/// [`reversed_infinite_projection`]: crate::app::model_preview::next::camera::projection::reversed_infinite_projection
/// [`FREE_CAMERA_NEAR`]: crate::app::model_preview::next::camera::free::FREE_CAMERA_NEAR
pub(crate) const INCLUDE_PATCHES: [(RenderMethodDialect, &str, &str, &str); 2] = [
    (RenderMethodDialect::Halo3, "common.fx", "zf = 0.007812500f", "zf = 0.0100000f"),
    (RenderMethodDialect::Halo3, "common.fx", "zn = 10240.00000f", "zn = 1.0e30f"),
];

/// The texture the soft fade reads the scene depth from (`common.fx`'s
/// `PARAM_SAMPLER_2D(depth_map)`, as the translation names it).
pub(crate) const SOFT_FADE_DEPTH: &str = "UserParameterTexture_depth_map";

/// `text` with every [`INCLUDE_PATCHES`] entry for `name` applied.
fn patch_include(dialect: RenderMethodDialect, name: &str, text: &str) -> String {
    INCLUDE_PATCHES
        .iter()
        .filter(|(patched, include, _, _)| *patched == dialect && include.eq_ignore_ascii_case(name))
        .fold(text.to_owned(), |text, (_, _, from, to)| text.replace(from, to))
}

/// What a pass is compiled from: its template, its options in both stages,
/// its entry point, and whether it takes its own albedo.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct PassKey {
    /// The definition's whole path.
    template: String,
    /// The options the vertex stage, then the pixel stage, reads.
    options: [Vec<Option<usize>>; 2],
    entry: String,
    own_albedo: bool,
}

/// A kit's sources, read once.
pub(crate) struct Gen3Sources {
    /// Its own reader: the definitions and files below keep what it reads.
    reader: TagReader,
    dialect: RenderMethodDialect,
    definitions: HashMap<String, Option<Arc<Gen3Definition>>>,
    /// Each `hlsl_include` read, split into lines once for every compile.
    files: HashMap<String, Option<Arc<Lines>>>,
    /// Each pass asked for, or why it could not be made: a template that
    /// fails to preprocess or translate fails the same way for every
    /// material that asks, so the failure is kept too.
    passes: HashMap<PassKey, Result<Arc<Gen3Pass>, Arc<str>>>,
    /// While set, [`Self::compile_for`] reflects ([`reflect`]) rather than
    /// translates: [`Self::reflected`]'s stages.
    reflecting: bool,
}

impl Gen3Sources {
    pub(crate) fn new(source: &TagSource) -> Self {
        let dialect = RenderMethodDialect::of(source);
        let reader = TagReader::new(source);
        Self {
            reader,
            dialect,
            definitions: HashMap::new(),
            files: HashMap::new(),
            passes: HashMap::new(),
            reflecting: false,
        }
    }

    pub(crate) fn dialect(&self) -> RenderMethodDialect {
        self.dialect
    }

    pub(crate) fn definition(&mut self, path: &str) -> Option<Arc<Gen3Definition>> {
        let reader = &self.reader;
        self.definitions
            .entry(path.to_owned())
            .or_insert_with(|| read_h3_definition(reader, path).map(Arc::new))
            .clone()
    }

    fn file(&mut self, name: &str) -> Option<Arc<Lines>> {
        let (reader, dialect) = (&self.reader, self.dialect);
        self.files
            .entry(name.to_owned())
            .or_insert_with(|| {
                let shim = HEADER_SHIMS.iter().find(|(shimmed, header, _)| {
                    *shimmed == dialect && header.eq_ignore_ascii_case(&name.replace('/', "\\"))
                });
                if let Some((_, _, text)) = shim {
                    return Some(Arc::new(Lines::of(text)));
                }
                let tag = reader
                    .load(&include_tag(dialect, name), "hlsl_include", *b"hlsl")
                    .ok()?;
                let data = tag.root().field("include file")?.as_data()?.to_vec();
                let text = String::from_utf8_lossy(&data);
                Some(Arc::new(Lines::of(&patch_include(
                    dialect,
                    name,
                    text.trim_end_matches('\0'),
                ))))
            })
            .clone()
    }

    /// `sub_140C587A0`'s defines, then the family's file for one stage.
    // A stage is all of these: definition, options, entry, vertex type, stage, albedo and target.
    #[allow(clippy::too_many_arguments)]
    fn stage(
        &mut self,
        definition: &Gen3Definition,
        options: &[usize],
        entry: &str,
        vertex_type: usize,
        stage: Stage,
        own_albedo: bool,
        target: TranslateOptions<'_>,
    ) -> Result<Translated, String> {
        let mut defines = base_defines(self.dialect, vertex_type, stage);
        defines.push(("entry_point".to_owned(), entry.to_owned()));
        // `sub_140C587A0`: a blended shader has no albedo pass to read back.
        // Reach's sources never read it; its blended shaders go by `blend_type`.
        if own_albedo && self.dialect == RenderMethodDialect::Halo3 {
            defines.push(("maybe_calc_albedo".to_owned(), "1".to_owned()));
        }
        defines.extend(option_defines(
            definition,
            &definition.stage_options(options, entry, stage),
        ));
        let main = format!("#include \"{}\"\n", definition.source_file);
        let (vertex, pixel) = entry_functions(self.dialect, entry);
        self.compile_for(
            target,
            &defines,
            &main,
            if stage == Stage::Vertex {
                &vertex
            } else {
                &pixel
            },
            stage,
        )
    }

    pub(in crate::app::model_preview) fn compile(
        &mut self,
        defines: &[(String, String)],
        main: &str,
        entry: &str,
        stage: Stage,
    ) -> Result<Translated, String> {
        self.compile_for(TranslateOptions::default(), defines, main, entry, stage)
    }

    /// [`Self::compile`] with `target`'s backend and sampler states.
    pub(in crate::app::model_preview) fn compile_for(
        &mut self,
        target: TranslateOptions<'_>,
        defines: &[(String, String)],
        main: &str,
        entry: &str,
        stage: Stage,
    ) -> Result<Translated, String> {
        let options = TranslateOptions { backend: target.backend, sampler_states: target.sampler_states, integer_inputs: target.integer_inputs, lod_bias: target.lod_bias, ..TranslateOptions::default() };
        // A stage is a pure function of its program and these options: kept
        // for the load's other readers too (LOAD-PERF E: the material
        // resolve's reflection and the wgpu passes translate the same).
        let reflecting = self.reflecting;
        let key = self.program_key(defines, main).map(|program| {
            let kind = if reflecting { "|reflection" } else { "" };
            let bias = if options.lod_bias { "|lod bias" } else { "" };
            format!("{program}|{entry}|{stage:?}|{:?}|{:?}|{:?}{kind}{bias}", options.backend, options.sampler_states, options.integer_inputs)
        });
        // Kept on disk between runs too (TAG-LOAD step 3).
        let kit = self.reader.source.loose_root().map(std::path::Path::to_path_buf);
        let disk_key = key.clone();
        crate::app::model_preview::common::program_memo::memo_translation(key, || {
            crate::app::model_preview::common::translation_cache::get_or_make(disk_key.as_deref(), kit.as_deref(), || {
                let program = self.program(defines, main)?;
                if reflecting { reflect(&program, entry, stage, &options) } else { translate(&program, entry, stage, &options) }
            })
        })
    }

    /// `main` preprocessed with `defines` and its includes, and parsed:
    /// once a load for every reader of the kit on the load's thread
    /// (LOAD-PERF C, [`memo_program`]), as the program is a pure function
    /// of the kit's includes, the dialect, `main` and `defines`.
    ///
    /// [`memo_program`]: crate::app::model_preview::common::program_memo::memo_program
    fn program(&mut self, defines: &[(String, String)], main: &str) -> Result<Arc<Program>, String> {
        use crate::app::model_preview::common::program_memo::memo_program;
        let key = self.program_key(defines, main);
        memo_program(key, || {
            let borrowed: Vec<_> = defines
                .iter()
                .map(|(name, value)| (name.as_str(), value.as_str()))
                .collect();
            let mut include = |name: &str, _: &str| self.file(name).map(|lines| (Arc::from(name), lines));
            let tokens = Preprocessor::new(&borrowed, &mut include).run(main)?;
            parse(&tokens)
        })
    }

    /// What [`Self::program`] keeps its program by: the kit, the dialect,
    /// `main` and `defines` (`None` for a source that is not a loose kit).
    fn program_key(&self, defines: &[(String, String)], main: &str) -> Option<String> {
        self.reader.source.loose_root().map(|root| format!("gen3|{}|{:?}|{main}|{defines:?}", root.display(), self.dialect))
    }

    /// A decorator set's explicit shader, `file`, as its reflection (no
    /// text): Halo 3's `shaders\<file>`, Reach's
    /// `shaders\decorators\<file>`. Reach's packs a placement's position
    /// into one `uint`, `POSITION1`, which arrives as one. The material binds
    /// its textures by these names; the wgpu decorator draws translate their
    /// own stages.
    pub(crate) fn decorator_pass(&mut self, file: &str) -> Result<Arc<Gen3Pass>, String> {
        let (main, integer_inputs): (String, &[&str]) = match self.dialect {
            RenderMethodDialect::Halo3 => (format!("#include \"{file}.hlsl\"\n"), &[]),
            RenderMethodDialect::Reach => (format!("#include \"decorators\\{file}.hlsl\"\n"), &["POSITION1"]),
        };
        let vertex_defines = base_defines(self.dialect, VERTEX_SKINNED, Stage::Vertex);
        let pixel_defines = base_defines(self.dialect, VERTEX_SKINNED, Stage::Pixel);
        let wgpu = TranslateOptions { backend: Backend::Wgpu450, ..TranslateOptions::default() };
        self.reflecting = true;
        let vertex = self.compile_for(TranslateOptions { integer_inputs, ..wgpu }, &vertex_defines, &main, "default_vs", Stage::Vertex);
        let pixel = self.compile_for(wgpu, &pixel_defines, &main, "default_ps", Stage::Pixel);
        self.reflecting = false;
        Ok(Arc::new(reflection_of(vertex?, pixel?)))
    }

    /// One of the HUD's shaders, `file` (`chud_meter`): Halo 3's
    /// `shaders\<file>`, Reach's `shaders\chud\<file>`. HUD quads are
    /// `s_chud_vertex_simple`: a 2D position and a texture coordinate.
    pub(crate) fn chud_pass(&mut self, file: &str) -> Result<LinkedPass, String> {
        let main = match self.dialect {
            RenderMethodDialect::Halo3 => format!("#include \"{file}.hlsl\"\n"),
            RenderMethodDialect::Reach => format!("#include \"chud\\{file}.hlsl\"\n"),
        };
        // The motion sensor's quads carry a colour too.
        let vertex_type = if file == "chud_sensor" {
            "s_chud_vertex_fancy"
        } else {
            "s_chud_vertex_simple"
        };
        let defines = |stage| {
            let mut defines = base_defines(self.dialect, VERTEX_SKINNED, stage);
            for (name, value) in &mut defines {
                match name.as_str() {
                    "vertex_type" => vertex_type.clone_into(value),
                    "deform" => "deform_chud".clone_into(value),
                    _ => {}
                }
            }
            defines
        };
        let (vertex_defines, pixel_defines) = (defines(Stage::Vertex), defines(Stage::Pixel));
        let wgpu = TranslateOptions { backend: Backend::Wgpu450, ..TranslateOptions::default() };
        let vertex = self.compile_for(wgpu, &vertex_defines, &main, "default_vs", Stage::Vertex)?;
        let pixel = self.compile_for(wgpu, &pixel_defines, &main, "default_ps", Stage::Pixel)?;
        // A widget draws its one bitmap through every sampler: one state.
        let states: Vec<(&str, u32)> =
            vertex.textures.iter().chain(&pixel.textures).map(|(name, _)| (name.as_str(), 0)).collect();
        link(&vertex, &pixel, &states)
    }

    /// A `shader_screen`'s pixel shader, fed by a triangle over the picture
    /// rather than the world vertices its family's `default_vs` reads: its
    /// reflection (no text), as [`Self::pass_with`]'s.
    pub(in crate::app::model_preview) fn screen_pass(
        &mut self,
        definition: &Gen3Definition,
        options: &[usize],
    ) -> Result<Arc<Gen3Pass>, String> {
        let mut pass = without_text(&*self.reflected(definition, options, "default", false)?);
        pass.fullscreen = true;
        Ok(Arc::new(pass))
    }

    /// [`Self::translate_entry`]'s two stages for `backend`, with
    /// `sampler_states` ([`TranslateOptions::sampler_states`]), as translated
    /// (before any of [`pass_of`]'s OpenGL patches): what the scenario
    /// preview's wgpu passes start from.
    // The scenario preview's pass assembly (Phase 2) calls it; until then, the wgpu sweep.
    #[cfg_attr(not(test), allow(dead_code))]
    // What picks a pass (definition, options, entry, vertex type, albedo) beside the target (backend, sampler states).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn translate_entry_for(
        &mut self,
        backend: Backend,
        sampler_states: &[(&str, u32)],
        definition: &Gen3Definition,
        options: &[usize],
        entry: &str,
        vertex_type: usize,
        own_albedo: bool,
    ) -> Result<(Translated, Translated), String> {
        // Reach's material samplers carry a `MipLODBias` (mode 10 by default,
        // Reach tool 0x1411623C0); Halo 3 and ODST never set one.
        let lod_bias = self.dialect() == RenderMethodDialect::Reach;
        let target = TranslateOptions { backend, sampler_states, lod_bias, ..TranslateOptions::default() };
        self.stages(definition, options, entry, vertex_type, own_albedo, target)
    }

    /// [`Self::translate_entry_for`]'s two stages reflected for the wgpu back
    /// end ([`reflect`]: no text, so past the sampler limit too): what a
    /// sweep groups sampler states by.
    #[cfg(test)]
    pub(crate) fn reflect_entry_for(&mut self, definition: &Gen3Definition, options: &[usize], entry: &str, vertex_type: usize, own_albedo: bool) -> Result<(Translated, Translated), String> {
        let wgpu = TranslateOptions { backend: Backend::Wgpu450, ..TranslateOptions::default() };
        self.reflecting = true;
        let stages = self.stages(definition, options, entry, vertex_type, own_albedo, wgpu);
        self.reflecting = false;
        stages
    }

    fn stages(
        &mut self,
        definition: &Gen3Definition,
        options: &[usize],
        entry: &str,
        vertex_type: usize,
        own_albedo: bool,
        target: TranslateOptions<'_>,
    ) -> Result<(Translated, Translated), String> {
        let vertex = self.stage(
            definition,
            options,
            entry,
            vertex_type,
            Stage::Vertex,
            own_albedo,
            target,
        )?;
        let pixel_type = definition.pixel_vertex_type;
        let pixel = self.stage(
            definition,
            options,
            entry,
            pixel_type,
            Stage::Pixel,
            own_albedo,
            target,
        )?;
        Ok((vertex, pixel))
    }
}

impl Gen3Sources {
    /// An entry point's reflection (LOAD-PERF E; GL removal P4): its
    /// uniforms and textures as the wgpu back end emits them, with no text
    /// written ([`reflect`]: so a pass past the back end's sampler limit
    /// reflects too), merged as [`pass_of`] merges them. No OpenGL
    /// translation is made. `p4_material_reflections_agree_in_every_kit_shader`
    /// holds it equal to the OpenGL pass's.
    pub(in crate::app::model_preview) fn reflected(&mut self, definition: &Gen3Definition, options: &[usize], entry: &str, own_albedo: bool) -> Result<Arc<Gen3Pass>, String> {
        let wgpu = TranslateOptions { backend: Backend::Wgpu450, ..TranslateOptions::default() };
        self.reflecting = true;
        let stages = self.stages(definition, options, entry, VERTEX_SKINNED, own_albedo, wgpu);
        self.reflecting = false;
        let (vertex, pixel) = stages?;
        Ok(Arc::new(reflection_of(vertex, pixel)))
    }

    /// The reader its definitions and files came through (its render method
    /// definitions, options and bitmaps are kept there too).
    pub(crate) fn reader(&self) -> &TagReader {
        &self.reader
    }

    /// An entry point's pass, kept for the next material of its template:
    /// its wgpu reflection (uniforms and textures, no text).
    pub(in crate::app::model_preview) fn pass(
        &mut self,
        definition: &Gen3Definition,
        options: &[usize],
        entry: &str,
        own_albedo: bool,
    ) -> Result<Arc<Gen3Pass>, String> {
        // Reach materials that differ only where a shared stage looks away
        // compile the same pass.
        let options_of = |stage| definition.stage_options(options, entry, stage);
        // By the definition's whole path: two of one file name in different
        // folders compile different passes.
        let key = PassKey {
            template: definition.path.clone(),
            options: [options_of(Stage::Vertex), options_of(Stage::Pixel)],
            entry: entry.to_owned(),
            // Only Halo 3's compile reads it (`stage`), so Reach materials
            // that differ in it alone share their pass.
            own_albedo: own_albedo && self.dialect == RenderMethodDialect::Halo3,
        };
        if let Some(pass) = self.passes.get(&key) {
            return pass.clone().map_err(|error| error.to_string());
        }
        let pass = self.reflected(definition, options, entry, own_albedo).map_err(Arc::<str>::from);
        self.passes.insert(key, pass.clone());
        pass.map_err(|error| error.to_string())
    }
}

/// `pass`'s reflection, no text.
pub(in crate::app::model_preview) fn without_text(pass: &Gen3Pass) -> Gen3Pass {
    Gen3Pass { fullscreen: pass.fullscreen, vertex: String::new(), pixel: String::new(), uniforms: pass.uniforms.clone(), textures: pass.textures.clone() }
}

#[cfg(test)]
mod include_patch_tests {
    use super::*;
    use crate::app::model_preview::harness::kit::kit_source;
    use crate::app::model_preview::next::camera::free::FREE_CAMERA_NEAR;
    use crate::core::game::GameId;

    /// `common.fx`'s `z_to_w` with the planes `zf` and `zn`, as it reads `z`.
    fn z_to_w(zf: f32, zn: f32, z: f32) -> f32 {
        let (kx, ky) = (zf / (zf - zn), -zn * zf / (zf - zn));
        ky / (z - kx)
    }

    /// A plane's value as a patch's text writes it (`zf = 0.01f`).
    fn plane(text: &str) -> f32 {
        text.split('=').nth(1).unwrap().trim().trim_end_matches('f').parse().unwrap()
    }

    /// The patched planes turn the level's depth (`near / distance`) back
    /// into the distance, and cleared depth (0) into one past any surface;
    /// control: the game's own planes misread the same depth by the ratio
    /// of the two near planes.
    #[test]
    fn the_patched_planes_recover_distance_from_the_levels_depth() {
        let [(_, _, game_zf, zf), (_, _, game_zn, zn)] = INCLUDE_PATCHES;
        let (zf, zn, game_zf, game_zn) = (plane(zf), plane(zn), plane(game_zf), plane(game_zn));
        assert_eq!(zf, FREE_CAMERA_NEAR);
        for distance in [1.0f32, 50.0, 1262.0, 3654.0, 9000.0] {
            let depth = FREE_CAMERA_NEAR / distance;
            let w = z_to_w(zf, zn, depth);
            assert!((w - distance).abs() <= distance * 1e-4, "{distance}: {w}");
            let game = z_to_w(game_zf, game_zn, depth);
            assert!((game - distance).abs() > distance * 0.1, "control {distance}: {game}");
        }
        assert!(z_to_w(zf, zn, 0.0) > 1.0e20, "cleared depth lies past everything");
    }

    /// Each patch's anchor is in the kit's `common_fx` exactly once and the
    /// patched text holds the preview's planes, none of the game's; control:
    /// another include passes through untouched.
    #[test]
    fn the_kits_common_fx_takes_the_patches() {
        let Some(source) = kit_source(GameId::Halo3) else {
            eprintln!("skipping: no Halo 3 kit");
            return;
        };
        let reader = TagReader::new(&source);
        let read = |name: &str| {
            let tag = reader.load(&include_tag(RenderMethodDialect::Halo3, name), "hlsl_include", *b"hlsl").expect(name);
            String::from_utf8_lossy(tag.root().field("include file").unwrap().as_data().unwrap()).into_owned()
        };
        let common = read("common.fx");
        let patched = patch_include(RenderMethodDialect::Halo3, "common.fx", &common);
        for (_, _, from, to) in INCLUDE_PATCHES {
            assert_eq!(common.matches(from).count(), 1, "{from}");
            assert!(!patched.contains(from) && patched.contains(to), "{to}");
        }
        assert!(patched.contains("PARAM_SAMPLER_2D(depth_map)"), "the soft fade's map keeps its name");
        let global = read("global.fx");
        assert_eq!(patch_include(RenderMethodDialect::Halo3, "global.fx", &global), global);
        assert_eq!(patch_include(RenderMethodDialect::Reach, "common.fx", &common), common, "Halo 3's planes only");
    }
}
