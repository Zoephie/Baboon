//! Parsed HLSL programs kept for the length of one level load (LOAD-PERF C).
//!
//! From Halo 3 on, a level load preprocesses and parses the kit's templated
//! sources once per material stage. That was about half the load (s3d_turf
//! 54 %, 30_settlement 59 %, z11_valhalla 48 %). The same program was parsed
//! again and again: once for the object preview's passes and once for the
//! wgpu passes (separate `Gen3Sources`), once per material that shares its
//! vertex defines, and Halo 4's `material_shader`s two or three times. A
//! [`with_load_memo`] scope keeps each parse by what it is a pure function
//! of (the kit, the dialect, the main text and the defines, or a Halo 4
//! shader's path), so every reader on the load's thread shares it. Outside
//! a scope nothing is kept and every caller parses as before.
//!
//! The memo holds at most [`PROGRAMS_KEPT`] programs, least recently used
//! out first, and goes when the scope ends: a kit edit between loads is
//! always read fresh.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};

use crate::core::hlsl::emit::Translated;
use crate::core::hlsl::parse::Program;
use crate::core::hlsl::pre::Lines;

/// How many parsed programs a load keeps. A material's passes are asked for
/// together (the object resolve, then its wgpu passes), and a template's
/// vertex programs come round again material after material, so a window
/// this size catches the repeats without holding every program of a level.
pub(in crate::app::model_preview) const PROGRAMS_KEPT: usize = 96;

/// How many translated stages a load keeps: far smaller than a program
/// (the text and its reflection), and a prewarm (LOAD-PERF F) translates a
/// whole level's ahead of its builders.
pub(in crate::app::model_preview) const TRANSLATIONS_KEPT: usize = 2048;

/// What a load's memo did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(in crate::app::model_preview) struct MemoStats {
    /// Programs answered from the memo.
    pub hits: u64,
    /// Programs parsed.
    pub misses: u64,
    /// Stages answered from the memo, and translated.
    pub translation_hits: u64,
    pub translation_misses: u64,
    /// Halo 4 include files answered from the memo, and split.
    pub line_hits: u64,
    pub line_misses: u64,
}

#[derive(Default)]
struct Memo {
    programs: HashMap<String, Result<Arc<Program>, Arc<str>>>,
    /// Keys, least recently used first.
    order: VecDeque<String>,
    /// Translated stages by program key and options, the same window.
    translations: HashMap<String, Result<Translated, Arc<str>>>,
    translation_order: VecDeque<String>,
    /// Whether materials learn their values and textures from the wgpu
    /// translation alone, with no OpenGL text ([`reflection_only`]).
    reflection_only: bool,
    /// Include files split into lines, by their text.
    lines: HashMap<Arc<str>, Arc<Lines>>,
    stats: MemoStats,
}

/// A load's memo, shareable with the threads it hands work to
/// ([`install`]).
#[derive(Clone, Default)]
pub(in crate::app::model_preview) struct LoadMemo(Arc<Mutex<Memo>>);

impl LoadMemo {
    fn lock(&self) -> std::sync::MutexGuard<'_, Memo> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(in crate::app::model_preview) fn stats(&self) -> MemoStats {
        self.lock().stats
    }
}

thread_local! {
    static CURRENT: RefCell<Option<LoadMemo>> = const { RefCell::new(None) };
}

/// The memo installed on this thread, if any.
pub(in crate::app::model_preview) fn current() -> Option<LoadMemo> {
    CURRENT.with(|current| current.borrow().clone())
}

/// Run `f` with `memo` installed on this thread (a worker the load hands
/// work to), the previous one put back after.
pub(in crate::app::model_preview) fn install<R>(memo: Option<LoadMemo>, f: impl FnOnce() -> R) -> R {
    struct Restore(Option<LoadMemo>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let previous = self.0.take();
            CURRENT.with(|current| *current.borrow_mut() = previous);
        }
    }
    let previous = CURRENT.with(|current| std::mem::replace(&mut *current.borrow_mut(), memo));
    let _restore = Restore(previous);
    f()
}

/// Whether the installed memo's load wants reflection only (LOAD-PERF E):
/// a material's passes translated for wgpu and kept as their uniforms and
/// textures, with no OpenGL text. False outside a level load.
pub(in crate::app::model_preview) fn reflection_only() -> bool {
    current().is_some_and(|memo| memo.lock().reflection_only)
}

/// [`with_load_memo`], its materials reflected from the wgpu translation
/// alone when `reflection_only` ([`reflection_only`]).
pub(in crate::app::model_preview) fn with_level_memo<R>(reflection_only: bool, f: impl FnOnce() -> R) -> (R, MemoStats) {
    if current().is_some() {
        return with_load_memo(f);
    }
    let memo = LoadMemo::default();
    memo.lock().reflection_only = reflection_only;
    let result = install(Some(memo.clone()), f);
    let stats = memo.stats();
    (result, stats)
}

/// Run `f` (a level load) with a fresh memo on this thread; a scope inside
/// another shares the outer one. Returns what the memo did.
pub(in crate::app::model_preview) fn with_load_memo<R>(f: impl FnOnce() -> R) -> (R, MemoStats) {
    if let Some(outer) = current() {
        let before = outer.stats();
        let result = f();
        let after = outer.stats();
        let stats = MemoStats {
            hits: after.hits - before.hits,
            misses: after.misses - before.misses,
            translation_hits: after.translation_hits - before.translation_hits,
            translation_misses: after.translation_misses - before.translation_misses,
            line_hits: after.line_hits - before.line_hits,
            line_misses: after.line_misses - before.line_misses,
        };
        return (result, stats);
    }
    let memo = LoadMemo::default();
    let result = install(Some(memo.clone()), f);
    let stats = memo.stats();
    (result, stats)
}

/// The program `key` names: the memo's, else `make`'s (kept, a failure
/// too). `key` `None`, or no memo installed: `make`'s, kept nowhere.
/// `make` runs without the memo locked.
pub(in crate::app::model_preview) fn memo_program(
    key: Option<String>,
    make: impl FnOnce() -> Result<Program, String>,
) -> Result<Arc<Program>, String> {
    let (Some(key), Some(memo)) = (key, current()) else {
        return make().map(Arc::new);
    };
    {
        let mut held = memo.lock();
        if let Some(found) = held.programs.get(&key).cloned() {
            held.stats.hits += 1;
            if let Some(at) = held.order.iter().position(|k| *k == key) {
                let k = held.order.remove(at).expect("the position found");
                held.order.push_back(k);
            }
            return found.map_err(|error| error.to_string());
        }
    }
    let made = make().map(Arc::new).map_err(Arc::<str>::from);
    let mut held = memo.lock();
    held.stats.misses += 1;
    if !held.programs.contains_key(&key) {
        held.order.push_back(key.clone());
        held.programs.insert(key, made.clone());
        while held.order.len() > PROGRAMS_KEPT {
            if let Some(oldest) = held.order.pop_front() {
                held.programs.remove(&oldest);
            }
        }
    }
    made.map_err(|error| error.to_string())
}

/// The stage `key` names (a program's key and the translation's options):
/// the memo's, else `make`'s, kept as [`memo_program`] keeps programs (up
/// to [`TRANSLATIONS_KEPT`]).
pub(in crate::app::model_preview) fn memo_translation(
    key: Option<String>,
    make: impl FnOnce() -> Result<Translated, String>,
) -> Result<Translated, String> {
    let (Some(key), Some(memo)) = (key, current()) else {
        return make();
    };
    {
        let mut held = memo.lock();
        if let Some(found) = held.translations.get(&key).cloned() {
            held.stats.translation_hits += 1;
            if let Some(at) = held.translation_order.iter().position(|k| *k == key) {
                let k = held.translation_order.remove(at).expect("the position found");
                held.translation_order.push_back(k);
            }
            return found.map_err(|error| error.to_string());
        }
    }
    let made = make().map_err(Arc::<str>::from);
    let mut held = memo.lock();
    held.stats.translation_misses += 1;
    if !held.translations.contains_key(&key) {
        held.translation_order.push_back(key.clone());
        held.translations.insert(key, made.clone());
        while held.translation_order.len() > TRANSLATIONS_KEPT {
            if let Some(oldest) = held.translation_order.pop_front() {
                held.translations.remove(&oldest);
            }
        }
    }
    made.map_err(|error| error.to_string())
}

/// `text` (an include file) split into lines: the memo's, else split now
/// (kept while a memo is installed).
pub(in crate::app::model_preview) fn memo_lines(text: &Arc<str>) -> Arc<Lines> {
    let Some(memo) = current() else {
        return Arc::new(Lines::of(text));
    };
    // The lookup's guard ends before the hit is counted under a second one.
    let found = memo.lock().lines.get(text).cloned();
    if let Some(found) = found {
        memo.lock().stats.line_hits += 1;
        return found;
    }
    let lines = Arc::new(Lines::of(text));
    let mut held = memo.lock();
    held.stats.line_misses += 1;
    held.lines.entry(Arc::clone(text)).or_insert_with(|| Arc::clone(&lines));
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(text: &str) -> Result<Program, String> {
        let mut include = |_: &str, _: &str| -> Option<(Arc<str>, Arc<Lines>)> { None };
        let tokens = crate::core::hlsl::pre::Preprocessor::new(&[], &mut include).run(text)?;
        crate::core::hlsl::parse::parse(&tokens)
    }

    /// In a load's scope a key is parsed once and every later ask gets the
    /// same program; control: outside a scope each ask parses its own.
    #[test]
    fn a_load_parses_each_program_once() {
        let source = "float4 main() : COLOR { return 1; }";
        let calls = std::cell::Cell::new(0);
        let make = || {
            calls.set(calls.get() + 1);
            parsed(source)
        };
        let ((a, b), stats) = with_load_memo(|| {
            (memo_program(Some("k".into()), make).unwrap(), memo_program(Some("k".into()), make).unwrap())
        });
        assert!(Arc::ptr_eq(&a, &b));
        assert_eq!(calls.get(), 1);
        assert_eq!((stats.hits, stats.misses), (1, 1));
        // Control: no scope, no sharing.
        let c = memo_program(Some("k".into()), make).unwrap();
        let d = memo_program(Some("k".into()), make).unwrap();
        assert!(!Arc::ptr_eq(&c, &d));
        assert_eq!(calls.get(), 3);
        assert!(current().is_none(), "the scope removes its memo");
    }

    /// A failure is kept as the same message; a key-less ask is never kept;
    /// past the window the oldest key is parsed again.
    #[test]
    fn failures_and_the_window() {
        let ((), _) = with_load_memo(|| {
            let first = memo_program(Some("bad".into()), || Err("no".to_owned()));
            let again = memo_program(Some("bad".into()), || panic!("kept"));
            assert_eq!(first.unwrap_err(), "no");
            assert_eq!(again.unwrap_err(), "no");
            let calls = std::cell::Cell::new(0);
            for _ in 0..2 {
                let _ = memo_program(None, || {
                    calls.set(calls.get() + 1);
                    parsed("float f;")
                });
            }
            assert_eq!(calls.get(), 2, "a key-less ask is never kept");
            let oldest = memo_program(Some("0".into()), || parsed("float f;")).unwrap();
            for n in 1..=PROGRAMS_KEPT {
                let _ = memo_program(Some(n.to_string()), || parsed("float f;"));
            }
            let again = memo_program(Some("0".into()), || parsed("float f;")).unwrap();
            assert!(!Arc::ptr_eq(&oldest, &again), "the oldest left the window");
        });
    }

    /// LOAD-PERF E: in a reflecting load, a Halo 3 material's pass is its
    /// reflection alone (no text) with the uniforms and textures the
    /// OpenGL pass has; control: a load that does not reflect keeps the
    /// OpenGL text.
    #[test]
    fn a_reflecting_load_keeps_the_reflection_alone() {
        use crate::app::model_preview::gen3::shaders::{Gen3Sources, read_h3_definition};
        use crate::core::game::GameId;
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(GameId::Halo3) else {
            eprintln!("skipping: no Halo 3 kit");
            return;
        };
        let reader = crate::app::model_preview::load::TagReader::new(&source);
        let definition = read_h3_definition(&reader, "shaders\\shader").expect("the shader definition");
        // The first template's options, as its name spells them.
        let root = source.loose_root().expect("a loose kit").to_path_buf();
        let mut templates: Vec<String> = std::fs::read_dir(root.join("shaders/shader_templates"))
            .expect("the shader templates")
            .flatten()
            .filter_map(|entry| entry.file_name().to_string_lossy().strip_suffix(".render_method_template").map(str::to_owned))
            .collect();
        templates.sort();
        let options: Vec<usize> = templates[0].split('_').filter_map(|digit| digit.parse().ok()).collect();
        for entry in ["albedo", "static_sh"] {
            let gl = Gen3Sources::new(&source).pass(&definition, &options, entry, false).expect(entry);
            let (reflected, _) = with_level_memo(true, || Gen3Sources::new(&source).pass(&definition, &options, entry, false).expect(entry));
            assert!(reflected.vertex.is_empty() && reflected.pixel.is_empty(), "{entry}: a reflection has no text");
            assert_eq!(reflected.uniforms, gl.uniforms, "{entry}");
            assert_eq!(reflected.textures, gl.textures, "{entry}");
            assert!(!gl.textures.is_empty(), "{entry}: the pass samples something");
            let (plain, _) = with_level_memo(false, || Gen3Sources::new(&source).pass(&definition, &options, entry, false).expect(entry));
            assert_eq!(plain.pixel, gl.pixel, "control: {entry} keeps its text");
        }
    }

    /// LOAD-PERF E3: a level load's material binds, untranslated, every
    /// texture and value the translated reflection bound (the same bitmap
    /// and the same value): guardian's shaders (Halo 3) and 30_settlement's
    /// (Reach). What it binds beyond them is printed. Control: outside a
    /// level load the passes are translated.
    #[test]
    fn an_untranslated_material_binds_what_the_reflection_bound() {
        use crate::core::game::GameId;
        untranslated_binds(GameId::Halo3, "levels\\multi\\guardian\\guardian", 24);
        untranslated_binds(GameId::HaloReach, "levels\\multi\\30_settlement\\30_settlement", 400);
    }

    /// The first `limit` render methods `bsp` (a structure BSP's tag path)
    /// lists, its clusters' and instances' alike.
    fn untranslated_binds(game: crate::core::game::GameId, bsp: &str, limit: usize) {
        use crate::app::model_preview::data::RenderModelPreviewMaterial;
        let Some(source) = crate::app::model_preview::harness::kit::kit_source(game) else {
            eprintln!("skipping: no {game:?} kit");
            return;
        };
        let reader = crate::app::model_preview::load::TagReader::new(&source);
        let tag = reader.load(bsp, "scenario_structure_bsp", *b"sbsp").expect("the BSP");
        let mut materials: Vec<RenderModelPreviewMaterial> = crate::app::model_preview::common::fields::elements(tag.root(), "materials")
            .iter()
            .filter_map(|material| material.read_tag_ref_with_group("render method").or_else(|| material.read_tag_ref_with_group("shader")))
            .map(|(group, path)| RenderModelPreviewMaterial { shader_path: path, shader_group: group, ..Default::default() })
            .collect();
        materials.dedup_by(|a, b| a.shader_path == b.shader_path);
        materials.truncate(limit);
        let resolve = || {
            let reader = crate::app::model_preview::load::TagReader::with_game_shaders(&source, true);
            let mut caches = crate::app::model_preview::materials::resolve_caches(&source);
            crate::app::model_preview::materials::resolve_model_textures_with(&reader, &mut caches, &materials)
        };
        let translated = resolve();
        let (untranslated, stats) = with_level_memo(true, resolve);
        // Only the shared passes a level load still translates (the shield
        // impact's), once each, are parsed: no program per material.
        println!("{game:?}: untranslated resolve of {} materials: {stats:?}", materials.len());
        assert!(stats.misses < 8, "{stats:?}");
        let mut compared = 0;
        let mut lost: Vec<String> = Vec::new();
        for ((material, old), new) in materials.iter().zip(&translated).zip(&untranslated) {
            let path = &material.shader_path;
            let (Some(old), Some(new)) = (old.gen3.as_ref(), new.gen3.as_ref()) else {
                assert_eq!(old.gen3.is_some(), new.gen3.is_some(), "{path}: resolved one way only");
                continue;
            };
            compared += 1;
            assert!(!old.lit.pixel.is_empty() && new.lit.pixel.is_empty(), "{path}: translated, then not");
            for texture in &old.textures {
                let found = new.textures.iter().find(|t| t.uniform == texture.uniform).unwrap_or_else(|| panic!("{path}: {} unbound", texture.uniform));
                use crate::app::model_preview::common::image::Image;
                let same = match (&*found.image, &*texture.image) {
                    (Image::Flat(a), Image::Flat(b)) => a.width == b.width && a.height == b.height && a.rgba == b.rgba,
                    (Image::Cube { size: a, faces: fa }, Image::Cube { size: b, faces: fb }) => a == b && fa == fb,
                    (Image::Volume { rgba: a, .. }, Image::Volume { rgba: b, .. }) => a == b,
                    _ => false,
                };
                assert!(same, "{path}: {} another image", texture.uniform);
                assert_eq!(found.texels, texture.texels, "{path}: {} texels", texture.uniform);
            }
            // What a level pass then reads: the material's value, else an
            // unbound transform's identity (`unbound_xform`, as the passes'
            // own lookups take it).
            for (uniform, value) in &old.values {
                let read = new.values.get(uniform).cloned().or_else(|| crate::app::model_preview::gen3::materials::unbound_xform(uniform));
                if read.as_ref() != Some(value) {
                    lost.push(format!("{path}: {uniform} was {value:?}, now {:?}", new.values.get(uniform)));
                }
            }
            assert_eq!(old.change_colors.iter().filter(|c| !new.change_colors.contains(c)).count(), 0, "{path}: change colours");
            let extra_values: Vec<&String> = new.values.keys().filter(|u| !old.values.contains_key(*u)).collect();
            let extra_textures: Vec<&String> = new.textures.iter().map(|t| &t.uniform).filter(|u| !old.textures.iter().any(|t| t.uniform == **u)).collect();
            if !extra_values.is_empty() || !extra_textures.is_empty() {
                println!("{path}: also binds values {extra_values:?}, textures {extra_textures:?}");
            }
            // Which of those a level entry's own wgpu pass reads: what the
            // level drew from zero before (LOAD-PERF E3's picture change).
            let extension = blam_tags::paths::group_tag_to_extension(material.shader_group).unwrap_or("shader");
            let reader = crate::app::model_preview::load::TagReader::new(&source);
            if let Ok(tag) = reader.load(path, extension, material.shader_group.to_be_bytes())
                && let Ok(method) = blam_tags::render_method::RenderMethod::from_tag(&tag)
                && let Some(definition) = crate::app::model_preview::gen3::shaders::read_h3_definition(&reader, &method.definition_path)
            {
                let options: Vec<usize> = method.options.iter().map(|o| (*o).max(0) as usize).collect();
                let mut sources = crate::app::model_preview::gen3::shaders::Gen3Sources::new(&source);
                for entry in ["albedo", "static_per_pixel", "static_per_vertex", "static_sh"] {
                    if !definition.entry_points.iter().any(|e| e == entry) {
                        continue;
                    }
                    let Ok((vertex, pixel)) = sources.translate_entry_for(crate::core::hlsl::emit::Backend::Wgpu450, &[], &definition, &options, entry, 0, false) else { continue };
                    let read: Vec<&String> = extra_values
                        .iter()
                        .copied()
                        .filter(|name| vertex.uniforms.iter().chain(&pixel.uniforms).any(|(u, _)| u == *name))
                        .collect();
                    if !read.is_empty() {
                        println!("{path} {entry}: its wgpu pass reads {read:?}: old {:?}, new {:?}", read.iter().map(|n| old.values.get(*n)).collect::<Vec<_>>(), read.iter().map(|n| new.values.get(*n)).collect::<Vec<_>>());
                    }
                }
            }
        }
        for line in &lost {
            println!("LOST {line}");
        }
        assert!(compared > 5, "{game:?}: {compared} materials compared");
        assert!(lost.is_empty(), "{game:?}: {} values the reflection bound are not bound", lost.len());
    }

    /// Include text split once per load, by its text; control: another text
    /// splits on its own.
    #[test]
    fn lines_are_split_once_per_text() {
        let ((a, b, c), stats) = with_load_memo(|| {
            let one: Arc<str> = Arc::from("#define A 1\nfloat f;\n");
            let same: Arc<str> = Arc::from("#define A 1\nfloat f;\n");
            let other: Arc<str> = Arc::from("float g;\n");
            (memo_lines(&one), memo_lines(&same), memo_lines(&other))
        });
        assert!(Arc::ptr_eq(&a, &b));
        assert!(!Arc::ptr_eq(&a, &c));
        assert_eq!((stats.line_hits, stats.line_misses), (1, 2));
    }
}
