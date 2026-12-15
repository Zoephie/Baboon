//! The kit's render method definitions and the passes they compile; the
//! sources and their includes are blam-shade's (`shader_include_gen3`),
//! read through the reader.

use crate::app::model_preview::common::model_glsl::MAX_PREVIEW_BONES;
use crate::app::model_preview::load::TagReader;
use super::defines::option_defines;
use super::definition::{Gen3Definition, read_h3_definition};
use super::{Stage, TagSource, Translated};
use blam_shade::hlsl::emit::{Backend, TranslateOptions};
use blam_shade::shader_compiler::shader_compiler_gen3::{Gen3Pass, VERTEX_SKINNED, entry_functions, reflection_of, without_text};
use blam_shade::shader_compiler::shader_define_gen3::base_defines;
use blam_shade::shader_compiler::shader_include_gen3::ShaderIncludes;
use blam_tags::render_method::dialect::RenderMethodDialect;
use std::collections::HashMap;
use std::sync::Arc;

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
    /// Its includes, read through its own reader: the definitions below
    /// keep what it reads.
    includes: ShaderIncludes<TagReader>,
    definitions: HashMap<String, Option<Arc<Gen3Definition>>>,
    /// Each pass asked for, or why it could not be made: a template that
    /// fails to preprocess or translate fails the same way for every
    /// material that asks, so the failure is kept too.
    passes: HashMap<PassKey, Result<Arc<Gen3Pass>, Arc<str>>>,
    /// While set, [`Self::compile_for`] reflects rather than translates:
    /// [`Self::reflected`]'s stages.
    reflecting: bool,
}

impl Gen3Sources {
    pub(crate) fn new(source: &TagSource) -> Self {
        crate::app::model_preview::common::shader_cache_policy::install();
        let dialect = crate::app::model_preview::load::rules(source.game()).gen3.dialect;
        Self {
            includes: ShaderIncludes::new(TagReader::new(source), dialect),
            definitions: HashMap::new(),
            passes: HashMap::new(),
            reflecting: false,
        }
    }

    pub(crate) fn dialect(&self) -> RenderMethodDialect {
        self.includes.dialect()
    }

    pub(crate) fn definition(&mut self, path: &str) -> Option<Arc<Gen3Definition>> {
        let reader = self.includes.sources();
        self.definitions
            .entry(path.to_owned())
            .or_insert_with(|| read_h3_definition(reader, path).map(Arc::new))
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
        let dialect = self.dialect();
        let mut defines = base_defines(dialect, vertex_type, stage);
        defines.push(("entry_point".to_owned(), entry.to_owned()));
        // `sub_140C587A0`: a blended shader has no albedo pass to read back.
        // Reach's sources never read it; its blended shaders go by `blend_type`.
        if own_albedo && dialect == RenderMethodDialect::Halo3 {
            defines.push(("maybe_calc_albedo".to_owned(), "1".to_owned()));
        }
        defines.extend(option_defines(
            definition,
            &definition.stage_options(options, entry, stage),
        ));
        let main = format!("#include \"{}\"\n", definition.source_file);
        let (vertex, pixel) = entry_functions(dialect, entry);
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

    /// [`Self::compile`] with `target`'s backend and sampler states
    /// (reflected while [`Self::reflected`]'s stages are made).
    pub(in crate::app::model_preview) fn compile_for(
        &mut self,
        target: TranslateOptions<'_>,
        defines: &[(String, String)],
        main: &str,
        entry: &str,
        stage: Stage,
    ) -> Result<Translated, String> {
        self.includes.compile_for(self.reflecting, target, defines, main, entry, stage)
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
        self.reflecting = true;
        let vertex = self.compile_for(TranslateOptions { integer_inputs, ..wgpu }, &vertex_defines, &main, "default_vs", Stage::Vertex);
        let pixel = self.compile_for(wgpu, &pixel_defines, &main, "default_ps", Stage::Pixel);
        self.reflecting = false;
        Ok(Arc::new(reflection_of(vertex?, pixel?, MAX_PREVIEW_BONES)))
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
    /// end (`reflect`: no text, so past the sampler limit too): what a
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
    /// written (`reflect`: so a pass past the back end's sampler limit
    /// reflects too), merged as [`pass_of`] merges them. No OpenGL
    /// translation is made. `p4_material_reflections_agree_in_every_kit_shader`
    /// holds it equal to the OpenGL pass's.
    pub(in crate::app::model_preview) fn reflected(&mut self, definition: &Gen3Definition, options: &[usize], entry: &str, own_albedo: bool) -> Result<Arc<Gen3Pass>, String> {
        let wgpu = TranslateOptions { backend: Backend::Wgpu450, ..TranslateOptions::default() };
        self.reflecting = true;
        let stages = self.stages(definition, options, entry, VERTEX_SKINNED, own_albedo, wgpu);
        self.reflecting = false;
        let (vertex, pixel) = stages?;
        Ok(Arc::new(reflection_of(vertex, pixel, MAX_PREVIEW_BONES)))
    }

    /// The reader its definitions and files came through (its render method
    /// definitions, options and bitmaps are kept there too).
    pub(crate) fn reader(&self) -> &TagReader {
        self.includes.sources()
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
