//! Synthetic loose editing kits for the characterization tests.
//!
//! Real tags, built from this repository's own definitions and written into a
//! temporary `<EK>/tags` folder, then installed as a loose source the way a
//! folder load installs one. The save, close, browser and refactor flows then
//! run against files a test can read back, without any editing kit installed.

use crate::core::format::TagNameIndexExt as _;
use super::*;
use crate::app::references::build_reverse_dependency_index_parallel;
use crate::core::document::apply::{DeferredOps, UndoStep};
use blam_tags::tag_files::tag_fields::{TagFieldData, TagReferenceData};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Held by every test that writes or reads the per-process last-session file
/// or the shared prefs, which all tests in one run share.
pub(in crate::app) static SESSION_FILE: Mutex<()> = Mutex::new(());

pub(in crate::app) fn session_file_lock() -> std::sync::MutexGuard<'static, ()> {
    SESSION_FILE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(in crate::app) fn definition(game: &str, group: &str) -> PathBuf {
    locate_definitions_root()
        .join(game)
        .join(format!("{group}.json"))
}

/// A group's tag, read from its definition rather than spelled out, so a
/// fixture cannot disagree with the schema it was built from.
pub(in crate::app) fn group_tag(game: &str, group: &str) -> u32 {
    let text = fs::read_to_string(definition(game, group)).expect("read the group's definition");
    let value: Value = serde_json::from_str(&text).expect("parse the group's definition");
    let tag = value
        .get("tag")
        .and_then(Value::as_str)
        .expect("the definition names its group tag");
    parse_group_tag(tag).expect("a group tag of at most 4 characters")
}

fn ek_folder(game: &str) -> &'static str {
    use crate::core::game::GameFacts as _;
    GameId::from_id(game)
        .and_then(|game| game.kit_name())
        .unwrap_or_else(|| panic!("no fixture editing kit for {game}"))
}

/// Set a root-level tag reference.
pub(in crate::app) fn set_reference(tag: &mut TagFile, field: &str, group: u32, path: &str) {
    tag.root_mut()
        .field_mut(field)
        .unwrap_or_else(|| panic!("no `{field}` field"))
        .set(TagFieldData::TagReference(TagReferenceData {
            group_tag_and_name: Some((group, path.to_owned())),
        }))
        .unwrap_or_else(|error| panic!("set `{field}`: {error:?}"));
}

/// A root-level tag reference's path, as the tag holds it.
pub(in crate::app) fn reference_of(tag: &TagFile, field: &str) -> Option<String> {
    match tag.root().field_path(field)?.value()? {
        TagFieldData::TagReference(reference) => {
            reference.group_tag_and_name.map(|(_, path)| path)
        }
        _ => None,
    }
}

/// A root-level real's value.
pub(in crate::app) fn real_of(tag: &TagFile, field: &str) -> Option<f32> {
    match tag.root().field_path(field)?.value()? {
        TagFieldData::Real(value) => Some(value),
        _ => None,
    }
}

/// A classic Halo CE tag of `group` with every body field zeroed: the 64-byte
/// header and a body exactly as long as the group's root struct reads.
pub(in crate::app) fn classic_ce_bytes(group: &str) -> Vec<u8> {
    let tag = group_tag("haloce_mcc", group);
    let mut bytes = vec![0u8; 64];
    bytes[36..40].copy_from_slice(&tag.to_be_bytes());
    bytes[56..58].copy_from_slice(&1u16.to_be_bytes());
    bytes[60..64].copy_from_slice(b"blam");
    let layout = || {
        blam_tags::tag_files::tag_group_layout::TagLayout::from_json(definition("haloce_mcc", group))
            .expect("read the CE layout")
    };
    // Sized by the reader itself: a body longer than the layout walks reports
    // how much it consumed.
    let mut probe = bytes.clone();
    probe.extend(std::iter::repeat_n(0u8, 4096));
    let consumed = match blam_tags::tag_files::tag_files_dx9::read_classic_tag_file(&probe, layout()) {
        Err(blam_tags::tag_files::tag_files_dx9::ClassicError::TrailingBytes { consumed, .. }) => consumed,
        other => panic!("sizing a zeroed {group} body: {:?}", other.err()),
    };
    bytes.extend(std::iter::repeat_n(0u8, consumed));
    blam_tags::tag_files::tag_files_dx9::read_classic_tag_file(&bytes, layout()).expect("the zeroed tag reads");
    bytes
}

/// [`classic_ce_bytes`] read back as a loose Halo CE kit reads its tags:
/// `TagFile::new` builds only MCC containers, and a CE tag in one is not
/// read as Halo CE by anything downstream.
pub(in crate::app) fn classic_ce_tag(group: &str) -> TagFile {
    let tag = crate::core::source::read_tag_from_bytes(
        &classic_ce_bytes(group),
        Some(GameId::HaloCe),
        Some(&locate_definitions_root()),
        group_tag("haloce_mcc", group),
    )
    .unwrap_or_else(|error| panic!("a fresh classic {group}: {error:#}"));
    assert_eq!(blam_tags::game::Game::of(&tag), blam_tags::game::Game::Halo1);
    tag
}

/// A temporary folder holding only the tag at `rel` (with its extension)
/// copied from the tags folder `tags`, at the same path, removed on drop:
/// for a test that a tag's references find nothing beside it.
pub(in crate::app) fn lone_tag_kit(tags: &Path, rel: &str) -> crate::core::test_kits::TempDirGuard {
    let guard = crate::core::test_kits::guarded_temp_dir("lone-tag");
    let to = guard.join(rel);
    fs::create_dir_all(to.parent().expect("a tag path has a folder")).unwrap();
    fs::copy(tags.join(rel), &to).unwrap();
    guard
}

/// A fresh context, for calls that only need one to hand.
pub(in crate::app) fn ctx() -> egui::Context {
    egui::Context::default()
}

/// How long a test waits for real worker jobs to land. Generous, because on
/// a loaded machine or a shared CI runner the full suite runs several times
/// slower, and a 30-second budget timed out under load while passing on its
/// own. Not a timing assertion: only a bound on a hang.
pub(in crate::app) const WORKER_WAIT: Duration = Duration::from_secs(180);

/// Apply worker messages as frames would, until `done` holds.
pub(in crate::app) fn pump_until(app: &mut Baboon, what: &str, mut done: impl FnMut(&Baboon) -> bool) {
    let deadline = Instant::now() + WORKER_WAIT;
    let ctx = ctx();
    while !done(app) {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {what}; status: {}",
            app.model.status
        );
        if let Ok(message) = app.rx.recv_timeout(Duration::from_millis(50)) {
            app.apply_worker_message(message, &ctx);
            app.process_worker_messages(&ctx);
        }
    }
}

/// Apply whatever worker messages arrive within `quiet` of each other.
///
/// A best-effort settle only: a message slower than `quiet` arrives after it
/// returns. Never put it before an assertion that something did *not*
/// happen, which would then pass without the work having run; wait on the
/// work's own completion with [`pump_until`] instead.
pub(in crate::app) fn drain_messages(app: &mut Baboon, quiet: Duration) {
    let ctx = ctx();
    while let Ok(message) = app.rx.recv_timeout(quiet) {
        app.apply_worker_message(message, &ctx);
        app.process_worker_messages(&ctx);
    }
}

/// A temporary `<EK>/tags` folder for one game, removed on drop.
pub(in crate::app) struct LooseKit {
    pub(in crate::app) base: PathBuf,
    pub(in crate::app) root: PathBuf,
    pub(in crate::app) game: &'static str,
    /// The game's group names, read once: every key, scan and open needs
    /// them, and each read parsed the definitions' metadata file again.
    names: TagNameIndex,
}

impl LooseKit {
    pub(in crate::app) fn new(name: &str, game: &'static str) -> Self {
        // Canonical, so a key made from this path agrees with one made from
        // its canonical form (the temp dir is `/var` -> `/private/var` on
        // macOS); a real kit's root has no such alias. Nor a verbatim `\\?\`
        // prefix, which canonicalizing gives on Windows and which resolves `.`
        // and `..` as a typed root never does.
        let base = crate::core::tag_key::without_verbatim_prefix(
            &fs::canonicalize(crate::core::test_kits::unique_temp_dir(name)).unwrap(),
        );
        let root = base.join(ek_folder(game)).join("tags");
        fs::create_dir_all(&root).unwrap();
        let names = TagNameIndex::load_game(&locate_definitions_root(), GameId::from_id(game).unwrap())
            .expect("load group names");
        Self { base, root, game, names }
    }

    /// The kit's game.
    pub(in crate::app) fn game_id(&self) -> GameId {
        GameId::from_id(self.game).expect("a fixture kit's game is known")
    }

    /// The file a tag path names in this kit: `objects\props\crate.model`.
    pub(in crate::app) fn path(&self, tag_path: &str) -> PathBuf {
        self.root.join(tag_path::to_relative(tag_path))
    }

    pub(in crate::app) fn names(&self) -> TagNameIndex {
        self.names.clone()
    }

    /// Write an MCC tag of `group` at `rel` (no extension), shaped by `edit`.
    pub(in crate::app) fn write_mcc(
        &self,
        rel: &str,
        group: &str,
        edit: impl FnOnce(&mut TagFile),
    ) -> PathBuf {
        let mut tag = TagFile::new(definition(self.game, group))
            .unwrap_or_else(|error| panic!("build a {group}: {error}"));
        edit(&mut tag);
        let path = self.path(&format!("{rel}.{group}"));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        tag.write(&path).unwrap();
        path
    }

    /// Write `tag` at `rel_with_extension`, as it serializes.
    pub(in crate::app) fn write_tag(&self, rel_with_extension: &str, tag: &TagFile) -> PathBuf {
        let path = self.path(rel_with_extension);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, tag.write_to_bytes().expect("serialize the tag")).unwrap();
        path
    }

    /// The loose-folder source this kit is.
    pub(in crate::app) fn tag_source(&self) -> TagSource {
        TagSource::LooseFolder {
            root: self.root.clone(),
            game: Some(self.game_id()),
            definitions_root: locate_definitions_root(),
        }
    }

    /// Write a zeroed classic Halo CE tag of `group` at `rel`.
    pub(in crate::app) fn write_classic_ce(&self, rel: &str, group: &str) -> PathBuf {
        assert_eq!(self.game, "haloce_mcc");
        let path = self.path(&format!("{rel}.{group}"));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, classic_ce_bytes(group)).unwrap();
        path
    }

    pub(in crate::app) fn entries(&self) -> Vec<TagEntry> {
        crate::core::source::scan_folder_subtree_entries(&self.root, Path::new(""), &self.names())
            .expect("scan the fixture")
    }

    /// The key the folder scan gives the tag at `rel_with_extension`.
    pub(in crate::app) fn key(&self, rel_with_extension: &str) -> String {
        loose_file_entry(&self.root, &self.path(rel_with_extension), &self.names())
            .unwrap()
            .unwrap_or_else(|| panic!("{rel_with_extension} does not probe as a tag"))
            .key
    }

    /// The source a completed folder load of this kit would hand over.
    pub(in crate::app) fn source(&self) -> LoadedSourceData {
        LoadedSourceData {
            tree: crate::core::source::build_folder_directory_tree(&self.root).unwrap(),
            ..LoadedSourceData::for_entries(
                "fixture",
                self.tag_source(),
                Some(self.game_id()),
                self.names(),
                self.entries(),
            )
        }
    }

    pub(in crate::app) fn install(&self, app: &mut Baboon) {
        app.install_loaded_source(self.source());
    }

    /// Open the tag at `rel_with_extension` and wait for its document.
    pub(in crate::app) fn open(&self, app: &mut Baboon, rel_with_extension: &str) -> String {
        let key = self.key(rel_with_extension);
        app.select_entry(key.clone(), &ctx());
        pump_until(app, &format!("{rel_with_extension} to load"), |app| {
            app.model.kits[app.model.active].parsed_tags.contains_key(&key)
        });
        key
    }
}

impl LooseKit {
    /// Open the tag at `rel_with_extension` as a document `holder` holds,
    /// with no tab, as a Material Editor opens a shader, and wait for it.
    pub(in crate::app) fn hold(&self, app: &mut Baboon, rel_with_extension: &str, holder: &str) -> String {
        let key = self.key(rel_with_extension);
        let active = app.model.active;
        app.model.kits[active].hold_document(&key, holder);
        app.load_tag_in(active, key.clone(), &ctx(), false);
        pump_until(app, &format!("{rel_with_extension} to load as a held document"), |app| {
            app.model.kits[app.model.active].parsed_tags.contains_key(&key)
        });
        key
    }
}

impl Drop for LooseKit {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

/// Edit one field of an open document through the editor's own entry point,
/// as one undo step.
pub(in crate::app) fn edit_field(app: &mut Baboon, key: &str, path: &str, input: &str) {
    let ops = DeferredOps {
        pending: vec![PendingFieldEdit {
            path: path.to_owned(),
            input: input.to_owned(),
        }],
        ..DeferredOps::default()
    };
    let active = app.model.active;
    let applied = app
        .apply_doc_ops(active, key, "Edit", ops, UndoStep::Own)
        .expect("the document is open");
    for outcome in &applied.outcomes {
        assert!(outcome.result.is_ok(), "edit {path}: {:?}", outcome.result);
    }
}

pub(in crate::app) fn app() -> Baboon {
    Baboon::for_test()
}

impl LooseKit {
    /// The reference index a full build over this kit makes.
    pub(in crate::app) fn index(&self) -> ReverseDependencyIndex {
        build_reverse_dependency_index_parallel(&self.tag_source(), &self.entries(), |_| {}).0
    }

    /// [`Self::install`], with the reference index already built.
    pub(in crate::app) fn install_indexed(&self, app: &mut Baboon) {
        let mut source = self.source();
        source.reverse_dependencies = Some(std::sync::Arc::new(self.index()));
        app.install_loaded_source(source);
    }
}

/// A press (`pressed`) or release of `button` at `pos`, with no modifiers:
/// the event every pointer test builds.
pub(in crate::app) fn pointer_button(
    pos: egui::Pos2,
    button: egui::PointerButton,
    pressed: bool,
) -> egui::Event {
    egui::Event::PointerButton { pos, button, pressed, modifiers: egui::Modifiers::NONE }
}

/// A primary-button press or release at `pos`.
pub(in crate::app) fn primary(pos: egui::Pos2, pressed: bool) -> egui::Event {
    pointer_button(pos, egui::PointerButton::Primary, pressed)
}

/// The pointer sliding from `from` to `to` over `steps` frames, one move a
/// frame and the last on `to`: egui only sees a widget hovered once the
/// pointer has arrived over it on an earlier frame than the press.
pub(in crate::app) fn slide(from: egui::Pos2, to: egui::Pos2, steps: usize) -> Vec<Vec<egui::Event>> {
    (1..=steps)
        .map(|step| vec![egui::Event::PointerMoved(from.lerp(to, step as f32 / steps as f32))])
        .collect()
}

/// A toggle widget drawn alone, frame after frame, on a fresh context: what
/// a parity test drives a themed widget and the native one it stands in
/// for through, the same input to each, to compare what they did.
pub(in crate::app) struct ToggleProbe<D> {
    ctx: egui::Context,
    draw: D,
    /// The value the widget edits.
    pub(in crate::app) value: bool,
    time: f64,
}

impl<D: FnMut(&mut egui::Ui, &mut bool) -> egui::Response> ToggleProbe<D> {
    /// A probe drawing with `draw`, the value false, on a context configured
    /// as the app's is.
    pub(in crate::app) fn new(draw: D) -> Self {
        let ctx = egui::Context::default();
        Baboon::configure_context(&ctx);
        Self { ctx, draw, value: false, time: 0.0 }
    }

    /// One frame with `events`, a tenth of a second after the last: the
    /// widget's response.
    pub(in crate::app) fn frame(&mut self, events: Vec<egui::Event>) -> egui::Response {
        let Self { ctx, draw, value, time } = self;
        let mut response = None;
        let _ = crate::app::run_ui_test(ctx, screen(events, *time), |ui| {
            response = Some(draw(ui, value));
        });
        *time += 0.1;
        response.expect("the widget was drawn")
    }

    /// Move to `at` and press there, then release next frame: the release
    /// frame's response.
    pub(in crate::app) fn click(&mut self, at: egui::Pos2) -> egui::Response {
        self.frame(vec![egui::Event::PointerMoved(at), primary(at, true)]);
        self.frame(vec![primary(at, false)])
    }

    /// Focus `id`, then press and release Space: whether either frame
    /// changed the value.
    pub(in crate::app) fn space(&mut self, id: egui::Id) -> bool {
        self.ctx.memory_mut(|memory| memory.request_focus(id));
        let mut changed = false;
        for pressed in [true, false] {
            changed |= self
                .frame(vec![egui::Event::Key {
                    key: egui::Key::Space,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }])
                .changed();
        }
        changed
    }
}

/// Input for one frame on a 1000x800 screen at `time`.
pub(in crate::app) fn screen(events: Vec<egui::Event>, time: f64) -> egui::RawInput {
    egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1000.0, 800.0),
        )),
        time: Some(time),
        events,
        ..Default::default()
    }
}

/// How long egui may wait before the next frame, once `before_frame` has
/// been applied just ahead of one drawn by `draw`. Frames run on an advancing
/// clock first, so egui's own start-up repaints and the scrollbars fading in
/// have settled.
pub(in crate::app) fn repaint_delay_after(
    app: &mut Baboon,
    draw: impl Fn(&mut Baboon, &mut egui::Ui),
    before_frame: impl FnOnce(&mut Baboon),
) -> Duration {
    let ctx = ctx();
    Baboon::configure_context(&ctx);
    let frame = |app: &mut Baboon, number: u32| {
        let input = screen(Vec::new(), f64::from(number) / 60.0);
        let output = crate::app::run_ui_test(&ctx, input, |ui| draw(app, ui));
        output.viewport_output[&egui::ViewportId::ROOT].repaint_delay
    };
    for number in 0..30 {
        frame(app, number);
    }
    before_frame(app);
    frame(app, 30)
}

/// Draws the save prompt frame after frame, with an advancing clock.
pub(in crate::app) struct PromptDriver {
    pub(in crate::app) ctx: egui::Context,
    pub(in crate::app) time: f64,
    /// Every command the frames sent the root viewport.
    pub(in crate::app) commands: Vec<egui::ViewportCommand>,
}

impl PromptDriver {
    pub(in crate::app) fn new() -> Self {
        Self::on(egui::Context::default(), 1.0)
    }

    pub(in crate::app) fn on(ctx: egui::Context, time: f64) -> Self {
        Self {
            ctx,
            time,
            commands: Vec::new(),
        }
    }

    pub(in crate::app) fn frame(
        &mut self,
        app: &mut Baboon,
        events: Vec<egui::Event>,
    ) -> Vec<(String, egui::Rect)> {
        self.time += 0.1;
        let output = crate::app::run_ui_test(&self.ctx, screen(events, self.time), |ui| {
            app.dialogs.draw(&cx!(app, ui.ctx()), &app_reads!(app));
            // What the prompt answered runs once drawing is over, inside the
            // same pass as in a frame, so a close it re-issues is in this
            // pass's output.
            app.apply_commands(ui.ctx());
        });
        self.commands.extend(root_commands(&output));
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
            .collect()
    }

    /// Where the button labelled exactly `label` is drawn now.
    pub(in crate::app) fn find(
        &mut self,
        app: &mut Baboon,
        label: &str,
        events: Vec<egui::Event>,
    ) -> egui::Pos2 {
        let labels = self.frame(app, events);
        labels
            .iter()
            .find(|(text, _)| text == label)
            .unwrap_or_else(|| panic!("no `{label}` button drawn; drew {labels:?}"))
            .1
            .center()
    }

    /// Click the prompt button labelled exactly `label`: slide onto it over a
    /// few frames, press, release.
    pub(in crate::app) fn click(&mut self, app: &mut Baboon, label: &str) {
        // A window lays itself out unseen on its first frame.
        self.frame(app, Vec::new());
        let mut pos = self.find(app, label, Vec::new());
        for step in [3.0, 2.0, 1.0, 0.0] {
            let at = pos + egui::vec2(step, 0.0);
            pos = self.find(app, label, vec![egui::Event::PointerMoved(at)]);
        }
        self.frame(app, vec![primary(pos, true)]);
        self.frame(app, vec![primary(pos, false)]);
    }
}

/// The commands a frame sent the root viewport.
pub(in crate::app) fn root_commands(output: &egui::FullOutput) -> Vec<egui::ViewportCommand> {
    output
        .viewport_output
        .get(&egui::ViewportId::ROOT)
        .map(|viewport| viewport.commands.clone())
        .unwrap_or_default()
}
