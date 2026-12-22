//! Shared builders for the sound tests: synthetic tags and the player harness.

use super::*;
use crate::app::export::sound_extract::extract_batch;
use blam_audio::media::decode::decode;
use blam_audio::media::{Clip, LibraryConfig, MediaLibrary};
use blam_sim::sound::sound_media::{MediaSource, PlannedMedia, TagSamples};
use blam_sim::tag_files::test_kits::documents;
use std::cell::RefCell;

// The sound player and its row model over synthetic tags.
//
// Characterization, with no kit: a Halo CE sound carries its audio inline,
// so a tag built from the definitions with a few permutations of 16-bit PCM
// is a complete sound — the rows, what they play, the extraction layout and
// the player all work from it alone.

pub(super) const SAMPLE_RATE: usize = 22_050;

/// The name of the sound under test in its kit.
pub(in crate::app::editor::sound) const THING: &str = r"sound\test\thing";

/// The `sound` tag `path` names.
pub(in crate::app::editor::sound) fn sound_named(path: &str) -> TagReference {
    TagReference { group: Some(u32::from_be_bytes(*b"snd!")), path: path.to_owned() }
}

/// A kit whose only tag is `tag`, the sound [`THING`].
pub(in crate::app::editor::sound) fn kit_of(game: GameId, tag: &TagFile) -> TagKit {
    documents(game, vec![(b"snd!", THING, tag.clone())])
}

/// The recordings of `sound`, found here rather than on a worker.
pub(in crate::app::editor::sound) fn recordings_in(
    kit: &TagKit,
    sound: &TagReference,
    language: Option<&str>,
) -> Recordings {
    let definition = kit
        .tags()
        .runtime::<SoundDefinition>(sound, &audition_params(kit.game(), language))
        .unwrap_or_else(|error| panic!("{}: {error}", sound.path));
    Recordings::Ready(definition)
}

/// What a page has of a sound whose audio is in the banks.
static IN_BANKS: Recordings = Recordings::InBanks;

/// Where `rows`, the sound at `rel`'s, play from in the banks beside
/// `tags_root`.
pub(super) fn from_banks<'a>(
    rows: &[SoundPermRow],
    tags_root: &'a Path,
    rel: &'a str,
    language: Option<&'a str>,
) -> RowSource<'a> {
    RowSource {
        place: ClipPlace { kit: None, tags_root: Some(tags_root), language },
        h2: None,
        recordings: &IN_BANKS,
        sound_rel: Some(rel),
        multi_pr: rows_span_multiple_pitch_ranges(rows),
    }
}

/// Where the rows of a sound with its samples in the tag play from.
pub(super) fn from_tag(recordings: &Recordings) -> RowSource<'_> {
    RowSource {
        place: ClipPlace { kit: None, tags_root: None, language: None },
        h2: None,
        recordings,
        sound_rel: None,
        multi_pr: false,
    }
}

/// The recording a clip names.
pub(super) fn planned(source: &ClipSource) -> &PlannedMedia {
    match source {
        ClipSource::Media(planned) => planned,
        ClipSource::Nothing(why) => panic!("nothing to play: {why}"),
        ClipSource::Named { sound, .. } => panic!("{} is still a name", sound.path),
        ClipSource::CampaignEvolved { tag, .. } => panic!("{} is still a name", tag.path),
    }
}

/// The samples in the tag that a clip plays, with its codec, channels and rate.
pub(super) fn tag_samples(source: &ClipSource) -> (&TagSamples, InlineCodec, u16, u32) {
    match &planned(source).media.source {
        MediaSource::InTag { samples, codec, channels, sample_rate, .. } => (samples, *codec, *channels, *sample_rate),
        other => panic!("not in the tag: {other:?}"),
    }
}

/// The channels, rate and samples of the 16-bit WAV file at `path`.
pub(super) fn read_wav(path: &Path) -> (u16, u32, Vec<i16>) {
    let bytes = std::fs::read(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    assert_eq!(&bytes[0..4], b"RIFF", "{}", path.display());
    assert_eq!(&bytes[8..12], b"WAVE", "{}", path.display());
    let samples = bytes[44..].as_chunks::<2>().0.iter().map(|sample| i16::from_le_bytes(*sample)).collect();
    let rate = u32::from_le_bytes([bytes[24], bytes[25], bytes[26], bytes[27]]);
    (u16::from_le_bytes([bytes[22], bytes[23]]), rate, samples)
}

/// A library that decodes in the request itself.
fn library() -> MediaLibrary {
    MediaLibrary::new(LibraryConfig { workers: 0, ..LibraryConfig::default() })
}

/// What a clip decodes to, or why it is silent.
pub(in crate::app::editor::sound) fn decoded(source: &ClipSource) -> Result<Clip, String> {
    match source {
        ClipSource::Media(planned) => decode(planned, &library()).map_err(|(_, why)| why),
        ClipSource::Nothing(why) => Err(why.to_string()),
        ClipSource::Named { sound, .. } => Err(format!("{} is still a name", sound.path)),
        ClipSource::CampaignEvolved { tag, .. } => Err(format!("{} is still a name", tag.path)),
    }
}

/// Write `items` as the extraction worker does, and the status it leaves.
pub(in crate::app::editor::sound) fn extracted(items: Vec<ExtractItem>) -> crate::app::status::Status {
    extract_batch(sound_extract_request(items, "test".to_owned()), &library())
}

pub(super) fn new_tag_for(game: &str, group: &str) -> TagFile {
    TagFile::new(
        crate::core::bundled::locate_definitions_root()
            .join(game)
            .join(format!("{group}.json")),
    )
    .unwrap_or_else(|error| panic!("{game}/{group}.json: {error:?}"))
}

/// The 16-bit sample bytes of permutation `index`: a ramp, so every
/// permutation's bytes differ.
pub(super) fn samples(index: usize, frames: usize) -> Vec<u8> {
    (0..frames)
        .flat_map(|frame| ((frame as i16).wrapping_mul(7).wrapping_add(index as i16)).to_be_bytes())
        .collect()
}

/// A Halo CE sound: one pitch range of `permutations` permutations, each
/// `frames` frames of inline mono PCM, named `perm_{index}`.
pub(super) fn ce_sound(permutations: usize, frames: usize) -> TagFile {
    crate::app::tests::fixture::ce_sound_with_samples(permutations, |index| samples(index, frames))
}

/// Draw the CE sound player for a few frames as the page of the loose tag
/// [`THING`]; see [`run_drawing`].
pub(super) fn run(tag: &TagFile, clicks: &[(&str, usize)]) -> (Vec<String>, VecDeque<SoundRequest>) {
    // A page's kit outlives every frame's context.
    let kit: &'static TagKit = Box::leak(Box::new(kit_of(GameId::HaloCe, tag)));
    run_drawing("haloce_mcc", clicks, &|ui, edit| {
        edit.tags = Some(kit);
        edit.tags_root = Some(Path::new("/kit/tags"));
        edit.tag_key = "file:/kit/tags/sound/test/thing.sound";
        draw_sound_player(ui, tag, edit);
    })
}

/// Draw `draw` for a few frames as `game`; see [`click_and_capture`].
pub(super) fn run_drawing(
    game: &'static str,
    clicks: &[(&str, usize)],
    draw: &dyn Fn(&mut Ui, &mut FieldEditContext<'_>),
) -> (Vec<String>, VecDeque<SoundRequest>) {
    let (texts, queued, _) = click_and_capture(GameId::from_id(game), None, clicks, draw);
    (texts, queued)
}

/// Draw `draw` for a few frames as `game` over `tags_root`, clicking each of
/// `clicks` (the `nth` painted text starting with `text`, top to bottom) in
/// turn, the pointer sliding onto it over three frames first; what the last
/// frame painted, every sound request queued, and the context it drew in.
/// What a page's workers find is waited for before the first click. The one
/// click-and-capture harness of the sound and player tests.
pub(in crate::app::editor::sound) fn click_and_capture(
    game: Option<GameId>,
    tags_root: Option<&std::path::Path>,
    clicks: &[(&str, usize)],
    draw: &dyn Fn(&mut Ui, &mut FieldEditContext<'_>),
) -> (Vec<String>, VecDeque<SoundRequest>, egui::Context) {
    let ctx = egui::Context::default();
    if let Some(root) = tags_root {
        await_sound_languages(&ctx, game, root);
    }
    let page = RefCell::new(String::new());
    let mut queued = VecDeque::new();
    let mut time = 0.0;
    let mut frame = |events: Vec<egui::Event>, queued: &mut VecDeque<SoundRequest>| {
        time += 1.0 / 60.0;
        let output = crate::app::run_ui_test(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1100.0, 900.0),
                )),
                time: Some(time),
                events,
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let mut sinks = EditSinks::default();
                    let mut edit = FieldEditContext::read_only(&mut sinks, "test", "test");
                    edit.game = game;
                    edit.tags_root = tags_root;
                    edit.sound.requests = SoundRequests::new(
                        queued,
                        Some(SoundOwner {
                            kit: crate::app::kits::kit::KitId(1),
                            key: "test".to_owned(),
                        }),
                    );
                    draw(ui, &mut edit);
                    page.replace(edit.tag_key.to_owned());
                });
            },
        );
        output
            .shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) => Some((
                    text.galley.text().to_owned(),
                    text.galley.rect.translate(text.pos.to_vec2()),
                )),
                _ => None,
            })
            .chain(crate::app::editor::sound::player::take_button_marks(&ctx))
            .collect::<Vec<_>>()
    };
    frame(Vec::new(), &mut queued);
    while is_finding_recordings(&ctx, &page.borrow()) {
        std::thread::sleep(std::time::Duration::from_millis(1));
        frame(Vec::new(), &mut queued);
    }
    let mut texts = frame(Vec::new(), &mut queued);
    for &(text, nth) in clicks {
        let mut found: Vec<egui::Rect> = texts
            .iter()
            .filter(|(shown, _)| shown.starts_with(text))
            .map(|(_, rect)| *rect)
            .collect();
        found.sort_by(|a, b| {
            a.top()
                .total_cmp(&b.top())
                .then(a.left().total_cmp(&b.left()))
        });
        let pos = found
            .get(nth)
            .unwrap_or_else(|| panic!("no {nth}th {text:?} in {texts:?}"))
            .center();
        for step in 1..=3 {
            let t = step as f32 / 3.0;
            let from = pos - egui::vec2(30.0, 30.0);
            frame(vec![egui::Event::PointerMoved(from + (pos - from) * t)], &mut queued);
        }
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(vec![button(true)], &mut queued);
        frame(vec![button(false)], &mut queued);
        texts = frame(Vec::new(), &mut queued);
    }
    (texts.into_iter().map(|(text, _)| text).collect(), queued, ctx)
}

pub(super) fn h3_tag(group: &str) -> TagFile {
    new_tag_for("halo3_mcc", group)
}

pub(super) fn add_element(tag: &mut TagFile, path: &str) {
    let mut root = tag.root_mut();
    let mut field = root
        .field_path_mut(path)
        .unwrap_or_else(|| panic!("{path} resolves"));
    field
        .as_block_mut()
        .unwrap_or_else(|| panic!("{path} is a block"))
        .add_element();
}

pub(super) fn set_field(tag: &mut TagFile, path: &str, input: &str) {
    crate::core::document::apply::apply_field_edit(tag, path, input)
        .unwrap_or_else(|error| panic!("{path} = {input}: {error}"));
}
