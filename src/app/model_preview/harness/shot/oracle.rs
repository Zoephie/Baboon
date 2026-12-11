//! The GL oracle's recordings: what the wgpu object gates compare against
//! once the GL preview is gone.
//!
//! With `BABOON_GL_ORACLE_BLESS=1`, every live-GL `shoot` writes its picture to
//! `$BABOON_GL_ORACLE_DIR/gl-oracle/<adapter>/<game>/<case>.png` and its line to
//! the committed manifest, `next/harness/goldens/gl-oracle.json`: the
//! picture's SHA-256 (of the RGBA bytes, bottom row first, as `shoot` gives
//! them), its size, the GL renderer that drew it, and the `Shot` and
//! `ShotOptions` that made it. The pictures are kit-derived game art, so they
//! never go in the repository: a `BABOON_GL_ORACLE_DIR` inside it is refused.
//!
//! - `<adapter>`: the GPU's name up to any `/`, lowercased, its words joined
//!   by `-` ([`adapter_key`]): GL's `GL_RENDERER` when recording, wgpu's
//!   adapter name when loading, which name one GPU alike on macOS ("Apple
//!   M5"). `BABOON_GL_ORACLE_ADAPTER` overrides both.
//! - `<game>`: the options' game id (`halo3_mcc`).
//! - `<case>`: the model's last path segment and the first 12 hex digits of
//!   the SHA-256 of the `Shot` and `ShotOptions` as `Debug` prints them
//!   ([`case_name`]), so a gate finds its picture again from the same shot
//!   and options with no name of its own.
//!
//! The loading side is `next::harness::gl_oracle::load_golden`.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use sha2::Digest as _;

use super::{SHOT_SIZE, Shot, ShotOptions, save_shot_png};

/// Set to `1`: live-GL shots record their pictures.
pub(in crate::app::model_preview) const BLESS_VAR: &str = "BABOON_GL_ORACLE_BLESS";
/// The folder the pictures go under (outside the repository).
pub(in crate::app::model_preview) const DIR_VAR: &str = "BABOON_GL_ORACLE_DIR";
/// An adapter key used in place of the one the GPU's name gives.
pub(in crate::app::model_preview) const ADAPTER_VAR: &str = "BABOON_GL_ORACLE_ADAPTER";

/// The manifest: per adapter, per `<game>/<case>`, the picture's line.
pub(in crate::app::model_preview) type Manifest = BTreeMap<String, BTreeMap<String, serde_json::Value>>;

/// Whether this run records the GL oracle (`BABOON_GL_ORACLE_BLESS=1`).
pub(in crate::app::model_preview) fn blessing() -> bool {
    std::env::var_os(BLESS_VAR).is_some_and(|value| value == "1")
}

/// The committed manifest's path.
pub(in crate::app::model_preview) fn manifest_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src/app/model_preview/next/harness/goldens/gl-oracle.json")
}

/// A GPU's name as a folder name: up to any `/` (GL renderers append
/// `/PCIe/SSE2` and the like), lowercased, its words joined by `-`.
pub(in crate::app::model_preview) fn adapter_key(name: &str) -> String {
    let name = name.split('/').next().unwrap_or(name);
    let words: Vec<String> = name
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    words.join("-")
}

/// The adapter key for the GPU named `name`, or `BABOON_GL_ORACLE_ADAPTER`'s.
pub(in crate::app::model_preview) fn adapter_for(name: &str) -> String {
    std::env::var(ADAPTER_VAR)
        .ok()
        .filter(|key| !key.is_empty())
        .unwrap_or_else(|| adapter_key(name))
}

/// A SHA-256 as hex.
pub(in crate::app::model_preview) fn sha256_hex(bytes: &[u8]) -> String {
    sha2::Sha256::digest(bytes).iter().fold(String::with_capacity(64), |mut hex, byte| {
        use std::fmt::Write as _;
        let _ = write!(hex, "{byte:02x}");
        hex
    })
}

/// The shot and options as the manifest keeps them and the case name hashes.
pub(in crate::app::model_preview) fn describe(shot: &Shot, options: &ShotOptions) -> String {
    // A field added later prints nothing at its default, so recorded cases keep their hashes.
    format!("{shot:?} {options:?}").replace(", screen_effect: None", "").replace(", skip_distortion_apply: false", "")
}

/// The case's file name, without `.png`: the model's last path segment and
/// 12 hex digits of [`describe`]'s SHA-256.
pub(in crate::app::model_preview) fn case_name(shot: &Shot, options: &ShotOptions) -> String {
    let leaf = shot.model.rsplit(['\\', '/']).next().unwrap_or(&shot.model);
    let leaf: String = leaf
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' { c.to_ascii_lowercase() } else { '_' })
        .collect();
    let hash = sha256_hex(describe(shot, options).as_bytes());
    format!("{leaf}-{}", &hash[..12])
}

/// The manifest key, `<game>/<case>`.
pub(in crate::app::model_preview) fn case_key(shot: &Shot, options: &ShotOptions) -> String {
    format!("{}/{}", options.game.as_str(), case_name(shot, options))
}

/// Where the case's picture is, under one adapter's `pictures` folder.
pub(in crate::app::model_preview) fn picture_path(pictures: &Path, shot: &Shot, options: &ShotOptions) -> PathBuf {
    pictures.join(options.game.as_str()).join(format!("{}.png", case_name(shot, options)))
}

/// `$BABOON_GL_ORACLE_DIR/gl-oracle/<adapter>`; panics when the variable is unset
/// or names a folder inside the repository.
pub(in crate::app::model_preview) fn pictures_dir(adapter: &str) -> PathBuf {
    let Some(root) = std::env::var_os(DIR_VAR).filter(|root| !root.is_empty()) else {
        panic!("the GL oracle's pictures need {DIR_VAR}: a folder outside the repository (they are game art)");
    };
    let root = PathBuf::from(root);
    assert_outside_repo(&root);
    root.join("gl-oracle").join(adapter)
}

/// Panics unless `folder` is an absolute path, without `..`, outside the
/// repository (its nearest existing ancestor compared, resolved).
pub(in crate::app::model_preview) fn assert_outside_repo(folder: &Path) {
    assert!(
        folder.is_absolute() && !folder.components().any(|part| part == Component::ParentDir),
        "{DIR_VAR} must be an absolute path without `..`, not {}",
        folder.display()
    );
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"));
    let repo = repo.canonicalize().unwrap_or_else(|_| repo.to_path_buf());
    let mut nearest = folder.to_path_buf();
    let mut rest = Vec::new();
    while !nearest.exists() {
        let Some(name) = nearest.file_name().map(ToOwned::to_owned) else {
            break;
        };
        rest.push(name);
        nearest.pop();
    }
    let mut resolved = nearest.canonicalize().unwrap_or(nearest);
    resolved.extend(rest.iter().rev());
    assert!(
        !resolved.starts_with(&repo),
        "{DIR_VAR} is inside the repository ({}): the GL oracle's pictures are game art and never go in it",
        resolved.display()
    );
}

/// The manifest at `path`, empty when there is none; panics when it is there
/// and does not parse, rather than writing over it.
pub(in crate::app::model_preview) fn read_manifest(path: &Path) -> Manifest {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|error| panic!("{}: not a GL oracle manifest: {error}", path.display())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Manifest::new(),
        Err(error) => panic!("{}: {error}", path.display()),
    }
}

/// Each `<adapter>/<game>/<case>` recorded this run and its picture's hash;
/// held while the manifest is read and written, one test thread at a time.
static RECORDED: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());

/// Records `pixels` (a [`SHOT_SIZE`] RGBA shot, bottom row first) of `shot`
/// as drawn by the GL renderer `renderer`: its picture under
/// `$BABOON_GL_ORACLE_DIR`, its line in the committed manifest.
pub(in crate::app::model_preview) fn record(renderer: &str, shot: &Shot, options: &ShotOptions, pixels: &[u8]) {
    let adapter = adapter_for(renderer);
    record_in(&manifest_path(), &pictures_dir(&adapter), &adapter, renderer, shot, options, pixels);
}

/// [`record`] with the manifest, the adapter's pictures folder and the
/// adapter made explicit. A case shot twice in one run must come out the
/// same both times: a picture that changes between shots is no oracle.
pub(in crate::app::model_preview) fn record_in(
    manifest: &Path,
    pictures: &Path,
    adapter: &str,
    renderer: &str,
    shot: &Shot,
    options: &ShotOptions,
    pixels: &[u8],
) {
    assert_eq!(pixels.len(), SHOT_SIZE[0] as usize * SHOT_SIZE[1] as usize * 4, "the GL oracle records whole SHOT_SIZE shots");
    let key = case_key(shot, options);
    let hash = sha256_hex(pixels);
    let mut recorded = RECORDED.lock().unwrap_or_else(PoisonError::into_inner);
    let seen = format!("{adapter}/{key}");
    if let Some(earlier) = recorded.get(&seen) {
        assert_eq!(earlier, &hash, "{key}: shot twice this run and drawn differently; the GL oracle is not deterministic for {}", describe(shot, options));
        return;
    }
    let path = picture_path(pictures, shot, options);
    save_shot_png(&path, pixels);
    let mut table = read_manifest(manifest);
    table.entry(adapter.to_owned()).or_default().insert(
        key.clone(),
        serde_json::json!({
            "sha256": hash,
            "size": SHOT_SIZE,
            "renderer": renderer,
            "shot": {
                "model": shot.model,
                "shaders": shot.shaders,
                "lights": shot.lights,
                "yaw": shot.yaw,
                "pitch": shot.pitch,
                "kind": shot.kind,
            },
            "options": format!("{options:?}"),
        }),
    );
    if let Some(folder) = manifest.parent() {
        std::fs::create_dir_all(folder).unwrap_or_else(|error| panic!("{}: {error}", folder.display()));
    }
    let text = serde_json::to_string_pretty(&table).expect("the manifest as JSON");
    std::fs::write(manifest, text + "\n").unwrap_or_else(|error| panic!("{}: {error}", manifest.display()));
    eprintln!("{key}: recorded the GL oracle's picture ({adapter}) at {}", path.display());
    recorded.insert(seen, hash);
}
