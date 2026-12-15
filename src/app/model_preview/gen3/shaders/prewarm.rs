//! A level's material passes translated ahead, on several threads, into the
//! load's memo (LOAD-PERF F).
//!
//! A level load translates its materials one after another on one thread.
//! Each stage is a pure function of its program and options
//! ([`super::Gen3Sources::compile_for`] keeps it in the load's memo by
//! exactly those), so translating the stages a builder is about to ask for
//! on other threads first changes nothing it gets: the builder's own ask
//! then finds the stage in the memo, and a stage the prewarm guessed wrong
//! is translated by the builder as before. Outside a load's memo there is
//! nowhere to keep the results, and nothing runs.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::{Gen3Definition, Gen3Sources};
use blam_shade::hlsl::program_memo::{current, install};
use blam_shade::hlsl::emit::Backend;
use crate::core::source::TagSource;

/// One pass a builder will ask for: its definition, options and entry, the
/// vertex type its vertex stage is compiled for, and whether it compiles its
/// own albedo, translated for `backend` with its sampler states.
#[derive(Clone)]
pub(in crate::app::model_preview) struct PrewarmPass {
    pub definition: Arc<Gen3Definition>,
    pub options: Vec<usize>,
    pub entry: String,
    pub vertex_type: usize,
    pub own_albedo: bool,
    pub backend: Backend,
    /// Texture name → sampler state id ([`blam_shade::hlsl::emit::TranslateOptions::sampler_states`]).
    pub states: Vec<(String, u32)>,
}

/// The most threads a prewarm takes: the app's UI and the pipeline workers
/// keep the rest.
const MOST_THREADS: usize = 6;

/// Translate `passes` (both stages each) on up to [`MOST_THREADS`] threads
/// into the installed memo, each thread reading `source` through its own
/// [`Gen3Sources`]. Returns how many passes translated; nothing runs, and 0
/// comes back, without a memo installed or with fewer than two passes.
pub(in crate::app::model_preview) fn prewarm_passes(source: &TagSource, passes: &[PrewarmPass]) -> usize {
    let Some(memo) = current() else { return 0 };
    if passes.len() < 2 {
        return 0;
    }
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get().saturating_sub(2)).clamp(1, MOST_THREADS).min(passes.len());
    let next = AtomicUsize::new(0);
    let done = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            let memo = memo.clone();
            let (next, done) = (&next, &done);
            scope.spawn(move || {
                install(Some(memo), || {
                    let mut sources = Gen3Sources::new(source);
                    loop {
                        let at = next.fetch_add(1, Ordering::Relaxed);
                        let Some(pass) = passes.get(at) else { break };
                        let states: Vec<(&str, u32)> = pass.states.iter().map(|(name, id)| (name.as_str(), *id)).collect();
                        let translated = sources.translate_entry_for(pass.backend, &states, &pass.definition, &pass.options, &pass.entry, pass.vertex_type, pass.own_albedo);
                        if translated.is_ok() {
                            done.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                });
            });
        }
    });
    done.into_inner()
}

#[cfg(test)]
mod tests {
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
        let definition = Arc::new(super::super::read_h3_definition(&reader, "shaders\\shader").expect("the shader definition"));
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
