//! The GL oracle, live or recorded (tests only). Owned by S2-GOLD.
//!
//! The object gates compare the wgpu frame with the GL preview's shot of the
//! same object. [`gl_pixels`] and [`gl_pictures`] give a gate that shot:
//! live from GL by default, or, with [`FROM_GOLDENS`] set (or
//! `BABOON_GL_ORACLE_GOLDENS=1` for one run), from the pictures a blessing run
//! recorded ([`load_golden`]), which outlive GL.
//!
//! Recording: run the gates once with live GL and `BABOON_GL_ORACLE_BLESS=1
//! BABOON_GL_ORACLE_DIR=<folder outside the repository>`. Every live `shoot`
//! writes its picture to `$BABOON_GL_ORACLE_DIR/gl-oracle/<adapter>/<game>/<case>.png`
//! and its line to `goldens/gl-oracle.json` (`harness::shot::oracle` names
//! the adapter, game and case). Commit the manifest, never the pictures: they
//! are kit-derived game art.
//!
//! Loading: the manifest must hold the case for this machine's adapter, the
//! picture must be there, of the shot's size, and hash to the manifest's
//! SHA-256, and the manifest's options must read as the shot's; anything
//! else panics, naming what is missing and how to record it.

use std::path::Path;

use crate::app::model_preview::harness::shot::oracle;
use crate::app::model_preview::harness::shot::{SHOT_SIZE, Shot, ShotOptions};
use crate::app::model_preview::next::harness::device;
use crate::core::source::TagSource;

/// The switch: `true` once the GL oracle is recorded, and before GL is
/// deleted. The gates then read the recorded pictures, never GL.
pub(in crate::app::model_preview) const FROM_GOLDENS: bool = true;

/// Set to `1`: this run's gates read the recorded pictures, as [`FROM_GOLDENS`].
pub(in crate::app::model_preview) const GOLDENS_VAR: &str = "BABOON_GL_ORACLE_GOLDENS";

/// Whether the gates read the recorded pictures: by default, unless this
/// run records them (`BABOON_GL_ORACLE_BLESS=1`, live GL). Asking for both by
/// name (`BABOON_GL_ORACLE_GOLDENS=1` with a bless) is refused in [`gl_pictures`].
pub(in crate::app::model_preview) fn from_goldens() -> bool {
    let asked = std::env::var_os(GOLDENS_VAR).is_some_and(|value| value == "1");
    asked || (FROM_GOLDENS && !oracle::blessing())
}

/// The GL preview's picture of `shot` (RGBA, bottom row first, at
/// [`SHOT_SIZE`]): live, or recorded under [`from_goldens`].
pub(in crate::app::model_preview) fn gl_pixels(source: &TagSource, shot: &Shot, options: &ShotOptions) -> Vec<u8> {
    gl_pictures(source, &[(shot.clone(), options.clone())]).remove(0)
}

/// [`gl_pixels`] for each shot, live ones taken in one GL context.
pub(in crate::app::model_preview) fn gl_pictures(source: &TagSource, shots: &[(Shot, ShotOptions)]) -> Vec<Vec<u8>> {
    if from_goldens() {
        assert!(
            !oracle::blessing(),
            "{} records live GL; it cannot run with the recorded pictures ({GOLDENS_VAR} or FROM_GOLDENS)",
            oracle::BLESS_VAR
        );
        return shots.iter().map(|(shot, options)| load_golden(shot, options)).collect();
    }
    crate::app::model_preview::harness::shot::shoot(source, shots)
        .into_iter()
        .map(|shown| shown.pixels)
        .collect()
}

/// The recorded GL picture of `shot` with `options` for this machine's
/// adapter: RGBA, bottom row first, at [`SHOT_SIZE`]. Panics when the
/// manifest has no line for it, the picture is missing, or either disagrees.
pub(in crate::app::model_preview) fn load_golden(shot: &Shot, options: &ShotOptions) -> Vec<u8> {
    let gpu = device::gpu().expect("an adapter: the GL oracle's pictures are filed under its name");
    let adapter = oracle::adapter_for(&gpu.info.name);
    load_golden_in(&oracle::manifest_path(), &oracle::pictures_dir(&adapter), &adapter, shot, options)
}

/// [`load_golden`] with the manifest, the adapter's pictures folder and the
/// adapter made explicit.
fn load_golden_in(manifest: &Path, pictures: &Path, adapter: &str, shot: &Shot, options: &ShotOptions) -> Vec<u8> {
    let key = oracle::case_key(shot, options);
    let record = || format!("record it with live GL: {}=1 {}=<folder outside the repository>", oracle::BLESS_VAR, oracle::DIR_VAR);
    let table = oracle::read_manifest(manifest);
    let Some(shots) = table.get(adapter) else {
        let known: Vec<&str> = table.keys().map(String::as_str).collect();
        panic!("{key}: {} holds no GL oracle for adapter {adapter} (it holds {known:?}); {}", manifest.display(), record());
    };
    let Some(line) = shots.get(&key) else {
        panic!("{key}: no GL oracle line for adapter {adapter} in {}; {}. The shot: {}", manifest.display(), record(), oracle::describe(shot, options));
    };
    let described = format!("{options:?}");
    assert_eq!(
        line.get("options").and_then(serde_json::Value::as_str),
        Some(described.as_str()),
        "{key}: the manifest's options are not the shot's"
    );
    let size: Option<Vec<u32>> = line.get("size").and_then(|size| serde_json::from_value(size.clone()).ok());
    assert_eq!(size.as_deref(), Some(&SHOT_SIZE[..]), "{key}: the manifest's size is not SHOT_SIZE");
    let path = oracle::picture_path(pictures, shot, options);
    let picture = image::open(&path)
        .unwrap_or_else(|error| panic!("{key}: the GL oracle's picture won't load ({}): {error}; {}", path.display(), record()))
        .to_rgba8();
    assert_eq!([picture.width(), picture.height()], SHOT_SIZE, "{key}: {} is not SHOT_SIZE", path.display());
    // The PNG is upright; shots are bottom row first.
    let row = SHOT_SIZE[0] as usize * 4;
    let pixels: Vec<u8> = picture.as_raw().chunks_exact(row).rev().flatten().copied().collect();
    let hash = oracle::sha256_hex(&pixels);
    assert_eq!(
        line.get("sha256").and_then(serde_json::Value::as_str),
        Some(hash.as_str()),
        "{key}: {} is not the picture the manifest recorded; {}",
        path.display(),
        record()
    );
    pixels
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::game::GameId;
    use std::path::PathBuf;

    /// A fresh folder of this test's own under the temporary folder.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("baboon-gl-oracle-{name}-{}", std::process::id()));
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

    /// A case is named by its shot and options alone: the same pair names
    /// the same case, and one option changed names another.
    #[test]
    fn a_case_is_named_by_its_shot_and_options() {
        let (shot, options) = shot();
        let (again, again_options) = self::shot();
        assert_eq!(oracle::case_key(&shot, &options), oracle::case_key(&again, &again_options));
        assert!(oracle::case_key(&shot, &options).starts_with("halo3_mcc/masterchief-"));
        let mut bloomed = options.clone();
        bloomed.bloom = true;
        assert_ne!(oracle::case_key(&shot, &options), oracle::case_key(&shot, &bloomed));
        let turned = Shot { yaw: 0.9, ..shot.clone() };
        assert_ne!(oracle::case_key(&shot, &options), oracle::case_key(&turned, &options));
        // The GL-only switch the distortion gate flips is its own case, and
        // at its default it leaves the case's description (and hash) alone.
        let unapplied = ShotOptions { skip_distortion_apply: true, ..options.clone() };
        assert_ne!(oracle::case_key(&shot, &options), oracle::case_key(&shot, &unapplied));
        assert!(!oracle::describe(&shot, &options).contains("skip_distortion_apply"));
        assert!(oracle::describe(&shot, &unapplied).contains("skip_distortion_apply: true"));
        assert_eq!(oracle::adapter_key("Apple M5"), "apple-m5");
        assert_eq!(oracle::adapter_key("NVIDIA GeForce RTX 4090/PCIe/SSE2"), "nvidia-geforce-rtx-4090");
    }

    /// What is recorded loads back as the same bytes, bottom row first (the
    /// red pixel's row is not mirrored), and the manifest says what made it.
    #[test]
    fn a_recorded_picture_loads_back_the_same() {
        let dir = scratch("round-trip");
        let (manifest, pictures) = (dir.join("gl-oracle.json"), dir.join("pictures"));
        let (shot, options) = shot();
        let pixels = picture(7);
        oracle::record_in(&manifest, &pictures, "round-trip", "Apple M5", &shot, &options, &pixels);
        assert_eq!(load_golden_in(&manifest, &pictures, "round-trip", &shot, &options), pixels);
        let table = oracle::read_manifest(&manifest);
        let line = &table["round-trip"][&oracle::case_key(&shot, &options)];
        assert_eq!(line["renderer"], "Apple M5");
        assert_eq!(line["shot"]["model"], shot.model.as_str());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A case the manifest lacks, an adapter it lacks, a missing picture and
    /// a picture changed since recording each fail loudly.
    #[test]
    fn a_missing_or_changed_golden_fails() {
        let dir = scratch("refusals");
        let (manifest, pictures) = (dir.join("gl-oracle.json"), dir.join("pictures"));
        let (shot, options) = shot();
        oracle::record_in(&manifest, &pictures, "refusals", "Apple M5", &shot, &options, &picture(7));
        let mut other = options.clone();
        other.camo = true;
        let fails = |adapter: &str, options: &ShotOptions| {
            std::panic::catch_unwind(|| load_golden_in(&manifest, &pictures, adapter, &shot, options)).is_err()
        };
        assert!(fails("refusals", &other), "a case never recorded loaded");
        assert!(fails("another-adapter", &options), "an adapter never recorded loaded");
        // The picture changed after recording: the hash disagrees.
        crate::app::model_preview::harness::shot::save_shot_png(&oracle::picture_path(&pictures, &shot, &options), &picture(8));
        assert!(fails("refusals", &options), "a changed picture loaded");
        std::fs::remove_file(oracle::picture_path(&pictures, &shot, &options)).unwrap();
        assert!(fails("refusals", &options), "a missing picture loaded");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A case shot twice in one run must draw the same: a second, different
    /// picture is refused.
    #[test]
    fn a_case_drawn_differently_twice_is_refused() {
        let dir = scratch("twice");
        let (manifest, pictures) = (dir.join("gl-oracle.json"), dir.join("pictures"));
        let (shot, options) = shot();
        oracle::record_in(&manifest, &pictures, "twice", "Apple M5", &shot, &options, &picture(7));
        oracle::record_in(&manifest, &pictures, "twice", "Apple M5", &shot, &options, &picture(7));
        let refused = std::panic::catch_unwind(|| oracle::record_in(&manifest, &pictures, "twice", "Apple M5", &shot, &options, &picture(8)));
        assert!(refused.is_err(), "a case drawn two ways was recorded");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The pictures never go in the repository: a folder inside it, even one
    /// not made yet, is refused, as is a relative one; the temporary folder is not.
    #[test]
    fn pictures_inside_the_repository_are_refused() {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR"));
        let inside = |folder: PathBuf| std::panic::catch_unwind(|| oracle::assert_outside_repo(&folder)).is_err();
        assert!(inside(repo.join("not-made-yet").join("gl")), "a folder in the repository was taken");
        assert!(inside(repo.to_path_buf()), "the repository itself was taken");
        assert!(inside(PathBuf::from("relative")), "a relative folder was taken");
        oracle::assert_outside_repo(&std::env::temp_dir().join("baboon-gl-oracle-outside"));
    }
}
