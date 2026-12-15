//! The kit's passes, compiled through blam-shade's `Gen3Compiler` (its
//! sources, includes and render method definitions, read through the
//! reader) and kept for the next material of their template.

use crate::app::model_preview::common::model_glsl::MAX_PREVIEW_BONES;
use crate::app::model_preview::load::TagReader;
use super::{TagSource, Translated};
use blam_shade::hlsl::emit::{Backend, Stage, TranslateOptions};
use blam_shade::shader_compiler::shader_compile_gen3::{Gen3Compiler, stage_options};
use blam_shade::shader_compiler::shader_compiler_gen3::{Gen3Pass, VERTEX_SKINNED, reflection_of, without_text};
use blam_shade::shader_compiler::shader_define_gen3::base_defines;
use blam_shade::shader_compiler::shader_prewarm_gen3::PrewarmPass;
use blam_tags::render_method::definition_gen3::Gen3Definition;
use blam_tags::render_method::dialect::RenderMethodDialect;
use std::collections::HashMap;
use std::sync::Arc;

/// The render method definition at `path`, read through `reader`.
pub(crate) fn read_h3_definition(reader: &TagReader, path: &str) -> Option<Gen3Definition> {
    let dialect = crate::app::model_preview::load::rules(reader.source().game()).gen3.dialect;
    let tag = reader.load(path, "render_method_definition", *b"rmdf").ok()?;
    Gen3Definition::read(tag.root(), path, dialect)
}

/// [`blam_shade::shader_compiler::shader_prewarm_gen3::prewarm_passes`],
/// each thread reading `source` through its own [`Gen3Sources`].
pub(in crate::app::model_preview) fn prewarm_passes(source: &TagSource, passes: &[PrewarmPass]) -> usize {
    blam_shade::shader_compiler::shader_prewarm_gen3::prewarm_passes(|| Gen3Sources::new(source).compiler, passes)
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
    /// Its includes and definitions, read through its own reader.
    compiler: Gen3Compiler<TagReader>,
    /// Each pass asked for, or why it could not be made: a template that
    /// fails to preprocess or translate fails the same way for every
    /// material that asks, so the failure is kept too.
    passes: HashMap<PassKey, Result<Arc<Gen3Pass>, Arc<str>>>,
}

impl Gen3Sources {
    pub(crate) fn new(source: &TagSource) -> Self {
        crate::app::model_preview::common::shader_cache_policy::install();
        let dialect = crate::app::model_preview::load::rules(source.game()).gen3.dialect;
        Self {
            compiler: Gen3Compiler::new(TagReader::new(source), dialect),
            passes: HashMap::new(),
        }
    }

    pub(crate) fn dialect(&self) -> RenderMethodDialect {
        self.compiler.dialect()
    }

    pub(crate) fn definition(&mut self, path: &str) -> Option<Arc<Gen3Definition>> {
        self.compiler.definition(path)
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
        self.compiler.compile_with(false, target, defines, main, entry, stage)
    }

    /// A decorator set's explicit shader, `file`, as its reflection (no
    /// text): Halo 3's `shaders\<file>`, Reach's
    /// `shaders\decorators\<file>`. Reach's packs a placement's position
    /// into one `uint`, `POSITION1`, which arrives as one. The material binds
    /// its textures by these names; the wgpu decorator draws translate their
    /// own stages.
    pub(crate) fn decorator_pass(&mut self, file: &str) -> Result<Arc<Gen3Pass>, String> {
        let dialect = self.dialect();
        let (main, integer_inputs): (String, &[&str]) = match dialect {
            RenderMethodDialect::Halo3 => (format!("#include \"{file}.hlsl\"\n"), &[]),
            RenderMethodDialect::Reach => (format!("#include \"decorators\\{file}.hlsl\"\n"), &["POSITION1"]),
        };
        let vertex_defines = base_defines(dialect, VERTEX_SKINNED, Stage::Vertex);
        let pixel_defines = base_defines(dialect, VERTEX_SKINNED, Stage::Pixel);
        let wgpu = TranslateOptions { backend: Backend::Wgpu450, ..TranslateOptions::default() };
        let vertex = self.compiler.compile_with(true, TranslateOptions { integer_inputs, ..wgpu }, &vertex_defines, &main, "default_vs", Stage::Vertex);
        let pixel = self.compiler.compile_with(true, wgpu, &pixel_defines, &main, "default_ps", Stage::Pixel);
        Ok(Arc::new(reflection_of(vertex?, pixel?, MAX_PREVIEW_BONES)))
    }

    /// A `shader_screen`'s pixel shader, fed by a triangle over the picture
    /// rather than the world vertices its family's `default_vs` reads: its
    /// reflection (no text), as [`Self::pass`]'s.
    pub(in crate::app::model_preview) fn screen_pass(
        &mut self,
        definition: &Gen3Definition,
        options: &[usize],
    ) -> Result<Arc<Gen3Pass>, String> {
        let mut pass = without_text(&*self.reflected(definition, options, "default", false)?);
        pass.fullscreen = true;
        Ok(Arc::new(pass))
    }

    /// The two stages of `entry` for `backend`, with `sampler_states`
    /// ([`TranslateOptions::sampler_states`]), as translated: what the
    /// scenario preview's wgpu passes start from.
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
        self.compiler.translate_entry_for(backend, sampler_states, definition, options, entry, vertex_type, own_albedo)
    }

    /// [`Self::translate_entry_for`]'s two stages reflected for the wgpu back
    /// end (`reflect`: no text, so past the sampler limit too): what a
    /// sweep groups sampler states by.
    #[cfg(test)]
    pub(crate) fn reflect_entry_for(&mut self, definition: &Gen3Definition, options: &[usize], entry: &str, vertex_type: usize, own_albedo: bool) -> Result<(Translated, Translated), String> {
        let wgpu = TranslateOptions { backend: Backend::Wgpu450, ..TranslateOptions::default() };
        self.compiler.stages(true, definition, options, entry, vertex_type, own_albedo, wgpu)
    }

    /// An entry point's reflection (LOAD-PERF E; GL removal P4): its
    /// uniforms and textures as the wgpu back end emits them, with no text
    /// written (`reflect`: so a pass past the back end's sampler limit
    /// reflects too). No OpenGL translation is made.
    /// `p4_material_reflections_agree_in_every_kit_shader` holds it equal to
    /// the OpenGL pass's.
    pub(in crate::app::model_preview) fn reflected(&mut self, definition: &Gen3Definition, options: &[usize], entry: &str, own_albedo: bool) -> Result<Arc<Gen3Pass>, String> {
        let wgpu = TranslateOptions { backend: Backend::Wgpu450, ..TranslateOptions::default() };
        let (vertex, pixel) = self.compiler.stages(true, definition, options, entry, VERTEX_SKINNED, own_albedo, wgpu)?;
        Ok(Arc::new(reflection_of(vertex, pixel, MAX_PREVIEW_BONES)))
    }

    /// The reader its definitions and files came through (its render method
    /// definitions, options and bitmaps are kept there too).
    pub(crate) fn reader(&self) -> &TagReader {
        self.compiler.sources()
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
        let options_of = |stage| stage_options(definition, options, entry, stage);
        // By the definition's whole path: two of one file name in different
        // folders compile different passes.
        let key = PassKey {
            template: definition.path.clone(),
            options: [options_of(Stage::Vertex), options_of(Stage::Pixel)],
            entry: entry.to_owned(),
            // Only Halo 3's compile reads it (`stage`), so Reach materials
            // that differ in it alone share their pass.
            own_albedo: own_albedo && self.dialect() == RenderMethodDialect::Halo3,
        };
        if let Some(pass) = self.passes.get(&key) {
            return pass.clone().map_err(|error| error.to_string());
        }
        let pass = self.reflected(definition, options, entry, own_albedo).map_err(Arc::<str>::from);
        self.passes.insert(key, pass.clone());
        pass.map_err(|error| error.to_string())
    }
}

#[cfg(test)]
mod include_patch_tests {
    use super::*;
    use blam_shade::shader_compiler::shader_include_gen3::{INCLUDE_PATCHES, include_tag, patch_include};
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
#[cfg(test)]
mod prewarm_tests {
    use super::*;
    use blam_shade::hlsl::program_memo::with_load_memo;
    use crate::core::game::GameId;

    /// Prewarmed passes are what a builder's own ask then translates, found
    /// in the memo rather than translated again; control: with no memo the
    /// prewarm runs nothing.
    #[test]
    fn a_prewarm_translates_what_the_builder_asks() {
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(GameId::Halo3) else {
            eprintln!("skipping: no Halo 3 kit");
            return;
        };
        let reader = crate::app::model_preview::load::TagReader::new(&source);
        let definition = Arc::new(read_h3_definition(&reader, "shaders\\shader").expect("the shader definition"));
        let root = source.loose_root().expect("a loose kit").to_path_buf();
        let mut templates: Vec<String> = std::fs::read_dir(root.join("shaders/shader_templates"))
            .expect("the shader templates")
            .flatten()
            .filter_map(|entry| entry.file_name().to_string_lossy().strip_suffix(".render_method_template").map(str::to_owned))
            .collect();
        templates.sort();
        let passes: Vec<PrewarmPass> = templates
            .iter()
            .take(3)
            .flat_map(|template| {
                let options: Vec<usize> = template.split('_').filter_map(|digit| digit.parse().ok()).collect();
                ["albedo", "static_sh"].map(|entry| PrewarmPass {
                    definition: Arc::clone(&definition),
                    options: options.clone(),
                    entry: entry.to_owned(),
                    vertex_type: blam_shade::shader_compiler::shader_compiler_gen3::VERTEX_RIGID,
                    own_albedo: false,
                    backend: Backend::Wgpu450,
                    states: Vec::new(),
                })
            })
            .collect();
        assert_eq!(prewarm_passes(&source, &passes), 0, "control: no memo, nothing runs");
        let plain: Vec<_> = passes
            .iter()
            .map(|p| Gen3Sources::new(&source).translate_entry_for(p.backend, &[], &p.definition, &p.options, &p.entry, p.vertex_type, p.own_albedo).map(|(v, f)| (v.source, f.source)))
            .collect();
        let (asked, stats) = with_load_memo(|| {
            assert!(prewarm_passes(&source, &passes) > 0, "the prewarm translated nothing");
            let mut sources = Gen3Sources::new(&source);
            passes
                .iter()
                .map(|p| sources.translate_entry_for(p.backend, &[], &p.definition, &p.options, &p.entry, p.vertex_type, p.own_albedo).map(|(v, f)| (v.source, f.source)))
                .collect::<Vec<_>>()
        });
        assert_eq!(asked, plain, "a prewarmed pass is the pass");
        // Each translated pass's two stages were found, none translated again.
        let translated = plain.iter().filter(|p| p.is_ok()).count() as u64;
        assert!(stats.translation_hits >= 2 * translated, "{stats:?}");
    }
}
