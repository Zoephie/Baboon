//! Object goldens: the recorded wgpu pictures the object gates compare
//! against (tests only). They replaced the GL oracle (P2 of the OpenGL
//! removal); its pictures are archived outside the repository, in
//! `~/Source/baboon-gates/gl-goldens-archive/`.
//!
//! A gate draws its wgpu picture of a kit object (a [`Shot`] with
//! [`ShotOptions`]) and asks [`golden_pixels`] for the picture to compare
//! it with: the one a blessing run recorded for the same gate, shot and
//! options on this machine's adapter. Each gate keeps its own controls (a
//! camera turned, a feature off), which must still fail against the golden.
//!
//! Blessing: run the gates once with `BABOON_OBJECT_GOLDENS_BLESS=1` and
//! `BABOON_OBJECT_GOLDENS_DIR=<folder outside the repository>`. Each
//! [`golden_pixels`] then records the gate's own picture as the golden (and
//! hands it back, so the gate's comparison passes and its controls are what
//! it judges): the picture goes to
//! `$BABOON_OBJECT_GOLDENS_DIR/object-goldens/<adapter>/<gate>/<game>/<case>.png`,
//! its line to the committed manifest, `goldens/objects.json`. Commit the
//! manifest, never the pictures: they are kit-derived game art.
//! `BABOON_OBJECT_GOLDENS_BLESS_ONLY=<file>` limits a blessing to the cases
//! and tests the file names (the rest are said and left unblessed), and
//! `BABOON_OBJECT_GOLDENS_MANIFEST=<file>` writes another manifest than the
//! committed one: with a scratch folder, a run that keeps every gate's
//! picture to look at. Each line records the test that drew it.
//!
//! - `<adapter>`: [`Gpu::adapter_key`](crate::app::model_preview::next::gpu::Gpu::adapter_key)
//!   (`apple-m5-metal`); `BABOON_OBJECT_GOLDENS_ADAPTER` overrides it.
//! - `<gate>`: the gate's name, given by the caller: two gates may draw one
//!   shot through different stages, so each keeps its own golden.
//! - `<game>`: the options' game id (`halo3_mcc`).
//! - `<case>`: the model's last path segment and the first 12 hex digits of
//!   the SHA-256 of the `Shot` and `ShotOptions` as `Debug` prints them
//!   ([`case_name`]).
//!
//! Loading: the manifest must hold the case for this adapter, the picture
//! must be there, of the shot's size, and hash to the manifest's SHA-256,
//! and the manifest's options must read as the shot's; anything else
//! panics, naming what is missing and how to bless it. A case recorded
//! twice in one blessing run must come out the same both times.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use crate::app::model_preview::harness::shot::{SHOT_SIZE, Shot, ShotOptions, save_shot_png};
use crate::app::model_preview::next::harness::device;
use crate::app::model_preview::next::harness::gates::sha256_hex;

/// Set to `1`: this run records each gate's picture as its golden.
pub(in crate::app::model_preview) const BLESS_VAR: &str = "BABOON_OBJECT_GOLDENS_BLESS";
/// The folder the pictures go under (outside the repository).
pub(in crate::app::model_preview) const DIR_VAR: &str = "BABOON_OBJECT_GOLDENS_DIR";
/// An adapter key used in place of the device's.
#[cfg_attr(target_os = "linux", allow(dead_code, reason = "used only by the macOS and Windows tests"))]
pub(in crate::app::model_preview) const ADAPTER_VAR: &str = "BABOON_OBJECT_GOLDENS_ADAPTER";
/// A file naming what a blessing run may record, one entry a line: a case
/// key (`<gate>/<game>/<case>`) or a test (its whole path, or its last
/// `::` segment). Anything else drawn that run is left unblessed, said.
#[cfg_attr(target_os = "linux", allow(dead_code, reason = "used only by the macOS and Windows tests"))]
pub(in crate::app::model_preview) const BLESS_ONLY_VAR: &str = "BABOON_OBJECT_GOLDENS_BLESS_ONLY";
/// A manifest used in place of the committed one (a scratch run that
/// records every gate's picture to look at, without touching the repository).
#[cfg_attr(target_os = "linux", allow(dead_code, reason = "used only by the macOS and Windows tests"))]
pub(in crate::app::model_preview) const MANIFEST_VAR: &str = "BABOON_OBJECT_GOLDENS_MANIFEST";

/// The manifest: per adapter, per `<gate>/<game>/<case>`, the picture's line.
pub(in crate::app::model_preview) type Manifest = BTreeMap<String, BTreeMap<String, serde_json::Value>>;

/// Whether this run blesses the object goldens (`BABOON_OBJECT_GOLDENS_BLESS=1`).
#[cfg_attr(target_os = "linux", allow(dead_code, reason = "used only by the macOS and Windows tests"))]
pub(in crate::app::model_preview) fn blessing() -> bool {
    std::env::var_os(BLESS_VAR).is_some_and(|value| value == "1")
}

/// The golden of gate `gate`'s picture of `shot` with `options` (RGBA,
/// bottom row first, at [`SHOT_SIZE`]), to compare `ours` (the gate's
/// picture of it) with. Blessing, `ours` is recorded as the golden and
/// returned.
#[cfg_attr(target_os = "linux", allow(dead_code, reason = "used only by the macOS and Windows tests"))]
pub(in crate::app::model_preview) fn golden_pixels(gate: &str, shot: &Shot, options: &ShotOptions, ours: &[u8]) -> Vec<u8> {
    let adapter = adapter();
    let (manifest, pictures) = (manifest_path(), pictures_dir(&adapter));
    if blessing() {
        let test = std::thread::current().name().unwrap_or("").to_owned();
        let key = case_key(gate, shot, options);
        match bless_only() {
            Some(only) if !allowed(&only, &test, &key) => eprintln!("{key}: not on {BLESS_ONLY_VAR}'s list (test {test}); left unblessed"),
            _ => record_in(&manifest, &pictures, &adapter, &test, gate, shot, options, ours),
        }
        return ours.to_vec();
    }
    load_golden_in(&manifest, &pictures, &adapter, gate, shot, options)
}

/// This machine's adapter key, or `BABOON_OBJECT_GOLDENS_ADAPTER`'s.
#[cfg_attr(target_os = "linux", allow(dead_code, reason = "used only by the macOS and Windows tests"))]
fn adapter() -> String {
    std::env::var(ADAPTER_VAR).ok().filter(|key| !key.is_empty()).unwrap_or_else(|| {
        device::gpu().expect("an adapter: the object goldens are filed under its key").adapter_key()
    })
}

/// The committed manifest's path, or `BABOON_OBJECT_GOLDENS_MANIFEST`'s.
#[cfg_attr(target_os = "linux", allow(dead_code, reason = "used only by the macOS and Windows tests"))]
pub(in crate::app::model_preview) fn manifest_path() -> PathBuf {
    match std::env::var_os(MANIFEST_VAR).filter(|path| !path.is_empty()) {
        Some(path) => PathBuf::from(path),
        None => Path::new(env!("CARGO_MANIFEST_DIR")).join("src/app/model_preview/next/harness/goldens/objects.json"),
    }
}

/// The entries of `BABOON_OBJECT_GOLDENS_BLESS_ONLY`'s file (blank lines
/// and `#` comments left out), or none when it is unset; panics when the
/// file won't read.
#[cfg_attr(target_os = "linux", allow(dead_code, reason = "used only by the macOS and Windows tests"))]
fn bless_only() -> Option<Vec<String>> {
    let path = std::env::var_os(BLESS_ONLY_VAR).filter(|path| !path.is_empty())?;
    let text = std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{BLESS_ONLY_VAR} {}: {error}", Path::new(&path).display()));
    Some(parse_bless_only(&text))
}

fn parse_bless_only(text: &str) -> Vec<String> {
    text.lines().map(str::trim).filter(|line| !line.is_empty() && !line.starts_with('#')).map(str::to_owned).collect()
}

/// Whether the case `key`, drawn by test `test` (its thread's name, the
/// test's whole path), is on the list `only`.
fn allowed(only: &[String], test: &str, key: &str) -> bool {
    let last = test.rsplit("::").next().unwrap_or(test);
    only.iter().any(|entry| entry == key || (!test.is_empty() && (entry == test || entry == last)))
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

/// The manifest key, `<gate>/<game>/<case>`.
pub(in crate::app::model_preview) fn case_key(gate: &str, shot: &Shot, options: &ShotOptions) -> String {
    format!("{gate}/{}/{}", options.game.as_str(), case_name(shot, options))
}

/// Where the case's picture is, under one adapter's `pictures` folder.
fn picture_path(pictures: &Path, gate: &str, shot: &Shot, options: &ShotOptions) -> PathBuf {
    pictures.join(gate).join(options.game.as_str()).join(format!("{}.png", case_name(shot, options)))
}

/// The command that blesses the goldens.
fn bless_hint() -> String {
    format!("bless them: {BLESS_VAR}=1 {DIR_VAR}=<folder outside the repository>")
}

/// `$BABOON_OBJECT_GOLDENS_DIR/object-goldens/<adapter>`; panics when the
/// variable is unset or names a folder inside the repository.
#[cfg_attr(target_os = "linux", allow(dead_code, reason = "used only by the macOS and Windows tests"))]
fn pictures_dir(adapter: &str) -> PathBuf {
    let Some(root) = std::env::var_os(DIR_VAR).filter(|root| !root.is_empty()) else {
        panic!("the object goldens' pictures need {DIR_VAR}: a folder outside the repository (they are game art); to make them, {}", bless_hint());
    };
    let root = PathBuf::from(root);
    assert_outside_repo(&root);
    root.join("object-goldens").join(adapter)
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
        "{DIR_VAR} is inside the repository ({}): the object goldens' pictures are game art and never go in it",
        resolved.display()
    );
}

/// The manifest at `path`, empty when there is none; panics when it is there
/// and does not parse, rather than writing over it.
fn read_manifest(path: &Path) -> Manifest {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|error| panic!("{}: not an object goldens manifest: {error}", path.display())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Manifest::new(),
        Err(error) => panic!("{}: {error}", path.display()),
    }
}

/// Each `<adapter>/<gate>/<game>/<case>` recorded this run and its picture's
/// hash; held while the manifest is read and written, one test thread at a time.
static RECORDED: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());

/// Records `pixels` (a [`SHOT_SIZE`] RGBA shot, bottom row first) as gate
/// `gate`'s golden of `shot`: its picture under `pictures`, its line in the
/// manifest at `manifest`. A case recorded twice in one run must come out the
/// same both times: a picture that changes between draws is no golden.
#[allow(clippy::too_many_arguments, reason = "the manifest, folder, adapter and test made explicit for tests")]
fn record_in(manifest: &Path, pictures: &Path, adapter: &str, test: &str, gate: &str, shot: &Shot, options: &ShotOptions, pixels: &[u8]) {
    assert_eq!(pixels.len(), SHOT_SIZE[0] as usize * SHOT_SIZE[1] as usize * 4, "the object goldens are whole SHOT_SIZE shots");
    let key = case_key(gate, shot, options);
    let hash = sha256_hex(pixels);
    let mut recorded = RECORDED.lock().unwrap_or_else(PoisonError::into_inner);
    let seen = format!("{adapter}/{key}");
    if let Some(earlier) = recorded.get(&seen) {
        assert_eq!(earlier, &hash, "{key}: drawn twice this run, differently; the gate's picture is not deterministic for {}", describe(shot, options));
        return;
    }
    let path = picture_path(pictures, gate, shot, options);
    save_shot_png(&path, pixels);
    let mut table = read_manifest(manifest);
    table.entry(adapter.to_owned()).or_default().insert(
        key.clone(),
        serde_json::json!({
            "sha256": hash,
            "size": SHOT_SIZE,
            "test": test,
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
    eprintln!("{key}: blessed the object golden ({adapter}) at {}", path.display());
    recorded.insert(seen, hash);
}

/// The recorded golden of gate `gate`'s `shot` with `options` for `adapter`:
/// RGBA, bottom row first, at [`SHOT_SIZE`]. Panics when the manifest has no
/// line for it, the picture is missing, or either disagrees.
fn load_golden_in(manifest: &Path, pictures: &Path, adapter: &str, gate: &str, shot: &Shot, options: &ShotOptions) -> Vec<u8> {
    let key = case_key(gate, shot, options);
    let table = read_manifest(manifest);
    let Some(shots) = table.get(adapter) else {
        let known: Vec<&str> = table.keys().map(String::as_str).collect();
        panic!("{key}: {} holds no object goldens for adapter {adapter} (it holds {known:?}); {}", manifest.display(), bless_hint());
    };
    let Some(line) = shots.get(&key) else {
        panic!("{key}: no object golden for adapter {adapter} in {}; {}. The shot: {}", manifest.display(), bless_hint(), describe(shot, options));
    };
    let described = format!("{options:?}");
    assert_eq!(line.get("options").and_then(serde_json::Value::as_str), Some(described.as_str()), "{key}: the manifest's options are not the shot's");
    let size: Option<Vec<u32>> = line.get("size").and_then(|size| serde_json::from_value(size.clone()).ok());
    assert_eq!(size.as_deref(), Some(&SHOT_SIZE[..]), "{key}: the manifest's size is not SHOT_SIZE");
    let path = picture_path(pictures, gate, shot, options);
    let picture = image::open(&path)
        .unwrap_or_else(|error| panic!("{key}: the object golden won't load ({}): {error}; {}", path.display(), bless_hint()))
        .to_rgba8();
    assert_eq!([picture.width(), picture.height()], SHOT_SIZE, "{key}: {} is not SHOT_SIZE", path.display());
    // The PNG is upright; shots are bottom row first.
    let row = SHOT_SIZE[0] as usize * 4;
    let pixels: Vec<u8> = picture.as_raw().chunks_exact(row).rev().flatten().copied().collect();
    let hash = sha256_hex(&pixels);
    assert_eq!(
        line.get("sha256").and_then(serde_json::Value::as_str),
        Some(hash.as_str()),
        "{key}: {} is not the picture the manifest recorded; {}",
        path.display(),
        bless_hint()
    );
    pixels
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::game::GameId;

    /// A fresh folder of this test's own under the temporary folder.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("baboon-object-goldens-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn shot() -> (Shot, ShotOptions) {
        let shot = Shot {
            model: "objects\\characters\\masterchief\\masterchief".to_owned(),
            shaders: true,
            lights: true,
            yaw: 0.6,
            pitch: 0.25,
            kind: Some("biped".to_owned()),
        };
        let mut options = ShotOptions::new(GameId::Halo3);
        options.no_prt = true;
        (shot, options)
    }

    /// A whole shot of one grey with a red pixel at `at`.
    fn picture(at: usize) -> Vec<u8> {
        let mut pixels = vec![60u8; SHOT_SIZE[0] as usize * SHOT_SIZE[1] as usize * 4];
        pixels[at * 4..at * 4 + 4].copy_from_slice(&[255, 0, 0, 255]);
        pixels
    }

    /// A case is named by its gate, shot and options alone: the same three
    /// name the same case, and any one changed names another.
    #[test]
    fn a_case_is_named_by_its_gate_shot_and_options() {
        let (shot, options) = shot();
        let (again, again_options) = self::shot();
        assert_eq!(case_key("gate", &shot, &options), case_key("gate", &again, &again_options));
        assert!(case_key("gate", &shot, &options).starts_with("gate/halo3_mcc/masterchief-"));
        assert_ne!(case_key("gate", &shot, &options), case_key("another_gate", &shot, &options));
        let mut bloomed = options.clone();
        bloomed.bloom = true;
        assert_ne!(case_key("gate", &shot, &options), case_key("gate", &shot, &bloomed));
        let turned = Shot { yaw: 0.9, ..shot.clone() };
        assert_ne!(case_key("gate", &shot, &options), case_key("gate", &turned, &options));
        // The distortion gate's switch is its own case, and at its default
        // it leaves the case's description (and hash) alone.
        let unapplied = ShotOptions { skip_distortion_apply: true, ..options.clone() };
        assert_ne!(case_key("gate", &shot, &options), case_key("gate", &shot, &unapplied));
        assert!(!describe(&shot, &options).contains("skip_distortion_apply"));
        assert!(describe(&shot, &unapplied).contains("skip_distortion_apply: true"));
    }

    /// What is blessed loads back as the same bytes, bottom row first (the
    /// red pixel's row is not mirrored), and the manifest says what made it.
    #[test]
    fn a_blessed_picture_loads_back_the_same() {
        let dir = scratch("round-trip");
        let (manifest, pictures) = (dir.join("objects.json"), dir.join("pictures"));
        let (shot, options) = shot();
        let pixels = picture(7);
        record_in(&manifest, &pictures, "round-trip", "test", "gate", &shot, &options, &pixels);
        assert_eq!(load_golden_in(&manifest, &pictures, "round-trip", "gate", &shot, &options), pixels);
        let table = read_manifest(&manifest);
        let line = &table["round-trip"][&case_key("gate", &shot, &options)];
        assert_eq!(line["shot"]["model"], shot.model.as_str());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A case the manifest lacks, a gate or adapter it lacks, a missing
    /// picture and a picture changed since blessing each fail loudly.
    #[test]
    fn a_missing_or_changed_golden_fails() {
        let dir = scratch("refusals");
        let (manifest, pictures) = (dir.join("objects.json"), dir.join("pictures"));
        let (shot, options) = shot();
        record_in(&manifest, &pictures, "refusals", "test", "gate", &shot, &options, &picture(7));
        let mut other = options.clone();
        other.camo = true;
        let fails = |adapter: &str, gate: &str, options: &ShotOptions| {
            std::panic::catch_unwind(|| load_golden_in(&manifest, &pictures, adapter, gate, &shot, options)).is_err()
        };
        assert!(!fails("refusals", "gate", &options), "the blessed case did not load");
        assert!(fails("refusals", "gate", &other), "a case never blessed loaded");
        assert!(fails("refusals", "another_gate", &options), "another gate's case loaded");
        assert!(fails("another-adapter", "gate", &options), "an adapter never blessed loaded");
        // The picture changed after blessing: the hash disagrees.
        save_shot_png(&picture_path(&pictures, "gate", &shot, &options), &picture(8));
        assert!(fails("refusals", "gate", &options), "a changed picture loaded");
        std::fs::remove_file(picture_path(&pictures, "gate", &shot, &options)).unwrap();
        assert!(fails("refusals", "gate", &options), "a missing picture loaded");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A case drawn twice in one blessing run must draw the same: a second,
    /// different picture is refused.
    #[test]
    fn a_case_drawn_differently_twice_is_refused() {
        let dir = scratch("twice");
        let (manifest, pictures) = (dir.join("objects.json"), dir.join("pictures"));
        let (shot, options) = shot();
        record_in(&manifest, &pictures, "twice", "test", "gate", &shot, &options, &picture(7));
        record_in(&manifest, &pictures, "twice", "test", "gate", &shot, &options, &picture(7));
        let refused = std::panic::catch_unwind(|| record_in(&manifest, &pictures, "twice", "test", "gate", &shot, &options, &picture(8)));
        assert!(refused.is_err(), "a case drawn two ways was blessed");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The bless list takes a case by its key, or a test by its whole path
    /// or its last segment; anything else, and every case of an unnamed
    /// test, is left out.
    #[test]
    fn the_bless_list_takes_named_cases_and_tests_only() {
        let only = parse_bless_only("# passing on the checkpoint\n\ngate/halo3_mcc/masterchief-0123456789ab\nhalo3_objects_match_the_gl_preview\n");
        assert_eq!(only.len(), 2);
        assert!(allowed(&only, "", "gate/halo3_mcc/masterchief-0123456789ab"));
        assert!(allowed(&only, "app::model_preview::next::games::halo3::object_frame::gate::halo3_objects_match_the_gl_preview", "halo3_objects/halo3_mcc/phantom-0123456789ab"));
        assert!(!allowed(&only, "app::x::reach_objects_match_the_gl_preview", "reach_objects/haloreach_mcc/spartans-0123456789ab"));
        assert!(!allowed(&only, "", "gate/halo3_mcc/masterchief-ffffffffffff"));
    }

    /// The pictures never go in the repository: a folder inside it, even one
    /// not made yet, is refused, as is a relative one; the temporary folder is not.
    #[test]
    fn pictures_inside_the_repository_are_refused() {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR"));
        let inside = |folder: PathBuf| std::panic::catch_unwind(|| assert_outside_repo(&folder)).is_err();
        assert!(inside(repo.join("not-made-yet").join("goldens")), "a folder in the repository was taken");
        assert!(inside(repo.to_path_buf()), "the repository itself was taken");
        assert!(inside(PathBuf::from("relative")), "a relative folder was taken");
        assert_outside_repo(&std::env::temp_dir().join("baboon-object-goldens-outside"));
    }
}
