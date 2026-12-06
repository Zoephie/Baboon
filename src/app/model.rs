//! The application model: the state every feature reads.
//!
//! Open kits and which one is active, the live preferences, the default tag
//! names and the status line. Held apart from the features' own state so a
//! draw can read all of it, through [`super::Ctx`], while holding its
//! feature's state mutably.

use super::*;
use crate::app::kits::Kit;

/// The application model: open kits and the active one, the live preferences,
/// the default tag names and the status line.
pub(in crate::app) struct Model {
    /// Shared, not copied: every source load hands it to its worker, and a
    /// kit's own names are seeded from it.
    pub(in crate::app) default_names: Arc<TagNameIndex>,
    /// Every open kit: the content store of the multi-kit model, each owning
    /// its source and all state scoped to it. **Never empty** — an unloaded
    /// Baboon holds one empty workspace kit, so readers of per-kit state need
    /// no "nothing loaded" special case. Cross-frame references use [`KitId`],
    /// never a position, since positions shift when a kit closes.
    pub(in crate::app) kits: Vec<Kit>,
    /// Index into `kits` of the kit the browser, tabs, and editor act on.
    /// Always a valid index; kept in range whenever `kits` changes.
    pub(in crate::app) active: usize,
    /// Monotonic [`KitId`] allocator; ids are never reused.
    pub(in crate::app) next_kit_id: u64,
    /// The live preferences: what Settings edits and every reader consults.
    /// `browser_mode` / `browser_sort` here are only the seed a new workspace
    /// starts from — each kit keeps its own — and [`Baboon::current_prefs`]
    /// takes the focused kit's when it writes them out.
    pub(in crate::app) prefs: GuiPrefs,
    /// The status line. Write it through [`Model::info`], [`Model::warning`]
    /// and [`Model::error`], which say what kind of message it is.
    pub(in crate::app) status: Status,
    /// Every keyword in the user's order, with its spelling and colour: one
    /// list for every game. Which tags carry which is each kit's
    /// [`Kit::keywords`].
    /// Behind an `Arc` so a frame can take the catalog the browser's tables draw from
    /// without copying it; edit through [`Model::keyword_catalog_mut`].
    pub(in crate::app) keyword_catalog:
        std::sync::Arc<crate::core::keyword_catalog::KeywordCatalog>,
}

impl Model {
    /// Put a progress or result message on the status line.
    pub(in crate::app) fn info(&mut self, text: impl Into<std::borrow::Cow<'static, str>>) {
        self.status = Status::info(text);
    }

    /// Put a caution or refusal on the status line.
    pub(in crate::app) fn warning(&mut self, text: impl Into<std::borrow::Cow<'static, str>>) {
        self.status = Status::warning(text);
    }

    /// Put a failure on the status line.
    pub(in crate::app) fn error(&mut self, text: impl Into<std::borrow::Cow<'static, str>>) {
        self.status = Status::error(text);
    }

    /// Put a message of a kind chosen elsewhere on the status line.
    pub(in crate::app) fn set_status(&mut self, status: Status) {
        self.status = status;
    }

    /// Blank the status line.
    pub(in crate::app) fn clear_status(&mut self) {
        self.status.clear();
    }

    /// The catalog, uniquely owned for an edit. Readers go through the `Arc` they were
    /// given, so a frame never copies the catalog; `Arc::make_mut` copies it only when a
    /// frame is still holding one, which is once per keyword the user changes -- a
    /// keystroke, not a frame.
    pub(in crate::app) fn keyword_catalog_mut(
        &mut self,
    ) -> &mut crate::core::keyword_catalog::KeywordCatalog {
        std::sync::Arc::make_mut(&mut self.keyword_catalog)
    }
}
