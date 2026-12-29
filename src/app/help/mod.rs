//! Help: the in-app documentation window, tutorials, HaloScript docs, field
//! docs, tag compatibility and map names.

use super::*;
use crate::app::editor::field_display_meta;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::app) enum HelpPanelTab {
    About,
    Doc,
    Tutorials,
    ScriptDoc,
    TagCompat,
    MapNames,
}

pub(in crate::app) mod docs;
pub(in crate::app) use docs::*;
mod markdown;
pub(in crate::app) mod script_docs;
pub(in crate::app) use script_docs::*;
pub(in crate::app) mod field_docs;
pub(in crate::app) use field_docs::*;
pub(in crate::app) mod tutorials;
pub(in crate::app) use tutorials::*;
pub(in crate::app) mod tag_compat;
pub(in crate::app) use tag_compat::*;
pub(in crate::app) mod map_names;
pub(in crate::app) use map_names::*;
pub(in crate::app) mod window;
pub(in crate::app) use window::HelpWindow;

pub(in crate::app) const FOLDER_BROWSER_HELP_SECTION: &str = "Folder Browser";
pub(in crate::app) const STRING_EDITOR_HELP_SECTION: &str = "Strings Editor";
pub(in crate::app) const FIND_REPLACE_HELP_SECTION: &str = "Find and Replace";
pub(in crate::app) const RENAMING_HELP_SECTION: &str = "Renaming";
pub(in crate::app) const PORTING_HELP_SECTION: &str = "Porting Tags";
pub(in crate::app) const MODEL_PREVIEW_HELP_SECTION: &str = "Model Preview";
pub(in crate::app) const HUD_PREVIEW_HELP_SECTION: &str = "HUD Preview";
pub(in crate::app) const AI_OBJECTIVES_HELP_SECTION: &str = "AI Objectives";
pub(in crate::app) const SOUND_PLAYER_HELP_SECTION: &str = "Sound Player";
pub(in crate::app) const BLOCK_EDITING_HELP_SECTION: &str = "Block and array editing";
pub(in crate::app) const COMPARING_TAGS_HELP_SECTION: &str = "Comparing tags";

/// A bundled SQLite database a Help tab opens on first use: not yet tried,
/// open, or refused with the reason the tab shows instead.
enum LazyDatabase {
    Unloaded,
    Loaded(rusqlite::Connection),
    Failed(String),
}

impl LazyDatabase {
    /// Why the database could not be opened or read, once it failed.
    fn error(&self) -> Option<&str> {
        match self {
            LazyDatabase::Failed(error) => Some(error),
            _ => None,
        }
    }
}

/// `text` made literal for a SQL `LIKE ... ESCAPE '\'` pattern. Tag group
/// and HaloScript names are full of underscores, which `LIKE` would otherwise
/// read as "any one character".
fn escape_like(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        if matches!(character, '\\' | '%' | '_') {
            escaped.push('\\');
        }
        escaped.push(character);
    }
    escaped
}

/// Help: the About and help windows, tutorials, HaloScript and field docs, tag
/// compatibility and map names.
pub(in crate::app) struct HelpFeature {
    /// The documentation and tutorials, read once per session and shared
    /// with every Help window opened over them.
    pub(in crate::app) docs: Rc<HelpDocsState>,
    pub(in crate::app) tutorials: Rc<TutorialsState>,
    /// Parsed-once documentation overlay (help/units + explanations) per group
    /// JSON, keyed by definition file path. Built lazily during render.
    pub(in crate::app) def_docs_cache: HashMap<PathBuf, std::sync::Arc<DefDocs>>,
}

/// What Help can be asked to do.
pub(in crate::app) enum HelpCommand {
    /// Open the Help window on this tab.
    Open(HelpPanelTab),
    /// Open the documentation directly on one dedicated section.
    ShowDocSection(&'static str),
    /// Open Help on the compatibility of one tag group crossing from one game
    /// to another.
    ShowTagCompat {
        source_game: GameId,
        target_game: GameId,
        group: String,
    },
    /// Ask where to write the compatibility rows on show, and write them.
    ExportTagCompatSheet,
}

impl Baboon {
    pub(in crate::app) fn apply_help_command(&mut self, command: HelpCommand) {
        match command {
            // Only a feature's About button lifts Help above dialogs. Opened
            // any other way it is an ordinary window again, so it does not
            // stay over every modal shown for as long as it is open.
            HelpCommand::Open(tab) => {
                let help = self.help_window();
                help.tab = tab;
                help.above_dialogs = false;
            }
            HelpCommand::ShowDocSection(section) => {
                let help = self.help_window();
                help.tab = HelpPanelTab::Doc;
                help.doc_section = Some(section.to_owned());
                help.doc_reveal_selection = true;
                help.above_dialogs = true;
            }
            HelpCommand::ShowTagCompat {
                source_game,
                target_game,
                group,
            } => {
                let help = self.help_window();
                help.tag_compat.ensure_loaded(&locate_help_docs_root());
                help.tag_compat.focus(source_game, target_game, &group);
                help.tab = HelpPanelTab::TagCompat;
                help.above_dialogs = false;
            }
            HelpCommand::ExportTagCompatSheet => self.export_tag_compat_sheet(),
        }
    }

    /// The open Help window, opening it on About if it is not.
    fn help_window(&mut self) -> &mut HelpWindow {
        // Failed loads are recoverable after documentation files are repaired.
        // Retry on an explicit Help request rather than caching the error for
        // the entire session or retrying file I/O on every rendered frame.
        if matches!(self.help.docs.as_ref(), HelpDocsState::Failed(_)) {
            self.help.docs = Rc::new(HelpDocsState::load());
            if let Some(window) = self.dialogs.get_mut::<HelpWindow>() {
                window.docs = self.help.docs.clone();
            }
        }
        if self.dialogs.get::<HelpWindow>().is_none() {
            self.dialogs
                .open(HelpWindow::new(&self.help, HelpPanelTab::About));
        }
        self.dialogs.get_mut::<HelpWindow>().expect("just opened")
    }
}
