use super::*;
use blam_sim::tag_files::test_kits::kit;

/// The kit tag at `rel` (its path below `tags`, `/`-separated), with the kit
/// it is read from; `None`, saying so, without that kit.
fn kit_sound(game: GameId, rel: &str) -> Option<(TagKit, TagReference, TagFile)> {
    let kit = kit(game)?;
    let sound = sound_named(&tag_path::from_input(rel));
    let tag = kit.tags().raw(&sound).unwrap_or_else(|error| panic!("{rel}: {error}")).tag.as_ref().clone();
    Some((kit, sound, tag))
}

/// One Halo CE permutation's inline Ogg stream, decoded by itself.
fn ce_inline_ogg_frames(rel: &str, permutation: usize) -> Option<usize> {
    let (_, _, tag) = kit_sound(GameId::HaloCe, rel)?;
    let root = tag.root();
    let ranges = root.block_containing("pitch range").unwrap();
    let permutations = ranges.element(0).unwrap().block_containing("permutation").unwrap();
    let permutation = permutations.element(permutation).unwrap();
    let bytes = permutation.field_ci("samples").and_then(|field| field.as_data()).unwrap();
    let pcm = blam_tags::audio::decode_ogg_vorbis(bytes).expect("the permutation decodes");
    Some(pcm.frame_count())
}

/// A Halo CE Ogg permutation plays for the length its stream states:
/// `bat1_ww`'s seventh piece decoded 448 frames of padding past it, a fade
/// to silence that clicked where the next piece continues the music. The
/// lengths are ffmpeg's decode of the same bytes.
#[test]
fn a_ce_ogg_permutation_plays_for_its_stated_length() {
    if let Some(frames) = ce_inline_ogg_frames("sound/music/battle1_themes/bat1_ww", 6) {
        assert_eq!(frames, 232_960);
    }
}

/// The one Halo CE permutation the Rust Vorbis decoder panics on still
/// plays, through libvorbis, at ffmpeg's length.
#[test]
fn the_ce_ogg_permutation_lewton_cannot_read_still_plays() {
    if let Some(frames) = ce_inline_ogg_frames("sound/music/spooky1/in", 1) {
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

    let recordings = recordings_in(&kit_of(GameId::HaloCe, &tag), &sound_named(THING), None);
    let clip = row_clip(&rows[0], from_tag(&recordings)).unwrap();
    let piece = SAMPLE_RATE * 2;
    let read = tag_samples(&clip).0.read().unwrap();
    assert_eq!(read.pieces, [piece, 2 * piece, 3 * piece]);
    assert_eq!(decoded(&clip).unwrap().frames, 3 * SAMPLE_RATE as u64, "all three pieces play");
    // The length shown is the whole chain's, not the head piece's.
    assert_eq!(rows[0].inline_bytes, 3 * piece);
    let (duration, _) = row_duration(&rows[0], from_tag(&recordings));
    assert!(duration.is_some_and(|secs| (secs - 3.0).abs() < 1e-6), "{duration:?}");
}

#[test]
fn halo2_warthog_large_permutations_are_playable_rows() {
    let Some((kit, sound, tag)) =
        kit_sound(GameId::Halo2, "sound/vehicles/warthog/new_warthog_left/track1/loop")
    else {
        return;
    };
    let rows = sound_permutation_rows_for_game(&tag, None, Some(GameId::Halo2));
    assert_eq!(rows.len(), 10);
    let recordings = recordings_in(&kit, &sound, None);
    for row in &rows {
        let clip = row_clip(row, from_tag(&recordings)).unwrap();
        let bytes = tag_samples(&clip).0.read().unwrap_or_else(|(_, why)| panic!("{}: {why}", row.name)).bytes;
        assert_eq!(bytes.len(), row.inline_bytes);
        let clip = decoded(&clip).unwrap_or_else(|why| panic!("{}: {why}", row.name));
        assert!(clip.frames > 0);
        eprintln!("{}: {} bytes, {} frames", row.name, bytes.len(), clip.frames);
    }
}

/// Halo CE's own chained music: `anfast.sound` is one track in 18 pieces,
/// and was listed as 18 rows, each playing its own fragment.
#[test]
fn a_chained_ce_music_track_plays_whole() {
    let Some((kit, sound, tag)) = kit_sound(GameId::HaloCe, "sound/music/anfast/anfast") else {
        return;
    };
    let rows = sound_permutation_rows_for_game(&tag, None, Some(GameId::HaloCe));
    assert_eq!(rows.len(), 1);
    let recordings = recordings_in(&kit, &sound, None);
    let clip = row_clip(&rows[0], from_tag(&recordings)).unwrap();
    assert_eq!(tag_samples(&clip).0.pieces.len(), 18, "every piece of the track");
    let whole = decoded(&clip).unwrap();
    assert!(whole.frames > 18 * 200_000, "{} frames", whole.frames);
}
