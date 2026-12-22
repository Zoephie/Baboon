use super::*;

/// One Halo CE permutation's inline Ogg, decoded the way the player does.
fn ce_inline_ogg_frames(rel: &str, permutation: usize) -> Option<usize> {
    let path = crate::core::test_kits::hceek_tags().join(rel);
    if !path.exists() {
        eprintln!("skip: set BLAM_TEST_HCEEK to a Halo CE kit's tags ({})", path.display());
        return None;
    }
    let defs = crate::core::test_kits::definitions();
    let tag = crate::core::source::read_tag_at_path(&path, Some(GameId::HaloCe), Some(defs), u32::from_be_bytes(*b"snd!"))
        .expect("read the CE sound");
    let root = tag.root();
    let ranges = root.field_path("pitch ranges").and_then(|f| f.as_block()).unwrap();
    let range = ranges.element(0).unwrap();
    let permutations = range.field("permutations").and_then(|f| f.as_block()).unwrap();
    let bytes = permutations.element(permutation).unwrap().field("samples").and_then(|f| f.as_data()).unwrap().to_vec();
    let pcm = super::audio::decode_inline(super::audio::InlineCodec::OggVorbis, &bytes, 2, 44_100)
        .expect("the permutation decodes");
    Some(pcm.frame_count())
}

/// A Halo CE Ogg permutation plays for the length its stream states:
/// `bat1_ww`'s seventh piece decoded 448 frames of padding past it, a fade
/// to silence that clicked where the next piece continues the music. The
/// lengths are ffmpeg's decode of the same bytes.
#[test]
fn a_ce_ogg_permutation_plays_for_its_stated_length() {
    if let Some(frames) = ce_inline_ogg_frames("sound/music/battle1_themes/bat1_ww.sound", 6) {
        assert_eq!(frames, 232_960);
    }
}

/// The one Halo CE permutation the Rust Vorbis decoder panics on still
/// plays, through libvorbis, at ffmpeg's length.
#[test]
fn the_ce_ogg_permutation_lewton_cannot_read_still_plays() {
    if let Some(frames) = ce_inline_ogg_frames("sound/music/spooky1/in.sound", 1) {
        assert_eq!(frames, 232_960);
    }
}

/// Every FMOD subsound decodes to the length its bank's header gives. The
/// stream is padded to a whole packet, and nearly every Halo 3 subsound
/// ran up to 1,024 frames long.
#[test]
fn h3_subsounds_decode_to_their_header_length() {
    let bank_path = crate::core::test_kits::h3ek_tags().join("../fmod/pc/sfx.fsb");
    if !bank_path.exists() {
        eprintln!("skip: no Halo 3 FMOD bank at {}", bank_path.display());
        return;
    }
    let bank = blam_tags::audio::fsb5::Fsb5::open(&bank_path).unwrap();
    let step = (bank.subsounds.len() / 200).max(1);
    let mut checked = 0;
    for index in (0..bank.subsounds.len()).step_by(step) {
        let sub = &bank.subsounds[index];
        let data = bank.read_subsound_data(index).unwrap();
        let pcm = blam_tags::audio::decode_subsound(&data, sub.channels, sub.frequency, sub.setup_hash, sub.num_samples)
            .unwrap_or_else(|error| panic!("subsound {index}: {error}"));
        assert_eq!(pcm.frame_count(), sub.num_samples as usize, "subsound {index} ({})", sub.name);
        checked += 1;
    }
    assert!(checked >= 100, "only {checked} subsounds checked");
}

/// A Halo CE sound stored as a chain is one row, whose audio is every
/// piece, end to end: here the pitch range's one actual permutation
/// continues into the other two.
#[test]
fn a_chained_ce_sound_is_one_row_playing_every_piece() {
    let mut tag = ce_sound(3, SAMPLE_RATE);
    {
        let mut root = tag.root_mut();
        let mut field = root.field_path_mut("pitch ranges[0]/actual permutation count").unwrap();
        field.set(TagFieldData::ShortInteger(1)).unwrap();
        for (index, next) in [(0, 1i16), (1, 2), (2, -1)] {
            let mut field = root
                .field_path_mut(&format!("pitch ranges[0]/permutations[{index}]/next permutation index"))
                .unwrap();
            field.set(TagFieldData::ShortInteger(next)).unwrap();
        }
    }

    let rows = sound_permutation_rows_for_game(&tag, None, Some(GameId::HaloCe));
    assert_eq!(rows.len(), 1, "the chained pieces are not rows of their own");
    assert_eq!(rows[0].name, "perm_0");

    let (bytes, offsets) = inline_permutation_chain(&tag, 0, 0).unwrap();
    let piece = SAMPLE_RATE * 2;
    assert_eq!(offsets, vec![0, piece, 2 * piece]);
    assert_eq!(bytes.len(), 3 * piece);
    let RowKind::InlinePermutation { codec: Some(codec), channels, sample_rate, .. } = rows[0].kind else {
        panic!("not an inline permutation");
    };
    let pcm = super::audio::decode_inline_chunked(codec, &bytes, &offsets, channels, sample_rate).unwrap().pcm;
    assert_eq!(pcm.frame_count(), 3 * SAMPLE_RATE, "all three pieces play");
    // The length shown is the whole chain's, not the head piece's.
    assert_eq!(rows[0].inline_bytes, 3 * piece);
    let source = RowSource { h2: None, language: None, sound_rel: None, multi_pr: false };
    let (duration, _) = row_duration(&rows[0], source);
    assert!(duration.is_some_and(|secs| (secs - 3.0).abs() < 1e-6), "{duration:?}");
}

#[test]
fn halo2_warthog_large_permutations_are_playable_rows() {
    let path = crate::core::test_kits::h2ek_tags().join("sound/vehicles/warthog/new_warthog_left/track1/loop.sound");
    if !path.exists() {
        return crate::core::test_kits::skip_missing("BLAM_TEST_H2EK", &path);
    }
    let defs = crate::core::test_kits::definitions();
    let tag = crate::core::source::read_tag_at_path(&path, Some(GameId::Halo2), Some(defs), u32::from_be_bytes(*b"snd!")).unwrap();
    let rows = sound_permutation_rows_for_game(&tag, None, Some(GameId::Halo2));
    assert_eq!(rows.len(), 10);
    for row in &rows {
        let (bytes, offsets) = inline_permutation_chain(&tag, row.pr_index, row.perm_index).expect("inline large sound");
        assert_eq!(bytes.len(), row.inline_bytes);
        let RowKind::InlinePermutation { codec: Some(codec), channels, sample_rate, .. } = row.kind else {
            panic!("missing inline codec for {}", row.name);
        };
        let pcm = super::audio::decode_inline_chunked(codec, &bytes, &offsets, channels, sample_rate).unwrap().pcm;
        assert!(pcm.frame_count() > 0);
        eprintln!("{}: {} bytes, {} frames", row.name, bytes.len(), pcm.frame_count());
    }
}

/// Halo CE's own chained music: `anfast.sound` is one track in 18 pieces,
/// and was listed as 18 rows, each playing its own fragment.
#[test]
fn a_chained_ce_music_track_plays_whole() {
    let path = crate::core::test_kits::hceek_tags().join("sound/music/anfast/anfast.sound");
    if !path.exists() {
        eprintln!("skip: set BLAM_TEST_HCEEK to a Halo CE kit's tags ({})", path.display());
        return;
    }
    let defs = crate::core::test_kits::definitions();
    let tag = crate::core::source::read_tag_at_path(&path, Some(GameId::HaloCe), Some(defs), u32::from_be_bytes(*b"snd!"))
        .unwrap();
    let rows = sound_permutation_rows_for_game(&tag, None, Some(GameId::HaloCe));
    assert_eq!(rows.len(), 1);
    let (bytes, offsets) = inline_permutation_chain(&tag, rows[0].pr_index, rows[0].perm_index).unwrap();
    assert_eq!(offsets.len(), 18, "every piece of the track");
    let RowKind::InlinePermutation { codec: Some(codec), channels, sample_rate, .. } = rows[0].kind else {
        panic!("not an inline permutation");
    };
    let whole = super::audio::decode_inline_chunked(codec, &bytes, &offsets, channels, sample_rate).unwrap().pcm;
    let mut ends = offsets;
    ends.push(bytes.len());
    let pieces: usize = ends
        .windows(2)
        .map(|span| super::audio::decode_inline(codec, &bytes[span[0]..span[1]], channels, sample_rate).unwrap().frame_count())
        .sum();
    assert_eq!(whole.frame_count(), pieces);
    assert!(whole.frame_count() > 18 * 200_000, "{} frames", whole.frame_count());
}
