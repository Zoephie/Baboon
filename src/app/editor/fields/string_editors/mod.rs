//! The kit tools' string editors: a menu of the values a `string_id` field
//! expects, on a button beside its box, and the shared error style while its value
//! isn't one of them. Drawn as Foundation's `TagFieldElementWithMenuPanel`
//! draws them, with buttons beside the box and the type label after them. blam-tags'
//! `string_editor` builds the menus, from the edited tag and the others it
//! leads to (the globals tag, a referenced object, the scenario a resource tag
//! belongs to).
//!
//! No row reads a tag. It asks [`MenuCache`] for what was made for its field
//! and draws a plain box while there is nothing yet; once a pane has drawn,
//! [`Baboon::make_wanted_menus`] has a worker make what its rows asked for.
//! What was made keeps the list of the tags it was read from, and is made
//! again when one of them changes ([`Baboon::menus_changed`]).

use super::*;
mod string_references;
use crate::app::documents::changes::ChangeBatch;
use crate::app::editor::hud_messages::{self, HudMessageUsage};
use crate::app::editor::string_picker;
use crate::app::kits::{Kit, KitStamp};
use crate::app::shell::WorkerMessage;
use crate::app::shell::worker::panic_text;
use crate::app::ui_kit::frame_pass;
use crate::core::source::store::{tag_file_name, tag_key};
use blam_sim::tag_files::{TagKit, Tags};
use blam_tags::string_editor::{Context as EditorContext, Menu, StringEditors, StringReferenceList};
use blam_tags::tag_files::TagFileName;
use blam_tags::{ChangedParts, StoreId, TagChange, TagKey, TagReadList, TagVersion};
use std::cell::RefCell;

const SCENARIO: u32 = u32::from_be_bytes(*b"scnr");

/// The tag a pane draws, as string editors need it.
#[derive(Clone, Copy)]
pub(in crate::app) struct EditedTag<'a> {
    pub(in crate::app) entry: &'a TagEntry,
    /// `EditorCaches::menus` of the pane's kit.
    pub(in crate::app) menus: &'a MenuCache,
}

/// The game's string editors, read once per definitions folder and game.
/// `None` when the definitions can't be read.
pub(in crate::app) fn string_editors(definitions_root: Option<&Path>, game: Option<GameId>) -> Option<Arc<StringEditors>> {
    static CACHE: crate::core::game_cache::DefinitionsCache<Option<Arc<StringEditors>>> =
        crate::core::game_cache::DefinitionsCache::new();
    let game = game?;
    CACHE.get(definitions_root, game, |root| match StringEditors::load(root.join(game.as_str())) {
        Ok(editors) => Some(Arc::new(editors)),
        Err(error) => {
            eprintln!("string editors for {}: {error}", game.as_str());
            None
        }
    })
}

/// Whether the string list being drawn is one the HUD takes its messages
/// from. `None` until that is known.
pub(in crate::app) fn is_hud_message_list(ctx: &egui::Context, edit: &FieldEditContext<'_>) -> Option<bool> {
    string_references::is_hud_message_list(ctx, edit)
}

/// The string editor of the field at `path`, with the game's editors.
pub(in crate::app) fn field_string_editor(edit: &FieldEditContext<'_>, path: &str) -> Option<(Arc<StringEditors>, String)> {
    let root = edit.root?;
    let editors = edit.string_editors()?;
    let editor = editors.editor_at(root, path)?.to_owned();
    Some((editors, editor))
}

/// How many menus are kept: one per string-editor field drawn lately, and
/// each open HUD message list's usage.
const KEPT_MENUS: usize = 512;
/// How many string-reference lists are kept: one per tag and editor drawn
/// lately.
const KEPT_LISTS: usize = 64;

/// What was asked. `tag`: the document's key; `editor`: the string editor's
/// name ([`StringEditors`]), `path`: the field's.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(in crate::app) enum MenuKey {
    Menu { tag: String, path: String, editor: String },
    /// The rules of a string list start at the globals, never at the field, so
    /// one list serves all fields of a tag: `path` is empty.
    References { tag: String, path: String, editor: String },
    HudUsage { tag: String },
}

impl MenuKey {
    fn tag(&self) -> &str {
        match self {
            Self::Menu { tag, .. } | Self::References { tag, .. } | Self::HudUsage { tag } => tag,
        }
    }

    fn is_list(&self) -> bool {
        match self {
            Self::References { .. } => true,
            Self::Menu { .. } | Self::HudUsage { .. } => false,
        }
    }
}

/// What came of it. A menu that could not be made is an empty `Menu` with its
/// `note`.
#[derive(Clone)]
pub(in crate::app) enum MenuMade {
    Menu(Arc<Menu>),
    References(Arc<StringReferenceList>),
    HudUsage(HudMessageUsage),
}

impl MenuMade {
    /// What stands for `key` when making it failed: nothing that marks a
    /// value wrong or locks a list.
    fn failed(key: &MenuKey, error: &str) -> Self {
        match key {
            MenuKey::Menu { .. } => Self::Menu(Arc::new(Menu { note: Some(error.to_owned()), ..Menu::default() })),
            MenuKey::References { .. } => Self::References(Arc::new(StringReferenceList::unavailable(error))),
            MenuKey::HudUsage { .. } => Self::HudUsage(HudMessageUsage::Unknown),
        }
    }
}

/// What [`WorkerMessage::MenuBuilt`] carries.
pub(in crate::app) struct MenuAnswer {
    pub(in crate::app) key: MenuKey,
    pub(in crate::app) made: MenuMade,
    /// The tags it was made from, the edited one too where the editor reads
    /// it ([`StringEditors::reads_edited_tag`]).
    pub(in crate::app) reads: TagReadList,
}

/// What a row has to draw with.
pub(in crate::app) enum MenuState<T> {
    Ready(Arc<T>),
    /// Drawn as a box without the red mark; the button keeps its width.
    Loading,
}

/// A menu, a reference list or a HUD usage being made, or made, with what it
/// was made from. In `EditorCaches::menus`; at most [`KEPT_MENUS`] menus and
/// [`KEPT_LISTS`] lists, least recently drawn out first.
///
/// Rows ask while they are drawn, through a shared reference, so what is held
/// is behind a cell.
#[derive(Default)]
pub(in crate::app) struct MenuCache(RefCell<Held>);

#[derive(Default)]
struct Held {
    made: HashMap<MenuKey, HeldMenu>,
    /// Asked for and not on its way yet, in the order it was asked for.
    wanted: Vec<MenuKey>,
    /// On its way, and whether the kit moved on ([`Basis`]) since it was
    /// started.
    running: HashMap<MenuKey, RunningMenu>,
    /// Changes published while something is on its way: only the answer tells
    /// which of them it has seen.
    waiting: Vec<TagChange>,
    /// The latest pass something was asked in.
    pass: u64,
    /// How many answers came in: the order among those last drawn together.
    landed: u64,
    basis: Option<Basis>,
}

struct RunningMenu {
    generation: Option<u64>,
    first_change: usize,
    stale: bool,
}

struct HeldMenu {
    made: MenuMade,
    reads: TagReadList,
    /// Something it was made from is another version by now. It stays up until
    /// the next one is made.
    stale: bool,
    /// The pass it was last drawn in, and its number.
    drawn: u64,
    number: u64,
}

/// What makes everything here out of date, whatever tags it read.
#[derive(PartialEq, Eq)]
struct Basis {
    store: StoreId,
    /// Moves when the kit's entries come or go.
    generation: u64,
    /// The reference index is there: a resource tag's scenario is found
    /// through it.
    indexed: bool,
    /// The open tags that may refer to a HUD message list.
    hud_documents: Vec<u64>,
}

impl Basis {
    fn of(kit: &Kit, source: &LoadedSourceData) -> Self {
        Self {
            store: source.tags.store().id(),
            generation: kit.generation,
            indexed: source.reverse_dependencies.is_some(),
            hud_documents: hud_messages::open_referrers(kit),
        }
    }
}

impl MenuCache {
    /// What was made for `key`, drawn in `pass`. Asks for it to be made if it
    /// never was, or is out of date.
    fn ask(&self, key: MenuKey, pass: u64) -> Option<MenuMade> {
        let held = &mut *self.0.borrow_mut();
        held.pass = held.pass.max(pass);
        let known = held.made.get_mut(&key).map(|menu| {
            menu.drawn = pass;
            (menu.made.clone(), menu.stale)
        });
        if known.as_ref().is_none_or(|(_, stale)| *stale) && !held.running.contains_key(&key) && !held.wanted.contains(&key) {
            held.wanted.push(key);
        }
        known.map(|(made, _)| made)
    }

    /// The usage of the HUD message list `tag` for a pane that shows it.
    pub(in crate::app::editor) fn shown_hud_usage(&self, ctx: &egui::Context, tag: &str) -> HudMessageUsage {
        match self.ask(MenuKey::HudUsage { tag: tag.to_owned() }, frame_pass(ctx)) {
            Some(MenuMade::HudUsage(usage)) => usage,
            Some(MenuMade::Menu(_) | MenuMade::References(_)) | None => HudMessageUsage::Unknown,
        }
    }

    /// The same as last worked out, without asking for it.
    pub(in crate::app::editor) fn hud_usage(&self, tag: &str) -> HudMessageUsage {
        match self.0.borrow().made.get(&MenuKey::HudUsage { tag: tag.to_owned() }).map(|menu| &menu.made) {
            Some(MenuMade::HudUsage(usage)) => *usage,
            Some(MenuMade::Menu(_) | MenuMade::References(_)) | None => HudMessageUsage::Unknown,
        }
    }

    pub(in crate::app::editor) fn hud_usage_is_stale(&self, tag: &str) -> bool {
        self.0.borrow().made.get(&MenuKey::HudUsage { tag: tag.to_owned() }).is_some_and(|menu| menu.stale)
    }

    /// Notes what the kit is now. Returns whether something held is out of
    /// date by it, which the next draw has to ask for.
    fn rebase(&self, basis: Basis) -> bool {
        let held = &mut *self.0.borrow_mut();
        if held.basis.as_ref() == Some(&basis) {
            return false;
        }
        let all = held.basis.as_ref().is_some_and(|before| {
            before.store != basis.store || before.generation != basis.generation || before.indexed != basis.indexed
        });
        if held.basis.replace(basis).is_none() {
            return false;
        }
        let concerns = |key: &MenuKey| all || matches!(key, MenuKey::HudUsage { .. });
        for (_, running) in held.running.iter_mut().filter(|(key, _)| concerns(key)) {
            running.stale = true;
        }
        let mut any = false;
        for (_, menu) in held.made.iter_mut().filter(|(key, _)| concerns(key)) {
            any |= !std::mem::replace(&mut menu.stale, true);
        }
        any
    }

    fn take_wanted(&self) -> Vec<MenuKey> {
        std::mem::take(&mut self.0.borrow_mut().wanted)
    }

    fn note_running<'k>(&self, keys: impl Iterator<Item = &'k MenuKey>, generation: Option<u64>) {
        let held = &mut *self.0.borrow_mut();
        let first_change = held.waiting.len();
        held.running.extend(keys.map(|key| (key.clone(), RunningMenu { generation, first_change, stale: false })));
    }

    /// Takes in what was published: what read a changed tag is out of date.
    fn note_changes(&self, changes: &[TagChange]) {
        let held = &mut *self.0.borrow_mut();
        if !held.running.is_empty() {
            held.waiting.extend_from_slice(changes);
        }
        for menu in held.made.values_mut() {
            for change in changes {
                menu.stale |= is_news(&mut menu.reads, change);
            }
        }
    }

    /// Holds what a worker made.
    fn land(&self, answer: MenuAnswer, generation: Option<u64>) {
        let MenuAnswer { key, made, mut reads } = answer;
        let held = &mut *self.0.borrow_mut();
        if held.running.get(&key).is_none_or(|running| running.generation != generation) {
            return;
        }
        let Some(running) = held.running.remove(&key) else { return };
        let mut stale = running.stale;
        for change in &held.waiting[running.first_change..] {
            stale |= is_news(&mut reads, change);
        }
        if held.running.is_empty() {
            held.waiting.clear();
        }
        if stale {
            if let Some(menu) = held.made.get_mut(&key) {
                menu.stale = true;
            }
            return;
        }
        let drawn = held.made.get(&key).map_or(held.pass, |menu| menu.drawn);
        held.landed += 1;
        held.made.insert(key, HeldMenu { made, reads, stale, drawn, number: held.landed });
        held.make_room();
    }

    /// Makes what was asked for of `doc` at once, as a worker would.
    #[cfg(test)]
    fn make_now(&self, source: &LoadedSourceData, entry: &TagEntry, doc: &TagDocument) {
        let edited = Arc::new(EditedDocument::new(source, entry, doc).expect("a game with string editors"));
        for key in self.take_wanted() {
            let order = MenuOrder::of_field(key, &source.tags, &edited).expect("asked for by a field's row");
            self.note_running(std::iter::once(&order.key), None);
            self.land(order.answer(), None);
        }
    }
}

impl Held {
    /// Lets the least recently drawn go. What is on screen stays, however
    /// much it is: its rows would ask for it again every frame.
    fn make_room(&mut self) {
        for (lists, kept) in [(false, KEPT_MENUS), (true, KEPT_LISTS)] {
            let of_kind = |key: &MenuKey| key.is_list() == lists;
            while self.made.keys().filter(|key| of_kind(key)).count() > kept {
                let oldest = self
                    .made
                    .iter()
                    .filter(|(key, menu)| of_kind(key) && menu.drawn + 1 < self.pass)
                    .min_by_key(|(_, menu)| (menu.drawn, menu.number))
                    .map(|(key, _)| key.clone());
                let Some(oldest) = oldest else { break };
                self.made.remove(&oldest);
            }
        }
    }
}

/// Whether `change` makes what was made from `reads` out of date. The same
/// content under a new version (a save) is noted in `reads` and is none, unless
/// what was read is an older content; a value still being dragged waits for the
/// change that ends it.
fn is_news(reads: &mut TagReadList, change: &TagChange) -> bool {
    let Some(read) = reads.get(&change.tag).filter(|read| !read.same(&change.to)) else {
        return false;
    };
    if change.parts == ChangedParts::Nothing && read.same(&change.from) {
        reads.set(&change.tag, change.to.clone());
        return false;
    }
    change.settled
}

/// The document a pane draws, as it was when its rows asked for something.
struct EditedDocument {
    name: TagFileName,
    key: TagKey,
    tag: Arc<TagFile>,
    version: TagVersion,
    editors: Arc<StringEditors>,
    /// The scenarios that reference the tag, from the kit's reference index.
    scenarios: Vec<TagFileName>,
}

impl EditedDocument {
    fn new(source: &LoadedSourceData, entry: &TagEntry, doc: &TagDocument) -> Option<Self> {
        let editors = string_editors(source.source.definitions_root(), source.game)?;
        let name = tag_file_name(&source.source, entry);
        let scenarios = source.reverse_dependencies.as_ref().map_or_else(Vec::new, |index| {
            index
                .dependents_for(entry.group_tag, &name.name)
                .iter()
                .filter_map(|key| source.entry_for_key(key))
                .filter(|referrer| referrer.group_tag == SCENARIO)
                .map(|referrer| tag_file_name(&source.source, referrer))
                .collect()
        });
        let (tag, _) = doc.share();
        Some(Self { key: tag_key(&source.tags, entry), name, tag, version: doc.version(), editors, scenarios })
    }
}

/// One thing to make, with everything only the UI thread can look up.
struct MenuOrder {
    key: MenuKey,
    tags: TagKit,
    make: Box<dyn FnOnce(&Tags) -> MenuMade + Send>,
    /// The edited tag, where what is made depends on what is in it.
    edited: Option<(TagKey, TagVersion)>,
}

impl MenuOrder {
    /// The menu or the list a string editor makes for a field of `edited`.
    fn of_field(key: MenuKey, tags: &TagKit, edited: &Arc<EditedDocument>) -> Option<Self> {
        let (path, editor) = match &key {
            MenuKey::Menu { path, editor, .. } | MenuKey::References { path, editor, .. } => (path.clone(), editor.clone()),
            MenuKey::HudUsage { .. } => return None,
        };
        let reads_it = edited.editors.reads_edited_tag(&editor);
        let depends_on = reads_it.then(|| (edited.key.clone(), edited.version.clone()));
        let (is_list, edited) = (key.is_list(), Arc::clone(edited));
        let make = move |tags: &Tags| {
            if is_list {
                MenuMade::References(Arc::new(string_references::make_list(tags, &edited, &editor, &path)))
            } else {
                MenuMade::Menu(Arc::new(make_menu(tags, &edited, &editor, &path)))
            }
        };
        Some(Self { key, tags: tags.clone(), make: Box::new(make), edited: depends_on })
    }

    fn of_usage(key: MenuKey, tags: &TagKit, usage: hud_messages::UsageOrder) -> Self {
        Self { key, tags: tags.clone(), make: Box::new(move |tags| MenuMade::HudUsage(usage.work_out(tags))), edited: None }
    }

    /// Makes it. Worker threads only. A crash in one is that one's answer: the
    /// others of the same job still come.
    fn answer(self) -> MenuAnswer {
        let Self { key, tags, make, edited } = self;
        let tags = tags.tags();
        let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| make(&tags)))
            .unwrap_or_else(|panic| MenuMade::failed(&key, &panic_text(panic.as_ref())));
        let mut reads = tags.finish();
        if let Some((tag, version)) = edited {
            reads.set(&tag, version);
        }
        MenuAnswer { key, made, reads }
    }
}

fn make_menu(tags: &Tags, edited: &EditedDocument, editor: &str, path: &str) -> Menu {
    let context = EditorContext { tag: &edited.tag, tag_path: &edited.name.name, field_path: path };
    edited.editors.menu(editor, &context, &EditorTags { tags, scenarios: &edited.scenarios })
}

/// The other tags a string editor reads, as one job sees them: open documents
/// with their unsaved edits.
struct EditorTags<'a> {
    tags: &'a Tags,
    scenarios: &'a [TagFileName],
}

impl blam_tags::string_editor::TagSource for EditorTags<'_> {
    fn tag(&self, group: u32, path: &str) -> Option<Arc<TagFile>> {
        self.tags.raw((group, path.trim_end_matches('\0'))).ok().map(|read| read.tag)
    }

    /// The scenario that references the tag, from the kit's reference
    /// index; failing that, the one scenario beside it (or beside its
    /// `resources` folder), as a level folder lays them out.
    fn owning_scenario(&self, group: u32, path: &str) -> Option<Arc<TagFile>> {
        if let Some(scenario) = self.scenarios.iter().find_map(|name| self.tags.raw(name).ok()) {
            return Some(scenario.tag);
        }
        let backend = self.tags.kit().store().backend();
        let extension = self.tags.group_name(SCENARIO)?;
        let file = backend.tag_file_path(&TagFileName::new(group, &*self.tags.group_name(group)?, path))?;
        let mut folder = file.parent()?;
        if folder.file_name().is_some_and(|name| name.eq_ignore_ascii_case("resources")) {
            folder = folder.parent()?;
        }
        let scenarios: Vec<PathBuf> = std::fs::read_dir(folder)
            .ok()?
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|path| path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case(&*extension)))
            .collect();
        let stem = file.file_stem()?.to_string_lossy().to_ascii_lowercase();
        let chosen = match scenarios.as_slice() {
            [only] => only,
            many => scenario_for_resource(&stem, many)?,
        };
        Some(self.tags.raw(&backend.tag_file_name_from_path(chosen)?).ok()?.tag)
    }
}

/// Of the scenarios in a level folder, the one a resource tag named `stem`
/// (lowercase) belongs to: the scenario whose name begins it, the longest
/// when several do, so `test_b_scenery` goes to `test_b`, not `test`. The
/// folder's listing comes in no particular order, so the answer can't depend
/// on it.
fn scenario_for_resource<'a>(stem: &str, scenarios: &'a [PathBuf]) -> Option<&'a PathBuf> {
    scenarios
        .iter()
        .filter_map(|path| {
            let name = path.file_stem()?.to_string_lossy().to_ascii_lowercase();
            stem.starts_with(&name).then_some((name.len(), path))
        })
        .max_by(|(a_len, a), (b_len, b)| a_len.cmp(b_len).then_with(|| b.cmp(a)))
        .map(|(_, path)| path)
}

impl Baboon {
    /// Has a worker make what the rows of kit `kit_index` asked for and nobody
    /// has made yet. Called after a pane of the kit has drawn.
    pub(in crate::app) fn make_wanted_menus(&self, kit_index: usize) {
        let Some((stamp, mut orders)) = self.wanted_menus(kit_index) else { return };
        let Some(last) = orders.pop() else { return };
        let built = move |answer| WorkerMessage::MenuBuilt { stamp, answer: Box::new(answer) };
        let (tx, ctx) = (self.tx.clone(), self.egui_ctx.clone());
        let key = last.key.clone();
        self.spawn_job(
            move || {
                for order in orders {
                    // Nobody listens once the app is closing.
                    if tx.send(built(order.answer())).is_err() {
                        break;
                    }
                    crate::app::ui_kit::pace::answer(&ctx);
                }
                built(last.answer())
            },
            move |error| {
                let made = MenuMade::failed(&key, &error);
                built(MenuAnswer { key, made, reads: TagReadList::default() })
            },
        );
    }

    /// What the rows of kit `kit_index` asked for, on its way from now on, in
    /// the order it was asked for. `None`: nothing.
    fn wanted_menus(&self, kit_index: usize) -> Option<(KitStamp, Vec<MenuOrder>)> {
        let kit = &self.model.kits[kit_index];
        let source = kit.source.as_ref()?;
        let menus = &self.views[kit.id].caches.menus;
        if menus.rebase(Basis::of(kit, source)) {
            // The rows that show it ask for it anew when they are drawn again.
            self.egui_ctx.request_repaint();
        }
        // Each document once, however many of its fields asked.
        let mut documents: HashMap<String, Option<Arc<EditedDocument>>> = HashMap::new();
        let orders: Vec<MenuOrder> = menus
            .take_wanted()
            .into_iter()
            .filter_map(|key| {
                // A document closed since its rows were drawn has none to show it.
                let doc = kit.parsed_tags.get(key.tag())?;
                let entry = kit.entry_for_key(key.tag())?;
                if matches!(key, MenuKey::HudUsage { .. }) {
                    return Some(MenuOrder::of_usage(key, &source.tags, hud_messages::UsageOrder::new(kit, source, entry)));
                }
                let edited = match documents.get(key.tag()) {
                    Some(edited) => edited.clone(),
                    None => {
                        let edited = EditedDocument::new(source, entry, doc).map(Arc::new);
                        documents.insert(key.tag().to_owned(), edited.clone());
                        edited
                    }
                };
                MenuOrder::of_field(key, &source.tags, &edited?)
            })
            .collect();
        menus.note_running(orders.iter().map(|order| &order.key), Some(kit.generation));
        (!orders.is_empty()).then_some((KitStamp { kit: kit.id, generation: kit.generation }, orders))
    }

    /// Takes in what a worker made. Its rows are drawn with it in the frame its
    /// message is handled in.
    pub(in crate::app) fn handle_menu_built(&mut self, stamp: KitStamp, answer: MenuAnswer) {
        let Some(kit) = self.model.kit(stamp.kit) else { return };
        let Some(source) = &kit.source else { return };
        let menus = &self.views[stamp.kit].caches.menus;
        menus.rebase(Basis::of(kit, source));
        menus.land(answer, Some(stamp.generation));
    }

    /// Tags changed: menus, reference lists and HUD usages made from one of
    /// them are made again when they are drawn next, and stay up until then.
    pub(in crate::app) fn menus_changed(&mut self, batch: &ChangeBatch) {
        if self.model.kit(batch.kit).is_some() {
            self.views[batch.kit].caches.menus.note_changes(&batch.changes);
        }
    }

    /// Makes what was asked for at once and takes it in, as a worker and its
    /// messages would. Returns how many that were.
    #[cfg(test)]
    pub(in crate::app) fn make_wanted_menus_now(&mut self, kit_index: usize) -> usize {
        let Some((stamp, orders)) = self.wanted_menus(kit_index) else { return 0 };
        let made = orders.len();
        for order in orders {
            self.handle_menu_built(stamp, order.answer());
        }
        made
    }
}

/// The menu of `editor` for the field at `path`. An empty one, which accepts
/// anything, in a view without a kit.
fn menu_for(ctx: &egui::Context, edit: &FieldEditContext<'_>, editor: &str, path: &str) -> MenuState<Menu> {
    let Some(tag) = edit.string_editor_tag else {
        return MenuState::Ready(Arc::default());
    };
    let key = MenuKey::Menu { tag: edit.tag_key.to_owned(), path: path.to_owned(), editor: editor.to_owned() };
    match tag.menus.ask(key, frame_pass(ctx)) {
        Some(MenuMade::Menu(menu)) => MenuState::Ready(menu),
        Some(MenuMade::References(_) | MenuMade::HudUsage(_)) | None => MenuState::Loading,
    }
}

/// A string editor's row: the value's box (styled as an error while the value isn't one
/// the menu offers), the units, and the editor's menu button. Picking a
/// menu entry writes it to the field.
pub(in crate::app) fn draw_string_editor_row(
    ui: &mut Ui,
    row: FieldRow<'_>,
    value: &str,
    suffix: &str,
    edit: &mut FieldEditContext<'_>,
    editors: &StringEditors,
    editor: &str,
) {
    let FieldRow { meta, depth: _, path } = row;
    if editors.is_string_reference(editor) {
        string_references::draw_row(ui, row, value, suffix, edit, editors, editor);
        return;
    }
    let menu = menu_for(ui.ctx(), edit, editor, path);
    let caption = string_picker::caption(editor, editors.caption(editor));
    let enabled = edit.can_edit(meta);
    let buffer_key = edit.buffers.row_key(edit.tag_key, path);
    let id = edit.widget_id(("text", &buffer_key));
    let menu_id = edit.widget_id(("string editor", &buffer_key));
    let draft = edit.buffers.draft_mut(&buffer_key, value);
    let valid = match &menu {
        MenuState::Ready(menu) => menu.accepts(&draft.text),
        MenuState::Loading => true,
    };
    let mut picked = None;
    let mut popup_drawn = false;
    let filter_id = menu_id.with("filter");
    let was_open_id = menu_id.with("was open");
    let grouping_id = egui::Id::unique("model variant picker prefix grouping");
    let can_group = matches!(editor, "default_model_variant" | "child_model_variant" | "object_variant" | "cinematic_object_variant");
    let mut grouped = can_group && ui.data(|data| data.get_temp::<bool>(grouping_id)).unwrap_or(false);
    let mut filter = ui.data(|data| data.get_temp::<String>(filter_id)).unwrap_or_default();
    let controls_width = foundation_picker_controls_width(ui, &caption, suffix, 0.0);
    draw_foundation_cell_row_with_min_width(ui, meta, "", controls_width, |ui, available_width| {
        let width = foundation_picker_value_width(ui, &draft.text, available_width, &caption, suffix, 0.0);
        let response = foundation_string_id_value_cell(ui, &mut draft.text, width, id, enabled, !valid);
        draft.note_response(&response);
        if enabled && draft.should_commit(ui, &response) {
            edit.ops.pending.extend(field_edit_ops(path, &draft.text).pending);
        }
        draft.keep_commit(|| single_field_commit(edit.tag_key, &buffer_key, path));
        ui.scope_builder(egui::UiBuilder::new().scope_id(menu_id), |ui| {
            ui.add_enabled_ui(enabled, |ui| {
                let image = string_picker::image(ui, editor);
                crate::app::ui_kit::button_icons::text_dropdown_button(ui, &caption, image, |ui| {
                    // Not counted as drawn yet: the search takes the focus when
                    // the list is there.
                    let MenuState::Ready(menu) = &menu else {
                        ui.add_enabled(false, egui::Label::new("Loading..."));
                        return;
                    };
                    popup_drawn = true;
                    let just_opened = !ui.data(|data| data.get_temp::<bool>(was_open_id)).unwrap_or(false);
                    if just_opened {
                        filter.clear();
                    }
                    let mut items = if grouped {
                        std::borrow::Cow::Owned(string_picker::prefix_groups(&menu.items))
                    } else {
                        std::borrow::Cow::Borrowed(menu.items.as_slice())
                    };
                    let width = string_picker::menu_popup_width(ui, &items, &filter);
                    // Built only while the popup is open.
                    let search_hint = match editor {
                        _ if string_picker::is_object_function_editor(editor) => "Search Functions".to_owned(),
                        _ if caption == "Select String" => "Search Strings".to_owned(),
                        _ => format!("Search {caption}"),
                    };
                    string_picker::search(ui, &mut filter, filter_id, just_opened, width, &search_hint);
                    if can_group && ui.baboon_checkbox(&mut grouped, "Group by Prefix").changed() {
                        items = if grouped {
                            std::borrow::Cow::Owned(string_picker::prefix_groups(&menu.items))
                        } else {
                            std::borrow::Cow::Borrowed(menu.items.as_slice())
                        };
                    }
                    ui.separator();
                    string_picker::scroll(ui, menu_id.with(("choices", grouped))).show(ui, |ui| {
                        if menu.items.is_empty() {
                            ui.add_enabled(false, egui::Label::new(menu.note.as_deref().unwrap_or("No values are available.")));
                        } else if !string_picker::menu_has_matches(&items, &filter) {
                            ui.label("No matching strings.");
                        } else {
                            string_picker::menu_items(ui, &items, &filter, menu_id.with(grouped), &mut picked);
                        }
                    });
                });
            });
        });
        if !suffix.is_empty() { ui.label(RichText::new(suffix).color(subtle_dark()).small()); }
    });
    if let Some(text) = picked {
        draft.text.clone_from(&text);
        edit.ops.pending.extend(field_edit_ops(path, &text).pending);
    }
    ui.data_mut(|data| {
        // Kept only while the popup is open: opening clears the filter, and
        // a closed row's entries would stay in egui's never-evicted temp data.
        if popup_drawn {
            data.insert_temp(filter_id, filter);
            data.insert_temp(was_open_id, true);
        } else {
            data.remove::<String>(filter_id);
            data.remove::<bool>(was_open_id);
        }
        if can_group { data.insert_temp(grouping_id, grouped); }
    });
    edit.buffers.give_back_row_key(buffer_key);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{click_events, text_rect};
    use blam_tags::string_editor::MenuItem;
    use crate::app::loose_fixture::LooseKit;
    use blam_tags::{StringIdData, TagFile};

    /// A tag path of group `matg` in no store that exists.
    fn a_tag(name: &str) -> TagKey {
        let kit = LooseKit::new("string_editor_cache", "halo3_mcc");
        TagKey::of(kit.source().tags.store().id(), &TagFileName::new(u32::from_be_bytes(*b"matg"), "globals", name))
    }

    fn menu_key(path: &str) -> MenuKey {
        MenuKey::Menu { tag: "tag".to_owned(), path: path.to_owned(), editor: "material".to_owned() }
    }

    fn revision(revision: u64) -> TagVersion {
        TagVersion::Document { id: 7, revision }
    }

    /// An answer for `key`, made from `tag` at `version`, that says `text`.
    fn made(key: &MenuKey, tag: &TagKey, version: u64, text: &str) -> MenuAnswer {
        let mut reads = TagReadList::default();
        reads.set(tag, revision(version));
        let menu = Menu { items: vec![MenuItem::item(text)], ..Menu::default() };
        MenuAnswer { key: key.clone(), made: MenuMade::Menu(Arc::new(menu)), reads }
    }

    fn shown(menus: &MenuCache, key: &MenuKey, pass: u64) -> Option<String> {
        match menus.ask(key.clone(), pass)? {
            MenuMade::Menu(menu) => Some(menu.items[0].text.clone()),
            MenuMade::References(_) | MenuMade::HudUsage(_) => panic!("a menu was asked for"),
        }
    }

    /// Takes what is wanted as a worker's job does, and says how much it was.
    fn start(menus: &MenuCache) -> usize {
        let wanted = menus.take_wanted();
        menus.note_running(wanted.iter(), None);
        wanted.len()
    }

    /// A menu is asked for once, however often its row is drawn, and again
    /// only when a tag it read has other contents: not for a save, nor while a
    /// value is still being dragged. The old one stays up meanwhile, and a
    /// change published while it is made counts too.
    #[test]
    fn a_menu_is_made_again_when_a_tag_it_read_changes() {
        let (menus, key, globals) = (MenuCache::default(), menu_key("a"), a_tag("globals\\globals"));
        let change = |from: u64, to: u64, parts: ChangedParts, settled: bool| TagChange {
            tag: globals.clone(),
            from: revision(from),
            to: revision(to),
            parts,
            cause: blam_tags::ChangeCause::Edit,
            settled,
        };
        assert_eq!((shown(&menus, &key, 1), shown(&menus, &key, 1)), (None, None));
        assert_eq!(start(&menus), 1);
        assert_eq!(shown(&menus, &key, 2), None);
        assert_eq!(start(&menus), 0, "it is on its way");
        menus.land(made(&key, &globals, 1, "one"), None);
        assert_eq!(shown(&menus, &key, 3).as_deref(), Some("one"));

        menus.note_changes(&[change(1, 2, ChangedParts::Nothing, true)]);
        menus.note_changes(&[change(2, 3, ChangedParts::Whole, false)]);
        assert_eq!(shown(&menus, &key, 4).as_deref(), Some("one"));
        assert_eq!(start(&menus), 0, "neither a save nor half a drag");

        menus.note_changes(&[change(2, 4, ChangedParts::Whole, true)]);
        assert_eq!(shown(&menus, &key, 5).as_deref(), Some("one"), "the old one stays up");
        assert_eq!(start(&menus), 1);
        menus.note_changes(&[change(4, 5, ChangedParts::Whole, true)]);
        menus.land(made(&key, &globals, 4, "two"), None);
        assert_eq!(shown(&menus, &key, 6).as_deref(), Some("one"));
        assert_eq!(start(&menus), 1, "it changed again while the second was made");
        menus.land(made(&key, &globals, 5, "three"), None);
        assert_eq!(shown(&menus, &key, 7).as_deref(), Some("three"));
        assert_eq!(start(&menus), 0);

        menus.note_changes(&[change(6, 7, ChangedParts::Nothing, true)]);
        shown(&menus, &key, 8);
        assert_eq!(start(&menus), 1, "a save of a content it never read");
    }

    /// More menus than are kept: what was not drawn lately goes, what is on
    /// screen stays, so no row asks again every frame.
    #[test]
    fn what_is_on_screen_is_kept_however_much_it_is() {
        let (menus, globals) = (MenuCache::default(), a_tag("globals\\globals"));
        let keys: Vec<MenuKey> = (0..KEPT_MENUS + 20).map(|index| menu_key(&index.to_string())).collect();
        let first = menu_key("drawn before");
        shown(&menus, &first, 1);
        start(&menus);
        menus.land(made(&first, &globals, 1, "first"), None);
        for pass in [10, 11] {
            for key in &keys {
                shown(&menus, key, pass);
            }
            start(&menus);
            if pass == 10 {
                for key in &keys {
                    menus.land(made(key, &globals, 1, "on screen"), None);
                }
            }
        }
        assert!(keys.iter().all(|key| shown(&menus, key, 12).is_some()));
        assert_eq!(start(&menus), 0);
        assert_eq!(shown(&menus, &first, 12), None);
    }

    /// The kit's entries came or went, or its reference index is there: all is
    /// asked for again, what is being made just then included.
    #[test]
    fn a_kit_that_moved_on_makes_its_menus_again() {
        let (menus, globals) = (MenuCache::default(), a_tag("globals\\globals"));
        let basis = |generation| Basis { store: globals.store, generation, indexed: false, hud_documents: Vec::new() };
        let (held, coming) = (menu_key("held"), menu_key("coming"));
        assert!(!menus.rebase(basis(1)));
        shown(&menus, &held, 1);
        start(&menus);
        menus.land(made(&held, &globals, 1, "held"), None);
        shown(&menus, &coming, 1);
        start(&menus);
        assert!(!menus.rebase(basis(1)));
        assert!(menus.rebase(basis(2)));
        menus.land(made(&coming, &globals, 1, "coming"), None);
        shown(&menus, &held, 2);
        shown(&menus, &coming, 2);
        assert_eq!(start(&menus), 2);
        assert!(!menus.rebase(Basis { hud_documents: vec![3], ..basis(2) }), "no list's usage is held");
    }

    /// A resource tag belongs to the scenario with the longest name that
    /// begins its own, whichever order the folder lists them in.
    #[test]
    fn a_resource_tag_goes_to_the_most_specific_scenario_in_any_listing_order() {
        let short = PathBuf::from("levels/test/test.scenario");
        let long = PathBuf::from("levels/test/test_b.scenario");
        let other = PathBuf::from("levels/test/other.scenario");
        for listing in [[short.clone(), long.clone(), other.clone()], [long.clone(), other, short.clone()]] {
            assert_eq!(scenario_for_resource("test_b_scenery", &listing), Some(&long));
            assert_eq!(scenario_for_resource("test_scenery", &listing), Some(&short));
            assert_eq!(scenario_for_resource("unrelated", &listing), None);
        }
    }

    /// Append one element per name to `block`, setting `label` (and
    /// `parent`, when given) on each.
    fn add_names(tag: &mut TagFile, block: &str, label: &str, parent: Option<&str>, rows: &[(&str, &str)]) {
        let mut root = tag.root_mut();
        let mut field = root.field_path_mut(block).expect("the block");
        let mut block = field.as_block_mut().expect("a block");
        for (index, (name, parent_name)) in rows.iter().enumerate() {
            block.add_element();
            let mut element = block.element_mut(index).expect("the element");
            let mut field = element.field_path_mut(label).expect("the label");
            let id = StringIdData { string: (*name).to_owned() };
            let value = if field.as_ref().field_type() == blam_tags::TagFieldType::OldStringId {
                TagFieldData::OldStringId(id)
            } else { TagFieldData::StringId(id) };
            field.set(value).unwrap();
            if let Some(parent) = parent {
                element.field_path_mut(parent).expect("the parent").set(TagFieldData::StringId(StringIdData { string: (*parent_name).to_owned() })).unwrap();
            }
        }
    }

    /// An H3 kit with a globals tag of two materials, `metal_thin` under
    /// `metal`, and a model whose material names `value`.
    fn material_kit(value: &str) -> (LooseKit, std::path::PathBuf) {
        let kit = LooseKit::new("string_editor_material", "halo3_mcc");
        kit.write_mcc("globals/globals", "globals", |tag| {
            add_names(tag, "materials", "name", Some("parent name"), &[("metal", ""), ("metal_thin", "metal")]);
        });
        let model = kit.write_mcc("objects/thing/thing", "model", |tag| {
            add_names(tag, "materials", "global material name", None, &[(value, "")]);
        });
        (kit, model)
    }

    /// What the row for the field at `path` of the tag at `rel` paints (its
    /// texts, and whether its box is pink), and the menu it built.
    fn draw_field(kit: &LooseKit, rel: &str, group: &str, path: &str, indexed: bool) -> (Vec<String>, bool, Arc<Menu>) {
        let game = GameId::from_id(kit.game);
        let file = kit.root.join(rel);
        let tag = crate::core::source::read_tag_at_path(&file, game, Some(&locate_definitions_root()), crate::app::loose_fixture::group_tag(kit.game, group)).unwrap();
        let doc = TagDocument::clean(tag);
        let mut source = kit.source();
        if indexed {
            source.reverse_dependencies = Some(std::sync::Arc::new(kit.index()));
        }
        let key = kit.key(rel);
        let entry = source.entry_for_key(&key).expect("the tag's entry").clone();
        let definitions_root = locate_definitions_root();
        let ctx = egui::Context::default();
        let menus = MenuCache::default();
        let draw = || {
            let mut menu = None;
            let mut caption = String::new();
            let output = crate::app::run_ui_test(&ctx, egui::RawInput::default(), |ui| {
                let mut sinks = EditSinks::default();
                let mut edit = FieldEditContext::read_only(&mut sinks, "test", &key);
                edit.root = Some(doc.tag().root());
                edit.game = game;
                edit.definitions_root = Some(&definitions_root);
                edit.editable = true;
                edit.string_editor_tag = Some(EditedTag { entry: &entry, menus: &menus });
                let (editors, editor) = field_string_editor(&edit, path).expect("the field has an editor");
                let value = match doc.tag().root().field_path(path).and_then(|field| field.value()) {
                    Some(TagFieldData::StringId(id)) | Some(TagFieldData::OldStringId(id)) => id.string,
                    _ => String::new(),
                };
                let meta = field_display_meta(path.rsplit('/').next().unwrap());
                draw_string_editor_row(ui, FieldRow { meta: &meta, depth: 0, path }, &value, "string id", &mut edit, &editors, &editor);
                menu = Some(menu_for(ui.ctx(), &edit, &editor, path));
                caption = string_picker::caption(&editor, editors.caption(&editor)).into_owned();
            });
            (output, menu.expect("drawn"), caption)
        };
        let (output, menu, _) = draw();
        assert!(matches!(menu, MenuState::Loading), "no row reads a tag");
        assert!(!output.shapes.iter().any(|clipped| is_pink(&clipped.shape)), "nothing is wrong while the menu is made");
        menus.make_now(&source, &entry, &doc);
        let (output, menu, caption) = draw();
        let MenuState::Ready(menu) = menu else { panic!("the menu was made") };
        // Type labels follow picker controls, like tag-reference rows.
        let rendered: Vec<_> = output.shapes.iter().filter_map(|clipped| {
            if let egui::Shape::Text(text) = &clipped.shape { Some((text.galley.text(), text.pos.x, text.galley.size().x)) } else { None }
        }).collect();
        let type_x = rendered.iter().find(|(text, _, _)| *text == "string id").unwrap().1;
        // Every field's picker, by the caption its row gives it: checked only
        // for "Materials", the variant and location fields went unchecked.
        let (_, x, width) = rendered
            .iter()
            .find(|(text, _, _)| *text == caption)
            .unwrap_or_else(|| panic!("no {caption:?} picker in {rendered:?}"));
        assert!(*x + *width <= type_x, "picker must precede type label");
        let mut texts = Vec::new();
        let mut pink = false;
        for clipped in &output.shapes {
            pink |= is_pink(&clipped.shape);
            if let egui::Shape::Text(text) = &clipped.shape {
                texts.push(text.galley.text().to_owned());
            }
        }
        (texts, pink, menu)
    }

    fn is_pink(shape: &egui::Shape) -> bool {
        matches!(shape, egui::Shape::Rect(rect) if rect.fill == invalid_value_fill())
    }

    fn draw(kit: &LooseKit, _model: &std::path::Path) -> (Vec<String>, bool, Option<Arc<Menu>>) {
        let (texts, pink, menu) = draw_field(kit, "objects/thing/thing.model", "model", "materials[0]/global material name", false);
        (texts, pink, Some(menu))
    }

    fn set_text(tag: &mut TagFile, path: &str, text: &str) {
        tag.root_mut().field_path_mut(path).unwrap_or_else(|| panic!("no {path}")).set(TagFieldData::StringId(StringIdData { string: text.to_owned() })).unwrap();
    }

    fn set_ref(tag: &mut TagFile, path: &str, group: u32, target: &str) {
        tag.root_mut()
            .field_path_mut(path)
            .unwrap_or_else(|| panic!("no {path}"))
            .set(TagFieldData::TagReference(blam_tags::TagReferenceData { group_tag_and_name: Some((group, target.to_owned())) }))
            .unwrap();
    }

    fn add(tag: &mut TagFile, block: &str) {
        tag.root_mut().field_path_mut(block).unwrap_or_else(|| panic!("no {block}")).as_block_mut().expect("a block").add_element();
    }

    /// A Reach kit with a location names tag (`area_a`, `area_b`), a
    /// scenario at `scenario` naming it, and a scenery resource in
    /// `levels\test\resources` whose multiplayer object's location is
    /// `value`. With `linked`, the scenario references the resource.
    fn location_kit(scenario: &str, value: &str, linked: bool) -> LooseKit {
        let kit = LooseKit::new("string_editor_locations", "haloreach_mcc");
        let locs = crate::app::loose_fixture::group_tag("haloreach_mcc", "location_name_globals_definition");
        let scenery = crate::app::loose_fixture::group_tag("haloreach_mcc", "scenario_scenery_resource");
        kit.write_mcc("levels/test/test_locations", "location_name_globals_definition", |tag| {
            add_names(tag, "location names", "name", None, &[("area_a", ""), ("area_b", "")]);
        });
        kit.write_mcc(scenario, "scenario", |tag| {
            set_ref(tag, "location name globals", locs, "levels\\test\\test_locations");
            if linked {
                add(tag, "scenario resources");
                add(tag, "scenario resources[0]/new split resources");
                set_ref(tag, "scenario resources[0]/new split resources[0]/scenery resource", scenery, "levels\\test\\resources\\test");
            }
        });
        kit.write_mcc("levels/test/resources/test", "scenario_scenery_resource", |tag| {
            add(tag, "scenerys");
            set_text(tag, "scenerys[0]/multiplayer data/location name", value);
        });
        kit
    }

    const RESOURCE_FIELD: &str = "scenerys[0]/multiplayer data/location name";

    /// A resource tag's location names are its scenario's: here the one in
    /// the level folder above `resources`, found with no reference index.
    #[test]
    fn a_resource_tag_lists_its_level_folders_scenarios_locations() {
        let kit = location_kit("levels/test/test", "area_b", false);
        let (_, pink, menu) = draw_field(&kit, "levels/test/resources/test.scenario_scenery_resource", "scenario_scenery_resource", RESOURCE_FIELD, false);
        assert_eq!(menu.picks(), vec!["area_a", "area_b"]);
        assert!(!pink, "area_b is a location");
        let kit = location_kit("levels/test/test", "nowhere", false);
        assert!(draw_field(&kit, "levels/test/resources/test.scenario_scenery_resource", "scenario_scenery_resource", RESOURCE_FIELD, false).1, "nowhere isn't one");
    }

    /// Through the reference index, the scenario that references the
    /// resource is found wherever it is; without the index, a scenario
    /// outside the level folder is not, and the menu is empty.
    #[test]
    fn a_resource_tag_finds_its_scenario_through_the_reference_index() {
        let kit = location_kit("levels/elsewhere/main", "area_a", true);
        let rel = "levels/test/resources/test.scenario_scenery_resource";
        let (_, _, menu) = draw_field(&kit, rel, "scenario_scenery_resource", RESOURCE_FIELD, true);
        assert_eq!(menu.picks(), vec!["area_a", "area_b"]);
        let (_, _, menu) = draw_field(&kit, rel, "scenario_scenery_resource", RESOURCE_FIELD, false);
        assert!(menu.picks().is_empty(), "no index and no scenario in the level folder: {:?}", menu.picks());
    }

    /// The material editor lists globals' materials as a tree, with a parent
    /// first in its own submenu, and its button uses the shared descriptive caption.
    #[test]
    fn material_menu_comes_from_globals() {
        let (kit, model) = material_kit("metal_thin");
        let (texts, pink, menu) = draw(&kit, &model);
        assert!(texts.iter().any(|text| text == "Materials"), "{texts:?}");
        assert!(!pink, "metal_thin is a material");
        let menu = menu.unwrap();
        assert_eq!(menu.items, vec![MenuItem::submenu("metal", vec![MenuItem::item("metal"), MenuItem::item("metal_thin")])]);
    }

    /// A string-editor picker row drawn alone, frame by frame: what the
    /// shared-picker tests click through. `frame` returns what was painted and
    /// the edits the frame queued; `filter_id` is the picker's search box once a
    /// frame has drawn the row.
    struct PickerHarness<'a> {
        ctx: egui::Context,
        sinks: EditSinks,
        time: f64,
        filter_id: Option<egui::Id>,
        /// The view scope, the tag's key, the field's path, and its label.
        row: (&'static str, &'a str, &'static str, &'static str),
        source: &'a LoadedSourceData,
        entry: &'a TagEntry,
        doc: TagDocument,
        menus: MenuCache,
        definitions: &'a std::path::Path,
    }

    impl<'a> PickerHarness<'a> {
        fn new(
            row: (&'static str, &'a str, &'static str, &'static str),
            source: &'a LoadedSourceData,
            tag: TagFile,
            definitions: &'a std::path::Path,
        ) -> Self {
            let ctx = egui::Context::default();
            Baboon::configure_context(&ctx);
            let entry = source.entry_for_key(row.1).expect("the tag's entry");
            let (doc, menus) = (TagDocument::clean(tag), MenuCache::default());
            Self { ctx, sinks: EditSinks::default(), time: 0.0, filter_id: None, row, source, entry, doc, menus, definitions }
        }

        /// One frame, and after it what a worker makes of what the row asked for.
        fn frame(&mut self, events: Vec<egui::Event>) -> (egui::FullOutput, Vec<PendingFieldEdit>) {
            self.time += 0.2;
            let (scope, key, path, label) = self.row;
            let tag = self.doc.tag();
            let edited = EditedTag { entry: self.entry, menus: &self.menus };
            let (sinks, definitions, source) = (&mut self.sinks, self.definitions, self.source);
            let mut filter_id = None;
            let mut pending = Vec::new();
            let output = crate::app::run_ui_test(&self.ctx, crate::app::loose_fixture::screen(events, self.time), |ui| {
                let mut edit = FieldEditContext::read_only(sinks, scope, key);
                edit.root = Some(tag.root());
                edit.game = Some(GameId::Halo3);
                edit.definitions_root = Some(definitions);
                edit.editable = true;
                edit.string_editor_tag = Some(edited);
                filter_id = Some(edit.widget_id(("string editor", format!("{key}|{path}"))).with("filter"));
                let field = tag.root().field_path(path).unwrap();
                draw_foundation_value_row(
                    ui,
                    FieldValue { field, type_name: "string id", value: &field.value().unwrap() },
                    FieldRow { meta: &field_display_meta(label), depth: 0, path },
                    &source.names,
                    &mut edit,
                    None,
                    300.0,
                );
                pending = std::mem::take(&mut edit.ops.pending);
            });
            self.filter_id = filter_id;
            self.menus.make_now(self.source, self.entry, &self.doc);
            (output, pending)
        }
    }

    #[test]
    fn string_picker_material_search_expands_hierarchy_and_selects_parent_values() {
        let long_name = "metal_thin_reinforced";
        let (kit, model) = material_kit(long_name);
        kit.write_mcc("globals/globals", "globals", |tag| {
            add_names(tag, "materials", "name", Some("parent name"), &[("metal", ""), (long_name, "metal")]);
        });
        let defs = locate_definitions_root();
        let tag = crate::core::source::read_tag_at_path(
            &model, Some(GameId::Halo3), Some(&defs), u32::from_be_bytes(*b"hlmt"),
        ).unwrap();
        let source = kit.source();
        let key = kit.key("objects/thing/thing.model");
        let path = "materials[0]/global material name";
        let mut harness = PickerHarness::new(("material-search", &key, path, "global material name"), &source, tag, &defs);
        let ctx = harness.ctx.clone();
        let (output, _) = harness.frame(vec![]);
        harness.frame(click_events(text_rect(&output, "Materials").unwrap().center()));
        harness.frame(vec![]);
        let (output, _) = harness.frame(vec![]);
        assert!(text_rect(&output, "Search Materials").is_some());
        assert!(text_rect(&output, "Search String IDs or Text").is_none());
        assert!(text_rect(&output, "metal (2)").is_some());
        assert!(text_rect(&output, "metal").is_none(), "browse leaves stay inside their submenu");
        let id = harness.filter_id.unwrap();
        let search = ctx.read_response(id).unwrap().rect;
        assert!((search.height() - BUTTON_HEIGHT).abs() < 1.0);
        assert!((search.width() - string_picker::POPUP_MIN_WIDTH).abs() < 1.0);
        let popup_size = || ctx.memory(|memory| memory.areas().visible_layer_ids().into_iter()
            .filter(|layer| layer.order == egui::Order::Foreground)
            .find_map(|layer| memory.area_rect(layer.id).map(|rect| rect.size())).unwrap());
        let original_size = popup_size();
        ctx.memory_mut(|memory| memory.request_focus(id));
        harness.frame(vec![egui::Event::Text("METAL_THIN".into())]);
        let (output, _) = harness.frame(vec![]);
        let narrow_size = popup_size();
        assert!((narrow_size.x - original_size.x).abs() < 2.0);
        assert!(narrow_size.y > original_size.y,
            "searching exposes the matching group and its entry inline");
        assert!(text_rect(&output, "metal (1)").is_some());
        assert!(text_rect(&output, long_name).is_some());
        assert!(text_rect(&output, "metal").is_none());
        let mut state = egui::TextEdit::load_state(&ctx, id).unwrap();
        state.cursor.set_char_range(Some(egui::text::CCursorRange::two(
            egui::text::CCursor::new(0), egui::text::CCursor::new(10),
        )));
        state.store(&ctx, id);
        harness.frame(vec![egui::Event::Text("metal".into())]);
        let (output, _) = harness.frame(vec![]);
        assert!(popup_size().y > narrow_size.y,
            "broadening a search grows to fit the additional matching entry");
        assert!(text_rect(&output, "metal (2)").is_some());
        let mut state = egui::TextEdit::load_state(&ctx, id).unwrap();
        state.cursor.set_char_range(Some(egui::text::CCursorRange::two(
            egui::text::CCursor::new(0), egui::text::CCursor::new(5),
        )));
        state.store(&ctx, id);
        harness.frame(vec![egui::Event::Key { key: egui::Key::Backspace, physical_key: None,
            pressed: true, repeat: false, modifiers: Default::default() }]);
        let (output, _) = harness.frame(vec![]);
        assert!((popup_size() - original_size).length() < 2.0,
            "clearing search restores the original browsing size");
        harness.frame(click_events(text_rect(&output, "metal (2)").unwrap().center()));
        harness.frame(vec![]);
        let (output, _) = harness.frame(vec![]);
        let widths = ctx.memory(|memory| memory.areas().visible_layer_ids().into_iter()
            .filter(|layer| layer.order == egui::Order::Foreground)
            .filter_map(|layer| memory.area_rect(layer.id).map(|rect| rect.width())).collect::<Vec<_>>());
        assert!(widths.len() >= 2 && widths.iter().any(|width| *width < 180.0),
            "short material names should produce a compact submenu: {widths:?}");
        for label in ["metal", long_name] {
            let painted = output.shapes.iter().rev().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == label => Some((text, shape.clip_rect)),
                _ => None,
            }).unwrap();
            let text_rect = egui::Rect::from_min_size(painted.0.pos, painted.0.galley.size());
            assert!(!painted.0.galley.elided && painted.1.contains_rect(text_rect),
                "submenu must fit {label}: elided={}, text={text_rect:?}, clip={:?}, widths={widths:?}",
                painted.0.galley.elided, painted.1);
        }
        let parent_rect = text_rect(&output, "metal").unwrap();
        let (_, pending) = harness.frame(click_events(parent_rect.center()));
        assert!(pending.iter().any(|edit| edit.path == path && edit.input == "metal"),
            "a hierarchical parent remains selectable as its own leaf");
    }

    fn variant_kit(value: &str) -> LooseKit {
        let kit = LooseKit::new("default_model_variant", "halo3_mcc");
        kit.write_mcc("objects/test/model", "model", |tag| {
            add_names(tag, "variants", "name", None, &[("default", ""), ("armored", "")]);
        });
        kit.write_mcc("objects/test/unit", "biped", |tag| {
            set_ref(tag, "unit/object/model", u32::from_be_bytes(*b"hlmt"), "objects\\test\\model");
            set_text(tag, "unit/object/default model variant", value);
        });
        kit
    }

    #[test]
    fn default_model_variant_uses_shared_validation_style() {
        for (value, invalid) in [("ARMORED", false), ("", false), ("missing_variant", true)] {
            let kit = variant_kit(value);
            let (texts, pink, menu) = draw_field(&kit, "objects/test/unit.biped", "biped",
                "unit/object/default model variant", false);
            assert!(texts.iter().any(|text| text == "Model Variants"));
            assert_eq!(menu.picks(), ["default", "armored"]);
            assert_eq!(pink, invalid, "{value}");
        }
    }

    #[test]
    fn default_model_variant_shared_picker_searches_and_commits_selection() {
        let kit = variant_kit("");
        kit.write_mcc("objects/test/model", "model", |tag| {
            add_names(tag, "variants", "name", None, &[("default", ""), ("armored", ""),
                ("minor_scl", ""), ("minor_dog", ""), ("major_scl", ""), ("major_dog", "")]);
        });
        let definitions = locate_definitions_root();
        let tag = crate::core::source::read_tag_at_path(&kit.path("objects/test/unit.biped"),
            Some(GameId::Halo3), Some(&definitions), u32::from_be_bytes(*b"bipd")).unwrap();
        let source = kit.source();
        let key = kit.key("objects/test/unit.biped");
        let path = "unit/object/default model variant";
        let mut harness = PickerHarness::new(("variant-search", &key, path, "default model variant"), &source, tag, &definitions);
        let ctx = harness.ctx.clone();
        let (output, _) = harness.frame(vec![]);
        harness.frame(click_events(text_rect(&output, "Model Variants").unwrap().center()));
        harness.frame(vec![]);
        let (output, _) = harness.frame(vec![]);
        assert!(text_rect(&output, "Search Model Variants").is_some());
        assert!(text_rect(&output, "default").is_some());
        assert!(text_rect(&output, "armored").is_some());
        assert!(text_rect(&output, "minor_scl").is_some(), "grouping starts off");
        assert!(text_rect(&output, "minor (2)").is_none());
        let (_, pending) = harness.frame(click_events(text_rect(&output, "Group by Prefix").unwrap().center()));
        assert!(pending.is_empty(), "grouping must not edit the tag");
        let (output, _) = harness.frame(vec![]);
        assert!(text_rect(&output, "minor (2)").is_some());
        assert!(text_rect(&output, "major (2)").is_some());
        assert!(text_rect(&output, "minor_scl").is_none(), "browse children stay in their submenu");
        assert!(text_rect(&output, "armored").is_some(), "singletons remain selectable");
        harness.frame(click_events(text_rect(&output, "Group by Prefix").unwrap().center()));
        let (output, _) = harness.frame(vec![]);
        assert!(text_rect(&output, "minor_scl").is_some(), "grouping can be disabled again");
        assert!(text_rect(&output, "minor (2)").is_none());
        harness.frame(click_events(text_rect(&output, "Group by Prefix").unwrap().center()));
        harness.frame(vec![egui::Event::Key { key: egui::Key::Escape, physical_key: None,
            pressed: true, repeat: false, modifiers: Default::default() }]);
        harness.frame(vec![]);
        let (output, _) = harness.frame(vec![]);
        harness.frame(click_events(text_rect(&output, "Model Variants").unwrap().center()));
        harness.frame(vec![]);
        let (output, _) = harness.frame(vec![]);
        assert!(text_rect(&output, "minor (2)").is_some(), "grouping survives closing and reopening");
        ctx.memory_mut(|memory| memory.request_focus(harness.filter_id.unwrap()));
        harness.frame(vec![egui::Event::Text("DOG".into())]);
        let (output, _) = harness.frame(vec![]);
        assert!(text_rect(&output, "default").is_none());
        assert!(text_rect(&output, "minor_scl").is_none());
        assert!(text_rect(&output, "minor (1)").is_some(), "search retains matching group headings");
        assert!(text_rect(&output, "major (1)").is_some());
        let (_, pending) = harness.frame(click_events(text_rect(&output, "minor_dog").unwrap().center()));
        assert!(pending.iter().any(|edit| edit.path == path && edit.input == "minor_dog"),
            "grouped selection writes the complete variant ID");
    }

    /// A name globals doesn't have turns the box pink; case doesn't count.
    #[test]
    fn a_name_the_menu_lacks_is_pink() {
        let (kit, model) = material_kit("stone");
        assert!(draw(&kit, &model).1, "stone isn't a material");
        let (kit, model) = material_kit("METAL");
        assert!(!draw(&kit, &model).1, "case is ignored");
    }

    /// The tags the menu of the field at `path` of the tag at `rel` is made
    /// from, by name.
    fn read_by(kit: &LooseKit, rel: &str, path: &str, editor: &str) -> Vec<String> {
        let source = kit.source();
        let entry = source.entry_for_key(&kit.key(rel)).expect("the tag's entry");
        let tag = crate::core::source::read_entry(&source.source, entry).unwrap();
        let edited = Arc::new(EditedDocument::new(&source, entry, &TagDocument::clean(tag)).unwrap());
        let key = MenuKey::Menu { tag: entry.key.clone(), path: path.to_owned(), editor: editor.to_owned() };
        let answer = MenuOrder::of_field(key, &source.tags, &edited).unwrap().answer();
        answer.reads.iter().map(|(tag, _)| tag.name.to_string()).collect()
    }

    /// A menu whose builder never reads the edited tag (a material list from
    /// the globals) outlives the tag's edits; one that starts at the tag's own
    /// reference is made again with them.
    #[test]
    fn a_menu_counts_the_edited_tag_among_what_it_read_only_if_it_does() {
        let (kit, _) = material_kit("metal");
        let read = read_by(&kit, "objects/thing/thing.model", "materials[0]/global material name", "material");
        assert_eq!(read, ["globals\\globals"]);
        let kit = variant_kit("");
        let read = read_by(&kit, "objects/test/unit.biped", "unit/object/default model variant", "default_model_variant");
        assert_eq!(read, ["objects\\test\\unit", "objects\\test\\model"]);
    }
}
