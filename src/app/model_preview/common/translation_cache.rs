//! Shader translations kept on disk between runs (TAG-LOAD step 3).
//!
//! Translating a kit's HLSL (preprocess, parse, emit) was 28–64 % of a
//! Halo 3, ODST, Reach or Halo 4 level load, all of it repeated on every open.
//! A translation is a pure function of:
//!
//! - its program (the kit, the dialect, `main`, `defines`) and the entry,
//!   stage and options: the memo's key ([`super::program_memo::memo_translation`]);
//! - the kit's `hlsl_include` files: a fingerprint of every one under
//!   `shaders\` (path, size, modification time), so changing any include
//!   misses every translation of that kit;
//! - the translator: this executable (its size and modification time), so a
//!   new build of Baboon misses everything.
//!
//! A hit is the stored translation, which compares its stored key with the
//! asked one; a failure to translate is not stored. The folder is bounded
//! ([`CACHE_BYTES`]): past it, the least recently used files go.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use crate::core::hlsl::emit::Translated;

/// The most the folder holds; past it, files are removed, least recently
/// used first, down to three quarters of it.
pub(in crate::app::model_preview) const CACHE_BYTES: u64 = 512 << 20;

static ENABLED: AtomicBool = AtomicBool::new(true);
static HITS: AtomicU64 = AtomicU64::new(0);
static MISSES: AtomicU64 = AtomicU64::new(0);
static WRITES: AtomicU64 = AtomicU64::new(0);

/// Use the disk cache (on by default). Off, every translation is made.
#[cfg(test)]
pub(in crate::app::model_preview) fn set_enabled(enabled: bool) {
    ENABLED.store(enabled, Ordering::Relaxed);
}

/// Translations found on disk and made, in this process.
#[cfg(test)]
pub(in crate::app::model_preview) fn stats() -> (u64, u64) {
    (HITS.load(Ordering::Relaxed), MISSES.load(Ordering::Relaxed))
}

fn folder_override() -> &'static Mutex<Option<PathBuf>> {
    static FOLDER: OnceLock<Mutex<Option<PathBuf>>> = OnceLock::new();
    FOLDER.get_or_init(Default::default)
}

/// Keep the cache in `folder` from now on (tests).
#[cfg(test)]
pub(in crate::app::model_preview) fn set_folder(folder: PathBuf) {
    *folder_override().lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(folder);
}

/// Where the translations are kept: Baboon's data folder (tests: the temp
/// folder, so no test fills the developer's cache).
fn folder() -> PathBuf {
    if let Some(folder) = folder_override().lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone() {
        return folder;
    }
    #[cfg(test)]
    {
        std::env::temp_dir().join("baboon-tests").join("shader_translations")
    }
    #[cfg(not(test))]
    {
        crate::core::storage::data_path("shader_translations")
    }
}

/// This executable, as the translator's version.
fn translator_stamp() -> u64 {
    static STAMP: OnceLock<u64> = OnceLock::new();
    *STAMP.get_or_init(|| {
        let metadata = std::env::current_exe().and_then(std::fs::metadata);
        metadata.map_or(0, |m| hash_of(&(m.len(), m.modified().ok())))
    })
}

fn hash_of(value: &impl std::hash::Hash) -> u64 {
    use std::hash::Hasher;
    // A fixed-key hash: the same input names the same file in every run.
    let mut hasher = std::hash::DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

/// How long a kit's include fingerprint is trusted before the files are
/// listed again (a load asks thousands of times).
const FINGERPRINT_FOR: Duration = Duration::from_secs(2);

/// Every `hlsl_include` file under `kit`'s `shaders` folder, by path, size
/// and modification time.
fn kit_fingerprint(kit: &Path) -> u64 {
    type Known = std::collections::HashMap<PathBuf, (Instant, u64)>;
    static KNOWN: OnceLock<Mutex<Known>> = OnceLock::new();
    let known = KNOWN.get_or_init(Default::default);
    if let Some((at, print)) = known.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(kit)
        && at.elapsed() < FINGERPRINT_FOR
    {
        return *print;
    }
    let mut files: Vec<(PathBuf, u64, Option<SystemTime>)> = Vec::new();
    let mut folders = vec![kit.join("shaders")];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(metadata) = entry.metadata() else { continue };
            if metadata.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("hlsl_include")) {
                files.push((path, metadata.len(), metadata.modified().ok()));
            }
        }
    }
    files.sort();
    let print = hash_of(&files);
    known.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(kit.to_path_buf(), (Instant::now(), print));
    print
}

/// What a file holds: the key it was made for, and the translation.
#[derive(serde::Serialize, serde::Deserialize)]
struct Stored<T> {
    key: String,
    translated: T,
}

/// The translation `key` names (the memo's key) for the loose kit `kit`:
/// kept on disk, else `make`'s, then kept. With no key or kit, `make`'s.
pub(in crate::app::model_preview) fn get_or_make(
    key: Option<&str>,
    kit: Option<&Path>,
    make: impl FnOnce() -> Result<Translated, String>,
) -> Result<Translated, String> {
    get_or_make_from(key, kit, &[], make)
}

/// [`get_or_make`] for any translation, made from `sources` as well as the
/// kit's includes (Halo 4's `material_shader` tags carry their own sources):
/// each file's size and modification time join the key.
pub(in crate::app::model_preview) fn get_or_make_from<T: serde::Serialize + serde::de::DeserializeOwned + Clone + Send + 'static>(
    key: Option<&str>,
    kit: Option<&Path>,
    sources: &[PathBuf],
    make: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    let (Some(key), Some(kit)) = (key, kit) else { return make() };
    if !ENABLED.load(Ordering::Relaxed) {
        return make();
    }
    let folder = folder();
    let stamps: Vec<(u64, Option<SystemTime>)> =
        sources.iter().map(|path| std::fs::metadata(path).map_or((0, None), |m| (m.len(), m.modified().ok()))).collect();
    let name = format!("{:016x}.json.gz", hash_of(&(key, kit_fingerprint(kit), translator_stamp(), stamps)));
    let file = folder.join(&name);
    if let Some(found) = read::<T>(&file).filter(|stored| stored.key == key) {
        HITS.fetch_add(1, Ordering::Relaxed);
        return Ok(found.translated);
    }
    MISSES.fetch_add(1, Ordering::Relaxed);
    let made = make()?;
    // Written on the writer thread: packing and writing a level's thousands
    // of translations on the load's thread made a first load slower.
    let stored = Stored { key: key.to_owned(), translated: made.clone() };
    write_later(Box::new(move || write(&folder, &file, &stored)));
    Ok(made)
}

/// Writes waiting for, or on, the writer thread.
static PENDING: AtomicU64 = AtomicU64::new(0);

/// `job` on the one writer thread, in order.
fn write_later(job: Box<dyn FnOnce() + Send>) {
    #[allow(clippy::type_complexity, reason = "a one-off type, spelled where it is used")]
    static WRITER: OnceLock<Mutex<std::sync::mpsc::Sender<Box<dyn FnOnce() + Send>>>> = OnceLock::new();
    let writer = WRITER.get_or_init(|| {
        let (send, receive) = std::sync::mpsc::channel::<Box<dyn FnOnce() + Send>>();
        // With no thread to write on, the receiver is gone and every send
        // fails: nothing is written, as with the cache off.
        let _ = std::thread::Builder::new().name("shader cache writer".to_owned()).spawn(move || {
            for job in receive {
                job();
                PENDING.fetch_sub(1, Ordering::Relaxed);
            }
        });
        Mutex::new(send)
    });
    PENDING.fetch_add(1, Ordering::Relaxed);
    if writer.lock().unwrap_or_else(std::sync::PoisonError::into_inner).send(job).is_err() {
        PENDING.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Wait until every translation made so far is written (tests).
#[cfg(test)]
pub(in crate::app::model_preview) fn flush() {
    while PENDING.load(Ordering::Relaxed) > 0 {
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn read<T: serde::de::DeserializeOwned>(file: &Path) -> Option<Stored<T>> {
    let bytes = std::fs::read(file).ok()?;
    let mut text = Vec::new();
    std::io::Read::read_to_end(&mut flate2::read::GzDecoder::new(&bytes[..]), &mut text).ok()?;
    let stored = serde_json::from_slice(&text).ok()?;
    // Used now: the pruning keeps the most recently used.
    if let Ok(handle) = std::fs::File::options().append(true).open(file) {
        let _ = handle.set_modified(SystemTime::now());
    }
    Some(stored)
}

/// `stored` written to `file` whole or not at all (a temporary file renamed
/// over it), then the folder pruned now and then.
fn write<T: serde::Serialize>(folder: &Path, file: &Path, stored: &Stored<T>) {
    let Ok(text) = serde_json::to_vec(stored) else { return };
    let mut packed = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    if std::io::Write::write_all(&mut packed, &text).is_err() {
        return;
    }
    let Ok(packed) = packed.finish() else { return };
    if std::fs::create_dir_all(folder).is_err() {
        return;
    }
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let temporary = folder.join(format!(".{}-{}.tmp", std::process::id(), SEQUENCE.fetch_add(1, Ordering::Relaxed)));
    if std::fs::write(&temporary, packed).is_ok() && std::fs::rename(&temporary, file).is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    if WRITES.fetch_add(1, Ordering::Relaxed).is_multiple_of(256) {
        prune(folder, CACHE_BYTES);
    }
}

/// The folder down to three quarters of `limit` once it holds more, least
/// recently used files first.
fn prune(folder: &Path, limit: u64) {
    let Ok(entries) = std::fs::read_dir(folder) else { return };
    let mut files: Vec<(SystemTime, u64, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let metadata = entry.metadata().ok()?;
            metadata.is_file().then(|| (metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH), metadata.len(), entry.path()))
        })
        .collect();
    // A write cut short (the app quit mid-write) leaves only its temporary
    // file, never a half-written translation: those go after ten minutes.
    let stale = SystemTime::now() - Duration::from_secs(600);
    files.retain(|(modified, _, path)| {
        let temporary = path.extension().is_some_and(|e| e == "tmp");
        !(temporary && *modified < stale && std::fs::remove_file(path).is_ok())
    });
    let mut total: u64 = files.iter().map(|(_, len, _)| len).sum();
    if total <= limit {
        return;
    }
    files.sort();
    for (_, len, path) in files {
        if total <= limit / 4 * 3 {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            total -= len;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A translation read back from disk is the translation made: its text,
    /// uniforms, textures, attributes and wgpu interface and bindings (every
    /// field, through `Debug`). A key that differs (another program) misses,
    /// and a failure is not kept.
    #[test]
    fn a_kept_translation_is_the_translation_made() {
        let dir = crate::core::test_kits::unique_temp_dir("translation-cache");
        let kit = dir.join("kit");
        std::fs::create_dir_all(kit.join("shaders")).unwrap();
        std::fs::write(kit.join("shaders/a.hlsl_include"), b"x").unwrap();
        let folder = dir.join("cache");
        let source = "float4 color; Texture2D map; SamplerState s;\nfloat4 main_ps(float2 uv : TEXCOORD0) : SV_Target { return map.Sample(s, uv) * color; }\n";
        let translate = || {
            let mut include = |_: &str, _: &str| -> Option<(std::sync::Arc<str>, std::sync::Arc<crate::core::hlsl::pre::Lines>)> { None };
            let tokens = crate::core::hlsl::pre::Preprocessor::new(&[], &mut include).run(source)?;
            let program = crate::core::hlsl::parse::parse(&tokens)?;
            let options = crate::core::hlsl::emit::TranslateOptions { backend: crate::core::hlsl::emit::Backend::Wgpu450, ..Default::default() };
            crate::core::hlsl::emit::translate(&program, "main_ps", crate::core::hlsl::emit::Stage::Pixel, &options)
        };
        let made = translate().expect("translates");
        let path = folder.join("probe");
        let stored = Stored { key: "k".into(), translated: made.clone() };
        write(&folder, &path, &stored);
        let back = read::<Translated>(&path).expect("reads back");
        assert_eq!(back.key, "k");
        assert_eq!(format!("{:?}", back.translated), format!("{made:?}"), "every field comes back");

        set_folder(folder);
        let (hits, misses) = stats();
        let first = get_or_make(Some("program a"), Some(&kit), translate).expect("made");
        flush();
        let again = get_or_make(Some("program a"), Some(&kit), || Err("not asked: kept".into())).expect("kept");
        assert_eq!(format!("{first:?}"), format!("{again:?}"));
        let other = get_or_make(Some("program b"), Some(&kit), || Err("another program is made".into()));
        assert!(other.is_err(), "another key misses");
        assert!(get_or_make(Some("program b"), Some(&kit), || Err("still made".into())).is_err(), "a failure is not kept");
        // An include changed: every translation of the kit misses.
        std::thread::sleep(FINGERPRINT_FOR + Duration::from_millis(100));
        std::fs::write(kit.join("shaders/a.hlsl_include"), b"xy").unwrap();
        assert!(get_or_make(Some("program a"), Some(&kit), || Err("an include changed".into())).is_err(), "a changed include misses");
        let (hits_now, misses_now) = stats();
        assert!(hits_now > hits && misses_now >= misses + 3);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The wgpu binding kinds' GLSL types are the emitter's for the source
    /// kinds they come from (what a kept translation's bindings rebuild).
    #[test]
    fn binding_texture_types_rebuild_as_the_emitter_wrote_them() {
        use crate::core::shader_interface::TextureKind;
        for (kind, written) in [(TextureKind::D2, "texture2D"), (TextureKind::D2Array, "texture2DArray"), (TextureKind::D3, "texture3D"), (TextureKind::Cube, "textureCube")] {
            assert_eq!(crate::core::hlsl::wgpu::glsl_texture_type(kind), written);
        }
    }

    /// Pruning removes the least recently used files first, down to three
    /// quarters of the limit, and leaves a folder under it alone.
    #[test]
    fn pruning_keeps_the_most_recently_used() {
        let dir = crate::core::test_kits::unique_temp_dir("translation-prune");
        std::fs::create_dir_all(&dir).unwrap();
        for n in 0..8u64 {
            let file = dir.join(format!("{n}.json.gz"));
            std::fs::write(&file, vec![0u8; 100]).unwrap();
            let at = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000 + n);
            std::fs::File::options().append(true).open(&file).unwrap().set_modified(at).unwrap();
        }
        prune(&dir, 1000);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 8, "under the limit: nothing goes");
        prune(&dir, 400);
        let mut left: Vec<String> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        left.sort();
        assert_eq!(left, ["5.json.gz", "6.json.gz", "7.json.gz"], "the oldest went first, down to 300 bytes");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
