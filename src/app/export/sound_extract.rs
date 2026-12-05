//! Sound-tag audio *extraction*: dump a `.sound` tag's permutations to disk in
//! a layout the game's `tool.exe` can reimport, closing the audition→edit→
//! reimport loop. No tool has a first-class audio export verb, so this fills
//! that gap by reusing the same decoders the audition path uses.
//! It owns this focused support concern; application workflow coordination and unrelated UI behavior belong elsewhere.
//!
//! Fidelity depends on the game (see the `audio` module notes):
//! - **CE** — the tag holds a *complete inline Ogg Vorbis* stream, so a raw
//!   passthrough (`.ogg`, verbatim bytes) is near-lossless; decoding to WAV
//!   instead forces `tool sounds ... ogg` to re-encode.
//! - **H2 PCM ("none")** — samples are uncompressed; WAV round-trips losslessly.
//! - **H2 opus/adpcm, H3/ODST/Reach** — decode→WAV→reimport re-encodes (same
//!   structure and perceptual audio, not byte-identical).
//! - **H4** — Wwise; extract-only (no `tool.exe` reimport path).
//!
//! The UI builds an [`ExtractRequest`] (resolving each permutation's bytes/key
//! up front); [`super::audio::AudioState::run_extract`] does the decode + write
//! off the render path's hot loop.

use std::path::{Path, PathBuf};

use super::audio::InlineCodec;
use crate::core::source::KitLayout;

/// One file to write during an extraction.
pub(in crate::app) struct ExtractItem {
    pub(in crate::app) out_path: PathBuf,
    pub(in crate::app) source: ExtractSource,
}

/// Where an item's audio comes from and how to turn it into a file.
pub(in crate::app) enum ExtractSource {
    /// Write these bytes verbatim (CE inline Ogg passthrough → near-lossless).
    Raw(Vec<u8>),
    /// Decode inline classic audio (CE/H2), then write 16-bit PCM WAV.
    /// `chunk_offsets` = H2 per-chunk byte offsets (empty = single stream / CE).
    Inline {
        bytes: Vec<u8>,
        codec: InlineCodec,
        channels: u16,
        sample_rate: u32,
        chunk_offsets: Vec<usize>,
    },
    /// Resolve an FMOD bank subsound (H3/ODST/Reach), decode, write WAV.
    /// `id` is the engine's `fmod bank subsound id hash` (preferred); `key` is
    /// the permutation leaf name (legacy fallback). See `AudioState::bank_pcm`.
    Bank {
        id: Option<u32>,
        key: String,
        language: Option<String>,
    },
    /// Resolve a Wwise event by name and language (H4), decode, write WAV.
    Event {
        name: String,
        language: Option<String>,
    },
    /// Decode one already-resolved Campaign Evolved Wwise media file, write
    /// WAV. Unlike [`ExtractSource::Event`] this needs no prior play: CE's
    /// media is addressed directly in the legacy `.pak` set rooted at
    /// `paks_root`, so nothing has to be indexed first.
    CeMedia {
        paks_root: PathBuf,
        media: Box<crate::core::source::ce_audio::CeSoundMedia>,
    },
}

/// A batch of files to extract, queued by the sound-player UI and drained by
/// the audio layer.
pub(in crate::app) struct ExtractRequest {
    pub(in crate::app) items: Vec<ExtractItem>,
    /// Tags root of the current source, needed to open FMOD/Wwise banks.
    pub(in crate::app) tags_root: Option<PathBuf>,
    /// Human label for the resulting status line (tag or permutation name).
    pub(in crate::app) label: String,
    /// Sounds the request meant to cover but could not read, so have no
    /// items. The status line names them, rather than reporting the rest as
    /// if they were everything.
    pub(in crate::app) skipped: usize,
}

/// The status line once a batch has run: `ok` of `total` items written, the
/// first error if any, and the `skipped` sounds left out before it started.
pub(in crate::app) fn extract_status_line(
    label: &str,
    ok: usize,
    total: usize,
    skipped: usize,
    first_err: Option<&str>,
) -> String {
    let skipped = match skipped {
        0 => String::new(),
        count => format!(", skipped {count} (unreadable)"),
    };
    match first_err {
        None => format!("extracted {ok}/{total}{skipped} \u{2014} {label}"),
        Some(err) => format!("extracted {ok}/{total}{skipped} \u{2014} {label} ({err})"),
    }
}

/// Turn a filesystem-unsafe permutation/pitch-range string-id into a clean file
/// stem (tool names permutations by filename, so keep it faithful but legal).
///
/// A name Windows reserves for a device (`con`, `nul`, `com1`, ...) gets a
/// leading underscore: as a file stem it names the device, so writing
/// `nul.wav` there writes nowhere and `con.wav` fails.
pub(in crate::app) fn sanitize_component(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c => c,
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    if trimmed.is_empty() {
        "sound".to_owned()
    } else if crate::app::kits::is_windows_reserved_name(trimmed) {
        format!("_{trimmed}")
    } else {
        trimmed.to_owned()
    }
}

/// One WAV item per Campaign Evolved media file, in `base`, named after the
/// file's authoring name. The sound panel's Extract All and a referenced
/// sound's extract share it.
pub(in crate::app) fn ce_media_extract_items(
    base: &Path,
    paks_root: &Path,
    media: impl IntoIterator<Item = crate::core::source::ce_audio::CeSoundMedia>,
) -> Vec<ExtractItem> {
    let media: Vec<_> = media.into_iter().collect();
    let stems = unique_stems(media.iter().map(|m| sanitize_component(&m.display_name())));
    media
        .into_iter()
        .zip(stems)
        .map(|(m, stem)| ExtractItem {
            out_path: base.join(format!("{stem}.wav")),
            source: ExtractSource::CeMedia {
                paks_root: paks_root.to_path_buf(),
                media: Box::new(m),
            },
        })
        .collect()
}

/// File stems for a batch written to one folder, each distinct. Two media of
/// one event can share an authoring name, and the second would overwrite the
/// first, so a repeat gets `_2`, `_3`... Compared ignoring letter case, since
/// Windows does.
fn unique_stems(stems: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut used = std::collections::HashSet::new();
    stems
        .into_iter()
        .map(|stem| {
            let mut candidate = stem.clone();
            let mut n = 2;
            while !used.insert(candidate.to_lowercase()) {
                candidate = format!("{stem}_{n}");
                n += 1;
            }
            candidate
        })
        .collect()
}

/// The reimport-layout base directory for a tag: `data[_<language>]\<tag path
/// minus extension>\`, in the kit's data folder for `language` (see
/// [`KitLayout::data_for_language`]); the tool exports and imports non-default
/// languages from `data_<language>\`. `abs_tag_path` is the loose `.sound` file,
/// which must be under the kit's tags folder.
pub(in crate::app) fn reimport_base_dir_lang(
    layout: &KitLayout,
    abs_tag_path: &Path,
    language: Option<&str>,
) -> Option<PathBuf> {
    let rel = abs_tag_path.strip_prefix(&layout.tags).ok()?;
    Some(
        layout
            .data_for_language(language)
            .join(rel.with_extension("")),
    )
}

/// Write interleaved 16-bit PCM as a canonical little-endian WAV, creating
/// parent directories. Channel count and sample rate are preserved verbatim so
/// a reimport sees the original geometry.
pub(in crate::app) fn write_wav_pcm16(
    path: &Path,
    samples: &[i16],
    channels: u16,
    sample_rate: u32,
) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let channels = channels.max(1);
    // The rate and channel count come from the tag, so a corrupt one must be
    // refused rather than wrap into a header that lies about the data. A WAV's
    // sizes are 32-bit, which also caps how much audio one file can hold.
    let invalid = |what: &str| std::io::Error::new(std::io::ErrorKind::InvalidData, what.to_owned());
    let block_align = u32::from(channels) * 2;
    let block_align_u16 =
        u16::try_from(block_align).map_err(|_| invalid("too many channels for a WAV file"))?;
    let byte_rate = sample_rate
        .checked_mul(block_align)
        .ok_or_else(|| invalid("the sample rate is too high for a WAV file"))?;
    let data_len = samples
        .len()
        .checked_mul(2)
        .and_then(|bytes| u32::try_from(bytes).ok())
        .filter(|bytes| bytes.checked_add(36).is_some())
        .ok_or_else(|| invalid("too much audio for one WAV file"))?;
    let mut buf = Vec::with_capacity(44 + samples.len() * 2);
    buf.extend_from_slice(b"RIFF");
    buf.extend_from_slice(&(36 + data_len).to_le_bytes());
    buf.extend_from_slice(b"WAVE");
    buf.extend_from_slice(b"fmt ");
    buf.extend_from_slice(&16u32.to_le_bytes()); // fmt chunk size
    buf.extend_from_slice(&1u16.to_le_bytes()); // PCM
    buf.extend_from_slice(&channels.to_le_bytes());
    buf.extend_from_slice(&sample_rate.to_le_bytes());
    buf.extend_from_slice(&byte_rate.to_le_bytes());
    buf.extend_from_slice(&block_align_u16.to_le_bytes());
    buf.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    buf.extend_from_slice(b"data");
    buf.extend_from_slice(&data_len.to_le_bytes());
    for sample in samples {
        buf.extend_from_slice(&sample.to_le_bytes());
    }
    std::fs::write(path, buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sounds a request left out because they would not read are counted on
    /// the status line, so "extracted 2/2" never hides a third that was
    /// skipped.
    #[test]
    fn a_request_with_skipped_sounds_says_so_on_its_status_line() {
        assert_eq!(
            extract_status_line("loop", 2, 2, 1, None),
            "extracted 2/2, skipped 1 (unreadable) \u{2014} loop"
        );
        assert_eq!(
            extract_status_line("loop", 1, 2, 1, Some("bad bank")),
            "extracted 1/2, skipped 1 (unreadable) \u{2014} loop (bad bank)"
        );
        assert_eq!(extract_status_line("loop", 2, 2, 0, None), "extracted 2/2 \u{2014} loop");
    }

    /// A batch never writes two files to one path: a repeated name, in any
    /// letter case, gets the next free number.
    #[test]
    fn repeated_extract_names_get_numbered_rather_than_overwritten() {
        let stems = unique_stems(["a", "b", "A", "a_2", "a"].map(str::to_owned));
        assert_eq!(stems, ["a", "b", "A_2", "a_2_2", "a_3"]);
    }

    #[test]
    fn a_corrupt_sample_rate_is_refused_rather_than_wrapped() {
        let path = std::env::temp_dir().join(format!("baboon_wav_overflow_{}.wav", std::process::id()));
        let error = write_wav_pcm16(&path, &[0, 1], 2, u32::MAX).expect_err("byte rate overflows");
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
        assert!(!path.exists(), "nothing is written for a header that cannot be right");
    }

    #[test]
    fn wav_header_is_canonical_pcm16() {
        let dir = crate::core::test_kits::unique_temp_dir("wav-test");
        let path = dir.join("t.wav");
        write_wav_pcm16(&path, &[0, 1, -1, 32767], 2, 44_100).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(&bytes[8..12], b"WAVE");
        assert_eq!(&bytes[12..16], b"fmt ");
        assert_eq!(u16::from_le_bytes([bytes[20], bytes[21]]), 1); // PCM
        assert_eq!(u16::from_le_bytes([bytes[22], bytes[23]]), 2); // channels
        assert_eq!(
            u32::from_le_bytes([bytes[24], bytes[25], bytes[26], bytes[27]]),
            44_100
        );
        assert_eq!(u16::from_le_bytes([bytes[34], bytes[35]]), 16); // bits
        assert_eq!(&bytes[36..40], b"data");
        // 4 samples * 2 bytes = 8 bytes of data.
        assert_eq!(
            u32::from_le_bytes([bytes[40], bytes[41], bytes[42], bytes[43]]),
            8
        );
        assert_eq!(bytes.len(), 44 + 8);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn sanitize_strips_path_separators() {
        assert_eq!(sanitize_component("ambient/expl:1"), "ambient_expl_1");
        assert_eq!(sanitize_component("  "), "sound");
        assert_eq!(sanitize_component("plain_name"), "plain_name");
        // Device names Windows reserves, alone or before a dot, in any case.
        assert_eq!(sanitize_component("con"), "_con");
        assert_eq!(sanitize_component("NUL"), "_NUL");
        assert_eq!(sanitize_component("com1"), "_com1");
        assert_eq!(sanitize_component("lpt9.loop"), "_lpt9.loop");
        assert_eq!(sanitize_component("console"), "console");
        assert_eq!(sanitize_component("com10"), "com10");
    }

    #[test]
    fn extract_base_dir_mirrors_the_tag() {
        let layout = KitLayout::from_tags_folder(Path::new("/ek/tags")).unwrap();
        let tag = Path::new("/ek/tags/sound/weapons/rifle.sound");
        assert_eq!(
            reimport_base_dir_lang(&layout, tag, None).unwrap(),
            PathBuf::from("/ek/data/sound/weapons/rifle")
        );
        // A non-default language routes to `data_<lang>\`.
        assert_eq!(
            reimport_base_dir_lang(&layout, tag, Some("french")).unwrap(),
            PathBuf::from("/ek/data_french/sound/weapons/rifle")
        );
    }
}
