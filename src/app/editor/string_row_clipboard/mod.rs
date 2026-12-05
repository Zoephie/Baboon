//! Whole-row clipboard data, spreadsheet conversion and destination planning.
//! Clipboard text is untrusted; only a locally held token can authorize Cut.
use super::*;
use blam_tags::string_list::{self as strings, StringEntry, StringList, StringListEdit, Storage, TextSyntax};
use serde::{Serialize, Deserialize};
use std::collections::BTreeSet;

mod app;
pub(in crate::app) use app::RowCommand;

const CLIPBOARD_ID: &str = "string row clipboard";
const ROW_MODE_ID: &str = "string row clipboard mode";
const DISMISSED_ID: &str = "dismissed string row clipboard";
const CURRENT_ID: &str = "current string row clipboard";
const CONSUMED_ID: &str = "consumed string row clipboard";
/// Where a test build keeps text "copied in another application".
#[cfg(test)]
const TEST_CLIPBOARD_ID: &str = "test string row clipboard";
const MARKER: &str = "<!--BABOON_STRING_ROWS_V1:";
const MAX_CLIPBOARD: usize = 16 * 1024 * 1024;

#[derive(Serialize, Deserialize, Debug, PartialEq, Eq)]
pub(in crate::app) struct RowData {
    pub token: String,
    pub classic: bool,
    #[serde(default)]
    pub hud: bool,
    pub languages: Vec<String>,
    pub language: usize,
    pub rows: Vec<Row>,
}

impl Clone for RowData {
    /// Hand-written rather than derived, so that the copy counter below can see it: the
    /// only way to assert that a frame deep-copied nothing is to count the deep copies.
    fn clone(&self) -> Self {
        note_row_data_copy();
        Self {
            token: self.token.clone(),
            classic: self.classic,
            hud: self.hud,
            languages: self.languages.clone(),
            language: self.language,
            rows: self.rows.clone(),
        }
    }
}

// How many paste payloads were deep-copied, per thread, under `cfg(test)` only -- a
// payload is the rows of every language of every selected string, and a 16 MiB clipboard
// holds a lot of them.
#[cfg(test)]
thread_local! {
    static ROW_DATA_COPIES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(in crate::app) fn row_data_copies() -> usize {
    ROW_DATA_COPIES.with(std::cell::Cell::get)
}

/// Counted only under `cfg(test)`; a release build pays nothing for the measurement.
fn note_row_data_copy() {
    #[cfg(test)]
    ROW_DATA_COPIES.with(|copies| copies.set(copies.get() + 1));
}

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq, Eq)]
pub(in crate::app) struct Row {
    pub id: Option<String>,
    pub texts: Vec<Option<String>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) struct RowDocument {
    pub kit: KitId,
    pub key: String,
    pub id: u64,
}

#[derive(Clone)]
pub(in crate::app) struct ActiveRows {
    pub cutting: bool,
    pub source: RowDocument,
    pub revision: u64,
    pub indices: BTreeSet<usize>,
    /// The rows held, whose `token` is the one a Cut checks for.
    pub data: RowData,
}

impl ActiveRows {
    pub(in crate::app) fn border_color(&self) -> Color32 {
        if self.cutting { clipboard_cut_mark() } else { clipboard_copy_mark() }
    }
}

pub(in crate::app) fn set_active(ctx: &egui::Context, active: ActiveRows) {
    ctx.data_mut(|data| data.insert_temp(egui::Id::unique(ROW_MODE_ID), Arc::new(active)));
    ctx.request_repaint();
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum PasteMode { Overwrite, Above, Below }

#[derive(Clone)]
pub(in crate::app) enum RowAction {
    Copy { cut: bool },
    Paste { mode: PasteMode, data: RowData },
}

#[derive(Clone)]
pub(in crate::app) struct RowRequest {
    pub action: RowAction,
    pub selected: BTreeSet<usize>,
    pub language: usize,
    pub scope: String,
}

#[derive(Clone)]
pub(in crate::app) struct LinkedMove {
    pub documents: [RowDocument; 2],
    pub steps: [u64; 2],
    pub redo: bool,
}

pub(in crate::app) fn active(ctx: &egui::Context) -> Option<Arc<ActiveRows>> {
    ctx.data(|data| data.get_temp(egui::Id::unique(ROW_MODE_ID)))
}

pub(in crate::app) fn cut(ctx: &egui::Context) -> Option<Arc<ActiveRows>> {
    active(ctx).filter(|active| active.cutting)
}

pub(in crate::app) fn cancel_cut(ctx: &egui::Context) {
    if let Some(active) = cut(ctx) {
        let mut active = (*active).clone();
        active.cutting = false;
        set_active(ctx, active);
    }
    ctx.request_repaint();
}

fn cancel_mode(ctx: &egui::Context) {
    ctx.data_mut(|data| data.remove::<Arc<ActiveRows>>(egui::Id::unique(ROW_MODE_ID)));
    ctx.request_repaint();
}

/// A completed move consumes the cut snapshot, even if the OS clipboard is busy.
/// Only clear the OS clipboard while it still holds that snapshot.
fn consume_cut(ctx: &egui::Context, rows: &RowData) -> Result<(), String> {
    let current = read(ctx).filter(|(text, html)| html.as_deref().and_then(decode)
        .is_some_and(|(data, visible)| data == *rows && visible == *text));
    cancel_mode(ctx);
    invalidate_paste_memo(ctx);
    ctx.data_mut(|memory| {
        memory.remove::<(String, String)>(egui::Id::unique(CLIPBOARD_ID));
        if let Some((text, html)) = &current {
            memory.insert_temp(egui::Id::unique(CONSUMED_ID), fingerprint(text, html.as_deref()));
        }
    });
    #[cfg(not(test))]
    if current.is_some() {
        arboard::Clipboard::new().and_then(|mut clipboard| clipboard.clear())
            .map_err(|error| format!("The rows were moved, but the system clipboard could not be cleared: {error}"))?;
    }
    Ok(())
}

fn fingerprint(text: &str, html: Option<&str>) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    hash.update(text.len().to_le_bytes());
    hash.update(text.as_bytes());
    hash.update(html.unwrap_or_default().as_bytes());
    hash.finalize().into()
}

/// Escape ends the row-copy mode without destroying the system clipboard.
/// Remember its identity so opening Insert does not reactivate the same copy.
pub(in crate::app) fn dismiss(ctx: &egui::Context) {
    let identity = read(ctx).map(|(text, html)| fingerprint(&text, html.as_deref()))
        .or_else(|| ctx.data(|data| data.get_temp::<[u8; 32]>(egui::Id::unique(CURRENT_ID))));
    if let Some(identity) = identity { ctx.data_mut(|data| data.insert_temp(egui::Id::unique(DISMISSED_ID), identity)); }
    cancel_mode(ctx);
    invalidate_paste_memo(ctx);
}

/// Whether an Escape this frame should end the row copy or cut. Only while one
/// is active, and only when nothing else claims the key: a focused cell or an
/// open popup closes on that Escape and must not also end a pending cut. An
/// Escape that ends nothing must not read the clipboard either, or the Insert
/// menu would stop offering rows copied in another application.
pub(in crate::app) fn escape_dismisses(ctx: &egui::Context) -> bool {
    active(ctx).is_some() && ctx.memory(|memory| memory.focused().is_none()) && !egui::Popup::is_any_open(ctx)
}

pub(in crate::app) fn insert_active(ctx: &egui::Context) -> bool {
    ctx.data(|data| {
        let dismissed = data.get_temp::<[u8; 32]>(egui::Id::unique(DISMISSED_ID));
        dismissed.is_none() || dismissed != data.get_temp::<[u8; 32]>(egui::Id::unique(CURRENT_ID))
    })
}

const VISIBLE_ID: &str = "string row clipboard visible";

/// Record that a string list was drawn this pass. The copy-mode clipboard
/// check runs only while one is on screen: copy mode can last as long as the
/// user likes, and polling the OS clipboard on a timer with no list visible
/// kept the whole app from ever going idle.
pub(in crate::app) fn mark_visible(ctx: &egui::Context) {
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|data| data.insert_temp(egui::Id::unique(VISIBLE_ID), pass));
}

/// Whether a string list was drawn this pass or the one before. The check runs
/// before the panes draw, so the previous pass is the one that says.
fn list_visible(ctx: &egui::Context) -> bool {
    let pass = ctx.cumulative_pass_nr();
    ctx.data(|data| data.get_temp::<u64>(egui::Id::unique(VISIBLE_ID)))
        .is_some_and(|drawn| drawn + 1 >= pass)
}

const CUT_CHECK_ID: &str = "string cut clipboard check";

/// The clipboard's change counter as this build sees it: the system's
/// ([`clipboard_generation`]), or in a test build a stand-in that moves
/// whenever the test clipboard's contents do, which is when the system's would.
///
/// [`clipboard_generation`]: crate::app::ui_kit::clipboard::clipboard_generation
fn generation(_ctx: &egui::Context) -> Option<u64> {
    #[cfg(test)]
    {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        _ctx.data(|data| {
            (
                data.get_temp::<String>(egui::Id::unique(TEST_CLIPBOARD_ID)),
                data.get_temp::<(String, String)>(egui::Id::unique(CLIPBOARD_ID)),
            )
        })
        .hash(&mut hasher);
        Some(hasher.finish())
    }
    #[cfg(not(test))]
    {
        crate::app::ui_kit::clipboard::clipboard_generation()
    }
}

/// Note that the clipboard has been checked at `generation`, so the cut check
/// does not read it again until something changes it.
fn mark_checked(ctx: &egui::Context, generation: Option<u64>) {
    ctx.data_mut(|data| data.insert_temp(egui::Id::unique(CUT_CHECK_ID), generation));
}

/// Once a frame, before the panes draw: end a cut whose source changed, and end
/// the copy mode once the clipboard no longer holds its rows. Returns whether a
/// cut was cancelled, for the status line.
///
/// The clipboard is read only when it may have changed: when the system's change
/// counter moved, when the window regains focus (another program can only have
/// copied while Baboon was in the background), and on the frame after a Copy or
/// Cut shortcut (whose text reaches the clipboard after the frame that saw it).
/// Where the platform keeps no counter, the last two are all there is. Nothing
/// here schedules a repaint of its own, so copy mode no longer keeps the app
/// awake four times a second.
pub(in crate::app) fn refresh_cut(model: &Model, ctx: &egui::Context) -> bool {
    let Some(active) = active(ctx) else { return false };
    let valid = model.kit_index(active.source.kit)
        .and_then(|index| model.kits[index].parsed_tags.get(&active.source.key))
        .is_some_and(|doc| doc.id == active.source.id && doc.dirty.revision() == active.revision);
    if !valid && active.cutting { cancel_cut(ctx); return true; }
    if !list_visible(ctx) { return false; }
    let check_id = egui::Id::unique(CUT_CHECK_ID);
    let (refocused, shortcut) = ctx.input(|input| {
        (
            input.events.iter().any(|event| matches!(event, egui::Event::WindowFocused(true))),
            input.events.iter().any(|event| matches!(event, egui::Event::Copy | egui::Event::Cut)),
        )
    });
    if shortcut {
        // What the shortcut copies reaches the clipboard after this frame:
        // check on the next one.
        ctx.data_mut(|data| data.remove::<Option<u64>>(check_id));
        ctx.request_repaint();
        return false;
    }
    let generation = generation(ctx);
    let changed = match ctx.data(|data| data.get_temp::<Option<u64>>(check_id)) {
        None => true,
        Some(checked) => generation.is_some() && checked != generation,
    };
    if refocused || changed {
        mark_checked(ctx, generation);
        if let Some((text, html)) = read(ctx) {
            let same = html.as_deref().and_then(decode).is_some_and(|(data, visible)| visible == text && data == active.data);
            if !same { cancel_mode(ctx); }
        }
    }
    false
}

fn field(text: &str) -> String {
    if text.contains(['\t', '\r', '\n', '"']) { format!("\"{}\"", text.replace('"', "\"\"")) }
    else { text.to_owned() }
}

fn html_escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

pub(in crate::app) fn encode(data: &RowData, syntax: &TextSyntax) -> Result<(String, String), String> {
    let mut table = "<table>".to_owned();
    let mut text = String::new();
    for row in &data.rows {
        let mut cells = Vec::new();
        if !data.classic { cells.push(row.id.clone().unwrap_or_default()); }
        // Spreadsheet formats mirror the visible columns. The hidden payload
        // below retains every language for whole-row pastes within Baboon.
        cells.push(strings::format_shown(row.texts.get(data.language).and_then(Option::as_deref).unwrap_or_default(), syntax));
        text.push_str(&cells.iter().map(|cell| field(cell)).collect::<Vec<_>>().join("\t"));
        text.push_str("\r\n");
        table.push_str("<tr>");
        for cell in cells {
            let _ = write!(table, "<td>{}</td>", html_escape(&cell));
        }
        table.push_str("</tr>");
    }
    table.push_str("</table>");
    let bytes = serde_json::to_vec(&(data, &text)).map_err(|error| error.to_string())?;
    if bytes.len() > MAX_CLIPBOARD { return Err("The copied rows exceed the clipboard size limit.".to_owned()); }
    let mut html = MARKER.to_owned();
    use std::fmt::Write;
    for byte in bytes { write!(html, "{byte:02x}").unwrap(); }
    html.push_str("-->");
    html.push_str(&table);
    Ok((text, html))
}

fn decode(html: &str) -> Option<(RowData, String)> {
    let encoded = html.split_once(MARKER)?.1.split_once("-->")?.0;
    if encoded.len() > MAX_CLIPBOARD * 2 || !encoded.len().is_multiple_of(2) { return None; }
    let bytes = encoded.as_bytes().as_chunks::<2>().0.iter().map(|pair| {
        let hex = std::str::from_utf8(pair).ok()?;
        u8::from_str_radix(hex, 16).ok()
    }).collect::<Option<Vec<_>>>()?;
    let (data, text): (RowData, String) = serde_json::from_slice(&bytes).ok()?;
    (!data.rows.is_empty() && !data.languages.is_empty() && data.languages.len() <= 64
        && data.language < data.languages.len()
        && (!data.classic || data.languages.len() == 1)
        && data.rows.iter().all(|row| row.texts.len() == data.languages.len()
            && row.id.as_deref().is_none_or(|id| id.trim() == id && !id.contains(['\r', '\n'])))).then_some((data, text))
}

pub(in crate::app) fn write(ctx: &egui::Context, data: &RowData, syntax: &TextSyntax) -> Result<(), String> {
    let (text, html) = encode(data, syntax)?;
    #[cfg(not(test))]
    arboard::Clipboard::new().and_then(|mut clipboard| clipboard.set_html(html.clone(), Some(text.clone())))
        .map_err(|error| format!("Could not write the clipboard: {error}"))?;
    ctx.data_mut(|memory| memory.insert_temp(egui::Id::unique(CLIPBOARD_ID), (text.clone(), html)));
    ctx.data_mut(|memory| memory.remove::<[u8; 32]>(egui::Id::unique(DISMISSED_ID)));
    invalidate_paste_memo(ctx);
    // The clipboard now holds exactly these rows: the copy mode they start has
    // nothing to check until it changes again.
    mark_checked(ctx, generation(ctx));
    #[cfg(test)]
    ctx.copy_text(text);
    Ok(())
}

// How many times the OS clipboard was read, per thread, under `cfg(test)` only: the
// frame harness's `clipboard_reads` column. Each read is two OS calls (text, then HTML),
// and the payload behind them can be 16 MiB.
#[cfg(test)]
thread_local! {
    pub(in crate::app) static CLIPBOARD_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn read(_ctx: &egui::Context) -> Option<(String, Option<String>)> {
    #[cfg(test)]
    {
        CLIPBOARD_READS.with(|reads| reads.set(reads.get() + 1));
        if let Some(text) = _ctx.data(|data| data.get_temp::<String>(egui::Id::unique(TEST_CLIPBOARD_ID))) {
            return Some((text, None));
        }
        _ctx.data(|data| data.get_temp::<(String, String)>(egui::Id::unique(CLIPBOARD_ID))).map(|(text, html)| (text, Some(html)))
    }
    #[cfg(not(test))]
    {
        let mut clipboard = arboard::Clipboard::new().ok()?;
        let text = clipboard.get_text().ok()?;
        let html = clipboard.get().html().ok();
        Some((text, html))
    }
}

/// What the paste payload was last parsed for, and when.
///
/// Three menus ask [`clipboard`] from inside their draw -- the Insert dropdown and both
/// row context-menu closures -- so while one is open the question is asked sixty times a
/// second. Each answer took an `arboard::Clipboard::new()` plus a text read and an HTML
/// read, a SHA-256 over up to `MAX_CLIPBOARD`, a hex decode and a `serde_json` of that
/// payload, or a `delimited_rows` parse of whatever arbitrary text was there (the audit's
/// WP07d-01, the last row in theme 7's disk cluster).
///
/// The memo holds until the system's clipboard change counter moves, so an open menu
/// reads the clipboard once, however long it stays open. Where the platform keeps no
/// counter, it holds for 250 ms instead. The memo is one slot rather than one per list: egui
/// has a single open popup at a time, and a slot that is replaced whenever the scope
/// changes cannot accumulate stale 16 MiB payloads the way a keyed map would.
#[derive(Clone)]
struct PasteMemo {
    scope: PasteScope,
    read_at: f64,
    /// The clipboard's change counter when it was read, where there is one.
    generation: Option<u64>,
    /// Shared, not copied: a menu asks once per frame and the payload can hold every
    /// language of every selected row, so handing back an owned `RowData` made the memo
    /// clone the thing it exists to avoid recomputing (the follow-on `12d2d30e` recorded).
    parsed: Option<std::sync::Arc<RowData>>,
}

/// What a parsed payload was parsed *for*, so a menu drawing over another list can never
/// be handed the wrong rows. The classic/HUD/multilingual shape, the target language, and
/// the language names decide the row shape; the syntax signature decides how text inside
/// a cell is read. Two syntaxes matching on all four counts have the same tables in the
/// same order, which is what makes their parses identical -- Halo 3 and Reach, for
/// instance, and they differ in nothing a paste can see.
type PasteScope = (u8, usize, u64, (bool, usize, usize, usize));

fn paste_scope(list: &StringList, language: usize, syntax: &TextSyntax) -> PasteScope {
    use std::hash::{Hash, Hasher};
    let storage = match list.storage {
        Storage::Multilingual => 0,
        Storage::Classic => 1,
        Storage::HudMessages => 2,
    };
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for name in &list.languages {
        name.name.hash(&mut hasher);
    }
    (
        storage,
        language,
        hasher.finish(),
        (
            syntax.has_glyphs(),
            syntax.glyph_names().len(),
            syntax.keywords().len(),
            syntax.hud_tokens().len(),
        ),
    )
}

/// How long a memo of the paste payload stands where the clipboard keeps no change
/// counter.
const PASTE_RECHECK_SECONDS: f64 = 0.25;

/// Whether a memo read at `read_at` and `then` (the change counter, if any) still
/// answers for the clipboard at `now`: until the counter moves where there is one, and
/// for [`PASTE_RECHECK_SECONDS`] where there is not.
fn memo_is_current(read_at: f64, then: Option<u64>, now: f64, generation: Option<u64>) -> bool {
    match (then, generation) {
        (Some(then), Some(generation)) => then == generation,
        _ => now < read_at + PASTE_RECHECK_SECONDS,
    }
}

/// The parsed paste payload for the list currently drawing, re-read from the clipboard
/// only when it may have changed ([`memo_is_current`]).
pub(in crate::app) fn clipboard(
    ctx: &egui::Context,
    list: &StringList,
    language: usize,
    syntax: &TextSyntax,
) -> Option<std::sync::Arc<RowData>> {
    let scope = paste_scope(list, language, syntax);
    let now = ctx.input(|input| input.time);
    let generation = generation(ctx);
    let key = egui::Id::unique(PASTE_MEMO_ID);
    if let Some(memo) = ctx.data(|data| data.get_temp::<PasteMemo>(key))
        && memo.scope == scope
        && memo_is_current(memo.read_at, memo.generation, now, generation)
    {
        // Without a counter, a menu that is open and idle does not repaint on its own;
        // ask to be woken when the window is next up, so a copy made in another
        // application reaches the menu that is already on screen. With one, that copy
        // took the focus away, and getting it back repaints.
        if generation.is_none() {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(
                read_at_remaining(memo.read_at, now, PASTE_RECHECK_SECONDS),
            ));
        }
        return memo.parsed;
    }
    note_paste_parse();
    let parsed = read_paste_payload(ctx, list, language, syntax);
    ctx.data_mut(|data| {
        data.insert_temp(key, PasteMemo { scope, read_at: now, generation, parsed: parsed.clone() })
    });
    parsed
}

fn read_at_remaining(read_at: f64, now: f64, window: f64) -> f64 {
    (read_at + window - now).max(0.016)
}

// How many times the clipboard was really read and its payload parsed, under
// `cfg(test)` only -- the cumulative-counter shape the other theme-7 rows use, because
// what is being asserted is that a frame did this zero times.
// Counted per thread, like the frame harness's other work counters -- a process-wide
// count would let a parallel test move the number this one is asserting about.
#[cfg(test)]
thread_local! {
    static PASTE_PARSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(in crate::app) fn paste_payload_parses() -> usize {
    PASTE_PARSES.with(std::cell::Cell::get)
}

/// Counted only under `cfg(test)`; a release build pays nothing for the measurement.
fn note_paste_parse() {
    #[cfg(test)]
    PASTE_PARSES.with(|parses| parses.set(parses.get() + 1));
}

const PASTE_MEMO_ID: &str = "string row clipboard memo";

/// Drop the memo: Baboon has just changed what is on the clipboard, and the next menu to
/// ask must see it rather than wait out the window.
fn invalidate_paste_memo(ctx: &egui::Context) {
    ctx.data_mut(|data| data.remove::<PasteMemo>(egui::Id::unique(PASTE_MEMO_ID)));
}

/// One read of the clipboard and its payload. Everything here is expensive enough to be
/// worth throttling: `read` is two OS calls, `fingerprint` hashes the whole payload, and
/// `decode` hex-decodes and deserializes up to 16 MiB.
fn read_paste_payload(
    ctx: &egui::Context,
    list: &StringList,
    language: usize,
    syntax: &TextSyntax,
) -> Option<std::sync::Arc<RowData>> {
    let (text, html) = read(ctx)?;
    let identity = fingerprint(&text, html.as_deref());
    if ctx.data(|memory| memory.get_temp::<[u8; 32]>(egui::Id::unique(CONSUMED_ID))) == Some(identity) { return None; }
    ctx.data_mut(|memory| memory.insert_temp(egui::Id::unique(CURRENT_ID), identity));
    if text.len() > MAX_CLIPBOARD { return None; }
    if let Some((data, _)) = html.as_deref().and_then(decode).filter(|(_, visible)| *visible == text) {
        // External apps can preserve HTML while changing plain text. Do not use
        // stale hidden rows when their visible counterpart no longer matches. The check
        // is `refresh_cut`'s -- it runs once a frame, before the panes draw, and
        // cancels when the clipboard no longer holds the mode's rows. It used to be here
        // as well, which meant a menu opening could quietly end the app's copy mode from
        // inside a draw (WP07d-01).
        if cut(ctx).is_some_and(|active| active.data.token == data.token) && (data.classic != (list.storage == Storage::Classic) || data.hud != (list.storage == Storage::HudMessages)) { return None; }
        let shares_a_language = data.languages.iter()
            .any(|name| list.languages.iter().any(|language| language_key(name) == language_key(&language.name)));
        if !data.classic && !data.hud && list.storage == Storage::Multilingual && !shares_a_language { return None; }
        return Some(std::sync::Arc::new(data));
    }
    // Same: a clipboard holding foreign text ends a stale cut, but that is the check
    // `refresh_cut` makes, not something a frame should do while it is drawing a menu.
    external(&text, list, language, syntax).map(std::sync::Arc::new).ok()
}

/// The rows a paste event brings. Whenever the clipboard can be read, its
/// answer stands: a refusal there (a consumed cut, a cut that cannot land in
/// this storage, an oversized payload) holds for the shortcut as it does for
/// the menu, and plain text there has already been parsed as external rows.
/// Only when the clipboard cannot be read is the event's own text parsed.
pub(in crate::app) fn paste_event_rows(ctx: &egui::Context, text: &str, list: &StringList, language: usize, syntax: &TextSyntax) -> Option<RowData> {
    // A paste is one user event: read afresh rather than trust a memo that may
    // predate the copy being pasted.
    invalidate_paste_memo(ctx);
    if let Some(data) = clipboard(ctx, list, language, syntax) { return Some(Arc::unwrap_or_clone(data)); }
    if read(ctx).is_some() || text.len() > MAX_CLIPBOARD { return None; }
    if ctx.data(|memory| memory.get_temp::<[u8; 32]>(egui::Id::unique(CONSUMED_ID))) == Some(fingerprint(text, None)) { return None; }
    external(text, list, language, syntax).ok()
}

pub(in crate::app) fn external(text: &str, list: &StringList, language: usize, syntax: &TextSyntax) -> Result<RowData, String> {
    let cells = crate::app::export::string_transfer::delimited_rows(text, '\t')?;
    let expected = if list.storage == Storage::Classic { 1 } else { 2 };
    if cells.is_empty() || cells.iter().any(|row| row.len() != expected) { return Err(format!("Paste requires exactly {expected} column(s).")); }
    let rows = cells.into_iter().map(|cells| {
        let shown = super::string_list::shown_input(cells.last().unwrap(), syntax);
        let text = strings::parse_shown(&shown, syntax).map_err(|_| "The clipboard contains an unsupported keyword or invalid string escape.".to_owned())?;
        let id = (expected == 2).then(|| cells[0].clone());
        if id.as_deref().is_some_and(|id| !id.is_empty() && (id.trim() != id || id.contains(['\r', '\n']))) {
            return Err("A String ID cannot contain line breaks or surrounding whitespace.".to_owned());
        }
        Ok(Row { id, texts: vec![Some(text)] })
    }).collect::<Result<Vec<_>, String>>()?;
    Ok(RowData { hud: list.storage == Storage::HudMessages, token: uuid::Uuid::new_v4().to_string(), classic: expected == 1,
        languages: vec![list.languages[language].name.clone()], language: 0, rows })
}

fn language_key(name: &str) -> String {
    name.to_lowercase().chars().filter(char::is_ascii_alphanumeric).collect()
}

pub(in crate::app) fn language_difference(data: &RowData, list: &StringList) -> (Vec<String>, Vec<String>) {
    if data.classic || data.hud || list.storage != Storage::Multilingual { return (Vec::new(), Vec::new()); }
    let missing = data.languages.iter().filter(|name| !list.languages.iter().any(|language| language_key(&language.name) == language_key(name))).cloned().collect();
    let extra = list.languages.iter().filter(|language| !data.languages.iter().any(|name| language_key(name) == language_key(&language.name))).map(|language| language.name.clone()).collect();
    (missing, extra)
}

/// `name` fitted to a HUD message name with room for `suffix` after it.
/// Characters a HUD name cannot hold are dropped and the rest cut at the
/// engine's byte limit, since the engine refuses the whole edit over one bad
/// name. Only ASCII survives, so counting characters counts bytes.
pub(in crate::app) fn fit_hud_name(name: &str, suffix: &str) -> String {
    let room = strings::MAX_HUD_NAME_LEN.saturating_sub(suffix.len());
    let kept: String = name.trim().chars().filter(|c| c.is_ascii() && !c.is_ascii_control() && *c != '=').take(room).collect();
    let kept = kept.trim();
    let kept = if kept.is_empty() { "new_string" } else { kept };
    format!("{kept}{suffix}")
}

/// `id` with `_copy` (or `_copy_2`, `_copy_3`, …) added, unused by any id in
/// `taken`, which it joins. Every copy of a string ID is named this way:
/// Duplicate, a pasted row whose id is taken, and a row dragged into a group
/// as a copy (owner's choice, 2026-12-05).
pub(in crate::app::editor) fn unused_copy_id(id: &str, taken: &mut BTreeSet<String>, storage: Storage) -> String {
    unused_copy_id_where(id, storage, |candidate| taken.insert(candidate.to_owned()))
}

/// [`unused_copy_id`], with the first candidate `claim` accepts (and
/// records): for a caller that must also keep clear of names it reserves.
pub(in crate::app::editor) fn unused_copy_id_where(id: &str, storage: Storage, mut claim: impl FnMut(&str) -> bool) -> String {
    for number in 1.. {
        let suffix = if number == 1 { "_copy".to_owned() } else { format!("_copy_{number}") };
        let candidate = if storage == Storage::HudMessages { fit_hud_name(id, &suffix) } else { format!("{id}{suffix}") };
        if claim(&candidate) { return candidate; }
    }
    unreachable!()
}

/// A pasted row's id: its own when no other row has it, else a copy's
/// ([`unused_copy_id`]).
fn numbered_id(id: &str, taken: &mut BTreeSet<String>, storage: Storage) -> String {
    let id = if id.is_empty() { "new_string" } else { id };
    // A HUD name is fitted even when it is already unique: a long or
    // non-ASCII name would otherwise fail the whole paste.
    let fitted = (storage == Storage::HudMessages).then(|| fit_hud_name(id, ""));
    let id = fitted.as_deref().unwrap_or(id);
    if taken.insert(id.to_owned()) { return id.to_owned(); }
    unused_copy_id(id, taken, storage)
}

pub(in crate::app) struct PastePlan {
    pub rows: Vec<StringEntry>,
    pub selected: BTreeSet<usize>,
}

pub(in crate::app) fn plan(list: &StringList, data: &RowData, language: usize, selected: &BTreeSet<usize>, mode: PasteMode, local_cut: &BTreeSet<usize>) -> Result<PastePlan, String> {
    if data.rows.is_empty() { return Err("The clipboard has no string rows.".to_owned()); }
    let start = match mode {
        PasteMode::Below => selected.last().map_or(list.entries.len(), |index| index + 1),
        _ => selected.first().copied().unwrap_or(list.entries.len()),
    }.min(list.entries.len());
    let mut rows: Vec<_> = list.entries.iter().cloned().enumerate().map(|(index, row)| (Some(index), row, false)).collect();
    for (offset, row) in data.rows.iter().enumerate() {
        let at = start + offset;
        let mut entry = if mode == PasteMode::Overwrite { list.entries.get(at).cloned().unwrap_or_else(|| list.new_entry()) } else { list.new_entry() };
        entry.id = list.storage.has_ids().then(|| row.id.clone().unwrap_or_default());
        if list.storage != Storage::Multilingual {
            entry.texts = vec![row.texts.get(if data.classic { 0 } else { data.language }).cloned().flatten()];
        } else if data.classic || data.hud {
            entry.texts[language] = row.texts.first().cloned().flatten();
        } else {
            let mut matched = false;
            for (column, source) in data.languages.iter().enumerate() {
                if let Some(target) = list.languages.iter().position(|language| language_key(&language.name) == language_key(source)) {
                    entry.texts[target] = row.texts.get(column).cloned().flatten();
                    matched = true;
                }
            }
            if !matched { return Err("The clipboard and destination have no matching languages.".to_owned()); }
        }
        if entry.texts.iter().flatten().any(|text| text.encode_utf16().count() > list.max_text_units()) { return Err("A pasted string exceeds this engine's string length limit.".to_owned()); }
        if mode == PasteMode::Overwrite && at < rows.len() { rows[at] = (Some(at), entry, true); }
        else { rows.insert(at, (None, entry, true)); }
    }
    rows.retain(|(origin, _, pasted)| *pasted || !origin.is_some_and(|index| local_cut.contains(&index)));
    let mut taken = rows.iter().filter(|(_, _, pasted)| !pasted).filter_map(|(_, row, _)| row.id.clone()).collect();
    let mut selected = BTreeSet::new();
    for (index, (_, row, pasted)) in rows.iter_mut().enumerate() {
        if *pasted {
            selected.insert(index);
            if let Some(id) = &mut row.id { *id = numbered_id(id, &mut taken, list.storage); }
        }
    }
    Ok(PastePlan { rows: rows.into_iter().map(|(_, row, _)| row).collect(), selected })
}

pub(in crate::app) fn replace_ops(list: &StringList, rows: Vec<StringEntry>, game: Option<GameId>) -> DeferredOps {
    let mut edits = Vec::new();
    if !list.entries.is_empty() { edits.push(StringListEdit::Remove { indices: (0..list.entries.len()).collect() }); }
    if !rows.is_empty() { edits.push(StringListEdit::Insert { at: 0, entries: rows }); }
    DeferredOps { string_list_ops: edits.into_iter().map(|edit| crate::core::document::ops::StringListOp { game, edit }).collect(), ..Default::default() }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A copied id takes `_copy`, then `_copy_2`, `_copy_3`, … (owner's
    /// choice), and a pasted row keeps its own id while no row has it.
    #[test]
    fn copied_ids_take_copy_then_numbered_copy_suffixes() {
        let mut taken = BTreeSet::from(["a".to_owned()]);
        assert_eq!(unused_copy_id("a", &mut taken, Storage::Multilingual), "a_copy");
        assert_eq!(unused_copy_id("a", &mut taken, Storage::Multilingual), "a_copy_2");
        assert_eq!(numbered_id("a", &mut taken, Storage::Multilingual), "a_copy_3");
        assert_eq!(numbered_id("b", &mut taken, Storage::Multilingual), "b");
        assert!(taken.contains("a_copy_3") && taken.contains("b"));
    }

    #[test]
    fn a_pasted_hud_name_that_is_already_unique_is_still_fitted_to_the_engine_limit() {
        let mut taken = BTreeSet::new();
        let long = "a_hud_message_name_that_runs_well_past_the_limit";
        let fitted = numbered_id(long, &mut taken, Storage::HudMessages);
        assert!(strings::validate_hud_name(&fitted).is_ok(), "{fitted}");
        let accented = numbered_id("caf\u{e9}_message", &mut taken, Storage::HudMessages);
        assert!(strings::validate_hud_name(&accented).is_ok(), "{accented}");
        let again = numbered_id(long, &mut taken, Storage::HudMessages);
        assert!(strings::validate_hud_name(&again).is_ok(), "{again}");
        assert_ne!(again, fitted);
        // Multilingual IDs have no such limit and stay as written.
        assert_eq!(numbered_id(long, &mut taken, Storage::Multilingual), long);
    }

    #[test]
    fn the_copy_mode_clipboard_check_waits_for_a_visible_string_list() {
        let ctx = egui::Context::default();
        assert!(!list_visible(&ctx), "no string list has been drawn");
        mark_visible(&ctx);
        assert!(list_visible(&ctx));
    }

    fn list(classic: bool, names: &[&str]) -> StringList {
        let path = crate::core::bundled::locate_definitions_root().join(if classic { "haloce_mcc/unicode_string_list.json" } else { "halo3_mcc/multilingual_unicode_string_list.json" });
        let tag = TagFile::new(path).unwrap();
        let mut list = strings::read_string_list(&tag).unwrap();
        list.entries = names.iter().map(|name| {
            let mut entry = list.new_entry();
            entry.id = (!classic).then(|| (*name).to_owned());
            for (index, text) in entry.texts.iter_mut().enumerate() { *text = Some(format!("{name}:{index}")); }
            entry
        }).collect();
        list
    }

    fn data(list: &StringList, indices: &[usize]) -> RowData {
        RowData { hud: list.storage == Storage::HudMessages, token: "test-token".to_owned(), classic: list.storage == Storage::Classic,
            languages: list.languages.iter().map(|language| language.name.clone()).collect(), language: 0,
            rows: indices.iter().map(|&index| Row { id: list.entries[index].id.clone(), texts: list.entries[index].texts.clone() }).collect() }
    }

    fn ids(rows: &[StringEntry]) -> Vec<&str> { rows.iter().map(|row| row.id.as_deref().unwrap()).collect() }

    #[test]
    fn insertion_at_a_destination_row_preserves_local_cut_ids_and_all_languages() {
        let list=list(false,&["A_one","B_one","A_two","plain"]);
        let source=data(&list,&[3]);
        let moved=plan(&list,&source,0,&BTreeSet::from([1]),PasteMode::Above,&BTreeSet::from([3])).unwrap();
        assert_eq!(ids(&moved.rows),vec!["A_one","plain","B_one","A_two"]);
        assert_eq!(moved.rows[1].texts,list.entries[3].texts);
        assert_eq!(moved.selected,BTreeSet::from([1]));
    }

    #[test]
    fn overwrite_inserts_append_and_noncontiguous_copies_use_numbered_names() {
        let list = list(false, &["A", "B", "C", "D", "E", "F"]);
        let source = data(&list, &[1, 3, 5]);
        let pasted = plan(&list, &source, 0, &BTreeSet::from([4, 5]), PasteMode::Overwrite, &BTreeSet::new()).unwrap();
        assert_eq!(ids(&pasted.rows), ["A", "B", "C", "D", "B_copy", "D_copy", "F"]);
        assert_eq!(pasted.selected, BTreeSet::from([4, 5, 6]));
        assert_eq!(pasted.rows[4].texts, list.entries[1].texts, "hidden languages are copied too");
        let inserted = plan(&list, &source, 0, &BTreeSet::from([1, 4]), PasteMode::Below, &BTreeSet::new()).unwrap();
        assert_eq!(ids(&inserted.rows), ["A", "B", "C", "D", "E", "B_copy", "D_copy", "F_copy", "F"]);
        let above = plan(&list, &source, 0, &BTreeSet::from([1, 4]), PasteMode::Above, &BTreeSet::new()).unwrap();
        assert_eq!(above.selected, BTreeSet::from([1, 2, 3]));
    }

    #[test]
    fn overlapping_cut_reuses_destination_rows_and_deletes_only_unused_sources() {
        let list = list(false, &["A", "B", "C", "D", "E", "F"]);
        let source = data(&list, &[1, 2]);
        let selected = BTreeSet::from([1, 2]);
        let moved = plan(&list, &source, 0, &BTreeSet::from([2]), PasteMode::Overwrite, &selected).unwrap();
        assert_eq!(ids(&moved.rows), ["A", "B", "C", "E", "F"]);
        assert_eq!(moved.selected, BTreeSet::from([1, 2]));
        assert_eq!(moved.rows[1].texts, list.entries[1].texts);
        assert_eq!(moved.rows[2].texts, list.entries[2].texts);
        for mode in [PasteMode::Above, PasteMode::Below, PasteMode::Overwrite] {
            let unchanged = plan(&list, &source, 0, &selected, mode, &selected).unwrap();
            assert_eq!(unchanged.rows, list.entries, "moving onto the original group is a no-op: {mode:?}");
        }
    }

    #[test]
    fn spreadsheet_input_converts_unicode_and_breaks_preserves_other_languages() {
        let list = list(false, &["A", "B"]);
        let syntax = crate::app::strings_syntax::text_syntax(None, Some(GameId::Halo3));
        let data = external("A\t\"日本語\n\u{E100}\"\r\n\tnew", &list, 0, &syntax).unwrap();
        let result = plan(&list, &data, 0, &BTreeSet::from([0]), PasteMode::Overwrite, &BTreeSet::new()).unwrap();
        assert_eq!(result.rows[0].texts[0].as_deref(), Some("日本語\n\u{E100}"));
        assert_eq!(result.rows[0].texts[1], list.entries[0].texts[1]);
        assert_eq!(result.rows[1].id.as_deref(), Some("new_string"));
        let blank = external("A\t", &list, 0, &syntax).unwrap();
        assert_eq!(plan(&list, &blank, 0, &BTreeSet::from([0]), PasteMode::Overwrite, &BTreeSet::new()).unwrap().rows[0].texts[0].as_deref(), Some(""));
        for invalid in ["one cell", "a\tb\tc", "a\tb\nwrong", "\"unterminated"] { assert!(external(invalid, &list, 0, &syntax).is_err(), "{invalid}"); }
    }

    #[test]
    fn ce_conversion_uses_selected_language_and_native_unicode_values() {
        let multilingual = list(false, &["A"]);
        let classic = list(true, &[]);
        let mut source = data(&multilingual, &[0]);
        source.language = 1;
        source.rows[0].texts[1] = Some("日本語 \u{E100}\r\n".to_owned());
        let converted = plan(&classic, &source, 0, &BTreeSet::new(), PasteMode::Overwrite, &BTreeSet::new()).unwrap();
        assert_eq!(converted.rows[0].id, None);
        assert_eq!(converted.rows[0].texts[0].as_deref(), Some("日本語 \u{E100}\r\n"));
        let classic_source = list(true, &["CE"]);
        let converted = plan(&multilingual, &data(&classic_source, &[0]), 2, &BTreeSet::new(), PasteMode::Above, &BTreeSet::new()).unwrap();
        assert_eq!(converted.rows[1].id.as_deref(), Some("new_string"));
        assert_eq!(converted.rows[1].texts[2], classic_source.entries[0].texts[0]);
        assert!(converted.rows[1].texts[1].is_none());
        assert!(external("one\r\ntwo", &classic, 0, &TextSyntax::unknown()).is_ok());
        assert_eq!(external("one\r\n\r\ntwo\r\n", &classic, 0, &TextSyntax::unknown()).unwrap().rows.len(), 3);
        assert_eq!(external("\r\n", &classic, 0, &TextSyntax::unknown()).unwrap().rows[0].texts[0].as_deref(), Some(""));
        assert!(external("id\ttext", &classic, 0, &TextSyntax::unknown()).is_err());
    }

    #[test]
    fn clipboard_keeps_all_languages_internally_and_only_visible_columns_externally() {
        let classic = data(&list(true, &["CE"]), &[0]);
        let list = list(false, &["A", "B"]);
        let mut source = data(&list, &[0, 1]);
        source.rows[0].texts[0] = Some("Quote \" comma, tab\tline\n\u{E100}".to_owned());
        let syntax = crate::app::strings_syntax::text_syntax(None, Some(GameId::Halo3));
        let (text, html) = encode(&source, &syntax).unwrap();
        assert!(text.starts_with("A\t"));
        assert!(!text.contains("String ID"));
        assert!(text.contains("&a_button"));
        let (decoded, visible) = decode(&html).unwrap();
        assert_eq!(decoded, source);
        assert_eq!(visible, text);
        let cells = crate::app::export::string_transfer::delimited_rows(&text, '\t').unwrap();
        assert_eq!(cells.len(), 2);
        assert_eq!(cells[0].len(), 2);
        assert_eq!(cells[0][1], strings::format_shown(source.rows[0].texts[0].as_deref().unwrap(), &syntax));
        let table = html.split_once("-->").unwrap().1;
        assert_eq!(table.matches("<td>").count(), 4);
        assert_eq!(table.matches("<tr>").count(), 2);
        source.language = 1;
        let (other_text, other_html) = encode(&source, &syntax).unwrap();
        let other_cells = crate::app::export::string_transfer::delimited_rows(&other_text, '\t').unwrap();
        assert_eq!(other_cells[0], ["A", source.rows[0].texts[1].as_deref().unwrap()]);
        assert_eq!(decode(&other_html).unwrap().0, source);
        source.language = 0;
        let ctx = egui::Context::default();
        ctx.data_mut(|memory| memory.insert_temp(egui::Id::unique(CLIPBOARD_ID), (text, html.clone())));
        assert_eq!(*clipboard(&ctx, &list, 0, &syntax).unwrap(), source);
        ctx.data_mut(|memory| memory.insert_temp(egui::Id::unique(CLIPBOARD_ID), ("Changed\ttext".to_owned(), html)));
        // The payload is memoized for a window (see `clipboard`), and this changed it
        // behind the memo's back -- dropping it is what `write` does when Baboon itself
        // copies, so the next ask reads again.
        ctx.data_mut(|data| data.remove::<PasteMemo>(egui::Id::unique(PASTE_MEMO_ID)));
        assert_eq!(clipboard(&ctx, &list, 0, &syntax).unwrap().rows[0].id.as_deref(), Some("Changed"));
        assert!(decode("<!--BABOON_STRING_ROWS_V1:invalid-->").is_none());
        let (text, html) = encode(&classic, &TextSyntax::unknown()).unwrap();
        assert_eq!(crate::app::export::string_transfer::delimited_rows(&text, '\t').unwrap()[0].len(), 1);
        assert_eq!(html.split_once("-->").unwrap().1.matches("<td>").count(), 1);
    }
    /// Forty asks from an open menu cost one clipboard read; the window expires, and a
    /// copy Baboon makes itself is visible immediately (WP07d-01).
    /// Forty asks from an open menu share one payload. The memo used to hand back an
    /// owned `RowData`, so it cloned every row of every language of the payload once per
    /// frame -- the copy the window was supposed to have made unnecessary -- and the only
    /// deep copy left is the paste the user actually commits.
    #[test]
    fn a_menu_reading_the_paste_payload_copies_no_rows() {
        use std::sync::Arc;

        let list = list(false, &["A", "B"]);
        let source = data(&list, &[0, 1]);
        let syntax = crate::app::strings_syntax::text_syntax(None, Some(GameId::Halo3));
        let ctx = crate::app::loose_fixture::ctx();
        let (text, html) = encode(&source, &syntax).unwrap();
        ctx.data_mut(|memory| memory.insert_temp(egui::Id::unique(CLIPBOARD_ID), (text, html)));

        let before = row_data_copies();
        let mut first = None;
        for frame in 0..40 {
            let payload = clipboard(&ctx, &list, 0, &syntax).expect("the payload is offered");
            assert_eq!(*payload, source, "frame {frame} changed the payload");
            let _ = first.get_or_insert(payload);
        }
        assert_eq!(
            row_data_copies(),
            before,
            "forty frames of an open menu deep-copied the paste payload {} times",
            row_data_copies() - before
        );
        assert!(
            Arc::ptr_eq(
                &first.expect("a payload"),
                &clipboard(&ctx, &list, 0, &syntax).expect("the same payload")
            ),
            "every frame gets the same rows, which is what makes copying none possible"
        );

        // A committed paste is different work: applying it needs owned rows, and it
        // happens once per user action.
        let before = row_data_copies();
        let pasted = clipboard(&ctx, &list, 0, &syntax)
            .map(Arc::unwrap_or_clone)
            .expect("the payload is still there");
        assert_eq!(pasted, source);
        assert_eq!(
            row_data_copies() - before,
            1,
            "taking the rows out of the memo should cost exactly one copy, when it costs one"
        );
    }

    #[test]
    fn a_paste_shortcut_honours_a_refused_clipboard_instead_of_reparsing_its_text() {
        let list = list(false, &["A", "B"]);
        let syntax = crate::app::strings_syntax::text_syntax(None, Some(GameId::Halo3));
        let ctx = crate::app::loose_fixture::ctx();
        let text = "pasted_id\tpasted text".to_owned();
        ctx.data_mut(|memory| memory.insert_temp(egui::Id::unique("test string row clipboard"), text.clone()));
        assert!(paste_event_rows(&ctx, &text, &list, 0, &syntax).is_some(), "plain rows on the clipboard paste");
        // The cut these rows came from has been consumed: the clipboard refuses
        // them, and the shortcut must not paste them again as a fresh copy.
        // Consuming drops the paste memo as well, as `consume_cut` does.
        ctx.data_mut(|memory| memory.insert_temp(egui::Id::unique(CONSUMED_ID), fingerprint(&text, None)));
        invalidate_paste_memo(&ctx);
        assert!(clipboard(&ctx, &list, 0, &syntax).is_none());
        assert!(paste_event_rows(&ctx, &text, &list, 0, &syntax).is_none());
    }

    /// An open menu reads the clipboard once and then only when its change counter
    /// moves: not once a frame, and not on a clock either.
    #[test]
    fn the_paste_payload_is_read_again_only_when_the_clipboard_changes() {
        let list = list(false, &["A", "B"]);
        let source = data(&list, &[0]);
        let syntax = crate::app::strings_syntax::text_syntax(None, Some(GameId::Halo3));
        let ctx = crate::app::loose_fixture::ctx();
        let (text, html) = encode(&source, &syntax).unwrap();
        ctx.data_mut(|memory| memory.insert_temp(egui::Id::unique(CLIPBOARD_ID), (text, html)));

        let before = paste_payload_parses();
        for frame in 0..40 {
            assert_eq!(
                clipboard(&ctx, &list, 0, &syntax).as_deref(),
                Some(&source),
                "frame {frame} read the payload differently"
            );
        }
        assert_eq!(
            paste_payload_parses(),
            before + 1,
            "forty frames of an open menu re-read and re-parsed the clipboard {} times",
            paste_payload_parses() - before
        );

        // Five seconds on, with nothing copied, the memo still answers.
        crate::app::run_ui_test(
            &ctx,
            crate::app::loose_fixture::screen(Vec::new(), 5.0),
            |ui| {
                assert_eq!(clipboard(ui.ctx(), &list, 0, &syntax).as_deref(), Some(&source));
            },
        );
        assert_eq!(paste_payload_parses(), before + 1, "an unchanged clipboard was read again on a clock");

        // A copy made in another application moves the counter, and the menu sees it.
        ctx.data_mut(|memory| memory.insert_temp(egui::Id::unique(TEST_CLIPBOARD_ID), "other_id\tother text".to_owned()));
        assert!(
            clipboard(&ctx, &list, 0, &syntax).is_some_and(|rows| rows.rows[0].id.as_deref() == Some("other_id")),
            "the menu kept the payload from before the copy made elsewhere"
        );
        assert_eq!(paste_payload_parses(), before + 2);
        ctx.data_mut(|memory| memory.remove::<String>(egui::Id::unique(TEST_CLIPBOARD_ID)));

        // And a copy Baboon makes is seen at once.
        write(&ctx, &data(&list, &[1]), &syntax).unwrap();
        assert!(
            clipboard(&ctx, &list, 0, &syntax).is_some_and(|rows| rows.rows[0].id.as_deref() == Some("B")),
            "write() left the memo holding the previous payload"
        );
        assert_eq!(paste_payload_parses(), before + 3);
    }

    /// Where the platform keeps no change counter, the memo falls back to a 250 ms
    /// clock; where it does, the clock plays no part.
    #[test]
    fn a_memo_stands_until_the_counter_moves_or_else_for_a_quarter_second() {
        assert!(memo_is_current(0.0, Some(7), 100.0, Some(7)));
        assert!(!memo_is_current(0.0, Some(7), 0.0, Some(8)));
        assert!(memo_is_current(1.0, None, 1.2, None));
        assert!(!memo_is_current(1.0, None, 1.3, None));
        // A counter that appears or vanishes cannot be compared: the clock decides.
        assert!(!memo_is_current(1.0, Some(7), 1.3, None));
    }

    /// Reading the clipboard is a question, not an edit: asking it from a menu draw no
    /// longer ends the app's copy mode (WP07d-01). `refresh_cut`, which the frame calls
    /// once, owns that check -- and the application-level tests that depend on
    /// a stale cut being dropped still pass.
    #[test]
    fn escape_ends_only_an_active_row_mode_and_leaves_a_foreign_copy_insertable() {
        let list = list(false, &["A", "B"]);
        let ctx = crate::app::loose_fixture::ctx();
        ctx.data_mut(|memory| memory.insert_temp(egui::Id::unique("test string row clipboard"), "copied_id\tcopied text".to_owned()));
        ctx.data_mut(|memory| memory.insert_temp(egui::Id::unique(CURRENT_ID), fingerprint("copied_id\tcopied text", None)));
        assert!(!escape_dismisses(&ctx), "no row mode is active, so Escape has nothing to end");
        assert!(insert_active(&ctx), "rows copied elsewhere stay insertable");
        set_active(&ctx, ActiveRows {
            cutting: true,
            source: RowDocument { kit: KitId(0), key: "tag".to_owned(), id: 1 },
            revision: 0,
            indices: [0].into_iter().collect(),
            data: RowData { token: "token".to_owned(), ..data(&list, &[0]) },
        });
        assert!(escape_dismisses(&ctx), "an active cut with nothing focused ends on Escape");
    }

    #[test]
    fn asking_for_the_paste_payload_does_not_cancel_the_copy_mode() {
        let list = list(false, &["A", "B"]);
        let syntax = crate::app::strings_syntax::text_syntax(None, Some(GameId::Halo3));
        let ctx = crate::app::loose_fixture::ctx();
        write(&ctx, &data(&list, &[0]), &syntax).unwrap();
        set_active(
            &ctx,
            ActiveRows {
                cutting: false,
                source: RowDocument {
                    kit: KitId(0),
                    key: "tag".to_owned(),
                    id: 1,
                },
                revision: 0,
                indices: [1].into_iter().collect(),
                data: RowData { token: "other-token".to_owned(), ..data(&list, &[1]) },
            },
        );

        assert!(
            clipboard(&ctx, &list, 0, &syntax).is_some(),
            "the payload on the clipboard is still offered to the menu"
        );
        assert!(
            active(&ctx).is_some(),
            "asking the clipboard from inside a draw cancelled the app's copy mode"
        );
        // A second ask is the memo, so the mode cannot be cancelled on a later frame
        // either.
        assert!(clipboard(&ctx, &list, 0, &syntax).is_some());
        assert!(active(&ctx).is_some());
    }


    #[test]
    fn language_columns_match_by_name_and_missing_columns_are_reported() {
        let list = list(false, &["A"]);
        let mut source = data(&list, &[0]);
        source.languages.swap(0, 1);
        source.rows[0].texts.swap(0, 1);
        let pasted = plan(&list, &source, 0, &BTreeSet::from([0]), PasteMode::Overwrite, &BTreeSet::new()).unwrap();
        assert_eq!(pasted.rows, list.entries);
        source.languages[0] = "Unsupported language".to_owned();
        let (missing, extra) = language_difference(&source, &list);
        assert_eq!(missing, ["Unsupported language"]);
        assert_eq!(extra, [list.languages[1].name.clone()]);
    }
}
