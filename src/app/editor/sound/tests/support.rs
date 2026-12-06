//! Shared builders for the sound tests: synthetic tags and the player harness.

use super::*;

// The sound player and its row model over synthetic tags.
//
// Characterization, with no kit: a Halo CE sound carries its audio inline,
// so a tag built from the definitions with a few permutations of 16-bit PCM
// is a complete sound — the rows, the play actions, the extraction layout
// and the player all work from it alone.

pub(super) const SAMPLE_RATE: usize = 22_050;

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

/// Draw the CE sound player for a few frames; see [`run_drawing`].
pub(super) fn run(tag: &TagFile, clicks: &[(&str, usize)]) -> (Vec<String>, VecDeque<SoundRequest>) {
    run_drawing("haloce_mcc", clicks, &|ui, edit| draw_sound_player(ui, tag, edit))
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
/// The one click-and-capture harness of the sound and player tests.
pub(in crate::app::editor::sound) fn click_and_capture(
    game: Option<GameId>,
    tags_root: Option<&std::path::Path>,
    clicks: &[(&str, usize)],
    draw: &dyn Fn(&mut Ui, &mut FieldEditContext<'_>),
) -> (Vec<String>, VecDeque<SoundRequest>, egui::Context) {
    let ctx = egui::Context::default();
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
                    edit.sound_play_request = SoundRequests::new(
                        queued,
                        Some(SoundOwner {
                            kit: crate::app::kits::kit::KitId(1),
                            key: "test".to_owned(),
                        }),
                    );
                    draw(ui, &mut edit);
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
