//! Pixel comparisons for the gates, and per-adapter goldens. Owned by B-1.
//!
//! Goldens are kept per adapter (`Gpu::adapter_key`: name and backend), as
//! Metal, WARP and lavapipe will never agree bit for bit (research 3
//! section 6): `goldens/<adapter>.json` holds each shot's SHA-256 and size,
//! and `goldens/<adapter>/<name>.png` the picture. A shot whose hash matches
//! passes; one that doesn't is compared with the PNG under the gate's
//! tolerance and differing-pixel count. A shot with no golden (an unknown
//! adapter, or a new gate) is recorded and skips its comparison, saying so;
//! `BABOON_BLESS=1` records over the old ones.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use sha2::Digest as _;

use crate::app::model_preview::next::gpu::Gpu;

/// How two RGBA8 pictures differ.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Diff {
    /// Pixels compared.
    pub pixels: usize,
    /// Pixels with a channel off by more than the tolerance.
    pub differing: usize,
    /// The largest channel difference, in 0..1.
    pub max: f32,
    /// The first differing pixel's index.
    pub first: Option<usize>,
}

/// Compare RGBA8 pictures: a pixel differs when any channel is off by more
/// than `tol` (in 0..1, so `2.0 / 255.0` is two steps).
pub fn compare(a: &[u8], b: &[u8], tol: f32) -> Diff {
    assert_eq!(a.len(), b.len(), "pictures of different sizes");
    compare_by(a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0).map(|(pa, pb)| {
        pa.iter().zip(pb).map(|(&x, &y)| f32::from(x.abs_diff(y)) / 255.0).fold(0.0, f32::max)
    }), tol)
}

/// Compare float pictures of `channels` channels the same way.
pub fn compare_f32(a: &[f32], b: &[f32], channels: usize, tol: f32) -> Diff {
    assert_eq!(a.len(), b.len(), "pictures of different sizes");
    compare_by(a.chunks_exact(channels).zip(b.chunks_exact(channels)).map(|(pa, pb)| {
        pa.iter().zip(pb).map(|(&x, &y)| if x.is_nan() || y.is_nan() { f32::INFINITY } else { (x - y).abs() }).fold(0.0, f32::max)
    }), tol)
}

fn compare_by(pixel_diffs: impl Iterator<Item = f32>, tol: f32) -> Diff {
    let mut diff = Diff { pixels: 0, differing: 0, max: 0.0, first: None };
    for (i, d) in pixel_diffs.enumerate() {
        diff.pixels += 1;
        diff.max = diff.max.max(d);
        if d > tol {
            diff.differing += 1;
            diff.first.get_or_insert(i);
        }
    }
    diff
}

/// Fail unless at most `max_diff_px` pixels of `a` and `b` differ by more
/// than `tol`.
pub fn assert_close(a: &[u8], b: &[u8], tol: f32, max_diff_px: usize) {
    let diff = compare(a, b, tol);
    assert!(
        diff.differing <= max_diff_px,
        "{} of {} pixels differ by more than {tol} (at most {max_diff_px} may); largest {}, first at pixel {:?}",
        diff.differing,
        diff.pixels,
        diff.max,
        diff.first
    );
}

/// A SHA-256 as hex.
pub fn sha256_hex(bytes: &[u8]) -> String {
    sha2::Sha256::digest(bytes).iter().fold(String::with_capacity(64), |mut hex, byte| {
        use std::fmt::Write as _;
        let _ = write!(hex, "{byte:02x}");
        hex
    })
}

/// What a golden check found.
#[derive(Debug, Clone, PartialEq)]
pub enum Golden {
    /// The hash matched.
    Matched,
    /// The hash differed, the picture is within tolerance.
    Close(Diff),
    /// There was no golden; this shot is now it, and nothing was compared.
    Recorded,
}

/// The folder holding the goldens.
pub fn goldens_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src/app/model_preview/next/harness/goldens")
}

/// One read-modify-write of a JSON file at a time across the test threads.
static GOLDENS: Mutex<()> = Mutex::new(());

/// Check shot `name` (`width × height` RGBA8) against this adapter's
/// golden; panics when it is off by more than `tol` in more than
/// `max_diff_px` pixels.
pub fn check_golden(gpu: &Gpu, name: &str, size: [u32; 2], rgba: &[u8], tol: f32, max_diff_px: usize) -> Golden {
    check_golden_in(&goldens_dir(), &gpu.adapter_key(), name, size, rgba, tol, max_diff_px)
}

#[allow(clippy::too_many_arguments, reason = "check_golden with the folder and adapter made explicit for tests")]
fn check_golden_in(dir: &Path, adapter: &str, name: &str, size: [u32; 2], rgba: &[u8], tol: f32, max_diff_px: usize) -> Golden {
    assert_eq!(rgba.len(), size[0] as usize * size[1] as usize * 4, "{name}: a picture of the wrong size");
    let _guard = GOLDENS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let json_path = dir.join(format!("{adapter}.json"));
    let png_path = dir.join(adapter).join(format!("{name}.png"));
    let mut table: serde_json::Map<String, serde_json::Value> = std::fs::read(&json_path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    let hash = sha256_hex(rgba);
    let bless = std::env::var_os("BABOON_BLESS").is_some_and(|v| v == "1");
    let golden = table.get(name).filter(|_| !bless).cloned();
    let Some(golden) = golden else {
        std::fs::create_dir_all(png_path.parent().expect("a folder")).expect("the goldens folder");
        image::RgbaImage::from_raw(size[0], size[1], rgba.to_vec())
            .expect("width × height × 4 bytes")
            .save(&png_path)
            .unwrap_or_else(|error| panic!("{}: {error}", png_path.display()));
        table.insert(name.to_owned(), serde_json::json!({ "sha256": hash, "size": size }));
        let text = serde_json::to_string_pretty(&table).expect("goldens as JSON");
        std::fs::write(&json_path, text + "\n").unwrap_or_else(|error| panic!("{}: {error}", json_path.display()));
        eprintln!("{name}: no golden for adapter {adapter}; recorded {}, comparison skipped", png_path.display());
        return Golden::Recorded;
    };
    if golden.get("sha256").and_then(serde_json::Value::as_str) == Some(hash.as_str()) {
        return Golden::Matched;
    }
    let reference = image::open(&png_path)
        .unwrap_or_else(|error| panic!("{name}: the hash differs and the golden picture won't load ({}): {error}", png_path.display()))
        .to_rgba8();
    assert_eq!([reference.width(), reference.height()], size, "{name}: the golden is another size");
    let diff = compare(reference.as_raw(), rgba, tol);
    if diff.differing > max_diff_px {
        let failed = std::env::temp_dir().join(format!("baboon-golden-{adapter}-{name}.png"));
        let _ = image::RgbaImage::from_raw(size[0], size[1], rgba.to_vec()).map(|picture| picture.save(&failed));
        panic!(
            "{name}: {} of {} pixels differ from the {adapter} golden by more than {tol} (at most {max_diff_px} may); largest {}, first at {:?}; this shot is at {}",
            diff.differing,
            diff.pixels,
            diff.max,
            diff.first,
            failed.display()
        );
    }
    eprintln!("{name}: hash differs, {} of {} pixels beyond {tol} (allowed {max_diff_px})", diff.differing, diff.pixels);
    Golden::Close(diff)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tolerance and pixel counts: one step under tolerance passes, three
    /// steps over it count, and the count is per pixel, not per channel.
    #[test]
    fn differences_count_pixels_beyond_tolerance() {
        let a = vec![100u8; 16];
        let mut b = a.clone();
        b[0] = 101; // pixel 0, one step
        b[5] = 103; // pixel 1, three steps
        b[6] = 90; // pixel 1 again
        let diff = compare(&a, &b, 2.0 / 255.0);
        assert_eq!((diff.pixels, diff.differing, diff.first), (4, 1, Some(1)));
        assert!((diff.max - 10.0 / 255.0).abs() < 1e-6);
        assert_close(&a, &b, 2.0 / 255.0, 1);
        assert!(std::panic::catch_unwind(|| assert_close(&a, &b, 2.0 / 255.0, 0)).is_err());
    }

    /// A golden is recorded once, then matched by hash, accepted within
    /// tolerance, and refused beyond it.
    #[test]
    fn goldens_record_match_and_refuse() {
        let dir = std::env::temp_dir().join(format!("baboon-goldens-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let picture = vec![50u8; 2 * 2 * 4];
        assert_eq!(check_golden_in(&dir, "test-adapter", "shot", [2, 2], &picture, 0.0, 0), Golden::Recorded);
        assert_eq!(check_golden_in(&dir, "test-adapter", "shot", [2, 2], &picture, 0.0, 0), Golden::Matched);
        let mut near = picture.clone();
        near[0] = 51;
        assert!(matches!(check_golden_in(&dir, "test-adapter", "shot", [2, 2], &near, 1.5 / 255.0, 0), Golden::Close(_)));
        let mut far = picture;
        far[0] = 90;
        let refused = std::panic::catch_unwind(|| check_golden_in(&dir, "test-adapter", "shot", [2, 2], &far, 1.5 / 255.0, 0));
        assert!(refused.is_err(), "a picture 40 steps off passed");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
