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

use crate::core::hlsl::parse::Program;
use crate::core::hlsl::pre::Lines;

/// How many parsed programs a load keeps. A material's passes are asked for
/// together (the object resolve, then its wgpu passes), and a template's
/// vertex programs come round again material after material, so a window
/// this size catches the repeats without holding every program of a level.
pub(in crate::app::model_preview) const PROGRAMS_KEPT: usize = 96;

/// What a load's memo did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(in crate::app::model_preview) struct MemoStats {
    /// Programs answered from the memo.
    pub hits: u64,
    /// Programs parsed.
    pub misses: u64,
    /// Halo 4 include files answered from the memo, and split.
    pub line_hits: u64,
    pub line_misses: u64,
}

#[derive(Default)]
struct Memo {
    programs: HashMap<String, Result<Arc<Program>, Arc<str>>>,
    /// Keys, least recently used first.
    order: VecDeque<String>,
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

/// `text` (an include file) split into lines: the memo's, else split now
/// (kept while a memo is installed).
pub(in crate::app::model_preview) fn memo_lines(text: &Arc<str>) -> Arc<Lines> {
    let Some(memo) = current() else {
        return Arc::new(Lines::of(text));
    };
    if let Some(found) = memo.lock().lines.get(text).cloned() {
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
